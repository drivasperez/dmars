//! Ratatui-based visualiser (`dmars watch`). Off by default behind the
//! `tui` feature flag so headless builds don't pull ratatui/crossterm.
//!
//! The module is split along UI/non-UI lines so the simulator-driving
//! state machine (`recording`, `player`) stays easy to test under
//! `proptest` without a terminal.

#![forbid(unsafe_code)]

pub mod app;
pub mod player;
pub mod recording;
pub mod view;

use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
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

/// M3.1 keymap: just `q`/`Ctrl-C` → quit. M4.1 replaces this with a
/// full vim-style keymap via `super::input`.
fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => app.quit(),
        KeyCode::Char('c') if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) => {
            app.quit()
        }
        _ => {}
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
        let mut app = imp_vs_dwarf_app();
        let k = KeyEvent::new(KeyCode::Char('q'), crossterm::event::KeyModifiers::NONE);
        handle_key(&mut app, k);
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_c_sets_should_quit() {
        let mut app = imp_vs_dwarf_app();
        let k = KeyEvent::new(
            KeyCode::Char('c'),
            crossterm::event::KeyModifiers::CONTROL,
        );
        handle_key(&mut app, k);
        assert!(app.should_quit);
    }

    #[test]
    fn skeleton_snapshot() {
        let mut t = Terminal::new(TestBackend::new(60, 4)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(123);
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        // Compact row-by-row dump for stable snapshots.
        let rendered = buffer_rows(&buf);
        insta::assert_snapshot!(rendered);
    }

    /// Convert a ratatui Buffer to a line-delimited string of the
    /// visible characters. Style is intentionally ignored in M3 —
    /// the style-map encoding arrives in M3.2 when color becomes
    /// meaningful.
    fn buffer_rows(buf: &ratatui::buffer::Buffer) -> String {
        let area = buf.area();
        let mut out = String::with_capacity((area.width as usize + 1) * area.height as usize);
        for y in 0..area.height {
            for x in 0..area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }
}
