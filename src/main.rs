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
use dmars::sim::{Cell, Core, LoadError, LoadedWarrior};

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
}

impl AssembleArgs {
    fn config(&self) -> Config {
        let mut c = Config::default();
        c.core_size = self.core_size;
        c.max_length = self.max_length;
        c.max_processes = self.max_processes;
        c.max_cycles = self.max_cycles;
        c.rounds = self.rounds;
        c.warriors = self.warriors;
        c.read_limit = self.core_size;
        c.write_limit = self.core_size;
        c.pspace_size = self.core_size / 16;
        c
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Assemble(args) => run_assemble(&args),
        Command::Run(args) => run_simulator(&args),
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
    let mut out = String::new();
    match &listing.org {
        Some(OrgTarget::Numeric(n)) => {
            out.push_str(&format!("{:6} {:>3}{:3}  {:>6}\n", "", "ORG", "", n));
        }
        Some(OrgTarget::Symbolic(s)) => {
            out.push_str(&format!("{:6} {:>3}{:3}  {:>6}\n", "", "ORG", "", s));
        }
        None => {}
    }
    for inst in &listing.instructions {
        out.push_str(&format!(
            "{:6} {:>3}.{:<2} {}{:6}, {}{:6} {:<4}\n",
            "", inst.opcode, inst.modifier, inst.a_mode, inst.a_value, inst.b_mode, inst.b_value, "",
        ));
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

    /// Fix a warrior's start position (repeatable; first --position pins
    /// warrior 1, second pins warrior 2, etc.). Unspecified slots default
    /// to 0 for warrior 1 and `min_distance * id` for the rest.
    #[arg(long = "position", value_name = "ADDR")]
    positions: Vec<i64>,

    /// RNG seed (currently only used to make unfixed positions
    /// deterministic; pmars-RNG parity is a separate milestone).
    #[arg(long, value_name = "N")]
    seed: Option<u64>,

    /// Output format.
    #[arg(short = 'o', long, value_enum, default_value_t = OutputFormat::Tally, value_name = "FMT")]
    output: OutputFormat,

    /// For `--output trace`, how many core cells to dump after loading.
    #[arg(long, default_value_t = 32, value_name = "N")]
    trace_cells: usize,

    /// Suppress per-round lines.
    #[arg(short = 'q', long)]
    quiet: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum OutputFormat {
    /// pmars `-b` parity: a single line `W1 W2 ... ties`.
    Tally,
    /// Structured per-round JSON (one record per round).
    Json,
    /// Per-cycle disassembly with PC and queue state.
    Trace,
}

impl RunArgs {
    fn assemble_config(&self) -> Config {
        let mut c = Config::default();
        c.core_size = self.core_size;
        c.max_length = self.max_length;
        c.max_processes = self.max_processes;
        c.max_cycles = self.max_cycles;
        c.rounds = self.rounds;
        c.warriors = self.warriors.len() as i64;
        c.min_distance = self.min_distance;
        c.read_limit = self.core_size;
        c.write_limit = self.core_size;
        c.pspace_size = self.core_size / 16;
        c
    }
}

fn run_simulator(args: &RunArgs) -> Result<(), RunError> {
    if args.core_size <= 0 || args.core_size > u32::MAX as i64 {
        return Err(RunError::Config(format!(
            "core size must be in (0, {}]",
            u32::MAX
        )));
    }
    let core_size = args.core_size as u32;
    let cfg = args.assemble_config();

    let mut sources = Vec::with_capacity(args.warriors.len());
    for path in &args.warriors {
        let text = fs::read_to_string(path).map_err(|source| RunError::Read {
            path: path.clone(),
            source,
        })?;
        let listing = assemble_with(&text, cfg)?;
        sources.push((path.clone(), listing));
    }

    let positions = resolve_positions(&sources, core_size, args.min_distance, &args.positions)?;

    let mut core = Core::new(core_size as usize);
    let mut loaded = Vec::with_capacity(sources.len());
    for ((path, listing), pos) in sources.iter().zip(positions.iter()) {
        let lw = core.load(listing, *pos, args.max_length as usize).map_err(|e| {
            RunError::Load {
                path: path.clone(),
                source: e,
            }
        })?;
        loaded.push((path.clone(), listing, lw));
    }

    match args.output {
        OutputFormat::Trace => print_trace(&core, &loaded, args.trace_cells)?,
        OutputFormat::Tally | OutputFormat::Json => {
            // Execution lands in M2/M3. For now, surface that we loaded
            // successfully so the CLI is exerciseable end-to-end.
            eprintln!(
                "dmars: simulator execution not yet implemented (loaded {} warrior(s) into core; \
                 try --output trace to inspect)",
                loaded.len()
            );
            return Err(RunError::NotImplemented);
        }
    }
    Ok(())
}

fn resolve_positions(
    sources: &[(PathBuf, ListingOutput)],
    core_size: u32,
    min_distance: i64,
    overrides: &[i64],
) -> Result<Vec<u32>, RunError> {
    let mut positions = Vec::with_capacity(sources.len());
    for (i, _) in sources.iter().enumerate() {
        let pos = if let Some(p) = overrides.get(i) {
            p.rem_euclid(core_size as i64) as u32
        } else if i == 0 {
            0
        } else {
            ((min_distance * i as i64).rem_euclid(core_size as i64)) as u32
        };
        positions.push(pos);
    }
    Ok(positions)
}

fn print_trace(
    core: &Core,
    loaded: &[(PathBuf, &ListingOutput, LoadedWarrior)],
    cells: usize,
) -> Result<(), RunError> {
    let mut out = io::stdout().lock();
    for (path, _listing, lw) in loaded {
        writeln!(
            out,
            "warrior {} loaded at {} (length {}, start_pc {})",
            path.display(),
            lw.position,
            lw.length,
            lw.start_pc
        )
        .map_err(RunError::Write)?;
    }
    let n = cells.min(core.size());
    writeln!(out, "core[0..{n}]:").map_err(RunError::Write)?;
    for addr in 0..n {
        let cell = core.get(addr as u32);
        writeln!(out, "{addr:6}  {}", format_cell(cell)).map_err(RunError::Write)?;
    }
    Ok(())
}

fn format_cell(cell: Cell) -> String {
    format!(
        "{}.{:<2} {}{:<6} {}{:<6}",
        cell.op().name(),
        cell.modifier().name(),
        cell.a_mode().glyph(),
        cell.a,
        cell.b_mode().glyph(),
        cell.b
    )
}

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error("reading {path}: {source}", path = path.display())]
    Read {
        path: PathBuf,
        source: io::Error,
    },
    #[error("writing {path}: {source}", path = path.display())]
    WriteFile {
        path: PathBuf,
        source: io::Error,
    },
    #[error("writing to stdout: {0}")]
    Write(io::Error),
    #[error(transparent)]
    Assemble(#[from] AssembleError),
    #[error("loading {path}: {source}", path = path.display())]
    Load {
        path: PathBuf,
        source: LoadError,
    },
    #[error("config: {0}")]
    Config(String),
    #[error("simulator execution is not yet implemented")]
    NotImplemented,
}

