//! Canonical assembled-warrior representation, shared between the internal
//! pipeline and the pmars-oracle test harness. Shape mirrors pmars `-A`
//! (ICWS'94 load-file) output: a numeric ORG, a flat list of instructions
//! with modes/values, and any errors/warnings emitted during assembly.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListingOutput {
    pub name: Option<String>,
    pub author: Option<String>,
    pub length: Option<usize>,
    pub org: Option<OrgTarget>,
    pub instructions: Vec<Instruction>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// Value of a `;pin N` directive (pmars's `pSpaceIDNumber`). Warriors
    /// with matching pin values share their P-space cells (but not
    /// `last_result`); `None` means each warrior gets its own private
    /// slot. See pmars `pmars.c:pspace_init`.
    pub pin: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrgTarget {
    /// pmars `-r 0` listing mode prints a symbolic target (usually `START`).
    Symbolic(String),
    /// pmars `-A` load-file mode prints a numeric target. This is what the
    /// internal DMARS pipeline produces; the `Symbolic` variant exists only so
    /// the test harness can parse either mode.
    Numeric(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub label: Option<String>,
    pub opcode: String,
    pub modifier: String,
    pub a_mode: char,
    pub a_value: i64,
    pub b_mode: char,
    pub b_value: i64,
    /// 1-indexed line in the original `.red` source that this instruction
    /// came from, if known. `None` for instructions produced by
    /// `FOR/ROF` expansion (fixed in a follow-up) and for `Instruction`s
    /// reconstructed from pmars `-A` output (which carries no line info).
    pub source_line: Option<u32>,
}
