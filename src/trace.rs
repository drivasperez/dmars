//! Single-round trace driver: drives `Battle` one step at a time,
//! emitting a structured event stream for either human (`-o trace`) or
//! machine (`-o events`, NDJSON) consumption.
//!
//! The driver is the debugger's raw surface area. It lets the caller:
//!   * focus on a subset of warriors (`focus_warriors`),
//!   * stop as soon as a specific `(warrior, pc)` pair fires
//!     (`break_on_pc`),
//!   * cap the total number of emitted step events
//!     (`max_trace_cycles`),
//!   * snapshot core-memory writes and pspace `last_result` changes
//!     per step (always on — cheap next to the I/O cost of emitting
//!     events).
//!
//! Everything is pmars-equivalent up to display: the simulator itself
//! runs the same `Battle::step_one` the non-trace driver does, so
//! outcomes remain identical.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::asm::listing::ListingOutput;
use crate::sim::cell::Cell;
use crate::sim::{Battle, StepOutcome, disassemble};

/// One piece of structured output from the trace driver. `Pretty`
/// renders these as multi-line human text; `Events` writes each as
/// one JSON object per line (NDJSON).
#[derive(Debug, Clone)]
pub enum TraceEvent {
    /// Initial warrior placement — emitted once per warrior after
    /// loading, before any execution.
    Loaded {
        warrior: usize,
        name: String,
        position: u32,
        length: u32,
        start_pc: u32,
    },
    /// One `step()` completed. Lists all writes observed during the
    /// step (core cell changes + per-warrior `last_result` changes).
    Step {
        cycle: u64,
        warrior: usize,
        pc: u32,
        disasm: String,
        queue_depth: u32,
        outcome: StepOutcomeKind,
        writes: Vec<CoreWrite>,
        last_result_change: Option<LastResultChange>,
    },
    /// A warrior ran its last process and died.
    Death { cycle: u64, warrior: usize },
    /// A breakpoint fired before (or after) the step that triggered it.
    Breakpoint {
        cycle: u64,
        warrior: usize,
        pc: u32,
        reason: String,
    },
    /// The round terminated — either mid-battle (winner/AllDead) or at
    /// `max_cycles` (tie).
    RoundEnd {
        cycle: u64,
        outcome: String,
        survivors: Vec<usize>,
    },
    /// Post-run summary stats, emitted last. Intended for
    /// at-a-glance debugging: "who ran how many instructions, who
    /// died when, winner".
    Summary {
        per_warrior_steps: Vec<u64>,
        per_warrior_death_cycle: Vec<Option<u64>>,
        final_queues: Vec<Vec<u32>>,
        winner: Option<usize>,
    },
}

/// Stringified `StepOutcome`. Kept as an enum so the JSON output
/// uses a stable set of tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcomeKind {
    Continue,
    Died,
}

impl StepOutcomeKind {
    pub fn name(self) -> &'static str {
        match self {
            StepOutcomeKind::Continue => "continue",
            StepOutcomeKind::Died => "died",
        }
    }
}

impl From<StepOutcome> for StepOutcomeKind {
    fn from(o: StepOutcome) -> Self {
        match o {
            StepOutcome::Continue => StepOutcomeKind::Continue,
            StepOutcome::Died => StepOutcomeKind::Died,
        }
    }
}

/// A cell that changed value during a step. Before/after are captured
/// from a full-core snapshot, so a post-increment that writes back to
/// the base cell shows up as a separate write from the instruction's
/// target write.
#[derive(Debug, Clone, Copy)]
pub struct CoreWrite {
    pub addr: u32,
    pub before: Cell,
    pub after: Cell,
}

#[derive(Debug, Clone, Copy)]
pub struct LastResultChange {
    pub before: u32,
    pub after: u32,
}

/// Per-warrior breakpoint on PC. `warrior = None` means any warrior.
#[derive(Debug, Clone, Copy)]
pub struct PcBreakpoint {
    pub warrior: Option<usize>,
    pub pc: u32,
}

/// Configuration. Build with `Default::default()` and tweak fields.
#[derive(Debug, Clone)]
pub struct TraceConfig {
    /// If `Some`, only emit step events for these warrior IDs. Load,
    /// death, round-end, and summary events are always emitted.
    pub focus_warriors: Option<Vec<usize>>,
    /// Halt as soon as one of these PC breakpoints fires (after
    /// emitting the step + breakpoint event).
    pub break_on_pc: Vec<PcBreakpoint>,
    /// Cap on the number of emitted `Step` events. `None` = no cap
    /// (still bounded by `max_cycles`).
    pub max_trace_cycles: Option<u64>,
    /// How many core cells to dump at startup (informational only;
    /// pretty format prints them, JSON skips them).
    pub core_cells_dump: usize,
    pub format: TraceFormat,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self {
            focus_warriors: None,
            break_on_pc: Vec::new(),
            max_trace_cycles: None,
            core_cells_dump: 32,
            format: TraceFormat::Pretty,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceFormat {
    Pretty,
    Events,
}

/// Run a trace against the supplied `Battle` (already populated with
/// warriors) and write events to `out`. The battle is consumed —
/// trace mode always drives a single round end-to-end.
pub fn run_trace<W: Write>(
    mut battle: Battle,
    sources: &[(PathBuf, ListingOutput)],
    cfg: &TraceConfig,
    max_cycles: u64,
    mut out: W,
) -> io::Result<()> {
    let n_warriors = battle.warriors().len();
    let single = n_warriors == 1;

    // Initial Loaded events.
    for (i, (path, _)) in sources.iter().enumerate() {
        let w = &battle.warriors()[i];
        emit(
            &mut out,
            &TraceEvent::Loaded {
                warrior: i,
                name: path.display().to_string(),
                position: w.position,
                length: w.length,
                start_pc: w.peek_head_pc().unwrap_or(w.position),
            },
            cfg.format,
        )?;
    }

    // Pretty mode: dump a chunk of core after load so the caller can
    // see the initial layout without scraping stdout.
    if cfg.format == TraceFormat::Pretty {
        let n = cfg.core_cells_dump.min(battle.core().size());
        if n > 0 {
            writeln!(out, "core[0..{n}]:")?;
            for addr in 0..n {
                let cell = battle.core().get(addr as u32);
                writeln!(out, "  {addr:6}  {}", disassemble(cell))?;
            }
            writeln!(out, "execution:")?;
        }
    }

    // Per-warrior stats we update as we go.
    let mut step_count: Vec<u64> = vec![0; n_warriors];
    let mut death_cycle: Vec<Option<u64>> = vec![None; n_warriors];
    let mut emitted_steps: u64 = 0;
    let mut breakpoint_triggered = false;

    // For delta tracking we keep a snapshot of the previous core and
    // per-warrior last_result. `Vec<Cell>` is 12 bytes × core_size —
    // on the curated 8000-cell benches that's 96KB; trace is
    // explicitly a slow path so the memcpy cost doesn't matter.
    let mut core_snap: Vec<Cell> = battle.core().cells().to_vec();
    let mut lr_snap: Vec<u32> = (0..n_warriors)
        .map(|wid| battle.warriors()[wid].last_result)
        .collect();

    'outer: for cycle in 0..max_cycles {
        for wid in 0..n_warriors {
            if !battle.warriors()[wid].is_alive() {
                continue;
            }
            let Some((pc, outcome, processes)) = battle.step_one(wid) else {
                continue;
            };
            step_count[wid] += 1;

            // Diff core against snapshot.
            let writes = diff_core(&core_snap, battle.core().cells());
            for w in &writes {
                core_snap[w.addr as usize] = w.after;
            }

            // Diff this warrior's last_result.
            let lr_after = battle.warriors()[wid].last_result;
            let last_result_change = if lr_snap[wid] != lr_after {
                let c = LastResultChange {
                    before: lr_snap[wid],
                    after: lr_after,
                };
                lr_snap[wid] = lr_after;
                Some(c)
            } else {
                None
            };

            let suppress = cfg
                .focus_warriors
                .as_ref()
                .map(|list| !list.contains(&wid))
                .unwrap_or(false);
            if !suppress {
                emit(
                    &mut out,
                    &TraceEvent::Step {
                        cycle,
                        warrior: wid,
                        pc,
                        disasm: disassemble(core_snap[pc as usize]),
                        queue_depth: processes,
                        outcome: outcome.into(),
                        writes,
                        last_result_change,
                    },
                    cfg.format,
                )?;
                emitted_steps += 1;
            }

            if outcome == StepOutcome::Died && !battle.warriors()[wid].is_alive() {
                death_cycle[wid] = Some(cycle);
                emit(
                    &mut out,
                    &TraceEvent::Death {
                        cycle,
                        warrior: wid,
                    },
                    cfg.format,
                )?;
            }

            // Breakpoint: PC match fires AFTER the step that brought us
            // here, so the user sees the effect in the writes list.
            for bp in &cfg.break_on_pc {
                let warrior_matches = bp.warrior.is_none_or(|w| w == wid);
                if warrior_matches && bp.pc == pc {
                    emit(
                        &mut out,
                        &TraceEvent::Breakpoint {
                            cycle,
                            warrior: wid,
                            pc,
                            reason: format!("PC == {pc}"),
                        },
                        cfg.format,
                    )?;
                    breakpoint_triggered = true;
                }
            }

            if breakpoint_triggered {
                break 'outer;
            }
            if let Some(cap) = cfg.max_trace_cycles
                && emitted_steps >= cap
            {
                break 'outer;
            }

            let alive = battle.alive_count();
            if (single && alive == 0) || (!single && alive <= 1) {
                let survivors: Vec<usize> = (0..n_warriors)
                    .filter(|i| battle.warriors()[*i].is_alive())
                    .collect();
                let outcome_str = match (single, survivors.len()) {
                    (true, 0) => "all-dead".to_string(),
                    (true, _) => format!("winner W{}", survivors[0]),
                    (false, 0) => "all-dead".to_string(),
                    (false, 1) => format!("winner W{}", survivors[0]),
                    (false, _) => "tie".to_string(),
                };
                emit(
                    &mut out,
                    &TraceEvent::RoundEnd {
                        cycle,
                        outcome: outcome_str,
                        survivors: survivors.clone(),
                    },
                    cfg.format,
                )?;
                emit_summary(
                    &mut out,
                    &step_count,
                    &death_cycle,
                    &battle,
                    survivors.first().copied(),
                    cfg.format,
                )?;
                return Ok(());
            }
        }
    }

    // Exited the loop without an early return — max_cycles / trace
    // cap / breakpoint. Emit a summary with no winner inferred.
    let survivors: Vec<usize> = (0..n_warriors)
        .filter(|i| battle.warriors()[*i].is_alive())
        .collect();
    let winner = if survivors.len() == 1 {
        Some(survivors[0])
    } else {
        None
    };
    emit_summary(
        &mut out,
        &step_count,
        &death_cycle,
        &battle,
        winner,
        cfg.format,
    )?;
    Ok(())
}

fn emit_summary<W: Write>(
    out: &mut W,
    step_count: &[u64],
    death_cycle: &[Option<u64>],
    battle: &Battle,
    winner: Option<usize>,
    format: TraceFormat,
) -> io::Result<()> {
    let final_queues: Vec<Vec<u32>> = (0..battle.warriors().len())
        .map(|wid| battle.warriors()[wid].queue_snapshot())
        .collect();
    emit(
        out,
        &TraceEvent::Summary {
            per_warrior_steps: step_count.to_vec(),
            per_warrior_death_cycle: death_cycle.to_vec(),
            final_queues,
            winner,
        },
        format,
    )
}

fn diff_core(before: &[Cell], after: &[Cell]) -> Vec<CoreWrite> {
    let mut writes = Vec::new();
    for (addr, (&b, &a)) in before.iter().zip(after.iter()).enumerate() {
        if b != a {
            writes.push(CoreWrite {
                addr: addr as u32,
                before: b,
                after: a,
            });
        }
    }
    writes
}

fn emit<W: Write>(out: &mut W, ev: &TraceEvent, format: TraceFormat) -> io::Result<()> {
    match format {
        TraceFormat::Pretty => render_pretty(out, ev),
        TraceFormat::Events => {
            render_event_json(out, ev)?;
            writeln!(out)
        }
    }
}

fn render_pretty<W: Write>(out: &mut W, ev: &TraceEvent) -> io::Result<()> {
    match ev {
        TraceEvent::Loaded {
            warrior,
            name,
            position,
            length,
            start_pc,
        } => {
            writeln!(
                out,
                "warrior {warrior}: {name} loaded at {position} (length {length}, start_pc {start_pc})"
            )
        }
        TraceEvent::Step {
            cycle,
            warrior,
            pc,
            disasm,
            queue_depth,
            outcome,
            writes,
            last_result_change,
        } => {
            write!(
                out,
                "  cycle {cycle:>5} W{warrior} pc={pc:>5} {disasm}    [procs={queue_depth}, {}]",
                outcome.name()
            )?;
            if !writes.is_empty() {
                write!(out, " writes=[")?;
                for (i, w) in writes.iter().enumerate() {
                    if i > 0 {
                        write!(out, ", ")?;
                    }
                    write!(
                        out,
                        "{}: {} → {}",
                        w.addr,
                        disassemble(w.before),
                        disassemble(w.after)
                    )?;
                }
                write!(out, "]")?;
            }
            if let Some(lr) = last_result_change {
                write!(out, " lastResult={}→{}", lr.before, lr.after)?;
            }
            writeln!(out)
        }
        TraceEvent::Death { cycle, warrior } => {
            writeln!(out, "  cycle {cycle:>5} W{warrior} DIED")
        }
        TraceEvent::Breakpoint {
            cycle,
            warrior,
            pc,
            reason,
        } => {
            writeln!(
                out,
                "  cycle {cycle:>5} W{warrior} pc={pc} BREAKPOINT ({reason})"
            )
        }
        TraceEvent::RoundEnd {
            cycle,
            outcome,
            survivors,
        } => {
            writeln!(
                out,
                "  round ended at cycle {cycle}: {outcome} (survivors={survivors:?})"
            )
        }
        TraceEvent::Summary {
            per_warrior_steps,
            per_warrior_death_cycle,
            final_queues,
            winner,
        } => {
            writeln!(out, "summary:")?;
            for (i, steps) in per_warrior_steps.iter().enumerate() {
                let death = match per_warrior_death_cycle[i] {
                    Some(c) => format!("died@{c}"),
                    None => "alive".to_string(),
                };
                writeln!(
                    out,
                    "  W{i}: steps={steps}, {death}, queue={:?}",
                    final_queues[i]
                )?;
            }
            match winner {
                Some(w) => writeln!(out, "  winner: W{w}"),
                None => writeln!(out, "  winner: (none)"),
            }
        }
    }
}

fn render_event_json<W: Write>(out: &mut W, ev: &TraceEvent) -> io::Result<()> {
    let mut buf = String::new();
    match ev {
        TraceEvent::Loaded {
            warrior,
            name,
            position,
            length,
            start_pc,
        } => {
            write!(
                &mut buf,
                r#"{{"type":"loaded","warrior":{warrior},"name":{},"position":{position},"length":{length},"start_pc":{start_pc}}}"#,
                json_string(name)
            ).unwrap();
        }
        TraceEvent::Step {
            cycle,
            warrior,
            pc,
            disasm,
            queue_depth,
            outcome,
            writes,
            last_result_change,
        } => {
            write!(
                &mut buf,
                r#"{{"type":"step","cycle":{cycle},"warrior":{warrior},"pc":{pc},"disasm":{},"queue_depth":{queue_depth},"outcome":"{}","writes":["#,
                json_string(disasm),
                outcome.name()
            ).unwrap();
            for (i, w) in writes.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                write!(
                    &mut buf,
                    r#"{{"addr":{},"before":{},"after":{}}}"#,
                    w.addr,
                    json_string(&disassemble(w.before)),
                    json_string(&disassemble(w.after)),
                )
                .unwrap();
            }
            buf.push(']');
            if let Some(lr) = last_result_change {
                write!(
                    &mut buf,
                    r#","last_result":{{"before":{},"after":{}}}"#,
                    lr.before, lr.after
                )
                .unwrap();
            }
            buf.push('}');
        }
        TraceEvent::Death { cycle, warrior } => {
            write!(
                &mut buf,
                r#"{{"type":"death","cycle":{cycle},"warrior":{warrior}}}"#
            )
            .unwrap();
        }
        TraceEvent::Breakpoint {
            cycle,
            warrior,
            pc,
            reason,
        } => {
            write!(
                &mut buf,
                r#"{{"type":"breakpoint","cycle":{cycle},"warrior":{warrior},"pc":{pc},"reason":{}}}"#,
                json_string(reason)
            ).unwrap();
        }
        TraceEvent::RoundEnd {
            cycle,
            outcome,
            survivors,
        } => {
            write!(
                &mut buf,
                r#"{{"type":"round_end","cycle":{cycle},"outcome":{},"survivors":["#,
                json_string(outcome)
            )
            .unwrap();
            for (i, s) in survivors.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                write!(&mut buf, "{s}").unwrap();
            }
            buf.push(']');
            buf.push('}');
        }
        TraceEvent::Summary {
            per_warrior_steps,
            per_warrior_death_cycle,
            final_queues,
            winner,
        } => {
            write!(&mut buf, r#"{{"type":"summary","per_warrior_steps":["#).unwrap();
            for (i, n) in per_warrior_steps.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                write!(&mut buf, "{n}").unwrap();
            }
            buf.push_str(r#"],"per_warrior_death_cycle":["#);
            for (i, c) in per_warrior_death_cycle.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                match c {
                    Some(v) => write!(&mut buf, "{v}").unwrap(),
                    None => buf.push_str("null"),
                }
            }
            buf.push_str(r#"],"final_queues":["#);
            for (i, q) in final_queues.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                buf.push('[');
                for (j, pc) in q.iter().enumerate() {
                    if j > 0 {
                        buf.push(',');
                    }
                    write!(&mut buf, "{pc}").unwrap();
                }
                buf.push(']');
            }
            buf.push_str(r#"],"winner":"#);
            match winner {
                Some(w) => write!(&mut buf, "{w}").unwrap(),
                None => buf.push_str("null"),
            }
            buf.push('}');
        }
    }
    out.write_all(buf.as_bytes())
}

/// Minimal JSON string escaper. Handles `"`, `\`, and control chars;
/// everything else is copied verbatim (UTF-8 is preserved). Good
/// enough for disassembly output and warrior paths.
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                write!(&mut out, "\\u{:04x}", c as u32).unwrap();
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    fn mk_battle(sources: &[(PathBuf, &str)]) -> (Battle, Vec<(PathBuf, ListingOutput)>) {
        let mut battle = Battle::new(8000, 1000, 64);
        let mut loaded = Vec::new();
        for (i, (path, src)) in sources.iter().enumerate() {
            let listing = assemble(src).unwrap();
            battle
                .load(
                    Some(path.display().to_string()),
                    &listing,
                    (i as u32) * 100,
                    100,
                )
                .unwrap();
            loaded.push((path.clone(), listing));
        }
        (battle, loaded)
    }

    #[test]
    fn dat_emits_death_then_summary() {
        let (battle, sources) = mk_battle(&[(PathBuf::from("dat"), "DAT.F #0, #0\nEND\n")]);
        let mut out = Vec::<u8>::new();
        let cfg = TraceConfig {
            core_cells_dump: 0,
            format: TraceFormat::Events,
            ..TraceConfig::default()
        };
        run_trace(battle, &sources, &cfg, 1000, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        // Must contain: loaded, step (died), death, round_end, summary.
        assert!(s.contains(r#""type":"loaded""#), "no loaded event: {s}");
        assert!(s.contains(r#""type":"step""#), "no step event: {s}");
        assert!(
            s.contains(r#""outcome":"died""#),
            "step not marked died: {s}"
        );
        assert!(s.contains(r#""type":"death""#), "no death event: {s}");
        assert!(s.contains(r#""type":"round_end""#), "no round_end: {s}");
        assert!(s.contains(r#""type":"summary""#), "no summary: {s}");
    }

    #[test]
    fn step_writes_are_reported() {
        // ADD.AB #5, $1 writes 5 into cell[1].b. One write event expected.
        let (battle, sources) =
            mk_battle(&[(PathBuf::from("w"), "ADD.AB #5, $1\nDAT.F #0, #0\nEND\n")]);
        let mut out = Vec::<u8>::new();
        let cfg = TraceConfig {
            core_cells_dump: 0,
            format: TraceFormat::Events,
            max_trace_cycles: Some(1),
            ..TraceConfig::default()
        };
        run_trace(battle, &sources, &cfg, 10, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        // Write recorded at addr=1, with some before/after.
        assert!(
            s.contains(r#""writes":[{"addr":1,"before":"#),
            "no writes reported: {s}"
        );
    }

    #[test]
    fn focus_warrior_suppresses_other_step_events() {
        let src = "MOV.I $0, $1\nEND\n";
        let (battle, sources) = mk_battle(&[(PathBuf::from("a"), src), (PathBuf::from("b"), src)]);
        let mut out = Vec::<u8>::new();
        let cfg = TraceConfig {
            core_cells_dump: 0,
            format: TraceFormat::Events,
            focus_warriors: Some(vec![0]),
            max_trace_cycles: Some(3),
            ..TraceConfig::default()
        };
        run_trace(battle, &sources, &cfg, 10, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        // Step events for W0 present, none for W1.
        assert!(s.contains(r#""warrior":0"#), "W0 steps missing: {s}");
        let w1_steps = s
            .matches(r#""type":"step","cycle":"#)
            .filter(|_| false)
            .count();
        // Easier: count substrings that pair step + warrior:1.
        let count_w1 = s
            .matches(r#""type":"step","cycle"#)
            .filter(|_| true)
            .count();
        assert!(count_w1 > 0, "expected step events: {s}");
        assert!(
            !s.contains(r#""warrior":1,"pc"#),
            "W1 step events leaked: {s}"
        );
        let _ = w1_steps; // silence unused
    }

    #[test]
    fn pc_breakpoint_halts_on_match() {
        // Imp runs forever. Breakpoint at PC=2 stops after a couple of steps.
        let (battle, sources) = mk_battle(&[(PathBuf::from("imp"), "MOV.I $0, $1\nEND\n")]);
        let mut out = Vec::<u8>::new();
        let cfg = TraceConfig {
            core_cells_dump: 0,
            format: TraceFormat::Events,
            break_on_pc: vec![PcBreakpoint {
                warrior: None,
                pc: 2,
            }],
            ..TraceConfig::default()
        };
        run_trace(battle, &sources, &cfg, 1000, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(
            s.contains(r#""type":"breakpoint""#),
            "breakpoint missing: {s}"
        );
        // Summary should still appear after breakpoint halt.
        assert!(
            s.contains(r#""type":"summary""#),
            "no summary after break: {s}"
        );
    }

    #[test]
    fn pretty_format_includes_disassembly() {
        let (battle, sources) = mk_battle(&[(PathBuf::from("imp"), "MOV.I $0, $1\nEND\n")]);
        let mut out = Vec::<u8>::new();
        let cfg = TraceConfig {
            core_cells_dump: 0,
            format: TraceFormat::Pretty,
            max_trace_cycles: Some(2),
            ..TraceConfig::default()
        };
        run_trace(battle, &sources, &cfg, 1000, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("MOV"), "expected disasm of MOV: {s}");
        assert!(s.contains("summary:"), "expected summary: {s}");
    }
}
