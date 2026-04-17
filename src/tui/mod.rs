//! Ratatui-based visualiser (`dmars watch`). Off by default behind the
//! `tui` feature flag so headless builds don't pull ratatui/crossterm.
//!
//! The module is split along UI/non-UI lines so the simulator-driving
//! state machine (`recording`, `player`) stays easy to test under
//! `proptest` without a terminal.

#![forbid(unsafe_code)]

pub mod player;
pub mod recording;
