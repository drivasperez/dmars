# pMARS: A Deep Dive into a Core War Simulator

This document provides a technical overview of the pMARS Core War simulator, focusing on its core components: the assembler and the simulation engine.

## 1. Introduction to pMARS and Core War

pMARS is a portable Core War simulator written in C. Core War is a game where two or more programs, called "warriors," fight for control of a virtual computer's memory, known as the "core." Warriors are written in an assembly language called Redcode. The goal is to terminate the opponent's processes, leaving your warrior as the sole survivor.

pMARS implements the ICWS'94 standard for Redcode, which extends the earlier ICWS'88 standard with new opcodes and addressing modes.

## 2. Core Components

The heart of pMARS lies in its assembler and simulation engine. These components work together to load and execute Redcode programs.

### 2.1. The Core

The core is the battleground of Core War. In pMARS, it's represented by a global array of `INST` structures:

```c
// From src/global.h
INST *CORE;
```

Each element in the `CORE` array represents a memory location. The `INST` structure (defined in `sim.h`) holds a Redcode instruction, which consists of:

*   **Opcode:** The instruction to be executed (e.g., `MOV`, `ADD`, `JMP`).
*   **Operands (A and B):**  Arguments for the instruction. Each operand has an addressing mode and a value.

### 2.2. Warriors

Warriors are the programs that compete in the core. Each warrior is represented by a `WARRIOR` structure (defined in `global.h`), which stores:

*   **Author's Name and Warrior's Name:** Metadata about the warrior.
*   **Start Instruction:** The offset in the core where the warrior's code begins.
*   **Process Queue:** A list of the warrior's active processes (threads of execution).

## 3. The Assembler (`asm.c`)

The assembler is responsible for reading a Redcode source file and translating it into a machine-readable format that can be loaded into the core.

### 3.1. Tokenization (`token.c`)

The assembly process begins with tokenization. The `get_token()` function in `token.c` reads the Redcode source file character by character and breaks it into a stream of tokens. Tokens can be opcodes, numbers, symbols, or punctuation.

### 3.2. Parsing and Instruction Encoding

The `assemble()` function in `asm.c` is the main entry point for the assembler. It orchestrates the parsing of the token stream and the encoding of instructions into the `CORE` array.

The assembler performs the following steps:

1.  **Initialization:** It initializes the core memory and sets up data structures for the warrior.
2.  **Two-Pass Assembly:** The assembler uses a two-pass approach to handle forward references to labels:
    *   **First Pass:** It scans the source code to identify all labels and their corresponding addresses in the core. These are stored in a symbol table.
    *   **Second Pass:** It re-reads the source code, and this time, it generates the final machine code for each instruction. When it encounters a label in an operand, it looks up its address in the symbol table.
3.  **Instruction Encoding:** For each instruction, the assembler:
    *   Determines the opcode.
    *   Parses the A and B operands, including their addressing modes (`#`, `$`, `@`, `<`, `>`).
    *   Constructs an `INST` structure with the encoded instruction.
    *   Writes the `INST` structure to the `CORE` array at the appropriate location.

## 4. The Simulation Engine (`sim.c`, `eval.c`)

The simulation engine is responsible for executing the Redcode programs loaded in the core.

### 4.1. The Simulation Loop

The main simulation loop is in `pmars.c`. It continues until the game ends (e.g., one warrior is eliminated, or a maximum number of cycles is reached). In each cycle of the loop, the simulator executes one instruction for each active process of each warrior.

### 4.2. Process Management

pMARS supports multiple processes for each warrior. The `WARRIOR` structure contains a pointer to the head of a linked list of `PROCESS` structures. Each `PROCESS` structure represents a single thread of execution and contains the program counter (PC) for that process.

### 4.3. Instruction Fetch, Decode, and Execution

The `evaluate()` function in `eval.c` is the heart of the simulation engine. For each active process, it performs the following steps:

1.  **Fetch:** It retrieves the instruction from the `CORE` at the address pointed to by the process's program counter (PC).
2.  **Decode:** It examines the instruction's opcode to determine the action to be taken.
3.  **Execute:** It executes the instruction. This may involve:
    *   Reading data from or writing data to the core.
    *   Performing arithmetic operations.
    *   Modifying the program counter (e.g., for jumps and branches).
    *   Creating new processes (`SPL` instruction).
    *   Terminating the current process (`DAT` instruction).

The `evaluate()` function uses a large `switch` statement to handle the different opcodes.

## 5. Key Data Structures

*   **`INST` (`src/sim.h`):** Represents a single Redcode instruction in the core.

    ```c
    typedef struct {
        unsigned short opcode;
        unsigned short a_mode;
        unsigned short b_mode;
        unsigned short unused;
        ADDR           a_field;
        ADDR           b_field;
    } INST;
    ```

*   **`WARRIOR` (`src/global.h`):** Represents a warrior program.

    ```c
    typedef struct warrior {
        char           *author;
        char           *name;
        long            start;
        int             p_size;
        PROCESS        *queue;
        int             tasks;
        struct warrior *next;
    } WARRIOR;
    ```

*   **`PROCESS` (`src/sim.h`):** Represents a single process (thread of execution).

    ```c
    typedef struct process {
        ADDR              pc;
        struct process   *next;
    } PROCESS;
    ```

## 6. Conclusion

pMARS is a well-structured and portable Core War simulator. Its core logic is cleanly separated into the assembler and the simulation engine. The use of a two-pass assembler allows for flexible Redcode programming with forward label references. The simulation engine is efficient and accurately implements the ICWS'94 standard, providing a robust platform for Core War competitions.
