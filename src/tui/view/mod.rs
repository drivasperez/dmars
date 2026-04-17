//! Rendering layer. Each sub-module is a widget rendered into some
//! rect of the root layout. The root `render` composes them. Stays
//! deliberately thin — every widget reads from `App` and writes
//! straight to the ratatui `Frame`, no intermediate buffers besides
//! what ratatui itself maintains.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::app::App;

/// Render the whole UI into `frame.area()`. M3.1 is just a cycle
/// counter and the warrior count — placeholder until M3.2/M3.3 add
/// the core grid and panels.
pub fn render(frame: &mut Frame, app: &App) {
    render_skeleton(frame, frame.area(), app);
}

fn render_skeleton(frame: &mut Frame, area: Rect, app: &App) {
    let p = &app.player;
    let alive = p.battle().alive_count();
    let n = p.battle().warriors().len();
    let text = vec![
        Line::from(vec![
            Span::raw("dmars watch — "),
            Span::styled("M3.1 skeleton", Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(format!("cycle {}/{}  alive {alive}/{n}", p.current_tick(), p.max_ticks())),
        Line::from(Span::styled(
            "press q to quit",
            Style::default().fg(Color::DarkGray),
        )),
    ];
    frame.render_widget(Paragraph::new(text), area);
}
