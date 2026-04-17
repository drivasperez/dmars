//! Keymap: translate a `KeyEvent` into a high-level `Action`.
//!
//! Keeping the keymap separate from both input (crossterm) and state
//! (App) means tests can assert `dispatch(key) == Some(action)`
//! without spinning up a terminal, and the Action type is where any
//! future `:`-command-palette input would dispatch too.
//!
//! Keymap (vim-ish, per project plan):
//!   q / Esc           Quit
//!   Ctrl-C            Quit
//!   Space / p         Toggle play
//!   .                 Step forward 1
//!   ,                 Step backward 1
//!   > (Shift+.)       Step forward 10
//!   < (Shift+,)       Step backward 10
//!   ]                 Speed up (next rung on the rate ladder)
//!   [                 Speed down
//!   r                 Restart round
//!
//! Nothing captures scroll / mouse / focus events yet — those are
//! M6/M7 additions.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    TogglePlay,
    StepForward(u64),
    StepBackward(u64),
    SpeedUp,
    SpeedDown,
    Restart,
}

pub fn dispatch(key: KeyEvent) -> Option<Action> {
    if key.kind != KeyEventKind::Press {
        return None;
    }
    match (key.code, key.modifiers) {
        (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => Some(Action::Quit),
        (KeyCode::Char('c'), m) if m.contains(KeyModifiers::CONTROL) => Some(Action::Quit),
        (KeyCode::Char(' '), _) | (KeyCode::Char('p'), _) => Some(Action::TogglePlay),
        (KeyCode::Char('.'), _) => Some(Action::StepForward(1)),
        (KeyCode::Char(','), _) => Some(Action::StepBackward(1)),
        (KeyCode::Char('>'), _) => Some(Action::StepForward(10)),
        (KeyCode::Char('<'), _) => Some(Action::StepBackward(10)),
        (KeyCode::Char(']'), _) => Some(Action::SpeedUp),
        (KeyCode::Char('['), _) => Some(Action::SpeedDown),
        (KeyCode::Char('r'), _) => Some(Action::Restart),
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

    #[test]
    fn quit_bindings() {
        assert_eq!(dispatch(k(KeyCode::Char('q'))), Some(Action::Quit));
        assert_eq!(dispatch(k(KeyCode::Esc)), Some(Action::Quit));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(dispatch(ctrl_c), Some(Action::Quit));
    }

    #[test]
    fn play_pause_bindings() {
        assert_eq!(dispatch(k(KeyCode::Char(' '))), Some(Action::TogglePlay));
        assert_eq!(dispatch(k(KeyCode::Char('p'))), Some(Action::TogglePlay));
    }

    #[test]
    fn step_bindings() {
        assert_eq!(dispatch(k(KeyCode::Char('.'))), Some(Action::StepForward(1)));
        assert_eq!(dispatch(k(KeyCode::Char(','))), Some(Action::StepBackward(1)));
        // > and < arrive as shift+./, from most terminals, but
        // crossterm also maps them as Char('>') / Char('<'). Cover
        // both spellings.
        assert_eq!(
            dispatch(k(KeyCode::Char('>'))),
            Some(Action::StepForward(10))
        );
        assert_eq!(
            dispatch(k(KeyCode::Char('<'))),
            Some(Action::StepBackward(10))
        );
        assert_eq!(
            dispatch(shift(KeyCode::Char('>'))),
            Some(Action::StepForward(10))
        );
    }

    #[test]
    fn speed_bindings() {
        assert_eq!(dispatch(k(KeyCode::Char(']'))), Some(Action::SpeedUp));
        assert_eq!(dispatch(k(KeyCode::Char('['))), Some(Action::SpeedDown));
    }

    #[test]
    fn restart_binding() {
        assert_eq!(dispatch(k(KeyCode::Char('r'))), Some(Action::Restart));
    }

    #[test]
    fn key_release_ignored() {
        let mut ev = k(KeyCode::Char('q'));
        ev.kind = KeyEventKind::Release;
        assert_eq!(dispatch(ev), None);
    }

    #[test]
    fn unhandled_keys_return_none() {
        assert_eq!(dispatch(k(KeyCode::Char('z'))), None);
        assert_eq!(dispatch(k(KeyCode::Char('Z'))), None);
        assert_eq!(dispatch(k(KeyCode::F(1))), None);
    }
}
