#![allow(dead_code)]
#![allow(clippy::new_without_default)]

pub mod asm;
pub mod sim;
pub mod trace;

#[cfg(feature = "tui")]
pub mod tui;

#[cfg(feature = "wasm")]
pub mod wasm;

// Oracle tooling: the listing parser is always available; FFI into
// the pmars static lib is gated inside the module behind
// `cfg(feature = "oracle-pmars")`.
pub mod oracle;

mod show;
