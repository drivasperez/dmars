//! WebAssembly bindings: expose the dmars assembler and simulator to a
//! JavaScript host.
//!
//! The surface is intentionally narrow and resembles the CLI:
//!
//!   * [`assemble`] — compile a single warrior's source into a
//!     [`AssembledWarrior`] containing metadata and pre-rendered cells.
//!   * [`Battle`] — stateful wrapper around [`sim::Battle`]. Load one
//!     or more warriors, then step or run to completion.
//!
//! Performance-sensitive views (`core_snapshot`, `process_counters`) are
//! exposed as typed arrays so the browser can render without JSON round
//! trips. Cells are encoded as 4 bytes (op, modes, a_lo16 + a_hi, b_lo16
//! + b_hi) packed into `Uint32Array` entries — see [`packed_cell`].

#![cfg(feature = "wasm")]

use wasm_bindgen::prelude::*;

use crate::asm::encoder::Config as AsmConfig;
use crate::asm::listing::{ListingOutput, OrgTarget};
use crate::asm::{AssembleError, assemble_with};
use crate::sim::cell::Cell;
use crate::sim::exec::{StepOutcome, disassemble};
use crate::sim::{Battle as SimBattle, Outcome, RoundResult};

/// One-time init: forward Rust panics to `console.error`. Call this
/// from JS at boot before touching anything else if you want readable
/// stack traces during development. No-op if called twice.
#[wasm_bindgen(start)]
pub fn _start() {
    console_error_panic_hook::set_once();
}

// -----------------------------------------------------------------------------
// Assemble
// -----------------------------------------------------------------------------

/// Result of compiling a single warrior. `cells` is a flat `Uint32Array`
/// of packed cells — see [`packed_cell`] for the layout. `start_pc` is
/// the warrior-relative PC at load time (offset into `cells`).
#[wasm_bindgen]
pub struct AssembledWarrior {
    name: Option<String>,
    author: Option<String>,
    start_offset: u32,
    pin: Option<i32>,
    length: u32,
    cells_packed: Vec<u32>,
    disasm: Vec<String>,
    warnings: Vec<String>,
}

#[wasm_bindgen]
impl AssembledWarrior {
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> Option<String> {
        self.name.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn author(&self) -> Option<String> {
        self.author.clone()
    }
    /// Offset into `cells_packed` where execution begins (already
    /// reduced mod length).
    #[wasm_bindgen(getter, js_name = startOffset)]
    pub fn start_offset(&self) -> u32 {
        self.start_offset
    }
    /// Warrior P-space pin (`;pin N`) if set.
    #[wasm_bindgen(getter)]
    pub fn pin(&self) -> Option<i32> {
        self.pin
    }
    /// Number of instruction cells in this warrior.
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> u32 {
        self.length
    }
    /// Packed cell view — four `u32`s per cell. See `packed_cell`.
    #[wasm_bindgen(getter, js_name = cellsPacked)]
    pub fn cells_packed(&self) -> Vec<u32> {
        self.cells_packed.clone()
    }
    /// One disassembly line per cell — handy for editor gutter output.
    #[wasm_bindgen(getter, js_name = disassembly)]
    pub fn disassembly(&self) -> Vec<String> {
        self.disasm.clone()
    }
    /// Non-fatal diagnostics produced during assembly.
    #[wasm_bindgen(getter)]
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
}

/// Compile a single warrior. `coreSize` and `maxLength` influence
/// address reduction and the `MAXLENGTH` predefined constant; pass 0
/// to use the defaults (8000 / 100).
#[wasm_bindgen(js_name = assembleWarrior)]
pub fn assemble(
    source: &str,
    core_size: u32,
    max_length: u32,
) -> Result<AssembledWarrior, JsError> {
    let mut cfg = AsmConfig::default();
    if core_size > 0 {
        cfg.core_size = core_size as i64;
    }
    if max_length > 0 {
        cfg.max_length = max_length as i64;
    }
    let listing = assemble_with(source, cfg).map_err(asm_err_to_js)?;
    Ok(build_assembled_with_source(&listing, cfg.core_size, source))
}

fn build_assembled(listing: &ListingOutput, core_size: i64) -> AssembledWarrior {
    build_assembled_with_source(listing, core_size, "")
}

fn build_assembled_with_source(
    listing: &ListingOutput,
    core_size: i64,
    source: &str,
) -> AssembledWarrior {
    let mut packed = Vec::with_capacity(listing.instructions.len() * 4);
    let mut disasm = Vec::with_capacity(listing.instructions.len());
    for inst in &listing.instructions {
        // Build a Cell so we can reuse the simulator's packing /
        // disassembly helpers. Reduction to `[0, core_size)` matches
        // what the Battle loader does later.
        let cell = crate::sim::cell::cell_from_instruction(inst, core_size).unwrap();
        packed.extend_from_slice(&packed_cell(cell));
        disasm.push(disassemble(cell));
    }
    let start_offset = match &listing.org {
        Some(OrgTarget::Numeric(n)) => n.rem_euclid(listing.instructions.len() as i64) as u32,
        _ => 0,
    };
    // The encoder doesn't populate `;name` / `;author`, so re-scan the
    // source text. Cheap (one linear pass over what's usually <2 KiB)
    // and means we don't have to plumb a metadata pass through the
    // assembler just for the WASM consumer.
    let (name, author) = scan_metadata(source);
    AssembledWarrior {
        name: listing.name.clone().or(name),
        author: listing.author.clone().or(author),
        start_offset,
        pin: listing.pin.map(|p| p as i32),
        length: listing.instructions.len() as u32,
        cells_packed: packed,
        disasm,
        warnings: listing.warnings.clone(),
    }
}

fn scan_metadata(source: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut author = None;
    for line in source.lines() {
        let l = line.trim_start();
        if !l.starts_with(';') {
            // Metadata comments are conventionally at the top — bail
            // as soon as we see real code so a `;name` comment buried
            // mid-warrior doesn't override an explicit one above.
            if !l.is_empty() && !l.starts_with(';') {
                break;
            }
            continue;
        }
        let rest = l.trim_start_matches(';').trim_start();
        let (head, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let value = tail.trim();
        if value.is_empty() {
            continue;
        }
        if name.is_none() && head.eq_ignore_ascii_case("name") {
            name = Some(value.to_string());
        } else if author.is_none() && head.eq_ignore_ascii_case("author") {
            author = Some(value.to_string());
        }
    }
    (name, author)
}

/// Pack a `Cell` into four `u32`s:
///   `[0]` op (low byte) | modifier (bits 8..10) | a_mode (bits 12..14) | b_mode (bits 16..18)
///   `[1]` a-value
///   `[2]` b-value
///   `[3]` reserved (currently 0)
///
/// Four `u32` per cell (16 bytes) is more than the packed representation
/// needs, but it keeps JS indexing trivial (`view[i*4 + k]`).
fn packed_cell(cell: Cell) -> [u32; 4] {
    let op = cell.op() as u32;
    let modifier = cell.modifier() as u32;
    let a_mode = cell.a_mode() as u32;
    let b_mode = cell.b_mode() as u32;
    let header = op | (modifier << 8) | (a_mode << 12) | (b_mode << 16);
    [header, cell.a(), cell.b(), 0]
}

fn asm_err_to_js(e: AssembleError) -> JsError {
    JsError::new(&e.to_string())
}

// -----------------------------------------------------------------------------
// Battle
// -----------------------------------------------------------------------------

/// Simulator handle. Owns a `SimBattle`, feeds it warriors via
/// [`Battle::load`], and exposes step / run primitives alongside
/// zero-copy views of the core memory and warrior state.
#[wasm_bindgen]
pub struct Battle {
    sim: SimBattle,
    core_size: u32,
    max_cycles: u64,
    cycles_done: u64,
    /// Round-robin cursor: which warrior goes next. Mirrors the inner
    /// loop in `SimBattle::run_from` but letting JS drive the cadence.
    next_warrior: u32,
    finished: Option<RoundResult>,
}

#[wasm_bindgen]
impl Battle {
    /// Create a new battle. `coreSize`, `maxCycles`, and `maxProcesses`
    /// mirror the pmars -s/-c/-p flags. Pass 0 for pmars defaults
    /// (8000 / 80000 / 8000).
    #[wasm_bindgen(constructor)]
    pub fn new(core_size: u32, max_cycles: u32, max_processes: u32) -> Battle {
        let cs = if core_size == 0 { 8000 } else { core_size };
        let mc = if max_cycles == 0 {
            80000
        } else {
            max_cycles as u64
        };
        let mp = if max_processes == 0 {
            8000
        } else {
            max_processes
        };
        let mut sim = SimBattle::new(cs as usize, mc, mp);
        // The JS renderer attributes cell ownership from `lastWrites`,
        // which reads the core's write log — off by default because
        // headless paths don't want to pay for it.
        sim.core_mut()
            .set_write_logging(crate::sim::WriteLogging::Enabled);
        Battle {
            sim,
            core_size: cs,
            max_cycles: mc,
            cycles_done: 0,
            next_warrior: 0,
            finished: None,
        }
    }

    /// Compile `source` then load it at `position`. Returns the warrior
    /// id. If `name` is empty the warrior is unnamed.
    #[wasm_bindgen(js_name = loadSource)]
    pub fn load_source(
        &mut self,
        source: &str,
        position: u32,
        name: Option<String>,
    ) -> Result<u32, JsError> {
        let mut cfg = AsmConfig::default();
        cfg.core_size = self.core_size as i64;
        let listing = assemble_with(source, cfg).map_err(asm_err_to_js)?;
        let max_length = cfg.max_length as usize;
        let id = self
            .sim
            .load(name, &listing, position, max_length)
            .map_err(|e| JsError::new(&e.to_string()))?;
        Ok(id as u32)
    }

    /// Core memory size (cells).
    #[wasm_bindgen(getter, js_name = coreSize)]
    pub fn core_size(&self) -> u32 {
        self.core_size
    }

    /// Cycles executed so far (round-robin iterations of the full
    /// warrior list). One `step()` advances this by one; `stepOne`
    /// does not.
    #[wasm_bindgen(getter, js_name = cyclesDone)]
    pub fn cycles_done(&self) -> u32 {
        self.cycles_done as u32
    }

    /// Configured cycle cap.
    #[wasm_bindgen(getter, js_name = maxCycles)]
    pub fn max_cycles(&self) -> u32 {
        self.max_cycles as u32
    }

    /// Number of warriors loaded.
    #[wasm_bindgen(getter, js_name = warriorCount)]
    pub fn warrior_count(&self) -> u32 {
        self.sim.warriors().len() as u32
    }

    /// Count of warriors still alive.
    #[wasm_bindgen(getter, js_name = aliveCount)]
    pub fn alive_count(&self) -> u32 {
        self.sim.alive_count() as u32
    }

    /// Whether the battle has a resolved outcome. Once true, further
    /// `step` / `stepOne` calls are no-ops.
    #[wasm_bindgen(getter)]
    pub fn finished(&self) -> bool {
        self.finished.is_some()
    }

    /// Outcome code: 0 = running, 1 = winner, 2 = tie, 3 = all dead.
    #[wasm_bindgen(getter, js_name = outcomeCode)]
    pub fn outcome_code(&self) -> u32 {
        match &self.finished {
            None => 0,
            Some(r) => match r.outcome {
                Outcome::Winner(_) => 1,
                Outcome::Tie => 2,
                Outcome::AllDead => 3,
                Outcome::NoWarriors => 3,
            },
        }
    }

    /// If a winner has been decided, returns its warrior id.
    #[wasm_bindgen(getter, js_name = winnerId)]
    pub fn winner_id(&self) -> Option<u32> {
        match &self.finished {
            Some(r) => match r.outcome {
                Outcome::Winner(id) => Some(id as u32),
                _ => None,
            },
            _ => None,
        }
    }

    /// Execute one round-robin pass: each alive warrior pops one PC
    /// and runs one instruction. Returns the number of processes
    /// actually executed (= alive warriors going into the pass).
    /// Updates `finished` if the pass ends the battle.
    #[wasm_bindgen]
    pub fn step(&mut self) -> u32 {
        if self.finished.is_some() {
            return 0;
        }
        let n = self.sim.warriors().len();
        if n == 0 {
            self.finished = Some(RoundResult {
                outcome: Outcome::NoWarriors,
                cycles: 0,
                survivors: vec![],
            });
            return 0;
        }
        let mut executed = 0u32;
        let before_alive = self.sim.alive_count();
        for offset in 0..n {
            let wid = (self.next_warrior as usize + offset) % n;
            if self.sim.step_one(wid).is_some() {
                executed += 1;
            }
        }
        self.cycles_done += 1;

        // End-of-round detection. Mirrors Battle::run_from but lets JS
        // drive the cadence.
        let alive_after = self.sim.alive_count();
        let single = n == 1;
        let should_finish = if single {
            alive_after == 0
        } else {
            alive_after <= 1 && before_alive >= 1
        };
        if should_finish {
            let survivors: Vec<usize> = self
                .sim
                .warriors()
                .iter()
                .enumerate()
                .filter_map(|(i, w)| if w.is_alive() { Some(i) } else { None })
                .collect();
            let outcome = if single {
                if survivors.is_empty() {
                    Outcome::AllDead
                } else {
                    Outcome::Winner(0)
                }
            } else if survivors.len() == 1 {
                Outcome::Winner(survivors[0])
            } else {
                Outcome::AllDead
            };
            self.finished = Some(RoundResult {
                outcome,
                cycles: self.cycles_done,
                survivors,
            });
        } else if self.cycles_done >= self.max_cycles {
            let survivors: Vec<usize> = self
                .sim
                .warriors()
                .iter()
                .enumerate()
                .filter_map(|(i, w)| if w.is_alive() { Some(i) } else { None })
                .collect();
            let outcome = if survivors.len() == 1 {
                Outcome::Winner(survivors[0])
            } else if survivors.is_empty() {
                Outcome::AllDead
            } else {
                Outcome::Tie
            };
            self.finished = Some(RoundResult {
                outcome,
                cycles: self.cycles_done,
                survivors,
            });
        }
        executed
    }

    /// Run up to `n` round-robin passes, stopping early if the battle
    /// finishes. Returns the number of passes actually executed.
    #[wasm_bindgen(js_name = runCycles)]
    pub fn run_cycles(&mut self, n: u32) -> u32 {
        let mut done = 0;
        for _ in 0..n {
            if self.finished.is_some() {
                break;
            }
            self.step();
            done += 1;
        }
        done
    }

    /// Step one specific warrior. Returns:
    ///   0 — warrior dead (nothing happened)
    ///   1 — continue
    ///   2 — died as a result of this step
    #[wasm_bindgen(js_name = stepOne)]
    pub fn step_one(&mut self, wid: u32) -> u32 {
        if self.finished.is_some() {
            return 0;
        }
        match self.sim.step_one(wid as usize) {
            None => 0,
            Some((_pc, StepOutcome::Continue, _)) => 1,
            Some((_pc, StepOutcome::Died, _)) => 2,
        }
    }

    /// Zero-copy-ish snapshot of the full core. Returns a
    /// `Uint32Array` with 4 entries per cell — layout as in
    /// [`packed_cell`]. Cheap to call per frame for visualisation.
    #[wasm_bindgen(js_name = coreSnapshot)]
    pub fn core_snapshot(&self) -> Vec<u32> {
        let cells = self.sim.core().cells();
        let mut out = Vec::with_capacity(cells.len() * 4);
        for c in cells {
            out.extend_from_slice(&packed_cell(*c));
        }
        out
    }

    /// Addresses written to the core during the most recent step.
    /// Useful for highlighting activity in the UI.
    #[wasm_bindgen(js_name = lastWrites)]
    pub fn last_writes(&self) -> Vec<u32> {
        self.sim.core().write_log().to_vec()
    }

    /// Clear the core write log. The UI typically calls this before
    /// each `step` so `lastWrites` returns only that step's writes.
    #[wasm_bindgen(js_name = clearWriteLog)]
    pub fn clear_write_log(&mut self) {
        self.sim.core_mut().clear_write_log();
    }

    /// Per-warrior state snapshot. Returns a flat `Uint32Array`:
    ///   [warrior_count, warrior0_pc, warrior0_processes, warrior0_alive,
    ///    warrior1_pc, warrior1_processes, warrior1_alive, ...]
    #[wasm_bindgen(js_name = warriorState)]
    pub fn warrior_state(&self) -> Vec<u32> {
        let ws = self.sim.warriors();
        let mut out = Vec::with_capacity(1 + ws.len() * 3);
        out.push(ws.len() as u32);
        for w in ws {
            let pc = w.peek_head_pc().unwrap_or(u32::MAX);
            out.push(pc);
            out.push(w.processes());
            out.push(if w.is_alive() { 1 } else { 0 });
        }
        out
    }

    /// Process-queue snapshot for a single warrior. Returns an array
    /// of PCs (head → tail). Empty if dead or `wid` out of range.
    #[wasm_bindgen(js_name = warriorQueue)]
    pub fn warrior_queue(&self, wid: u32) -> Vec<u32> {
        self.sim
            .warriors()
            .get(wid as usize)
            .map(|w| w.queue_snapshot())
            .unwrap_or_default()
    }

    /// Warrior position (where it was loaded) and length — useful so
    /// the UI can tint that warrior's initial range.
    #[wasm_bindgen(js_name = warriorBounds)]
    pub fn warrior_bounds(&self, wid: u32) -> Vec<u32> {
        match self.sim.warriors().get(wid as usize) {
            Some(w) => vec![w.position, w.length],
            None => vec![],
        }
    }

    /// Warrior name if set (may be empty string).
    #[wasm_bindgen(js_name = warriorName)]
    pub fn warrior_name(&self, wid: u32) -> String {
        self.sim
            .warriors()
            .get(wid as usize)
            .and_then(|w| w.name.clone())
            .unwrap_or_default()
    }

    /// Disassemble a single core address.
    #[wasm_bindgen(js_name = disasmAt)]
    pub fn disasm_at(&self, addr: u32) -> String {
        let cs = self.core_size;
        if cs == 0 {
            return String::new();
        }
        let a = addr % cs;
        disassemble(self.sim.core().get(a))
    }
}

#[cfg(test)]
mod tests {
    // The `wasm` feature cannot be usefully exercised from native
    // `cargo test`, but the helpers that don't touch wasm-bindgen
    // types can. Keep this module tiny — the browser integration is
    // the real test bed.

    use super::*;

    #[test]
    fn packs_cell_in_expected_layout() {
        let cell = crate::sim::cell::Cell::pack(
            crate::sim::cell::Op::Mov,
            crate::sim::cell::Modifier::I,
            crate::sim::cell::Mode::Direct,
            crate::sim::cell::Mode::Immediate,
            42,
            1337,
        );
        let packed = packed_cell(cell);
        assert_eq!(packed[1], 42);
        assert_eq!(packed[2], 1337);
        // Header: op in low byte, modifier << 8, a_mode << 12, b_mode << 16.
        let header = packed[0];
        assert_eq!(header & 0xff, crate::sim::cell::Op::Mov as u32);
        assert_eq!((header >> 8) & 0xf, crate::sim::cell::Modifier::I as u32);
        assert_eq!((header >> 12) & 0xf, crate::sim::cell::Mode::Direct as u32);
        assert_eq!(
            (header >> 16) & 0xf,
            crate::sim::cell::Mode::Immediate as u32
        );
    }
}
