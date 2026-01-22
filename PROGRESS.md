# DMARS Project Progress Report

**Date:** 2026-01-22
**Last Active Development:** August 2025
**Current Status:** Preprocessor foundation complete, expansion pass needed

## Executive Summary

The DMARS Redcode assembler has a **solid, well-tested preprocessor foundation** but is currently **non-functional as an assembler**. The project successfully parses, tokenizes, and structures Redcode source files but does not yet expand macros, unroll loops, or generate executable code.

**All 164 tests pass**, which is misleading - tests validate parsing correctness but not semantic operations (macro expansion, loop unrolling).

## Current Architecture

### Working Components (src/asm/preprocessor/)

```
Source Code (.red file)
    ↓
[LEXER] ✅ Tokenization with mode awareness
    ↓
[NORMALIZER] ✅ Line-by-line classification
    ↓
[BLOCK BUILDER] ✅ High-level block structures
    ↓
[EXPANDER] ❌ NOT IMPLEMENTED
    ↓
[ENCODER] ❌ NOT IMPLEMENTED
    ↓
Binary Warrior Output
```

### Module Breakdown

#### 1. `lexer.rs` (1,300 lines) ✅ COMPLETE

**Purpose:** Convert raw Redcode source into tokens with context awareness.

**Key Features:**
- Mode-based state machine with 4 modes:
  - `Default` - Standard tokenization
  - `ParsingEquDefn` - EQU definition capture (raw string)
  - `ParsingForExpression` - FOR loop count expression
  - `ParsingForBody` - FOR body content (raw string)
- 23 token kinds (Opcode, Equ, For, Rof, Ident, Number, RawString, etc.)
- Keyword boundary validation (prevents "FORMAT" matching as "FOR")
- Nested FOR/ROF tracking
- Source span preservation for error reporting
- CRLF and LF line ending support

**Test Coverage:** 30+ tests including:
- Keyword detection
- Nested FOR/ROF blocks
- Comment handling
- RawString boundaries
- 6 snapshot tests against warrior files

**Implementation Quality:** Production-ready. Uses `memchr` for performance, handles edge cases correctly.

#### 2. `normalize.rs` (730 lines) ✅ COMPLETE

**Purpose:** Convert token stream into structured lines with metadata and semantic analysis.

**Key Structures:**
- `NormalizedWarriorFile` - Container for tokens and processed lines
- `PLine` - Logical source line with:
  - `kind` - LineKind enum (Empty, DirectiveEqu, DirectiveFor, DirectiveRof, CodeLike)
  - `range` - Token range in buffer
  - `span` - Source text span
  - `sem_end` - Semantic boundary (stops at comments)
  - `starts_with_label` - Label detection flag
  - Token counts, position tracking, line breaks

**Analysis Process:**
1. Semantic bounds calculation (find comment boundaries)
2. Label detection (leading identifiers)
3. Line classification (based on first significant token)

**Test Coverage:** 20+ tests including:
- Empty line handling
- Label detection with EQU
- Directive classification
- Semantic bounds
- Multi-line warrior files
- 6 snapshot tests

**Known Issue:** Line 4 TODO - "This module allocates a lot of vecs in places where it is not strictly necessary." Performance optimization opportunity.

#### 3. `block_builder.rs` (500 lines) ✅ COMPLETE

**Purpose:** Convert normalized lines into high-level block structures.

**Block Types:**
```rust
enum Block {
    Code { line_idx: u32, span: Span },
    Equ { name: String, body: PToken, span: Span },
    For { count_expr: Vec<PToken>, header_span: Span, body_span: Span },
}
```

**Key Functions:**
- `build_blocks()` - Main entry point
- `parse_equ()` - Parse EQU directives (Ident, EQU, RawString)
- `parse_for_header()` - Parse FOR headers (optional Ident, FOR, expression)
- `sem_slice()` - Extract semantic tokens (stops at comments)

**Test Coverage:** 17+ tests including:
- Token expectation/error handling
- EQU parsing with complex expressions
- FOR header parsing
- Line break span detection
- Full integration with all block types
- 6 snapshot tests

**Known Issues:**
- Line 237 TODO - "Add specific FOR error" (currently uses MalformedEquDirective as placeholder)
- Line 244 TODO - "Can you have multiple definitions? e.g. 'a, b, c EQU 2' as with labels." (not implemented)

#### 4. `symbol_table.rs` (300 lines) ✅ COMPLETE

**Purpose:** Manage symbols (labels, text macros, FOR counters) with scoping support.

**Symbol Types:**
```rust
enum SymbolValue {
    Label(usize),           // Memory address
    Text(String),           // Text macro replacement
    ForCounter(usize),      // FOR loop iteration counter
}
```

**Key Features:**
- Global symbol map: `HashMap<String, SymbolValue>`
- Scope stack for nested FOR loops: `Vec<HashMap<String, SymbolValue>>`
- Nested lookups (searches innermost to outermost scope)
- Symbol shadowing support

**Test Coverage:** 15 tests including:
- All symbol types
- Scope push/pop
- Symbol shadowing
- Deep nesting (10 levels)
- Multiple symbol types in same scope

**Implementation Quality:** Production-ready, well-tested scoping mechanism.

#### 5. Supporting Files ✅ COMPLETE

- `cursor.rs` (145 lines) - Text cursor utilities for parsing
- `types.rs` (47 lines) - Core data types (PToken, Span, etc.)
- `error.rs` (8 error variants) - PreprocessorError types
- `mod.rs` - Module exports

### Legacy Components (src/assembler/)

**Status:** Mostly abandoned in favor of `src/asm/` module (per `assembler/mod.rs:1`)

**Still Useful:**
- `arith_eval.rs` - Arithmetic expression evaluator (can be reused)
- `lexer/` - Old lexer implementation (superseded by PToken lexer)
- `parser.rs` - Instruction parsing (not integrated with new preprocessor)
- `error.rs` - Error types

## Test Results

**Total Tests:** 164 passing, 0 failing

**Breakdown:**
- Preprocessor lexer: 30+ tests
- Preprocessor normalizer: 20+ tests
- Preprocessor block builder: 17+ tests
- Preprocessor symbol table: 15 tests
- Legacy assembler: ~82 tests (lexer, parser, arith_eval)

**Snapshot Tests:** 26 snapshot files validating against real Redcode warriors:
- `warriors/aeka.red` - Complex stone+imp warrior with nested FOR loops
- `warriors/flashpaper.red` - Paper warrior with FOR/EQU macros
- `warriors/pspace.red` - P-space utilizing warrior
- `warriors/rave.red` - Replicator-style warrior
- `warriors/test_eval.red` - Expression evaluation test cases
- `warriors/validate.red` - Validation warrior

**Important Note:** Tests validate **parsing correctness** (structure, token classification, span tracking) but NOT **semantic operations** (macro expansion, loop unrolling, actual assembly).

## What's Missing

### Critical Gap: Expansion Pass ❌

The preprocessor correctly identifies this structure:
```redcode
count EQU 5
FOR i, 10
    mov i, i+1
ROF
```

But it does NOT:
- Substitute `count` with `5` in expressions
- Unroll the FOR loop into 10 actual `mov` instructions
- Evaluate ASSERT directives
- Produce a flat list of expanded instructions

**Required Implementation:**
- Create `src/asm/preprocessor/expander.rs`
- Recursive EQU substitution (handle nested macros)
- FOR loop unrolling with counter substitution
- ASSERT evaluation (compile-time assertions)
- Output: Vec of expanded code lines ready for encoding

### Missing: Encoding Pass ❌

Even after expansion, the project needs:
- Instruction parser (opcode, modifier, addressing modes)
- Expression evaluation (reuse `assembler/arith_eval.rs`)
- Symbol resolution (convert labels to addresses)
- Binary instruction generation
- Output format (warrior binary file)

### Missing: CLI Interface ❌

**Current `src/main.rs`:**
```rust
fn main() {
    println!("Hello, world!");
}
```

**Needs:**
- Argument parsing (input file, output file, options)
- File I/O (read `.red` files, write warrior binaries)
- Error reporting (user-friendly messages with line numbers)
- Integration of all pipeline stages

### Missing: Integration ❌

No code currently connects:
- Preprocessor to expander
- Expander to encoder
- Any components to main.rs

## Git History Analysis

**Recent Commits (August 2025):**

1. `d75d654` (Aug 31) - "Fix for body parsing (again) and remove whitespace PToken"
   - Removed whitespace PToken variant
   - Fixed FOR body parsing edge cases
   - Updated 16 snapshot files

2. `a4700ee` (Aug 31) - "Block parser pass"
   - Added `block_builder.rs` (521 lines)
   - Created Block enum and parsing logic
   - Added Show trait for debugging

3. `ddc7f14` (Aug 29) - "Fix rawstring parsing in for body"
   - Major lexer refactoring (259 line changes)
   - Fixed nested FOR/ROF with comments
   - Updated normalizer and snapshots

4. `b72d986` (Aug 25) - "Normalization pass"
   - Added `normalize.rs` (596 lines)
   - Created PLine structures
   - Added CLAUDE.md documentation
   - 18 new snapshot tests

5. `e31b4a8` (Aug 24) - "PToken implementation"
   - Added `lexer.rs` (986 lines)
   - Created cursor utilities
   - Added benchmark suite
   - 20 snapshot tests

**Pattern:** Iterative refinement of parsing, particularly around FOR/ROF loop handling and RawString tokenization. Development stopped after achieving correct block parsing.

## Known Issues / TODOs

### Explicit TODOs in Code:

1. **`normalize.rs:4`** - Performance
   ```rust
   // TODO: This module allocates a lot of vecs in places where it is not strictly necessary.
   ```

2. **`block_builder.rs:237`** - Error Handling
   ```rust
   // TODO: Add specific FOR error
   return Err(PreprocessorError::MalformedEquDirective);
   ```

3. **`block_builder.rs:244`** - Feature Support
   ```rust
   // TODO: Can you have multiple definitions? e.g. `a, b, c EQU 2` as with labels.
   ```

### Architectural Concerns:

- No `unimplemented!()` macros found (good)
- Heavy reliance on snapshot testing without functional tests
- Dual module structure (`asm/` vs `assembler/`) creates confusion
- No integration tests for full pipeline

## Benchmarks

Two benchmark suites defined in `benches/`:

1. **`arithmetic_eval.rs`** - Tests legacy arithmetic evaluator performance
2. **`ptoken_lexer.rs`** - Tests new preprocessor lexer performance

Can be run with:
```bash
cargo bench arithmetic_eval
cargo bench ptoken_lexer
```

## Documentation

### Existing Documentation:

1. **`CLAUDE.md`** (75 lines) - Project overview for Claude Code
   - Architecture explanation
   - Development commands
   - Testing strategy
   - Key implementation details

2. **`doc/notes/asm_overview.md`** (127 lines) - pMARS assembler internals
   - Detailed explanation of pMARS two-pass assembly
   - Data structures (src_st, line_st, grp_st, ref_st)
   - Pass 1: Expansion (expand, trav2, equsub)
   - Pass 2: Encoding (encode, dfashell, automaton)
   - **Critical Reference:** This document describes what needs to be implemented

3. **`doc/notes/pmars_overview.md`** (129 lines) - pMARS simulator overview
   - Core War introduction
   - Core memory structure
   - Warrior representation
   - Simulation engine

### Documentation Gaps:

- No API documentation (rustdoc comments minimal)
- No user guide or tutorial
- No example `.red` files with explanations (though warrior files exist)
- No architecture decision records (ADRs)

## Dependencies

From `Cargo.toml`:

**Production:**
- `logos = "0.15.1"` - (Unused? Old lexer dependency)
- `memchr = "2.7.5"` - Fast byte searching (used in lexer)
- `regex = "1.11.1"` - Regular expressions
- `thiserror = "2.0.15"` - Error handling macros

**Development:**
- `criterion = "0.7"` - Benchmarking with HTML reports
- `insta = "1.43.1"` - Snapshot testing framework

**Note:** Edition 2024 (very recent Rust edition)

## Code Quality Assessment

### Strengths:

1. **Excellent test coverage** (73 preprocessor tests, all passing)
2. **Well-structured modules** with clear responsibilities
3. **Production-quality lexer** with proper state management
4. **Comprehensive span tracking** for error reporting
5. **Snapshot testing** against real Redcode warriors
6. **Performance-conscious** (uses memchr, shrink_to_fit)
7. **Modern Rust idioms** (thiserror, proper error handling)

### Weaknesses:

1. **Incomplete pipeline** - stops at block building
2. **No integration** - components not wired together
3. **Misleading test results** - parsing tests, not functional tests
4. **Code duplication** - two separate assembler implementations
5. **No executable output** - can't actually assemble files
6. **Performance TODOs** - known allocation inefficiencies

### Design Patterns:

- **Mode-based state machine** (lexer)
- **Three-phase processing** (normalizer)
- **Token-as-first-class-citizen** (spans preserved throughout)
- **Snapshot testing** for golden-file validation
- **Recursive descent parsing** (planned for expansion)

## Comparison to pMARS Reference Implementation

Based on `doc/notes/asm_overview.md`, pMARS has:

**Pass 1: Expansion (expand function)**
- ✅ Reads source line-by-line (DMARS: done via lexer/normalizer)
- ❌ EQU macro expansion with recursive substitution (DMARS: not implemented)
- ❌ FOR/ROF loop unrolling (DMARS: not implemented)
- ❌ ASSERT directive evaluation (DMARS: not implemented)
- ❌ Label association with memory locations (DMARS: not implemented)
- ✅ Symbol table management (DMARS: done via symbol_table.rs)

**Pass 2: Encoding (encode function)**
- ❌ DFA-based instruction parsing (DMARS: not implemented for new preprocessor)
- ❌ Symbol resolution (DMARS: not implemented)
- ❌ Expression evaluation (DMARS: exists in legacy assembler)
- ❌ Binary generation (DMARS: not implemented)

**DMARS is approximately 35% complete** compared to pMARS reference implementation.

## Recommended Next Steps

### Immediate Priority: Expansion Pass

**Implement `src/asm/preprocessor/expander.rs`:**

1. **EQU Expansion**
   - Take blocks from block_builder
   - Build symbol table from EQU definitions
   - Recursively substitute EQU symbols in expressions
   - Handle circular reference detection

2. **FOR Loop Unrolling**
   - Evaluate FOR count expression
   - Duplicate loop body N times
   - Substitute loop counter in each iteration
   - Handle nested FOR loops with proper scoping

3. **ASSERT Evaluation**
   - Parse ASSERT expressions
   - Evaluate at assembly time
   - Emit errors for failed assertions

4. **Output Format**
   - Produce flat Vec<ExpandedLine>
   - Each line ready for encoding
   - Preserve source spans for errors

**Test Strategy:**
- Unit tests for each expansion type
- Integration tests for nested structures
- Functional tests: input → expanded output
- Snapshot tests for warrior files

### Medium Priority: Encoding Pass

**Implement `src/asm/encoder.rs`:**

1. **Instruction Parser**
   - Parse opcode + modifier (e.g., "MOV.AB")
   - Parse addressing modes (#, $, @, <, >, etc.)
   - Parse A and B field expressions
   - Use DFA or parser combinators

2. **Expression Evaluator**
   - Reuse `assembler/arith_eval.rs` or rewrite
   - Evaluate arithmetic expressions
   - Resolve label references to addresses
   - Handle forward references (two-pass)

3. **Binary Generation**
   - Produce instruction structs
   - Calculate final addresses
   - Handle CORESIZE wrapping
   - Output binary format

### Low Priority: CLI and Polish

1. **Wire up main.rs**
   - Argument parsing (clap crate?)
   - File I/O
   - Error reporting with source context
   - Pipeline integration

2. **Clean up legacy code**
   - Decide fate of `src/assembler/`
   - Remove or document unused dependencies (logos?)
   - Consolidate documentation

3. **Add functional tests**
   - End-to-end assembly tests
   - Compare output to pMARS
   - Regression test suite

4. **Performance optimization**
   - Address allocation TODOs
   - Profile and optimize hot paths
   - Benchmark against pMARS

5. **Documentation**
   - Add rustdoc comments
   - Create user guide
   - Document Redcode examples
   - Architecture decision records

## Timeline Estimate (Rough)

**Assuming full-time development:**

- Expansion pass: 2-3 weeks (complex, many edge cases)
- Encoding pass: 2-3 weeks (instruction parsing, expression eval)
- CLI integration: 1 week (wiring, error handling)
- Testing/polish: 1-2 weeks (functional tests, docs)

**Total: ~6-9 weeks to functional assembler**

**Note:** Project has been dormant since August 2025 (~5 months).

## Conclusion

DMARS is a **well-engineered but incomplete** Redcode assembler. The preprocessor foundation is production-quality with excellent test coverage, but the project lacks the critical expansion and encoding passes needed to actually assemble Redcode programs.

The good news: The hard part (complex Redcode syntax parsing) is done. The path forward is clear based on pMARS reference documentation.

**To make this project functional, implement expansion first, then encoding.** Everything else is polish.

---

**Report compiled by:** Claude Sonnet 4.5
**Next steps:** Implement `src/asm/preprocessor/expander.rs` per pMARS Pass 1 design
