//! Packed core-memory cell + the enums (Op, Modifier, Mode) that name its
//! fields. One cell is 12 bytes — `op` and `modes` packed into two `u8`s,
//! followed by two `u32` operand values pre-reduced into `[0, core_size)`.
//!
//! The byte layout is deliberately not pinned (`#[repr(Rust)]`): we don't
//! mmap, FFI, or transmute. We do rely on `(op, modes)` packing for fast
//! dispatch; the bit shape of those two bytes *is* part of the contract.

use crate::asm::listing::Instruction;

/// Opcode. Order is internal — used only as an index into the dispatch
/// table. Mirrors pmars `enum op` for grep-ability, not for binary parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    Mov = 0,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Jmz,
    Jmn,
    Djn,
    Cmp, // alias of Seq in ICWS'94; kept distinct for assembler round-trip
    Slt,
    Spl,
    Dat,
    Jmp,
    Seq,
    Sne,
    Nop,
    Ldp,
    Stp,
}

/// (name, variant) pairs are the single source of truth for `parse`
/// and `name`. Linear scan over 19 entries is fine; neither is hot.
const OP_TABLE: &[(&str, Op)] = &[
    ("MOV", Op::Mov),
    ("ADD", Op::Add),
    ("SUB", Op::Sub),
    ("MUL", Op::Mul),
    ("DIV", Op::Div),
    ("MOD", Op::Mod),
    ("JMZ", Op::Jmz),
    ("JMN", Op::Jmn),
    ("DJN", Op::Djn),
    ("CMP", Op::Cmp),
    ("SLT", Op::Slt),
    ("SPL", Op::Spl),
    ("DAT", Op::Dat),
    ("JMP", Op::Jmp),
    ("SEQ", Op::Seq),
    ("SNE", Op::Sne),
    ("NOP", Op::Nop),
    ("LDP", Op::Ldp),
    ("STP", Op::Stp),
];

impl Op {
    pub fn parse(s: &str) -> Option<Self> {
        OP_TABLE.iter().find(|(n, _)| *n == s).map(|(_, op)| *op)
    }

    pub fn name(self) -> &'static str {
        OP_TABLE
            .iter()
            .find(|(_, op)| *op == self)
            .map(|(n, _)| *n)
            .unwrap()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Modifier {
    A = 0,
    B,
    AB,
    BA,
    F,
    X,
    I,
}

const MODIFIER_TABLE: &[(&str, Modifier)] = &[
    ("A", Modifier::A),
    ("B", Modifier::B),
    ("AB", Modifier::AB),
    ("BA", Modifier::BA),
    ("F", Modifier::F),
    ("X", Modifier::X),
    ("I", Modifier::I),
];

impl Modifier {
    pub fn parse(s: &str) -> Option<Self> {
        MODIFIER_TABLE
            .iter()
            .find(|(n, _)| *n == s)
            .map(|(_, m)| *m)
    }

    pub fn name(self) -> &'static str {
        MODIFIER_TABLE
            .iter()
            .find(|(_, m)| *m == self)
            .map(|(n, _)| *n)
            .unwrap()
    }

    /// For "field-aligned" ops (MOV non-I, ADD/SUB/MUL/DIV/MOD,
    /// CMP/SEQ/SNE, SLT): each tuple is `(src_a_field, src_b_field,
    /// dst_field)` — i.e. which field of the A-operand to read, which
    /// field of the B-operand to read (for the existing value), and
    /// which field of the destination cell to write. `.F` and `.I`
    /// touch both A and B; `.X` swaps. Encodes the entire pmars
    /// modifier-dispatch table in one place.
    pub fn field_ops(self) -> &'static [(Field, Field, Field)] {
        use Field::{A, B};
        match self {
            Modifier::A => &[(A, A, A)],
            Modifier::B => &[(B, B, B)],
            Modifier::AB => &[(A, B, B)],
            Modifier::BA => &[(B, A, A)],
            Modifier::F | Modifier::I => &[(A, A, A), (B, B, B)],
            Modifier::X => &[(A, B, B), (B, A, A)],
        }
    }

    /// For ops that test or mutate one or both fields of the
    /// B-operand (JMZ, JMN, DJN): which field(s) to touch.
    pub fn b_test_fields(self) -> &'static [Field] {
        use Field::{A, B};
        match self {
            Modifier::A | Modifier::BA => &[A],
            Modifier::B | Modifier::AB => &[B],
            Modifier::F | Modifier::X | Modifier::I => &[A, B],
        }
    }
}

/// Which field of an operand cell. Used by [`Modifier::field_ops`] and
/// friends to drive the field-aligned dispatch in `exec.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    A,
    B,
}

impl Field {
    /// Read the corresponding field of `cell`.
    #[inline]
    pub fn of_cell(self, cell: &Cell) -> u32 {
        match self {
            Field::A => cell.a,
            Field::B => cell.b,
        }
    }

    /// Write `value` into the corresponding field of `cell`.
    #[inline]
    pub fn set_in_cell(self, cell: &mut Cell, value: u32) {
        match self {
            Field::A => cell.a = value,
            Field::B => cell.b = value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Immediate = 0,  // #
    Direct,         // $
    BIndirect,      // @
    BPredecrement,  // <
    BPostincrement, // >
    AIndirect,      // *
    APredecrement,  // {
    APostincrement, // }
}

const MODE_TABLE: &[(char, Mode)] = &[
    ('#', Mode::Immediate),
    ('$', Mode::Direct),
    ('@', Mode::BIndirect),
    ('<', Mode::BPredecrement),
    ('>', Mode::BPostincrement),
    ('*', Mode::AIndirect),
    ('{', Mode::APredecrement),
    ('}', Mode::APostincrement),
];

impl Mode {
    pub fn parse(c: char) -> Option<Self> {
        MODE_TABLE.iter().find(|(g, _)| *g == c).map(|(_, m)| *m)
    }

    pub fn glyph(self) -> char {
        MODE_TABLE
            .iter()
            .find(|(_, m)| *m == self)
            .map(|(g, _)| *g)
            .unwrap()
    }
}

/// A core memory cell. 12 bytes; `Copy` so `core[a] = core[b]` is a single
/// memcpy and so the `MOV.I` hot path stays branch-free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// `(op << 3) | modifier` — packed for the dispatch table.
    pub op: u8,
    /// `(a_mode << 4) | b_mode` — both modes in one byte.
    pub modes: u8,
    /// A-field, pre-reduced into `[0, core_size)`.
    pub a: u32,
    /// B-field, pre-reduced into `[0, core_size)`.
    pub b: u32,
}

impl Cell {
    pub const fn pack(
        op: Op,
        modifier: Modifier,
        a_mode: Mode,
        b_mode: Mode,
        a: u32,
        b: u32,
    ) -> Self {
        Self {
            op: ((op as u8) << 3) | (modifier as u8),
            modes: ((a_mode as u8) << 4) | (b_mode as u8),
            a,
            b,
        }
    }

    /// Initial-core fill: `DAT.F $0, $0` — both modes are DIRECT, matching
    /// pmars's `INITIALINST` (set in `pmars.c`:165–167 via `A_mode = B_mode
    /// = DIRECT`). Notably *not* `#0, #0`: warriors that compare against
    /// uninitialised cells with CMP.I distinguish on mode (e.g. validate's
    /// "core initialization" probe at `cmp start-1, t26`).
    pub const INITIAL: Self = Self {
        op: ((Op::Dat as u8) << 3) | (Modifier::F as u8),
        modes: ((Mode::Direct as u8) << 4) | (Mode::Direct as u8),
        a: 0,
        b: 0,
    };

    /// Decoded opcode. Explicit match per variant: with all 19 valid
    /// codes enumerated and `_ => unreachable!()` for the rest, LLVM
    /// elides the bounds check that an array lookup would carry. Only
    /// reachable through `Cell::pack`; direct field mutation that
    /// stores an out-of-range encoding is a contract violation.
    #[inline]
    pub fn op(self) -> Op {
        match self.op >> 3 {
            0 => Op::Mov,
            1 => Op::Add,
            2 => Op::Sub,
            3 => Op::Mul,
            4 => Op::Div,
            5 => Op::Mod,
            6 => Op::Jmz,
            7 => Op::Jmn,
            8 => Op::Djn,
            9 => Op::Cmp,
            10 => Op::Slt,
            11 => Op::Spl,
            12 => Op::Dat,
            13 => Op::Jmp,
            14 => Op::Seq,
            15 => Op::Sne,
            16 => Op::Nop,
            17 => Op::Ldp,
            18 => Op::Stp,
            _ => unreachable!(),
        }
    }

    #[inline]
    pub fn modifier(self) -> Modifier {
        match self.op & 0b111 {
            0 => Modifier::A,
            1 => Modifier::B,
            2 => Modifier::AB,
            3 => Modifier::BA,
            4 => Modifier::F,
            5 => Modifier::X,
            6 => Modifier::I,
            _ => unreachable!(),
        }
    }

    #[inline]
    pub fn a_mode(self) -> Mode {
        decode_mode(self.modes >> 4)
    }

    #[inline]
    pub fn b_mode(self) -> Mode {
        decode_mode(self.modes & 0b1111)
    }

    /// Dispatch key: `(op << 3) | modifier`. Matches pmars `OP(op, mod)`
    /// macro — used to index the per-(op, modifier) handler table.
    #[inline]
    pub fn dispatch(self) -> u8 {
        self.op
    }
}

#[inline]
fn decode_mode(v: u8) -> Mode {
    match v {
        0 => Mode::Immediate,
        1 => Mode::Direct,
        2 => Mode::BIndirect,
        3 => Mode::BPredecrement,
        4 => Mode::BPostincrement,
        5 => Mode::AIndirect,
        6 => Mode::APredecrement,
        7 => Mode::APostincrement,
        _ => unreachable!(),
    }
}

/// Convert an assembler `Instruction` (display-form, signed values) into a
/// packed `Cell` (normalised values, packed enums). The reduction step
/// guarantees `0 <= a, b < core_size` so the simulator's hot loop never
/// needs to fold them.
pub fn cell_from_instruction(inst: &Instruction, core_size: i64) -> Result<Cell, CellDecodeError> {
    let op = Op::parse(&inst.opcode)
        .ok_or_else(|| CellDecodeError::UnknownOpcode(inst.opcode.clone()))?;
    let modifier = Modifier::parse(&inst.modifier)
        .ok_or_else(|| CellDecodeError::UnknownModifier(inst.modifier.clone()))?;
    let a_mode = Mode::parse(inst.a_mode).ok_or(CellDecodeError::UnknownMode(inst.a_mode))?;
    let b_mode = Mode::parse(inst.b_mode).ok_or(CellDecodeError::UnknownMode(inst.b_mode))?;
    let a = reduce(inst.a_value, core_size);
    let b = reduce(inst.b_value, core_size);
    Ok(Cell::pack(op, modifier, a_mode, b_mode, a, b))
}

fn reduce(value: i64, core_size: i64) -> u32 {
    let r = value.rem_euclid(core_size);
    r as u32
}

#[derive(Debug, thiserror::Error)]
pub enum CellDecodeError {
    #[error("unknown opcode '{0}'")]
    UnknownOpcode(String),
    #[error("unknown modifier '{0}'")]
    UnknownModifier(String),
    #[error("unknown addressing mode '{0}'")]
    UnknownMode(char),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_size_is_12_bytes() {
        assert_eq!(std::mem::size_of::<Cell>(), 12);
    }

    #[test]
    fn pack_round_trips() {
        let c = Cell::pack(Op::Mov, Modifier::I, Mode::Direct, Mode::Immediate, 1, 2);
        assert_eq!(c.op(), Op::Mov);
        assert_eq!(c.modifier(), Modifier::I);
        assert_eq!(c.a_mode(), Mode::Direct);
        assert_eq!(c.b_mode(), Mode::Immediate);
        assert_eq!(c.a, 1);
        assert_eq!(c.b, 2);
    }

    #[test]
    fn initial_is_dat_f_direct_zero_zero() {
        let c = Cell::INITIAL;
        assert_eq!(c.op(), Op::Dat);
        assert_eq!(c.modifier(), Modifier::F);
        assert_eq!(c.a_mode(), Mode::Direct);
        assert_eq!(c.b_mode(), Mode::Direct);
        assert_eq!(c.a, 0);
        assert_eq!(c.b, 0);
    }

    #[test]
    fn negative_values_are_reduced() {
        let inst = Instruction {
            label: None,
            opcode: "MOV".into(),
            modifier: "I".into(),
            a_mode: '$',
            a_value: -1,
            b_mode: '$',
            b_value: -8001,
            source_line: None,
        };
        let cell = cell_from_instruction(&inst, 8000).unwrap();
        assert_eq!(cell.a, 7999);
        assert_eq!(cell.b, 7999);
    }
}
