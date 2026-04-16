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
    match cli.command {
        Command::Assemble(args) => match run_assemble(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("dmars: {e}");
                ExitCode::FAILURE
            }
        },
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
}

