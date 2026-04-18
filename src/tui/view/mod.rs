//! Rendering layer. Each sub-module is a widget rendered into some
//! rect of the root layout. The root `render` composes them. Stays
//! deliberately thin — every widget reads from `App` and writes
//! straight to the ratatui `Frame`, no intermediate buffers besides
//! what ratatui itself maintains.

pub mod core_grid;
pub mod event_ticker;
pub mod inspect_popover;
pub mod scrubber;
pub mod source_panel;
pub mod warrior_panel;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::app::App;
use super::input::InputMode;
use super::player::Mode;
use core_grid::CoreGrid;

/// Format a cycles-per-second rate compactly. "125", "2.5k", "10k".
fn fmt_rate(r: f64) -> String {
    if r >= 10_000.0 {
        format!("{:.0}k", r / 1000.0)
    } else if r >= 1000.0 {
        format!("{:.1}k", r / 1000.0)
    } else {
        format!("{r:.0}")
    }
}

/// Minimum and maximum right-column (source+warriors) widths. The
/// actual width scales with terminal size — we want a comfortable
/// reading pane on big monitors but don't starve the core grid.
///
/// Longest Redcode line in the corpus is ~78 chars (banner
/// comments); 80 keeps them intact. Below `MIN_PANEL_WIDTH` the
/// panel is too cramped to be useful and we hide it.
const MIN_PANEL_WIDTH: u16 = 48;
const MAX_PANEL_WIDTH: u16 = 84;
const MIN_PANEL_TERMINAL: u16 = 80;
/// Minimum rows the warrior list needs before we'd rather give the
/// space to the source panel. Below this, the source panel takes
/// the whole right column.
const MIN_WARRIOR_LIST_ROWS: u16 = 10;

/// Given the full body width, return the panel width. Scales
/// roughly as 1/3 of the terminal, clamped to [MIN, MAX].
fn panel_width(body_w: u16) -> u16 {
    (body_w / 3).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH)
}

/// Compose the UI. Layout as of M3.3:
///
///   ┌──────────────────┬─panel─┐
///   │                  │  W0   │
///   │   core grid      │  W1   │
///   │                  │       │
///   ├──────────────────┴───────┤
///   │  status bar              │
///   └──────────────────────────┘
pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),     // body (grid + panel)
            Constraint::Length(1),  // event ticker
            Constraint::Length(1),  // scrubber
            Constraint::Length(1),  // status bar
        ])
        .split(area);
    let body = outer[0];
    let ticker_area = outer[1];
    let scrubber_area = outer[2];
    let status = outer[3];

    if body.width >= MIN_PANEL_TERMINAL && !app.focus_mode() {
        let pw = panel_width(body.width);
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(0), Constraint::Length(pw)])
            .split(body);
        frame.render_widget(CoreGrid::new(app), cols[0]);

        // Right column: source panel on top, warrior list at bottom.
        // Warrior list height: one block per warrior (6 rows each,
        // from warrior_panel's LINES_PER_WARRIOR). If the column is
        // too short to justify both, give it all to the source panel.
        let n_warriors = app.player.battle().warriors().len().min(4) as u16;
        let warrior_rows = n_warriors * 6;
        let panel_col = cols[1];
        if panel_col.height > warrior_rows + MIN_WARRIOR_LIST_ROWS {
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Min(0),
                    Constraint::Length(warrior_rows),
                ])
                .split(panel_col);
            source_panel::render(frame, split[0], app);
            warrior_panel::render(frame, split[1], app);
        } else {
            source_panel::render(frame, panel_col, app);
        }
    } else {
        frame.render_widget(CoreGrid::new(app), body);
    }

    event_ticker::render(frame, ticker_area, app);
    app.set_scrubber_rect(scrubber_area);
    frame.render_widget(scrubber::Scrubber::new(app), scrubber_area);
    render_status_line(frame, status, app);

    // Popover last so it overlays everything.
    inspect_popover::render(frame, area, app);
}

fn render_status_line(frame: &mut Frame, area: Rect, app: &App) {
    let p = &app.player;
    let alive = p.battle().alive_count();
    let n = p.battle().warriors().len();
    // Diff-on-pause (M8.4): while paused, show how many cells
    // changed on the most recent step. Because `last_touched` is
    // updated every time a cell is written (and for the executed
    // PC even without a write), the cells with `touched == now`
    // are exactly this step's footprint.
    let changed_last_step = if matches!(p.mode(), Mode::Paused) && !p.is_finished() {
        let now = p.current_tick();
        let count = p
            .last_touched()
            .iter()
            .filter(|&&t| t != u64::MAX && t == now)
            .count();
        Some(count)
    } else {
        None
    };
    let (mode_glyph, mode_style) = match p.mode() {
        Mode::Paused => ("⏸", Style::default().fg(Color::Yellow)),
        Mode::Playing { .. } => ("▶", Style::default().fg(Color::Green)),
    };
    // Show the *configured* rate (from the ladder) so the user sees
    // it whether or not playback is currently active. Matches the
    // behaviour of video players where the rate indicator persists
    // through pauses.
    let rate_str = format!("{:>5} cps  ", fmt_rate(app.current_rate()));

    let (state_text, state_color) = if p.is_finished() {
        ("finished  ", Color::Red)
    } else {
        match p.mode() {
            Mode::Paused => ("paused    ", Color::Yellow),
            Mode::Playing { .. } => ("playing   ", Color::Green),
        }
    };

    // Goto mode takes over the keybinding hint with an input
    // prompt. Blinking isn't available cross-terminal so we just
    // surround the buffer in markers.
    let trailing = match app.input_mode() {
        InputMode::Goto => (
            format!("goto: {}_  (enter=commit  esc=cancel)", app.goto_buffer()),
            Style::default().fg(Color::Yellow),
        ),
        InputMode::Palette => (
            format!(":{}_  (enter=run  esc=cancel)", app.palette_buffer()),
            Style::default().fg(Color::Cyan),
        ),
        InputMode::Normal => {
            if let Some(msg) = app.palette_feedback() {
                (msg.to_string(), Style::default().fg(Color::Red))
            } else {
                (
                    ": palette  space play  , . step  H L jump10%  hjkl cursor  enter inspect  tab focus  q quit".into(),
                    Style::default().fg(Color::DarkGray),
                )
            }
        }
    };
    let mut spans = vec![
        Span::styled(mode_glyph, mode_style),
        Span::raw(" "),
        Span::styled(rate_str, Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!("cycle {}/{}  ", p.current_tick(), p.max_ticks()),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("alive {alive}/{n}  "),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(state_text, Style::default().fg(state_color)),
    ];
    if let Some(count) = changed_last_step {
        spans.push(Span::styled(
            format!("Δ{count}  "),
            Style::default().fg(Color::Magenta),
        ));
    }
    spans.push(Span::styled(trailing.0, trailing.1));
    let text = Line::from(spans);
    frame.render_widget(Paragraph::new(text), area);
}

