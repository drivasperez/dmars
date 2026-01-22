# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

DMARS is a Rust implementation of a Redcode assembler, inspired by the pMARS (portable Memory Array Redcode Simulator) project. This is a Corewar-related project that assembles Redcode programs into executable warriors for memory-based combat simulation.

## Architecture

The codebase is organized into two main modules:

### `src/asm/` - Modern Preprocessor Implementation
- **`preprocessor/`** - Main preprocessing pipeline with handwritten lexer, parser, normalizer
  - Custom lexer implementation for efficient tokenization of Redcode syntax
  - Handles EQU macro expansion, FOR/ROF loops, ASSERT directives
  - Symbol table management for labels and macros
  - Snapshot testing with `insta` for validation
- **`cursor.rs`** - Text cursor utilities for parsing
- **`types.rs`** - Core data types for the preprocessing system

### `src/assembler/` - Legacy Assembly Implementation  
- **Note**: According to `src/assembler/mod.rs`, this module is largely abandoned in favor of the `asm` module
- **`arith_eval.rs`** - Arithmetic expression evaluation
- **`lexer/`** - Token generation and jump table parsing
- **`parser.rs`** - Instruction parsing and code generation
- **`error.rs`** - Error handling types

## Common Development Commands

### Building
```bash
cargo build          # Debug build
cargo build --release # Release build
```

### Testing

Use cargo nextest to run tests instead of the default cargo test command.
There is a `t` alias defined in `.cargo/config.toml`, so you can use `cargo t` to run tests.

```bash
cargo t            # Run all tests
cargo t [TESTNAME] # Run specific test
cargo t --lib      # Test only library code
cargo t --no-run   # Compile tests but don't run
```

### Benchmarking
```bash
cargo bench                    # Run all benchmarks
cargo bench [BENCHNAME]       # Run specific benchmark
cargo bench arithmetic_eval   # Benchmark arithmetic evaluation
cargo bench ptoken_lexer      # Benchmark preprocessor token lexing
```

The project uses Criterion for benchmarking with HTML report generation enabled.

### Development Dependencies
- **`insta`** - Snapshot testing framework for validating parser output
- **`criterion`** - Benchmarking framework with HTML reports
- **`regex`** - Regular expression support
- **`thiserror`** - Error handling macros
- **`memchr`** - Fast byte searching utilities

## Testing Strategy

The project extensively uses snapshot testing with `insta` to validate preprocessor and assembler behavior. Test warriors are stored in the `warriors/` directory:
- `aeka.red`, `flashpaper.red`, `pspace.red`, `rave.red`, `test_eval.red`, `validate.red`

Snapshots are stored in `src/asm/preprocessor/snapshots/` and `src/assembler/snapshots/`.

## Key Implementation Details

- The `asm` module represents the current active development focus
- Preprocessing uses a handwritten lexer optimized for Redcode syntax parsing
- Preprocessing handles complex Redcode features like macro expansion and loop unrolling
- The project follows a two-pass assembly approach (expand then encode)
- Heavy use of snapshot testing ensures parsing consistency across refactoring
