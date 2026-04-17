//! Top-level app state: wraps `Player`, owns the ratatui-visible
//! fields that aren't simulator state (cursor position, focus, modal
//! flags). The render layer reads from here; the input layer dispatches
//! keystrokes to `Player` methods via actions defined in `super::input`
//! (added in M4.1).

use super::player::Player;

/// Minimal app state for M3. Later milestones will add a focused
/// warrior index, a cursor cell, an overlay selection, and so on.
#[derive(Debug)]
pub struct App {
    pub player: Player,
    /// Set by the input loop to signal the run loop to exit cleanly.
    pub should_quit: bool,
}

impl App {
    pub fn new(player: Player) -> Self {
        Self {
            player,
            should_quit: false,
        }
    }

    pub fn quit(&mut self) {
        self.should_quit = true;
    }
}
