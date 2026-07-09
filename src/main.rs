//! dmars — Redcode assembler, pMARS-compatible.
//!
//! Subcommand layout leaves room for a future `dmars run` once the simulator
//! lands; today we only expose `dmars assemble`.

// `mimalloc` as the global allocator. The assembler is allocation-heavy
// (every operand expression builds a small String, and profiling put
// ~30% of corpus-benchmark CPU time in `libsystem_malloc`). mimalloc
// chews through those small, short-lived allocations substantially
// faster than macOS's default allocator.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use dmars::asm::encoder::Config;
use dmars::asm::listing::{ListingOutput, OrgTarget};
use dmars::asm::{AssembleError, assemble_with};
use dmars::sim::{Battle, LoadError, Outcome, PSpaceStore, RoundResult};

#[derive(Parser)]
#[command(
    version,
    about = "Redcode assembler, pMARS-compatible",
    long_about = "A Rust reimplementation of pMARS's Redcode assembler. \
                  Produces ICWS'94 load-file output byte-compatible with \
                  `pmars -A`."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Assemble a Redcode source file into an ICWS'94 load file.
    Assemble(AssembleArgs),
    /// Run one or more warriors in the simulator.
    Run(RunArgs),
    /// Visualise a battle in an interactive terminal UI: play, pause,
    /// scrub the timeline, and inspect cells.
    #[cfg(feature = "tui")]
    Watch(RunArgs),
}

#[derive(clap::Args)]
struct AssembleArgs {
    /// Redcode source file (`.red`).
    file: PathBuf,

    /// Write output to this path (default: stdout).
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,

    /// Core memory size (pmars: -s).
    #[arg(short = 's', long, default_value_t = 8000, value_name = "N")]
    core_size: i64,

    /// Maximum warrior length in instructions (pmars: -l).
    #[arg(short = 'l', long, default_value_t = 100, value_name = "N")]
    max_length: i64,

    /// Maximum processes per warrior (pmars: -p).
    #[arg(short = 'p', long, default_value_t = 8000, value_name = "N")]
    max_processes: i64,

    /// Maximum cycles per round (pmars: -c).
    #[arg(short = 'c', long, default_value_t = 80000, value_name = "N")]
    max_cycles: i64,

    /// Number of rounds — exposed as the predefined `ROUNDS` constant
    /// (pmars: -r).
    #[arg(short = 'r', long, default_value_t = 1, value_name = "N")]
    rounds: i64,

    /// Number of warriors — exposed as the predefined `WARRIORS` constant.
    #[arg(short = 'w', long, default_value_t = 2, value_name = "N")]
    warriors: i64,

    /// Enforce ICWS'88 restrictions (pmars `-8`): banned opcodes
    /// (MUL/DIV/MOD/SEQ/SNE/NOP/LDP/STP), banned modes (`*`, `{`, `}`,
    /// `>`), no explicit modifiers, no ORG/PIN, per-opcode operand-
    /// mode rules.
    #[arg(short = '8', long = "icws88")]
    icws88: bool,
}

impl AssembleArgs {
    fn config(&self) -> Config {
        Config {
            core_size: self.core_size,
            max_length: self.max_length,
            max_processes: self.max_processes,
            max_cycles: self.max_cycles,
            rounds: self.rounds,
            warriors: self.warriors,
            read_limit: self.core_size,
            write_limit: self.core_size,
            pspace_size: self.core_size / 16,
            icws88: self.icws88,
            ..Config::default()
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Assemble(args) => run_assemble(&args),
        Command::Run(args) => run_simulator(&args),
        #[cfg(feature = "tui")]
        Command::Watch(args) => run_watch(&args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dmars: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_assemble(args: &AssembleArgs) -> Result<(), RunError> {
    let source = fs::read_to_string(&args.file).map_err(|source| RunError::Read {
        path: args.file.clone(),
        source,
    })?;
    let listing = assemble_with(&source, args.config())?;
    let rendered = render_load_file(&listing);

    match &args.output {
        None => {
            io::stdout()
                .write_all(rendered.as_bytes())
                .map_err(RunError::Write)?;
        }
        Some(path) => {
            fs::write(path, rendered).map_err(|source| RunError::WriteFile {
                path: path.clone(),
                source,
            })?;
        }
    }
    Ok(())
}

/// Render a `ListingOutput` in pmars `-A` load-file format. Matches the
/// exact widths and trailing whitespace from `disasm.c`'s
/// `"%3s%c%-2s %c%6d, %c%6d %4s"` so round-trips through the pmars oracle
/// diff identically.
fn render_load_file(listing: &ListingOutput) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    match &listing.org {
        Some(OrgTarget::Numeric(n)) => {
            writeln!(out, "{:6} {:>3}{:3}  {:>6}", "", "ORG", "", n).unwrap()
        }
        Some(OrgTarget::Symbolic(s)) => {
            writeln!(out, "{:6} {:>3}{:3}  {:>6}", "", "ORG", "", s).unwrap()
        }
        None => {}
    }
    for inst in &listing.instructions {
        writeln!(
            out,
            "{:6} {:>3}.{:<2} {}{:6}, {}{:6} {:<4}",
            "",
            inst.opcode,
            inst.modifier,
            inst.a_mode,
            inst.a_value,
            inst.b_mode,
            inst.b_value,
            "",
        )
        .unwrap();
    }
    out.push_str("       END\n");
    out
}

#[derive(clap::Args)]
struct RunArgs {
    /// One or more warrior source files (`.red`).
    #[arg(required = true)]
    warriors: Vec<PathBuf>,

    /// Number of rounds.
    #[arg(short = 'r', long, default_value_t = 1, value_name = "N")]
    rounds: i64,

    /// Core memory size.
    #[arg(short = 's', long, default_value_t = 8000, value_name = "N")]
    core_size: i64,

    /// Maximum cycles per round.
    #[arg(short = 'c', long, default_value_t = 80000, value_name = "N")]
    max_cycles: i64,

    /// Maximum processes per warrior.
    #[arg(short = 'p', long, default_value_t = 8000, value_name = "N")]
    max_processes: i64,

    /// Maximum warrior length in instructions.
    #[arg(short = 'l', long, default_value_t = 100, value_name = "N")]
    max_length: i64,

    /// Minimum separation between warriors.
    #[arg(short = 'd', long, default_value_t = 100, value_name = "N")]
    min_distance: i64,

    /// Read-window limit (pmars `-R`). Operand reads fold through this
    /// window around the program counter. Default = core size
    /// (unrestricted).
    #[arg(short = 'R', long = "read-limit", value_name = "N")]
    read_limit: Option<i64>,

    /// Write-window limit (pmars `-W`). Operand writes fold through
    /// this window around the program counter. Default = core size
    /// (unrestricted). Currently must equal `--read-limit` if both are
    /// set — asymmetric limits require tracking per-operand read/
    /// write-folded addresses separately (not yet ported).
    #[arg(short = 'W', long = "write-limit", value_name = "N")]
    write_limit: Option<i64>,

    /// Fix a warrior's start position (repeatable; first --position pins
    /// warrior 1, second pins warrior 2, etc.). Unspecified slots default
    /// to 0 for warrior 1 and `min_distance * id` for the rest.
    #[arg(long = "position", value_name = "ADDR")]
    positions: Vec<i64>,

    /// Seed the positioning RNG from a deterministic checksum of the
    /// assembled warrior bytes (pmars `-f`). Mutually exclusive with
    /// `--position`; at least one of the two is required.
    #[arg(short = 'f', long = "checksum-seed", conflicts_with = "positions")]
    checksum_seed: bool,

    /// Output format.
    #[arg(short = 'o', long, value_enum, default_value_t = OutputFormat::Tally, value_name = "FMT")]
    output: OutputFormat,

    /// For `--output trace`, how many core cells to dump after loading.
    #[arg(long, default_value_t = 32, value_name = "N")]
    trace_cells: usize,

    /// For `--output trace|events`: only emit step events for these
    /// warrior IDs (0-indexed, repeatable).
    #[arg(long = "trace-warrior", value_name = "W")]
    trace_warriors: Vec<usize>,

    /// For `--output trace|events`: halt tracing the instant a
    /// warrior executes at this PC. Format: `ADDR` (any warrior) or
    /// `ADDR:W` (only warrior W). Repeatable.
    #[arg(long = "break-on-pc", value_name = "ADDR[:W]")]
    break_on_pc: Vec<String>,

    /// For `--output trace|events`: cap on emitted step events. Trace
    /// exits early once this many steps have been rendered (the
    /// round's simulation still ran everything up to that point).
    #[arg(long = "trace-max-cycles", value_name = "N")]
    trace_max_cycles: Option<u64>,

    /// Rounds to run concurrently (default: all CPU cores). Rounds
    /// are independent battles unless a warrior uses P-space (LDP/
    /// STP), in which case later rounds read state written by earlier
    /// ones and the run drops to serial regardless of this flag. The
    /// tally and per-round output are identical at any job count.
    #[arg(short = 'j', long, value_name = "N")]
    jobs: Option<usize>,

    /// Suppress per-round lines.
    #[arg(short = 'q', long)]
    quiet: bool,

    /// Assemble warriors in ICWS'88 mode (pmars `-8`). Rejects '94-only
    /// opcodes, modes, modifiers, ORG, and PIN.
    #[arg(short = '8', long = "icws88")]
    icws88: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum OutputFormat {
    /// pmars `-b` parity: a single line `W1 W2 ... ties`.
    Tally,
    /// Structured per-round JSON (one record per round).
    Json,
    /// Human-readable per-cycle disassembly, writes, queue state,
    /// and an end-of-round summary.
    Trace,
    /// NDJSON event stream — one structured event per line (load,
    /// step, death, breakpoint, round_end, summary). Machine-friendly
    /// counterpart to `trace`.
    Events,
}

impl RunArgs {
    fn assemble_config(&self) -> Config {
        let read_limit = self.read_limit.unwrap_or(self.core_size);
        let write_limit = self.write_limit.unwrap_or(self.core_size);
        Config {
            core_size: self.core_size,
            max_length: self.max_length,
            max_processes: self.max_processes,
            max_cycles: self.max_cycles,
            rounds: self.rounds,
            warriors: self.warriors.len() as i64,
            min_distance: self.min_distance,
            read_limit,
            write_limit,
            pspace_size: self.core_size / 16,
            icws88: self.icws88,
            ..Config::default()
        }
    }

    /// Resolve the effective R/W fold window. We only support symmetric
    /// limits; if the user sets them separately, require them to agree.
    fn limit(&self) -> Result<i64, RunError> {
        match (self.read_limit, self.write_limit) {
            (None, None) => Ok(self.core_size),
            (Some(r), None) => Ok(r),
            (None, Some(w)) => Ok(w),
            (Some(r), Some(w)) if r == w => Ok(r),
            (Some(r), Some(w)) => Err(RunError::Config(format!(
                "asymmetric --read-limit ({r}) and --write-limit ({w}) not supported yet; pass them equal"
            ))),
        }
    }
}

fn run_simulator(args: &RunArgs) -> Result<(), RunError> {
    if args.core_size <= 0 || args.core_size > u32::MAX as i64 {
        return Err(RunError::Config(format!(
            "core size must be in (0, {}]",
            u32::MAX
        )));
    }
    if args.rounds <= 0 {
        return Err(RunError::Config("rounds must be positive".into()));
    }
    let core_size = args.core_size as u32;
    let cfg = args.assemble_config();
    let limit_i64 = args.limit()?;
    if limit_i64 <= 0 || limit_i64 > core_size as i64 {
        return Err(RunError::Config(format!(
            "read/write limit must be in (0, {core_size}]"
        )));
    }
    let limit = limit_i64 as u32;

    let mut sources = Vec::with_capacity(args.warriors.len());
    for path in &args.warriors {
        let text = fs::read_to_string(path).map_err(|source| RunError::Read {
            path: path.clone(),
            source,
        })?;
        let listing = assemble_with(&text, cfg)?;
        sources.push((path.clone(), listing));
    }

    let per_round_positions = resolve_positions(
        &sources,
        core_size,
        args.min_distance,
        &args.positions,
        args.checksum_seed,
        args.rounds as u32,
    )?;

    // Tally: per-warrior wins, plus a tie counter.
    let mut wins = vec![0u32; sources.len()];
    let mut ties = 0u32;
    let mut last_round_cycles = 0u64;

    // Rounds are independent battles *unless* P-space is observable:
    // the store (per-warrior last_result + PIN-shared cells) threads
    // from round to round, and LDP is the only reader. Opcodes can't
    // be synthesized at runtime — arithmetic writes operand fields
    // only, and MOV.I copies existing cells — so "no LDP/STP in any
    // load image" guarantees no round ever reads P-space, and the
    // rounds can run concurrently with per-round positions and
    // starters precomputed above. Trace output drives a single round
    // interactively, so it stays on the serial path too.
    let uses_pspace = sources
        .iter()
        .any(|(_, listing)| listing_uses_pspace(listing));
    let jobs = args
        .jobs
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        })
        .clamp(1, args.rounds.max(1) as usize);
    let parallel = jobs > 1
        && args.rounds > 1
        && !uses_pspace
        && !matches!(args.output, OutputFormat::Trace | OutputFormat::Events);

    if parallel {
        let results = run_rounds_parallel(&sources, &per_round_positions, args, limit, jobs)?;
        for (round, result) in results.iter().enumerate() {
            last_round_cycles = result.cycles;
            match result.outcome {
                Outcome::Winner(w) => wins[w] += 1,
                Outcome::Tie | Outcome::AllDead => ties += 1,
                Outcome::NoWarriors => {
                    return Err(RunError::Config("no warriors loaded".into()));
                }
            }
            if !args.quiet {
                eprintln!(
                    "round {}/{}: {} ({} cycles)",
                    round + 1,
                    args.rounds,
                    describe_outcome(result, &sources),
                    result.cycles
                );
            }
        }
        match args.output {
            OutputFormat::Trace | OutputFormat::Events => unreachable!("trace is serial"),
            OutputFormat::Tally => print_tally(&wins, ties),
            OutputFormat::Json => print_json(&wins, ties, args.rounds, last_round_cycles),
        }
        return Ok(());
    }

    // P-space persists across rounds (per pmars). The store retains
    // both per-warrior last_result and (optionally shared via PIN) cell
    // slots so all round-to-round state threads through unchanged.
    let pspace_size = (args.core_size / 16).max(1) as usize;
    let mut pspaces = PSpaceStore::new(pspace_size, core_size);

    for round in 0..args.rounds {
        let positions = &per_round_positions[round as usize];
        let mut battle = Battle::with_pspaces(
            core_size as usize,
            args.max_cycles as u64,
            args.max_processes as u32,
            std::mem::take(&mut pspaces),
        );
        battle.set_limit(limit);
        for ((path, listing), pos) in sources.iter().zip(positions.iter()) {
            battle
                .load(
                    Some(path.display().to_string()),
                    listing,
                    *pos,
                    args.max_length as usize,
                )
                .map_err(|e| RunError::Load {
                    path: path.clone(),
                    source: e,
                })?;
        }

        if matches!(args.output, OutputFormat::Trace | OutputFormat::Events) {
            return drive_trace(battle, &sources, args);
        }

        let starter = (round as usize) % sources.len();
        let result = battle.run_from(starter);
        last_round_cycles = result.cycles;
        match result.outcome {
            Outcome::Winner(w) => wins[w] += 1,
            Outcome::Tie => ties += 1,
            Outcome::AllDead => ties += 1,
            Outcome::NoWarriors => return Err(RunError::Config("no warriors loaded".into())),
        }
        if !args.quiet && args.rounds > 1 {
            eprintln!(
                "round {}/{}: {} ({} cycles)",
                round + 1,
                args.rounds,
                describe_outcome(&result, &sources),
                result.cycles
            );
        }
        // Reclaim the P-space store for the next round.
        pspaces = battle.into_pspaces();
    }

    match args.output {
        OutputFormat::Trace | OutputFormat::Events => unreachable!("trace handled above"),
        OutputFormat::Tally => print_tally(&wins, ties),
        OutputFormat::Json => print_json(&wins, ties, args.rounds, last_round_cycles),
    }
    Ok(())
}

/// Does this warrior's load image contain a P-space opcode? LDP is
/// the only reader of round-to-round P-space state (STP the only
/// writer), and opcodes cannot appear at runtime that weren't in some
/// load image — arithmetic mutates operand fields only, and MOV.I
/// copies cells that already exist. So a `false` here for every
/// warrior proves rounds are observationally independent.
fn listing_uses_pspace(listing: &ListingOutput) -> bool {
    use dmars::sim::Op;
    listing
        .instructions
        .iter()
        .any(|inst| matches!(Op::parse(&inst.opcode), Some(Op::Ldp | Op::Stp)))
}

/// Run one self-contained round: fresh battle, fresh P-space store.
/// Only valid when no warrior uses P-space (see
/// [`listing_uses_pspace`]) — the fresh store's contents are then
/// unobservable, so the outcome matches the serial store-threading
/// path exactly.
fn run_one_round(
    sources: &[(PathBuf, ListingOutput)],
    positions: &[u32],
    args: &RunArgs,
    limit: u32,
    starter: usize,
) -> Result<RoundResult, RunError> {
    let core_size = args.core_size as u32;
    let pspace_size = (args.core_size / 16).max(1) as usize;
    let mut battle = Battle::with_pspaces(
        core_size as usize,
        args.max_cycles as u64,
        args.max_processes as u32,
        PSpaceStore::new(pspace_size, core_size),
    );
    battle.set_limit(limit);
    for ((path, listing), pos) in sources.iter().zip(positions.iter()) {
        battle
            .load(
                Some(path.display().to_string()),
                listing,
                *pos,
                args.max_length as usize,
            )
            .map_err(|e| RunError::Load {
                path: path.clone(),
                source: e,
            })?;
    }
    Ok(battle.run_from(starter))
}

/// Run all rounds across `jobs` worker threads and return the results
/// in round order. Workers claim rounds dynamically off a shared
/// atomic counter, which keeps them balanced even when round lengths
/// vary wildly (an early kill is ~100× shorter than a max-cycles
/// tie), and each collects its own `(round, result)` pairs so the
/// result path needs no locks.
fn run_rounds_parallel(
    sources: &[(PathBuf, ListingOutput)],
    per_round_positions: &[Vec<u32>],
    args: &RunArgs,
    limit: u32,
    jobs: usize,
) -> Result<Vec<RoundResult>, RunError> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let total = args.rounds as usize;
    let next_round = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let mut slots: Vec<Option<Result<RoundResult, RunError>>> = Vec::new();
    slots.resize_with(total, || None);

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(jobs);
        for _ in 0..jobs {
            handles.push(scope.spawn(|| {
                let mut out: Vec<(usize, Result<RoundResult, RunError>)> = Vec::new();
                while !abort.load(Ordering::Relaxed) {
                    let round = next_round.fetch_add(1, Ordering::Relaxed);
                    if round >= total {
                        break;
                    }
                    let starter = round % sources.len();
                    let result =
                        run_one_round(sources, &per_round_positions[round], args, limit, starter);
                    if result.is_err() {
                        abort.store(true, Ordering::Relaxed);
                    }
                    out.push((round, result));
                }
                out
            }));
        }
        for handle in handles {
            for (round, result) in handle.join().expect("round worker panicked") {
                slots[round] = Some(result);
            }
        }
    });

    let mut results = Vec::with_capacity(total);
    for slot in slots {
        match slot {
            Some(Ok(result)) => results.push(result),
            Some(Err(e)) => return Err(e),
            // Rounds are claimed off the counter in index order, so an
            // unclaimed (never-run) slot can only appear at an index
            // above an errored round — and that error returns first.
            None => unreachable!("unclaimed round without a preceding error"),
        }
    }
    Ok(results)
}

/// Compute warrior starting positions for each round.
///
/// For a 2-warrior battle, mirrors pmars's `-F`/seed-driven flow: round 1
/// pins warrior 1 at the supplied `--position`, subsequent rounds
/// derive its position from the Park-Miller LCG just like
/// `simulator1()` does. This is what makes a `dmars run -r N --position
/// X` invocation diff bit-for-bit against `pmars -b -r N -F X`.
///
/// For 1 warrior, position is always 0. For 3+ warriors, uses pmars's
/// `posit()`/`npos()` per round.
///
/// Seed source mirrors sim.c:321: with `--position`, the first
/// override is `SWITCH_Fnum` and the initial seed is `f_value -
/// separation`. With `--checksum-seed` (pmars `-f`), the seed is
/// `rng(checksum_warriors(listings))` — no `- separation` adjustment.
/// If enough overrides are supplied to pin *every* warrior, they take
/// precedence and the RNG path is skipped entirely.
fn resolve_positions(
    sources: &[(PathBuf, ListingOutput)],
    core_size: u32,
    min_distance: i64,
    overrides: &[i64],
    checksum_seed: bool,
    rounds: u32,
) -> Result<Vec<Vec<u32>>, RunError> {
    use dmars::sim::{rng, seed as seed_mod};
    let n = sources.len();
    if sources.is_empty() {
        return Err(RunError::Config("no warriors loaded".into()));
    }

    // Full pin: user pinned every warrior; honour those every round.
    if overrides.len() >= n {
        let fixed: Vec<u32> = (0..n)
            .map(|i| overrides[i].rem_euclid(core_size as i64) as u32)
            .collect();
        return Ok((0..rounds).map(|_| fixed.clone()).collect());
    }

    if n == 1 {
        return Ok((0..rounds).map(|_| vec![0u32]).collect());
    }

    let separation = min_distance.max(1) as u32;

    // Compute the initial positioning seed. `-f` and `-F` are the two
    // deterministic seed paths pmars supports (sim.c:321).
    let initial_seed: i32 = if checksum_seed {
        let listings: Vec<&ListingOutput> = sources.iter().map(|(_, l)| l).collect();
        let checksum = seed_mod::checksum_warriors(&listings, core_size)
            .map_err(|e| RunError::Config(format!("checksum_warriors: {e}")))?;
        seed_mod::seed_from_checksum(checksum)
    } else {
        let f_value = overrides.first().copied().unwrap_or(min_distance);
        (f_value as i32).wrapping_sub(separation as i32)
    };

    if n == 2 {
        let positions =
            rng::positions_for_2warrior_from_seed(initial_seed, rounds, core_size, separation);
        return Ok(positions.into_iter().map(|p| vec![0, p]).collect());
    }

    // 3+ warriors: thread seed across rounds so per-round posit()/
    // npos() advancement matches pmars exactly.
    let mut seed = initial_seed;
    let mut per_round = Vec::with_capacity(rounds as usize);
    for _ in 0..rounds {
        let (positions, new_seed) =
            rng::positions_for_nwarrior_battle(seed, n, core_size, separation);
        per_round.push(positions);
        seed = new_seed;
    }
    Ok(per_round)
}

/// Bridge between the CLI args and [`dmars::trace::run_trace`].
/// Parses `--break-on-pc` strings, wires up `--trace-warrior` /
/// `--trace-max-cycles`, and hands a `TraceConfig` to the library.
fn drive_trace(
    battle: Battle,
    sources: &[(PathBuf, ListingOutput)],
    args: &RunArgs,
) -> Result<(), RunError> {
    use dmars::trace::{TraceConfig, TraceFormat};

    let format = match args.output {
        OutputFormat::Trace => TraceFormat::Pretty,
        OutputFormat::Events => TraceFormat::Events,
        _ => unreachable!("drive_trace is only called for Trace/Events"),
    };

    let n_warriors = sources.len();
    let mut break_on_pc = Vec::with_capacity(args.break_on_pc.len());
    for spec in &args.break_on_pc {
        let bp = parse_pc_breakpoint(spec, n_warriors)?;
        break_on_pc.push(bp);
    }

    // Validate --trace-warrior ids against loaded warriors.
    for &wid in &args.trace_warriors {
        if wid >= n_warriors {
            return Err(RunError::Config(format!(
                "--trace-warrior {wid} out of range (loaded {n_warriors} warriors)"
            )));
        }
    }

    let cfg = TraceConfig {
        focus_warriors: if args.trace_warriors.is_empty() {
            None
        } else {
            Some(args.trace_warriors.clone())
        },
        break_on_pc,
        max_trace_cycles: args.trace_max_cycles,
        core_cells_dump: args.trace_cells,
        format,
    };

    let out = io::stdout().lock();
    dmars::trace::run_trace(battle, sources, &cfg, args.max_cycles as u64, out)
        .map_err(RunError::Write)
}

/// Parse a `--break-on-pc` spec of the form `ADDR` or `ADDR:W`.
/// Returns a `PcBreakpoint` with `warrior = None` (any) or
/// `Some(w)`.
fn parse_pc_breakpoint(
    spec: &str,
    n_warriors: usize,
) -> Result<dmars::trace::PcBreakpoint, RunError> {
    let err = |msg: String| RunError::Config(format!("--break-on-pc {spec:?}: {msg}"));
    let (addr_str, warrior) = match spec.split_once(':') {
        Some((addr, w)) => {
            let wid: usize = w
                .parse()
                .map_err(|_| err(format!("warrior id {w:?} is not a number")))?;
            if wid >= n_warriors {
                return Err(err(format!(
                    "warrior {wid} out of range (loaded {n_warriors})"
                )));
            }
            (addr, Some(wid))
        }
        None => (spec, None),
    };
    let addr: u32 = addr_str
        .parse()
        .map_err(|_| err(format!("address {addr_str:?} is not a u32")))?;
    Ok(dmars::trace::PcBreakpoint { warrior, pc: addr })
}

fn print_tally(wins: &[u32], ties: u32) {
    let parts: Vec<String> = wins.iter().map(|w| w.to_string()).collect();
    println!("{} {}", parts.join(" "), ties);
}

fn print_json(wins: &[u32], ties: u32, rounds: i64, last_cycles: u64) {
    println!(
        "{}",
        JsonReport {
            wins,
            ties,
            rounds,
            last_cycles
        }
    );
}

struct JsonReport<'a> {
    wins: &'a [u32],
    ties: u32,
    rounds: i64,
    last_cycles: u64,
}

impl std::fmt::Display for JsonReport<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, r#"{{"rounds":{},"wins":["#, self.rounds)?;
        for (i, w) in self.wins.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, "{w}")?;
        }
        write!(
            f,
            r#"],"ties":{},"last_round_cycles":{}}}"#,
            self.ties, self.last_cycles
        )
    }
}

fn describe_outcome(r: &RoundResult, sources: &[(PathBuf, ListingOutput)]) -> String {
    match r.outcome {
        Outcome::Winner(w) => {
            let name = sources
                .get(w)
                .map(|(p, _)| p.display().to_string())
                .unwrap_or_else(|| format!("W{w}"));
            format!("winner {name}")
        }
        Outcome::Tie => "tie".into(),
        Outcome::AllDead => "all dead".into(),
        Outcome::NoWarriors => "no warriors".into(),
    }
}

/// `dmars watch` entry. Assembles + loads warriors like
/// `run_simulator`, then hands the `Battle` to the TUI player instead
/// of running it to completion.
#[cfg(feature = "tui")]
fn run_watch(args: &RunArgs) -> Result<(), RunError> {
    use dmars::tui::{self, app::App, player::Player};

    if args.core_size <= 0 || args.core_size > u32::MAX as i64 {
        return Err(RunError::Config(format!(
            "core size must be in (0, {}]",
            u32::MAX
        )));
    }
    let core_size = args.core_size as u32;
    let cfg = args.assemble_config();
    let limit_i64 = args.limit()?;
    if limit_i64 <= 0 || limit_i64 > core_size as i64 {
        return Err(RunError::Config(format!(
            "read/write limit must be in (0, {core_size}]"
        )));
    }
    let limit = limit_i64 as u32;

    // Keep `text` around so the source panel can display each
    // warrior's `.red` file verbatim.
    let mut assembled: Vec<(PathBuf, String, ListingOutput)> =
        Vec::with_capacity(args.warriors.len());
    for path in &args.warriors {
        let text = fs::read_to_string(path).map_err(|source| RunError::Read {
            path: path.clone(),
            source,
        })?;
        let listing = assemble_with(&text, cfg)?;
        assembled.push((path.clone(), text, listing));
    }

    let resolve_input: Vec<(PathBuf, ListingOutput)> = assembled
        .iter()
        .map(|(p, _, l)| (p.clone(), l.clone()))
        .collect();
    let positions = resolve_positions(
        &resolve_input,
        core_size,
        args.min_distance,
        &args.positions,
        args.checksum_seed,
        1,
    )?
    .into_iter()
    .next()
    .ok_or_else(|| RunError::Config("no rounds".into()))?;

    let pspace_size = (args.core_size / 16).max(1) as usize;
    let pspaces = PSpaceStore::new(pspace_size, core_size);
    let mut battle = Battle::with_pspaces(
        core_size as usize,
        args.max_cycles as u64,
        args.max_processes as u32,
        pspaces,
    );
    battle.set_limit(limit);
    for ((path, _text, listing), pos) in assembled.iter().zip(positions.iter()) {
        battle
            .load(
                Some(path.display().to_string()),
                listing,
                *pos,
                args.max_length as usize,
            )
            .map_err(|e| RunError::Load {
                path: path.clone(),
                source: e,
            })?;
    }

    // `max_ticks` is max_cycles × warriors in pmars's slot model.
    let max_ticks = args
        .max_cycles
        .saturating_mul(assembled.len() as i64)
        .max(0) as u64;
    let player = Player::new(battle, 0, max_ticks, 256, 512);

    let warrior_sources: Vec<dmars::tui::app::WarriorSource> = assembled
        .into_iter()
        .map(|(path, text, listing)| dmars::tui::app::WarriorSource {
            path: path.display().to_string(),
            text,
            listing,
        })
        .collect();
    let app = App::new(player).with_sources(warrior_sources);
    tui::run(app).map_err(RunError::Write)?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error("reading {path}: {source}", path = path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("writing {path}: {source}", path = path.display())]
    WriteFile { path: PathBuf, source: io::Error },
    #[error("writing to stdout: {0}")]
    Write(io::Error),
    #[error(transparent)]
    Assemble(#[from] AssembleError),
    #[error("loading {path}: {source}", path = path.display())]
    Load { path: PathBuf, source: LoadError },
    #[error("config: {0}")]
    Config(String),
}
