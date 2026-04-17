//! Ratatui-based visualiser (`dmars watch`). Off by default behind the
//! `tui` feature flag so headless builds don't pull ratatui/crossterm.
//!
//! The module is split along UI/non-UI lines so the simulator-driving
//! state machine (`recording`, `player`) stays easy to test under
//! `proptest` without a terminal.

#![forbid(unsafe_code)]

pub mod app;
pub mod input;
pub mod player;
pub mod recording;
pub mod theme;
pub mod view;

use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyEvent};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use self::app::App;

/// Entry point called by `dmars watch`. Sets up the alternate screen,
/// installs a Ctrl-C–ish quit hook via `q`, and runs the event loop
/// until the user quits. M3.1 shows only a cycle counter; subsequent
/// milestones fill in the grid and panels.
pub fn run(app: App) -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = event_loop(&mut terminal, app);

    // Always restore the terminal, even if the loop errored.
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

/// Frame cadence. 60 Hz is smooth but cheap — the work per frame is
/// tiny (read battle state + render a few widgets).
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    mut app: App,
) -> io::Result<()> {
    let mut last_tick = Instant::now();
    loop {
        app.refresh();
        terminal.draw(|f| view::render(f, &app))?;

        let elapsed = last_tick.elapsed();
        let timeout = FRAME_INTERVAL.saturating_sub(elapsed);
        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                handle_key(&mut app, key);
            }
        }
        let dt = last_tick.elapsed();
        last_tick = Instant::now();
        app.player.tick(dt);
        if app.should_quit {
            break;
        }
    }
    Ok(())
}

/// Dispatch a key event to an `Action` and apply it. Unknown keys
/// fall through silently — the keymap lives in `input::dispatch`.
fn handle_key(app: &mut App, key: KeyEvent) {
    if let Some(action) = input::dispatch(key) {
        app.apply(action);
    }
}

/// Test hook: render one frame into a `TestBackend`-backed terminal.
/// Snapshot tests call this, assert on the resulting buffer, and
/// never touch the real TTY.
#[cfg(test)]
pub(crate) fn render_once(
    terminal: &mut Terminal<ratatui::backend::TestBackend>,
    app: &App,
) {
    terminal.draw(|f| view::render(f, app)).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::Battle;
    use ratatui::backend::TestBackend;

    fn imp_vs_dwarf_app() -> App {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let dwarf = assemble(
            "ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n",
        )
        .unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(Some("imp".into()), &imp, 0, 100).unwrap();
        b.load(Some("dwarf".into()), &dwarf, 200, 100).unwrap();
        App::new(player::Player::new(b, 0, 10_000, 128, 32))
    }

    #[test]
    fn skeleton_renders_without_panic() {
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let app = imp_vs_dwarf_app();
        render_once(&mut t, &app);
    }

    #[test]
    fn q_key_sets_should_quit() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        let k = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        handle_key(&mut app, k);
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_c_sets_should_quit() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        let k = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut app, k);
        assert!(app.should_quit);
    }

    #[test]
    fn space_toggles_play() {
        use crossterm::event::{KeyCode, KeyModifiers};
        use crate::tui::player::Mode;
        let mut app = imp_vs_dwarf_app();
        assert_eq!(app.player.mode(), Mode::Paused);
        handle_key(&mut app, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(matches!(app.player.mode(), Mode::Playing { .. }));
        handle_key(&mut app, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert_eq!(app.player.mode(), Mode::Paused);
    }

    #[test]
    fn dot_steps_forward_and_pauses() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.play(100.0);
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('.'), KeyModifiers::NONE));
        assert_eq!(app.player.current_tick(), 1);
        assert!(!app.player.mode().is_playing());
    }

    #[test]
    fn brackets_change_rate() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        let start_rate = app.current_rate();
        handle_key(&mut app, KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
        assert!(app.current_rate() > start_rate);
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE));
        assert_eq!(app.current_rate(), start_rate);
    }

    #[test]
    fn core_grid_fills_area_at_default_terminal() {
        // 80×24: panel takes the rightmost 32 cols, grid fills cols
        // 0..48 of the top 23 rows. Every char in the grid region
        // is a half-block.
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(200);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        for y in 0..23 {
            for x in 0..48 {
                let sym = buf[(x, y)].symbol();
                assert_eq!(sym, "▀", "non-block char at ({x},{y}): {sym:?}");
            }
        }
    }

    #[test]
    fn narrow_terminal_omits_panel_and_grid_uses_full_width() {
        // Below MIN_PANEL_TERMINAL (60) the panel is dropped and
        // the grid uses the full width.
        let mut t = Terminal::new(TestBackend::new(50, 20)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(10);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        for y in 0..19 {
            for x in 0..50 {
                let sym = buf[(x, y)].symbol();
                assert_eq!(sym, "▀", "expected half-block at ({x},{y})");
            }
        }
    }

    #[test]
    fn full_layout_snapshot_at_120x40() {
        // Full UI including warrior panel + status bar. We snapshot
        // the right 32 cols (the panel) + the bottom row (status).
        // The core grid is implicitly tested by the ownermap test
        // below, so no need to re-snapshot the 120×39 half-block
        // region.
        let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(250);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();

        // Panel region: x in 88..120, y in 0..39.
        let mut panel = String::new();
        for y in 0..39u16 {
            for x in 88u16..120 {
                panel.push_str(buf[(x, y)].symbol());
            }
            panel.push('\n');
        }
        insta::assert_snapshot!("warrior_panel_120x40", panel.trim_end());

        // Status bar (new, mode-glyph + rate + status).
        let status: String = (0..buf.area().width)
            .map(|x| buf[(x, 39)].symbol().to_string())
            .collect();
        insta::assert_snapshot!("status_line_120x40_m33", status.trim_end());
    }

    #[test]
    fn ownermap_snapshot_at_120x40() {
        // Snapshot the app's *owner* map rather than raw ANSI so
        // diffs surface as readable single-letter regressions.
        let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(500);
        app.refresh();
        render_once(&mut t, &app);

        let ownermap = ownermap_rows(&app);
        insta::assert_snapshot!("ownermap_120x40", ownermap);
    }

    /// Build a compact readable "owner grid": one character per
    /// terminal cell, `0`/`1`/… for owner wid, `.` for unowned.
    /// Uses the same half-block layout the renderer does so the
    /// snapshot dimensions match what the user would see.
    fn ownermap_rows(app: &App) -> String {
        use crate::tui::app::NO_OWNER;
        use crate::tui::view::core_grid::GridLayout;
        let core_size = app.player.battle().core().size();
        // Grid rect: 40 rows − 1 status line = 39 chars high.
        // Width = 120 − 32 panel = 88 chars wide.
        let area_h = 39u16;
        let area_w = 88u16;
        let lay = GridLayout::for_area(
            ratatui::layout::Rect::new(0, 0, area_w, area_h),
            core_size,
        );
        let mut out = String::with_capacity((lay.cols as usize + 1) * lay.char_rows as usize * 2);
        for cy in 0..lay.char_rows {
            for cx in 0..lay.cols {
                let top_addr = (cy as usize * 2) * lay.cols as usize + cx as usize;
                out.push(owner_char(app.owners(), top_addr));
            }
            out.push('\n');
            for cx in 0..lay.cols {
                let bot_addr = (cy as usize * 2 + 1) * lay.cols as usize + cx as usize;
                out.push(owner_char(app.owners(), bot_addr));
            }
            out.push('\n');
        }
        out
    }

    fn owner_char(owners: &[u8], addr: usize) -> char {
        use crate::tui::app::NO_OWNER;
        if addr >= owners.len() {
            return ' ';
        }
        match owners[addr] {
            NO_OWNER => '.',
            n if n < 10 => (b'0' + n) as char,
            _ => '?',
        }
    }
}
