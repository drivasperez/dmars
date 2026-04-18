# pMARS Assembler Internals (asm.c/asm.h)

This document provides a detailed explanation of the pMARS Redcode assembler, implemented in `asm.c` and `asm.h`. It covers the high-level architecture, core data structures, and the step-by-step process of transforming Redcode source into an executable warrior.

## High-Level Overview

The pMARS assembler is a powerful two-pass assembler responsible for interpreting Redcode source files (`.red`) and producing a binary "warrior" program that the pMARS simulator can execute.

Its design is more complex than a standard assembler, incorporating a sophisticated pre-processing and macro-expansion pass before the final code generation.

1.  **Pass 1: Expansion and Pre-processing (`expand` function)**: This pass is the core of the assembler's logic. It reads the source code line-by-line and performs several critical tasks:
    *   **Macro Expansion**: It resolves all `EQU` directives, recursively substituting symbol definitions.
    *   **Loop Unrolling**: It processes `FOR`/`ROF` blocks, unrolling the enclosed code a specified number of times.
    *   **Directive Handling**: It processes `ASSERT` statements to verify conditions at assembly time.
    *   **Label Association**: It begins associating labels with their eventual locations.
    The output of this pass is a "clean", expanded list of instructions, free of macros and loops.

2.  **Pass 2: Code Generation (`encode` function)**: This pass takes the simplified instruction list from Pass 1.
    *   **Instruction Parsing**: It uses a finite automaton to parse each instruction's opcode, modifier, addressing modes, and A/B field expressions.
    *   **Symbol Resolution**: It resolves all remaining label references to their final memory addresses.
    *   **Expression Evaluation**: It calculates the final values for the A and B fields.
    *   **Binary Generation**: It writes the final, binary `mem_struct` instructions into the warrior's instruction bank.

## Core Data Structures

The assembler relies on a set of interconnected structs to manage the entire process.

### `struct src_st`
Stores the original source code for a given line, which is crucial for error reporting.
```c
typedef struct src_st {
  char   *src;      // The original line of text from the file
  uShrt   loc;      // The original line number
  struct src_st *nextsrc;
} src_st;
```

### `struct line_st`
Represents a single line of Redcode as it's being processed. It links to its original source via `linesrc`.
```c
typedef struct line_st {
  char   *vline;     // The processed (and potentially modified) line content
  FIELD_T dbginfo;   // Debugging flags (TRACE, BREAK)
  src_st *linesrc;   // Pointer to the original source info
  struct line_st *nextline;
} line_st;
```

### `struct grp_st`
Represents a single symbol name (a label or a variable).
```c
typedef struct grp_st {
  char   *symn;      // The symbol name
  struct grp_st *nextsym;
} grp_st;
```

### `struct ref_st`
This is the primary structure for the symbol table. It represents a symbol's definition. A single `ref_st` can have multiple names (e.g., `label1: label2: MOV...`) via a linked list of `grp_st` structs.
```c
typedef enum RType {
  RTEXT, RSTACK, RLABEL
} RType;

typedef struct ref_st {
  grp_st *grpsym;   // Linked list of names for this symbol
  line_st *sline;   // If RTEXT (EQU), points to the definition lines
  uShrt   value;    // If RLABEL/RSTACK, stores the calculated address/value
  uShrt   visit;    // Flag to detect recursive definitions
  RType   reftype;  // The type of symbol
  struct ref_st *nextref;
} ref_st;
```
*   **`RTEXT`**: The symbol is an `EQU` macro. `sline` points to the text that will be substituted.
*   **`RLABEL`**: The symbol is a standard address label. `value` holds its address.
*   **`RSTACK`**: The symbol is a loop counter for a `FOR` block. `value` holds the current iteration number.

## The Assembly Workflow

The entire process is kicked off by the `assemble()` function (not shown in the provided snippet, but it's the main entry point). It reads the file and calls the functions that drive the two passes.

### Pass 1: Pre-processing and Expansion (`expand`)

The `expand` function iterates through the initial list of source lines and uses the `trav2` function to process each one.

#### `trav2()`: The Recursive Pre-processor
`trav2` is the most critical function in the first pass. It's a recursive-descent parser that scans a line of code, identifies tokens, and acts on them.

*   **State Management**: It uses an integer `wdecl` (what declared) to track its state (e.g., `SNIL` - neutral, `SLBL` - processing a label, `SVAL` - processing an instruction).
*   **Label Handling**: When it finds a token that isn't a keyword, it assumes it's a label and adds it to a temporary symbol list (`symtbl`).
*   **Opcode Handling**: When it finds an opcode, it attaches any pending labels from `symtbl` to the current memory location (`line`) and transitions its state to `SVAL` or `SPSE` (pseudo-op) to process the operands.
*   **`EQU` Handling**: If it finds `EQU`, it creates a new `ref_st` of type `RTEXT` and stores the following line(s) as the macro definition. When it later encounters a symbol defined by `EQU`, it recursively calls `equsub` which in turn calls `trav2` to substitute the macro's text back into the instruction stream.
*   **`FOR`/`ROF` Handling**: If it finds `FOR`, it evaluates the loop count expression. It then enters a loop, repeatedly calling `trav2` on the lines between `FOR` and `ROF` until the count is met. It uses a temporary `RSTACK` symbol to track the iteration count, which can be used inside the loop.
*   **Output**: The result of `trav2` is a fully expanded, "flat" instruction that is added to a new list of lines (`sline[dspnt]`).

### Pass 2: Code Generation (`encode`)

After `expand` has produced a clean list of instructions, `encode` is called to perform the final translation.

#### `dfashell()` and `automaton()`: The Instruction Parser
For each instruction, `encode` calls `dfashell`, which sets up and invokes the `automaton` function. `automaton` is a classic Deterministic Finite Automaton (DFA) that parses the instruction string.

It moves through a series of states to identify each part of the instruction:
1.  `S_OP`: Expects an opcode.
2.  `S_MOD_ADDR_EXP`: Expects a modifier (`.A`, `.B`, etc.), an addressing mode (`#`, `$`, `@`), or the start of the A-field expression.
3.  `S_MODF`: Expects a modifier name after seeing a `.`.
4.  `S_ADDR_EXP_A`: Expects an addressing mode or the A-field expression.
5.  `S_EXP_FS`: Parses the A-field expression until it sees a comma (`,`).
6.  `S_ADDR_EXP_B`: Expects an addressing mode or the B-field expression.
7.  `S_EXPR`: Parses the B-field expression.

As it parses, it fills two buffers, `A_expr` and `B_expr`, with the text of the operand expressions.

#### Expression Evaluation and Finalization
Once the `automaton` has run, `encode` does the following:
1.  Calls `eval_expr` (a function from `eval.c`) on `A_expr` and `B_expr` to get their final numeric values. This function handles all arithmetic and resolves any remaining label references by looking them up in the `reftbl` and using their `value`.
2.  Calls `normalize()` to ensure the final values are within the `CORESIZE`.
3.  Populates a `mem_struct` with the final opcode, modifier, addressing modes, and A/B values.
4.  Adds the completed `mem_struct` to the warrior's `instBank`.

## Header File (`asm.h`)

The header file `asm.h` defines the public interface for the assembler.
*   It defines constants for token types (`ADDRTOKEN`, `FSEPTOKEN`, etc.) and special characters (`sep_sym`, `com_sym`).
*   It declares the external arrays for `opname`, `modname`, etc.
*   It provides the function prototypes for the main entry points: `assemble()` and `parse()`. The `parse` function appears to be a variant for assembling a single line of code dynamically.
