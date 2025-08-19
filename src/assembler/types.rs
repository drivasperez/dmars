#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opcode {
    Dat,
    Mov,
    Add,
    Sub,
    Cmp,
    Jmp,
    Jmz,
    Jmn,
    Djn,
    Spl,
    Mul,
    Div,
    Mod,
    Seq,
    Sne,
    Nop,
    Ldp,
    Stp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressMode {
    Immediate, // #
    Direct,    // $
    Indirect,  // @
    Predecr,   // <
    Postinc,   // >
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modifier {
    A,
    B,
    AB,
    BA,
    F,
    X,
    I,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub opcode: Opcode,
    pub modifier: Option<Modifier>,
    pub a_mode: AddressMode,
    pub a_value: i32,
    pub b_mode: AddressMode,
    pub b_value: i32,
}
