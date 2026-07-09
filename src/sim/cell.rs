//! Packed core-memory cell + the enums (Op, Modifier, Mode) that name its
//! fields. One cell is a single bit-packed `u64`:
//!
//! ```text
//!   63       56 55       48 47              24 23               0
//!   ┌──────────┬───────────┬──────────────────┬──────────────────┐
//!   │ op ‖ mod │ am ‖ bm   │ a-field (24 bit) │ b-field (24 bit) │
//!   └──────────┴───────────┴──────────────────┴──────────────────┘
//!    (op<<3)|m  (am<<4)|bm
//! ```
//!
//! The operand fields are pre-reduced into `[0, core_size)`, which is
//! what lets 24 bits suffice: core sizes up to [`MAX_CORE_SIZE`]
//! (16.7M cells — past any pmars deployment) are representable. One
//! 8-byte cell instead of the previous 12-byte struct means eight
//! cells per 64-byte cache line with no cell ever straddling a line,
//! whole-cell copies and `.I` compares are single u64 ops, and the
//! core's footprint drops by a third — all for a few shifts and masks
//! on field access, which the latency-bound interpreter has cycles to
//! spare for.
//!
//! Placing the `(op << 3) | modifier` dispatch byte at the top makes
//! its extraction a single shift; the top five bits alone are the
//! opcode.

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
}

/// Which field of an operand cell. Drives LDP's destination-field
/// selection in `exec.rs`. The field-aligned dispatch for the
/// arithmetic/compare families is spelled out per modifier in
/// `exec::apply_field_ops` and friends — straight-line code beats a
/// table walk in the per-instruction hot path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    A,
    B,
}

impl Field {
    /// Write `value` into the corresponding field of `cell`.
    #[inline]
    pub fn set_in_cell(self, cell: &mut Cell, value: u32) {
        match self {
            Field::A => cell.set_a(value),
            Field::B => cell.set_b(value),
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

/// Largest supported core: operand fields are stored in 24 bits, so
/// any `core_size <= 1 << 24` round-trips exactly. pmars's biggest
/// documented experiments (8M cells) fit comfortably.
pub const MAX_CORE_SIZE: u64 = 1 << 24;

const FIELD_BITS: u32 = 24;
const FIELD_MASK: u64 = (1 << FIELD_BITS) - 1;
const B_SHIFT: u32 = 0;
const A_SHIFT: u32 = FIELD_BITS;
const MODES_SHIFT: u32 = 2 * FIELD_BITS;
const DISPATCH_SHIFT: u32 = 2 * FIELD_BITS + 8;

/// A core memory cell, bit-packed into one `u64` (layout in the
/// module docs). `Copy` so `core[a] = core[b]` — and MOV.I itself —
/// is a single 8-byte move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell(u64);

impl Cell {
    pub const fn pack(
        op: Op,
        modifier: Modifier,
        a_mode: Mode,
        b_mode: Mode,
        a: u32,
        b: u32,
    ) -> Self {
        debug_assert!(a as u64 <= FIELD_MASK && b as u64 <= FIELD_MASK);
        Self(
            ((((op as u8) << 3) | (modifier as u8)) as u64) << DISPATCH_SHIFT
                | ((((a_mode as u8) << 4) | (b_mode as u8)) as u64) << MODES_SHIFT
                | (a as u64) << A_SHIFT
                | (b as u64) << B_SHIFT,
        )
    }

    /// Initial-core fill: `DAT.F $0, $0` — both modes are DIRECT, matching
    /// pmars's `INITIALINST` (set in `pmars.c`:165–167 via `A_mode = B_mode
    /// = DIRECT`). Notably *not* `#0, #0`: warriors that compare against
    /// uninitialised cells with CMP.I distinguish on mode (e.g. validate's
    /// "core initialization" probe at `cmp start-1, t26`).
    pub const INITIAL: Self = Self::pack(Op::Dat, Modifier::F, Mode::Direct, Mode::Direct, 0, 0);

    /// A-field, pre-reduced into `[0, core_size)`.
    #[inline]
    pub fn a(self) -> u32 {
        ((self.0 >> A_SHIFT) & FIELD_MASK) as u32
    }

    /// B-field, pre-reduced into `[0, core_size)`.
    #[inline]
    pub fn b(self) -> u32 {
        ((self.0 >> B_SHIFT) & FIELD_MASK) as u32
    }

    #[inline]
    pub fn set_a(&mut self, value: u32) {
        debug_assert!(value as u64 <= FIELD_MASK);
        self.0 = (self.0 & !(FIELD_MASK << A_SHIFT)) | ((value as u64) << A_SHIFT);
    }

    #[inline]
    pub fn set_b(&mut self, value: u32) {
        debug_assert!(value as u64 <= FIELD_MASK);
        self.0 = (self.0 & !(FIELD_MASK << B_SHIFT)) | ((value as u64) << B_SHIFT);
    }

    /// This cell's opcode/modifier/modes with both operand fields
    /// replaced — the shape MOV.I wants: op and modes from the
    /// source cell's current state, fields from the captured operand.
    #[inline]
    pub fn with_fields(self, a: u32, b: u32) -> Self {
        debug_assert!(a as u64 <= FIELD_MASK && b as u64 <= FIELD_MASK);
        Self(
            (self.0 & !((FIELD_MASK << A_SHIFT) | (FIELD_MASK << B_SHIFT)))
                | ((a as u64) << A_SHIFT)
                | ((b as u64) << B_SHIFT),
        )
    }

    /// Decoded opcode. Explicit match per variant: with all 19 valid
    /// codes enumerated and `_ => unreachable!()` for the rest, LLVM
    /// elides the bounds check that an array lookup would carry. Only
    /// reachable through `Cell::pack`, which cannot store an
    /// out-of-range encoding.
    #[inline]
    pub fn op(self) -> Op {
        match (self.0 >> (DISPATCH_SHIFT + 3)) as u8 {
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
        match ((self.0 >> DISPATCH_SHIFT) & 0b111) as u8 {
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
        decode_mode(((self.0 >> (MODES_SHIFT + 4)) & 0b1111) as u8)
    }

    #[inline]
    pub fn b_mode(self) -> Mode {
        decode_mode(((self.0 >> MODES_SHIFT) & 0b1111) as u8)
    }

    /// The packed `(a_mode << 4) | b_mode` byte — the key of `step`'s
    /// operand fast path.
    #[inline]
    pub fn modes(self) -> u8 {
        (self.0 >> MODES_SHIFT) as u8
    }

    /// Dispatch key: `(op << 3) | modifier`. Matches pmars `OP(op, mod)`
    /// macro — used to index the per-(op, modifier) handler table.
    #[inline]
    pub fn dispatch(self) -> u8 {
        (self.0 >> DISPATCH_SHIFT) as u8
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
    fn cell_size_is_8_bytes() {
        assert_eq!(std::mem::size_of::<Cell>(), 8);
    }

    #[test]
    fn pack_round_trips() {
        let c = Cell::pack(Op::Mov, Modifier::I, Mode::Direct, Mode::Immediate, 1, 2);
        assert_eq!(c.op(), Op::Mov);
        assert_eq!(c.modifier(), Modifier::I);
        assert_eq!(c.a_mode(), Mode::Direct);
        assert_eq!(c.b_mode(), Mode::Immediate);
        assert_eq!(c.a(), 1);
        assert_eq!(c.b(), 2);
    }

    /// Exhaustive enum round-trip plus field extremes at the 24-bit
    /// boundary — the packing invariant everything else rests on.
    #[test]
    fn pack_round_trips_all_enums_and_field_extremes() {
        let max = (MAX_CORE_SIZE - 1) as u32;
        for &(_, op) in OP_TABLE {
            for &(_, m) in MODIFIER_TABLE {
                for &(_, am) in MODE_TABLE {
                    for &(_, bm) in MODE_TABLE {
                        let c = Cell::pack(op, m, am, bm, max, 0);
                        assert_eq!(c.op(), op);
                        assert_eq!(c.modifier(), m);
                        assert_eq!(c.a_mode(), am);
                        assert_eq!(c.b_mode(), bm);
                        assert_eq!(c.a(), max);
                        assert_eq!(c.b(), 0);
                    }
                }
            }
        }
    }

    #[test]
    fn set_fields_do_not_disturb_neighbours() {
        let mut c = Cell::pack(Op::Add, Modifier::X, Mode::BIndirect, Mode::Direct, 5, 6);
        c.set_a((MAX_CORE_SIZE - 1) as u32);
        c.set_b(7);
        assert_eq!(c.a(), (MAX_CORE_SIZE - 1) as u32);
        assert_eq!(c.b(), 7);
        assert_eq!(c.op(), Op::Add);
        assert_eq!(c.modifier(), Modifier::X);
        assert_eq!(c.a_mode(), Mode::BIndirect);
        assert_eq!(c.b_mode(), Mode::Direct);
    }

    #[test]
    fn with_fields_keeps_op_and_modes() {
        let src = Cell::pack(
            Op::Spl,
            Modifier::B,
            Mode::APostincrement,
            Mode::Immediate,
            1,
            2,
        );
        let c = src.with_fields(300, 400);
        assert_eq!(c.op(), Op::Spl);
        assert_eq!(c.modifier(), Modifier::B);
        assert_eq!(c.a_mode(), Mode::APostincrement);
        assert_eq!(c.b_mode(), Mode::Immediate);
        assert_eq!(c.a(), 300);
        assert_eq!(c.b(), 400);
    }

    #[test]
    fn initial_is_dat_f_direct_zero_zero() {
        let c = Cell::INITIAL;
        assert_eq!(c.op(), Op::Dat);
        assert_eq!(c.modifier(), Modifier::F);
        assert_eq!(c.a_mode(), Mode::Direct);
        assert_eq!(c.b_mode(), Mode::Direct);
        assert_eq!(c.a(), 0);
        assert_eq!(c.b(), 0);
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
        assert_eq!(cell.a(), 7999);
        assert_eq!(cell.b(), 7999);
    }
}
