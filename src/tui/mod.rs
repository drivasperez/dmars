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

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEvent, MouseButton, MouseEvent,
    MouseEventKind,
};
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
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = event_loop(&mut terminal, app);

    // Always restore the terminal, even if the loop errored.
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    result
}

/// Frame cadence. 60 Hz is smooth but cheap — the work per frame is
/// tiny (read battle state + render a few widgets).
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

fn event_loop(terminal: &mut Terminal<CrosstermBackend<Stdout>>, mut app: App) -> io::Result<()> {
    let mut last_tick = Instant::now();
    loop {
        app.refresh();
        terminal.draw(|f| view::render(f, &app))?;

        let elapsed = last_tick.elapsed();
        let timeout = FRAME_INTERVAL.saturating_sub(elapsed);
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) => handle_key(&mut app, key),
                Event::Mouse(me) => handle_mouse(&mut app, me),
                _ => {}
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
    if let Some(action) = input::dispatch(key, app.input_mode()) {
        app.apply(action);
    }
}

/// Mouse events. Supported today:
///   - Left click: translates via `App::click` (scrubber → seek,
///     core grid → cursor + inspector).
///   - Scroll wheel: currently ignored; could drive cycle-stepping
///     in a future revision.
fn handle_mouse(app: &mut App, me: MouseEvent) {
    if let MouseEventKind::Down(MouseButton::Left) = me.kind {
        app.click(me.column, me.row);
    }
}

/// Test hook: render one frame into a `TestBackend`-backed terminal.
/// Snapshot tests call this, assert on the resulting buffer, and
/// never touch the real TTY.
#[cfg(test)]
pub(crate) fn render_once(terminal: &mut Terminal<ratatui::backend::TestBackend>, app: &App) {
    terminal.draw(|f| view::render(f, app)).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::Battle;
    use ratatui::backend::TestBackend;

    fn imp_vs_dwarf_app() -> App {
        use crate::tui::app::WarriorSource;

        let imp_src = "MOV.I $0, $1\nEND\n";
        let dwarf_src = "ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n";
        let imp = assemble(imp_src).unwrap();
        let dwarf = assemble(dwarf_src).unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(Some("imp".into()), &imp, 0, 100).unwrap();
        b.load(Some("dwarf".into()), &dwarf, 200, 100).unwrap();
        App::new(player::Player::new(b, 0, 10_000, 128, 32)).with_sources(vec![
            WarriorSource {
                path: "imp".into(),
                text: imp_src.into(),
                listing: imp,
            },
            WarriorSource {
                path: "dwarf".into(),
                text: dwarf_src.into(),
                listing: dwarf,
            },
        ])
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
        use crate::tui::player::Mode;
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        assert_eq!(app.player.mode(), Mode::Paused);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        );
        assert!(matches!(app.player.mode(), Mode::Playing { .. }));
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        );
        assert_eq!(app.player.mode(), Mode::Paused);
    }

    #[test]
    fn dot_steps_forward_and_pauses() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.play(100.0);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('.'), KeyModifiers::NONE),
        );
        assert_eq!(app.player.current_tick(), 1);
        assert!(!app.player.mode().is_playing());
    }

    #[test]
    fn brackets_change_rate() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        let start_rate = app.current_rate();
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE),
        );
        assert!(app.current_rate() > start_rate);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE),
        );
        assert_eq!(app.current_rate(), start_rate);
    }

    #[test]
    fn capital_l_jumps_forward_10_percent() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        // max_ticks = 10_000, so 10% = 1000 cycles.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('L'), KeyModifiers::NONE),
        );
        assert_eq!(app.player.current_tick(), 1000);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('H'), KeyModifiers::NONE),
        );
        assert_eq!(app.player.current_tick(), 0);
    }

    #[test]
    fn goto_cycle_flow() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(500);
        // Enter goto mode: buffer starts empty.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
        );
        assert_eq!(app.input_mode(), crate::tui::input::InputMode::Goto);
        // Type "100".
        for c in ['1', '0', '0'] {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        assert_eq!(app.goto_buffer(), "100");
        // Commit.
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.input_mode(), crate::tui::input::InputMode::Normal);
        assert_eq!(app.player.current_tick(), 100);
    }

    #[test]
    fn first_hjkl_only_reveals_cursor() {
        // The cursor is hidden at startup; the first movement key
        // just surfaces it (at addr 0) without applying a delta.
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.set_grid_cols_hint(40);
        assert!(!app.cursor_visible());
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
        );
        assert!(app.cursor_visible());
        assert_eq!(app.cursor_addr(), 0);
    }

    #[test]
    fn hjkl_moves_cursor_once_visible() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.set_grid_cols_hint(40);
        // Surface the cursor with a priming keystroke.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 0);
        // Subsequent keys now move it.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 1);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 41);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 40);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 0);
    }

    #[test]
    fn cursor_wraps_at_core_boundaries() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.set_grid_cols_hint(40);
        // Surface cursor first.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
        );
        // Now moving left from addr 0 → wraps to core_size - 1 = 7999.
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
        );
        assert_eq!(app.cursor_addr(), 7999);
    }

    #[test]
    fn palette_goto_command_seeks() {
        use crate::tui::input::InputMode;
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(500);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        );
        assert_eq!(app.input_mode(), InputMode::Palette);
        for c in "goto 120".chars() {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        assert_eq!(app.palette_buffer(), "goto 120");
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.input_mode(), InputMode::Normal);
        assert_eq!(app.player.current_tick(), 120);
    }

    #[test]
    fn palette_focus_command_switches_warrior() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        assert_eq!(app.focus_wid(), 0);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        );
        for c in "focus 1".chars() {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.focus_wid(), 1);
    }

    #[test]
    fn palette_unknown_command_shows_feedback() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        );
        for c in "wat".chars() {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.palette_feedback().unwrap_or("").contains("unknown"));
    }

    #[test]
    fn palette_esc_cancels_without_side_effect() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(100);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        );
        for c in "goto 999".chars() {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.player.current_tick(), 100);
        assert_eq!(app.palette_buffer(), "");
    }

    #[test]
    fn mouse_click_on_grid_moves_cursor_and_opens_inspector() {
        use ratatui::layout::Rect;
        let mut app = imp_vs_dwarf_app();
        // Simulate a render that stamped a grid at (0,0) of 40
        // cols × 20 char-rows (= 800 cells).
        app.set_grid_layout(
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
            },
            40,
        );
        app.click(5, 3);
        // char-row 3, col 5 → top cell at 3*2*40 + 5 = 245.
        assert_eq!(app.cursor_addr(), 245);
        assert!(app.cursor_visible());
        assert!(app.inspect_open());
    }

    #[test]
    fn mouse_click_on_scrubber_seeks() {
        use ratatui::layout::Rect;
        let mut app = imp_vs_dwarf_app();
        // Scrubber row at y=5, x=0..100. Click at col 50 ≈ 50%.
        app.set_scrubber_rect(Rect {
            x: 0,
            y: 5,
            width: 100,
            height: 1,
        });
        let max = app.player.max_ticks();
        app.click(50, 5);
        // col 50 / (width-1=99) × max_ticks.
        let expected = 50 * max / 99;
        assert_eq!(app.player.current_tick(), expected);
    }

    #[test]
    fn enter_reveals_cursor_and_opens_inspector() {
        // Enter must work from a cold start: reveal the cursor at
        // addr 0 and open the inspector.
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        assert!(!app.cursor_visible());
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.cursor_visible());
        assert!(app.inspect_open());
    }

    #[test]
    fn enter_opens_and_esc_closes_inspector() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        assert!(!app.inspect_open());
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.inspect_open());
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.inspect_open());
    }

    #[test]
    fn esc_without_open_inspector_quits() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.should_quit);
    }

    #[test]
    fn goto_cancel_does_not_seek() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(500);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
        );
        for c in ['1', '0'] {
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            );
        }
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.input_mode(), crate::tui::input::InputMode::Normal);
        assert_eq!(app.player.current_tick(), 500);
    }

    #[test]
    fn scrubber_renders_into_dedicated_row() {
        // 80×24 layout: body 22 rows, scrubber 1 row, status 1 row.
        // The scrubber row (y=22) must contain at least one played
        // cell (█), the cursor marker (▌), and some future cells (░).
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(2000); // 20% of max_ticks
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        let scrubber: String = (0..80u16)
            .map(|x| buf[(x, 22)].symbol().to_string())
            .collect();
        assert!(
            scrubber.contains('█'),
            "played region missing: {scrubber:?}"
        );
        assert!(scrubber.contains('▌'), "cursor missing: {scrubber:?}");
        assert!(
            scrubber.contains('░'),
            "future region missing: {scrubber:?}"
        );
    }

    #[test]
    fn core_grid_fills_area_at_default_terminal() {
        // 80×24: MIN_PANEL_TERMINAL (80). Panel=48, grid fills
        // cols 0..32. Body rows 0..21 (1 each for ticker,
        // scrubber, status).
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(200);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        for y in 0..21 {
            for x in 0..32 {
                let sym = buf[(x, y)].symbol();
                // `▀` = normal half-block; `▓` = cursor cell. Both acceptable.
                assert!(
                    matches!(sym, "▀" | "▓"),
                    "non-block char at ({x},{y}): {sym:?}"
                );
            }
        }
    }

    #[test]
    fn narrow_terminal_omits_panel_and_grid_uses_full_width() {
        // Below MIN_PANEL_TERMINAL (80) the panel is dropped; grid
        // uses the full width. 70×20 → body rows 0..17, ticker 17,
        // scrubber 18, status 19.
        let mut t = Terminal::new(TestBackend::new(70, 20)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(10);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();
        for y in 0..17 {
            for x in 0..70 {
                let sym = buf[(x, y)].symbol();
                assert!(
                    matches!(sym, "▀" | "▓"),
                    "expected half-block at ({x},{y}), got {sym:?}"
                );
            }
        }
    }

    #[test]
    fn full_layout_snapshot_at_120x40() {
        // 120×40: body rows 0..37, ticker 37, scrubber 38, status
        // 39. Right column at x=72..120 (48 wide). Source panel +
        // warrior list inside.
        let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let mut app = imp_vs_dwarf_app();
        app.player.step_forward(250);
        app.refresh();
        render_once(&mut t, &app);
        let buf = t.backend().buffer().clone();

        let mut panel = String::new();
        for y in 0..37u16 {
            for x in 72u16..120 {
                panel.push_str(buf[(x, y)].symbol());
            }
            panel.push('\n');
        }
        insta::assert_snapshot!("right_column_120x40", panel.trim_end());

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
        use crate::tui::view::core_grid::GridLayout;
        let core_size = app.player.battle().core().size();
        // Grid rect: 40 − 1 ticker − 1 scrubber − 1 status = 37.
        // Width = 120 − 48 panel = 72 chars wide.
        let area_h = 37u16;
        let area_w = 72u16;
        let lay = GridLayout::for_area(ratatui::layout::Rect::new(0, 0, area_w, area_h), core_size);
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
