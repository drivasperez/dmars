//! Rendering layer. Each sub-module is a widget rendered into some
//! rect of the root layout. The root `render` composes them. Stays
//! deliberately thin — every widget reads from `App` and writes
//! straight to the ratatui `Frame`, no intermediate buffers besides
//! what ratatui itself maintains.

pub mod core_grid;
pub mod warrior_panel;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::app::App;
use super::player::Mode;
use core_grid::CoreGrid;

/// Panel width (characters). Wide enough for a long path truncated
/// to ~30 chars plus padding. If the terminal is narrower than
/// grid_min + panel we shrink the grid; if it's narrower than
/// `MIN_PANEL_TERMINAL`, the panel is dropped entirely.
const PANEL_WIDTH: u16 = 32;
const MIN_PANEL_TERMINAL: u16 = 60;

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
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(area);
    let body = outer[0];
    let status = outer[1];

    if body.width >= MIN_PANEL_TERMINAL {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(0), Constraint::Length(PANEL_WIDTH)])
            .split(body);
        frame.render_widget(CoreGrid::new(app), cols[0]);
        warrior_panel::render(frame, cols[1], app);
    } else {
        frame.render_widget(CoreGrid::new(app), body);
    }

    render_status_line(frame, status, app);
}

fn render_status_line(frame: &mut Frame, area: Rect, app: &App) {
    let p = &app.player;
    let alive = p.battle().alive_count();
    let n = p.battle().warriors().len();
    let (mode_glyph, mode_style) = match p.mode() {
        Mode::Paused => ("⏸", Style::default().fg(Color::Yellow)),
        Mode::Playing { .. } => ("▶", Style::default().fg(Color::Green)),
    };
    let rate_str = p
        .mode()
        .rate()
        .map(|r| format!("{r:>5.0}×  "))
        .unwrap_or_else(|| "      ".to_string());

    let (state_text, state_color) = if p.is_finished() {
        ("finished  ", Color::Red)
    } else {
        match p.mode() {
            Mode::Paused => ("paused    ", Color::Yellow),
            Mode::Playing { .. } => ("playing   ", Color::Green),
        }
    };

    let text = Line::from(vec![
        Span::styled(mode_glyph, mode_style),
        Span::raw(" "),
        Span::raw(rate_str),
        Span::styled(
            format!("cycle {}/{}  ", p.current_tick(), p.max_ticks()),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("alive {alive}/{n}  "),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(state_text, Style::default().fg(state_color)),
        Span::styled("q quit", Style::default().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(text), area);
}

