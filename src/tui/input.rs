//! Keymap: translate a `KeyEvent` into a high-level `Action`.
//!
//! Keeping the keymap separate from both input (crossterm) and state
//! (App) means tests can assert `dispatch(key) == Some(action)`
//! without spinning up a terminal, and the Action type is where any
//! future `:`-command-palette input would dispatch too.
//!
//! Keymap (vim-ish, per project plan):
//!
//! ```text
//!   q / Esc           Quit (or cancel goto)
//!   Ctrl-C            Quit
//!   Space / p         Toggle play
//!   .                 Step forward 1
//!   ,                 Step backward 1
//!   > (Shift+.)       Step forward 10
//!   < (Shift+,)       Step backward 10
//!   ]                 Speed up (next rung on the rate ladder)
//!   [                 Speed down
//!   r                 Restart round
//!   L / H             Jump forward / backward 10% of timeline
//!   g                 Begin goto-cycle prompt (then digits + Enter)
//! ```
//!
//! Goto-cycle mode is a small modal state on `App`. While active,
//! digit keys append to a buffer, Enter commits, Esc cancels; other
//! keys are swallowed. The dispatcher is stateless, so the caller
//! passes its current `InputMode` and we return actions for either.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputMode {
    #[default]
    Normal,
    /// User pressed `g` and is typing a target cycle number.
    Goto,
    /// User pressed `:` and is typing a palette command.
    Palette,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    TogglePlay,
    StepForward(u64),
    StepBackward(u64),
    SpeedUp,
    SpeedDown,
    Restart,
    /// Jump by a signed fraction of max_ticks, expressed as
    /// percent points. `+10` = forward 10%; `-10` = back 10%.
    JumpPercent(i8),
    /// Enter goto-cycle input mode.
    BeginGoto,
    /// While in goto mode, append a digit to the current buffer.
    GotoDigit(char),
    /// Delete the last digit (backspace) while in goto mode.
    GotoBackspace,
    /// Apply the buffered target cycle and return to Normal mode.
    GotoCommit,
    /// Leave goto mode without seeking.
    GotoCancel,
    /// Cycle focus to the next warrior (Tab).
    CycleFocus,
    /// Move the cell cursor by `(dx, dy)` in grid coordinates.
    /// `dx = ±1` = one cell horizontally; `dy = ±1` = one grid row
    /// (the grid cell below / above the current one — distance
    /// depends on the current `cols` which the caller tracks).
    MoveCursor {
        dx: i32,
        dy: i32,
    },
    /// Open the inspector popover for the cell under the cursor.
    OpenInspector,
    /// Generic "back out" (Esc). App decides what to close based on
    /// current state (inspector > palette > goto > quit).
    Escape,
    /// Enter the palette (`:`).
    BeginPalette,
    /// Append a character to the palette buffer. Letters, digits,
    /// spaces — we accept printable ASCII and let the command
    /// parser reject garbage on commit.
    PaletteChar(char),
    PaletteBackspace,
    PaletteCommit,
    PaletteCancel,
    /// Toggle focus mode (`f`): hides side panels and gives the
    /// core grid the whole body width for a cinematic view.
    ToggleFocusMode,
    /// Toggle a PC breakpoint at the cursor's current address.
    ToggleBreakAtCursor,
    /// Cycle the grid overlay (`v`): owner → heat → queue → owner.
    CycleOverlay,
}

pub fn dispatch(key: KeyEvent, mode: InputMode) -> Option<Action> {
    if key.kind != KeyEventKind::Press {
        return None;
    }
    match mode {
        InputMode::Normal => dispatch_normal(key),
        InputMode::Goto => dispatch_goto(key),
        InputMode::Palette => dispatch_palette(key),
    }
}

fn dispatch_normal(key: KeyEvent) -> Option<Action> {
    match (key.code, key.modifiers) {
        (KeyCode::Char('q'), _) => Some(Action::Quit),
        (KeyCode::Esc, _) => Some(Action::Escape),
        (KeyCode::Char('c'), m) if m.contains(KeyModifiers::CONTROL) => Some(Action::Quit),
        (KeyCode::Char(' '), _) | (KeyCode::Char('p'), _) => Some(Action::TogglePlay),
        (KeyCode::Char('.'), _) => Some(Action::StepForward(1)),
        (KeyCode::Char(','), _) => Some(Action::StepBackward(1)),
        (KeyCode::Char('>'), _) => Some(Action::StepForward(10)),
        (KeyCode::Char('<'), _) => Some(Action::StepBackward(10)),
        (KeyCode::Char(']'), _) => Some(Action::SpeedUp),
        (KeyCode::Char('['), _) => Some(Action::SpeedDown),
        (KeyCode::Char('r'), _) => Some(Action::Restart),
        (KeyCode::Char('L'), _) => Some(Action::JumpPercent(10)),
        (KeyCode::Char('H'), _) => Some(Action::JumpPercent(-10)),
        (KeyCode::Char('g'), _) => Some(Action::BeginGoto),
        (KeyCode::Tab, _) => Some(Action::CycleFocus),
        (KeyCode::Char('h'), _) | (KeyCode::Left, _) => Some(Action::MoveCursor { dx: -1, dy: 0 }),
        (KeyCode::Char('l'), _) | (KeyCode::Right, _) => Some(Action::MoveCursor { dx: 1, dy: 0 }),
        (KeyCode::Char('k'), _) | (KeyCode::Up, _) => Some(Action::MoveCursor { dx: 0, dy: -1 }),
        (KeyCode::Char('j'), _) | (KeyCode::Down, _) => Some(Action::MoveCursor { dx: 0, dy: 1 }),
        (KeyCode::Enter, _) => Some(Action::OpenInspector),
        (KeyCode::Char(':'), _) => Some(Action::BeginPalette),
        (KeyCode::Char('f'), _) => Some(Action::ToggleFocusMode),
        (KeyCode::Char('b'), _) => Some(Action::ToggleBreakAtCursor),
        (KeyCode::Char('v'), _) => Some(Action::CycleOverlay),
        _ => None,
    }
}

fn dispatch_palette(key: KeyEvent) -> Option<Action> {
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(Action::PaletteCancel),
        (KeyCode::Enter, _) => Some(Action::PaletteCommit),
        (KeyCode::Backspace, _) => Some(Action::PaletteBackspace),
        (KeyCode::Char('c'), m) if m.contains(KeyModifiers::CONTROL) => Some(Action::Quit),
        (KeyCode::Char(c), _) if c.is_ascii() && !c.is_ascii_control() => {
            Some(Action::PaletteChar(c))
        }
        _ => None,
    }
}

fn dispatch_goto(key: KeyEvent) -> Option<Action> {
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => Some(Action::GotoCancel),
        (KeyCode::Enter, _) => Some(Action::GotoCommit),
        (KeyCode::Backspace, _) => Some(Action::GotoBackspace),
        (KeyCode::Char(c), _) if c.is_ascii_digit() => Some(Action::GotoDigit(c)),
        // `q` quits even in goto mode so the user is never trapped.
        (KeyCode::Char('q'), _) => Some(Action::Quit),
        (KeyCode::Char('c'), m) if m.contains(KeyModifiers::CONTROL) => Some(Action::Quit),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn shift(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::SHIFT)
    }

    fn normal(key: KeyEvent) -> Option<Action> {
        dispatch(key, InputMode::Normal)
    }

    fn goto(key: KeyEvent) -> Option<Action> {
        dispatch(key, InputMode::Goto)
    }

    #[test]
    fn quit_bindings() {
        assert_eq!(normal(k(KeyCode::Char('q'))), Some(Action::Quit));
        // Esc is now `Escape` (App decides close-inspector vs quit).
        assert_eq!(normal(k(KeyCode::Esc)), Some(Action::Escape));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(normal(ctrl_c), Some(Action::Quit));
    }

    #[test]
    fn cursor_movement_bindings() {
        assert_eq!(
            normal(k(KeyCode::Char('h'))),
            Some(Action::MoveCursor { dx: -1, dy: 0 })
        );
        assert_eq!(
            normal(k(KeyCode::Char('l'))),
            Some(Action::MoveCursor { dx: 1, dy: 0 })
        );
        assert_eq!(
            normal(k(KeyCode::Char('k'))),
            Some(Action::MoveCursor { dx: 0, dy: -1 })
        );
        assert_eq!(
            normal(k(KeyCode::Char('j'))),
            Some(Action::MoveCursor { dx: 0, dy: 1 })
        );
        // Arrow keys alias to the same actions.
        assert_eq!(
            normal(k(KeyCode::Left)),
            Some(Action::MoveCursor { dx: -1, dy: 0 })
        );
    }

    #[test]
    fn enter_opens_inspector() {
        assert_eq!(normal(k(KeyCode::Enter)), Some(Action::OpenInspector));
    }

    #[test]
    fn play_pause_bindings() {
        assert_eq!(normal(k(KeyCode::Char(' '))), Some(Action::TogglePlay));
        assert_eq!(normal(k(KeyCode::Char('p'))), Some(Action::TogglePlay));
    }

    #[test]
    fn step_bindings() {
        assert_eq!(normal(k(KeyCode::Char('.'))), Some(Action::StepForward(1)));
        assert_eq!(normal(k(KeyCode::Char(','))), Some(Action::StepBackward(1)));
        assert_eq!(normal(k(KeyCode::Char('>'))), Some(Action::StepForward(10)));
        assert_eq!(
            normal(k(KeyCode::Char('<'))),
            Some(Action::StepBackward(10))
        );
        assert_eq!(
            normal(shift(KeyCode::Char('>'))),
            Some(Action::StepForward(10))
        );
    }

    #[test]
    fn speed_bindings() {
        assert_eq!(normal(k(KeyCode::Char(']'))), Some(Action::SpeedUp));
        assert_eq!(normal(k(KeyCode::Char('['))), Some(Action::SpeedDown));
    }

    #[test]
    fn restart_binding() {
        assert_eq!(normal(k(KeyCode::Char('r'))), Some(Action::Restart));
    }

    #[test]
    fn jump_percent_bindings() {
        assert_eq!(normal(k(KeyCode::Char('L'))), Some(Action::JumpPercent(10)));
        assert_eq!(
            normal(k(KeyCode::Char('H'))),
            Some(Action::JumpPercent(-10))
        );
    }

    #[test]
    fn goto_begin_and_digit_flow() {
        assert_eq!(normal(k(KeyCode::Char('g'))), Some(Action::BeginGoto));
        assert_eq!(goto(k(KeyCode::Char('1'))), Some(Action::GotoDigit('1')));
        assert_eq!(goto(k(KeyCode::Char('0'))), Some(Action::GotoDigit('0')));
        assert_eq!(goto(k(KeyCode::Backspace)), Some(Action::GotoBackspace));
        assert_eq!(goto(k(KeyCode::Enter)), Some(Action::GotoCommit));
        assert_eq!(goto(k(KeyCode::Esc)), Some(Action::GotoCancel));
        // Non-digits are swallowed; no spurious actions.
        assert_eq!(goto(k(KeyCode::Char('x'))), None);
        assert_eq!(goto(k(KeyCode::Char(' '))), None);
        // But quit escapes even from goto mode.
        assert_eq!(goto(k(KeyCode::Char('q'))), Some(Action::Quit));
    }

    #[test]
    fn key_release_ignored() {
        let mut ev = k(KeyCode::Char('q'));
        ev.kind = KeyEventKind::Release;
        assert_eq!(normal(ev), None);
    }

    #[test]
    fn unhandled_keys_return_none() {
        assert_eq!(normal(k(KeyCode::Char('z'))), None);
        assert_eq!(normal(k(KeyCode::Char('Z'))), None);
        assert_eq!(normal(k(KeyCode::F(1))), None);
    }
}
