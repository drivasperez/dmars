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

impl Op {
    pub const COUNT: u8 = 19;

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "MOV" => Op::Mov,
            "ADD" => Op::Add,
            "SUB" => Op::Sub,
            "MUL" => Op::Mul,
            "DIV" => Op::Div,
            "MOD" => Op::Mod,
            "JMZ" => Op::Jmz,
            "JMN" => Op::Jmn,
            "DJN" => Op::Djn,
            "CMP" => Op::Cmp,
            "SLT" => Op::Slt,
            "SPL" => Op::Spl,
            "DAT" => Op::Dat,
            "JMP" => Op::Jmp,
            "SEQ" => Op::Seq,
            "SNE" => Op::Sne,
            "NOP" => Op::Nop,
            "LDP" => Op::Ldp,
            "STP" => Op::Stp,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Op::Mov => "MOV",
            Op::Add => "ADD",
            Op::Sub => "SUB",
            Op::Mul => "MUL",
            Op::Div => "DIV",
            Op::Mod => "MOD",
            Op::Jmz => "JMZ",
            Op::Jmn => "JMN",
            Op::Djn => "DJN",
            Op::Cmp => "CMP",
            Op::Slt => "SLT",
            Op::Spl => "SPL",
            Op::Dat => "DAT",
            Op::Jmp => "JMP",
            Op::Seq => "SEQ",
            Op::Sne => "SNE",
            Op::Nop => "NOP",
            Op::Ldp => "LDP",
            Op::Stp => "STP",
        }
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

impl Modifier {
    pub const COUNT: u8 = 7;

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "A" => Modifier::A,
            "B" => Modifier::B,
            "AB" => Modifier::AB,
            "BA" => Modifier::BA,
            "F" => Modifier::F,
            "X" => Modifier::X,
            "I" => Modifier::I,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Modifier::A => "A",
            Modifier::B => "B",
            Modifier::AB => "AB",
            Modifier::BA => "BA",
            Modifier::F => "F",
            Modifier::X => "X",
            Modifier::I => "I",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Immediate = 0,      // #
    Direct,             // $
    BIndirect,          // @
    BPredecrement,      // <
    BPostincrement,     // >
    AIndirect,          // *
    APredecrement,      // {
    APostincrement,     // }
}

impl Mode {
    pub fn parse(c: char) -> Option<Self> {
        Some(match c {
            '#' => Mode::Immediate,
            '$' => Mode::Direct,
            '@' => Mode::BIndirect,
            '<' => Mode::BPredecrement,
            '>' => Mode::BPostincrement,
            '*' => Mode::AIndirect,
            '{' => Mode::APredecrement,
            '}' => Mode::APostincrement,
            _ => return None,
        })
    }

    pub fn glyph(self) -> char {
        match self {
            Mode::Immediate => '#',
            Mode::Direct => '$',
            Mode::BIndirect => '@',
            Mode::BPredecrement => '<',
            Mode::BPostincrement => '>',
            Mode::AIndirect => '*',
            Mode::APredecrement => '{',
            Mode::APostincrement => '}',
        }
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
    pub const fn pack(op: Op, modifier: Modifier, a_mode: Mode, b_mode: Mode, a: u32, b: u32) -> Self {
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

    /// Decoded opcode index. Use `dispatch()` for the (op, modifier) key.
    #[inline]
    pub fn op(self) -> Op {
        // Safe: every Cell we construct sets op via `pack`, which masks to
        // valid Op variants. We index dispatch tables by `dispatch()` so
        // mis-decoding here doesn't escape into UB.
        unsafe { std::mem::transmute(self.op >> 3) }
    }

    #[inline]
    pub fn modifier(self) -> Modifier {
        unsafe { std::mem::transmute(self.op & 0b111) }
    }

    #[inline]
    pub fn a_mode(self) -> Mode {
        unsafe { std::mem::transmute(self.modes >> 4) }
    }

    #[inline]
    pub fn b_mode(self) -> Mode {
        unsafe { std::mem::transmute(self.modes & 0b1111) }
    }

    /// Dispatch key: `(op << 3) | modifier`. Matches pmars `OP(op, mod)`
    /// macro — used to index the per-(op, modifier) handler table.
    #[inline]
    pub fn dispatch(self) -> u8 {
        self.op
    }
}

/// Convert an assembler `Instruction` (display-form, signed values) into a
/// packed `Cell` (normalised values, packed enums). The reduction step
/// guarantees `0 <= a, b < core_size` so the simulator's hot loop never
/// needs to fold them.
pub fn cell_from_instruction(inst: &Instruction, core_size: i64) -> Result<Cell, CellDecodeError> {
    let op = Op::parse(&inst.opcode).ok_or_else(|| CellDecodeError::UnknownOpcode(inst.opcode.clone()))?;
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
        };
        let cell = cell_from_instruction(&inst, 8000).unwrap();
        assert_eq!(cell.a, 7999);
        assert_eq!(cell.b, 7999);
    }
}
