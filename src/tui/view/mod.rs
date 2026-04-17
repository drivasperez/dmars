//! Rendering layer. Each sub-module is a widget rendered into some
//! rect of the root layout. The root `render` composes them. Stays
//! deliberately thin — every widget reads from `App` and writes
//! straight to the ratatui `Frame`, no intermediate buffers besides
//! what ratatui itself maintains.

pub mod core_grid;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::app::App;
use core_grid::CoreGrid;

/// Compose the UI. M3.2 layout:
///   [core grid, fills except bottom 1 row]
///   [status line]
/// M3.3 will split the right column off for the warrior panel.
pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(area);
    frame.render_widget(CoreGrid::new(app), chunks[0]);
    render_status_line(frame, chunks[1], app);
}

fn render_status_line(frame: &mut Frame, area: Rect, app: &App) {
    let p = &app.player;
    let alive = p.battle().alive_count();
    let n = p.battle().warriors().len();
    let text = Line::from(vec![
        Span::raw(format!("cycle {}/{}  ", p.current_tick(), p.max_ticks())),
        Span::styled(
            format!("alive {alive}/{n}  "),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(
            if p.is_finished() { "finished" } else { "running" },
            Style::default().fg(if p.is_finished() { Color::Red } else { Color::Green }),
        ),
        Span::raw("  q: quit"),
    ]);
    frame.render_widget(Paragraph::new(text), area);
}
