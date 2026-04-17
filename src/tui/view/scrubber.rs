//! Timeline scrubber: a 1-character-tall bar showing play progress.
//!
//! Visual language:
//!   `█`  played region (up to current tick), cyan
//!   `▌`  cursor at exact current-tick position, bright white
//!   `░`  unplayed region (future), dark gray
//!
//! Snapshot-tick overlay was removed in v1.0: with a 512-slot ring
//! and interval=256 the ring is dense enough that `·` marks covered
//! the entire played region, hiding the fill entirely. If we want
//! them back later we'll need a smarter policy (e.g. merge marks
//! beyond a threshold, or render them as an underline modifier so
//! the `█` stays visible).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use super::super::app::App;

/// Renders into a 1-row `Rect`. If given a taller rect we only use
/// the first row; wider rects stretch horizontally.
pub struct Scrubber<'a> {
    app: &'a App,
}

impl<'a> Scrubber<'a> {
    pub fn new(app: &'a App) -> Self {
        Self { app }
    }
}

impl Widget for Scrubber<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        let p = &self.app.player;
        let cur = p.current_tick();
        let max = p.max_ticks().max(1);
        let w = area.width as u64;

        // Position of the cursor in character-cells. Clamp so even
        // at tick 0 we're visible at col 0, and at max we're at the
        // last col.
        let cursor_col = ((cur * (w - 1)) / max) as u16;

        let played_style = Style::default().fg(Color::Cyan);
        let future_style = Style::default().fg(Color::DarkGray);
        let cursor_style = Style::default().fg(Color::White);

        for col in 0..area.width {
            let x = area.x + col;
            let y = area.y;
            let (sym, style) = if col < cursor_col {
                ("█", played_style)
            } else {
                ("░", future_style)
            };
            let cell = &mut buf[(x, y)];
            cell.set_symbol(sym);
            cell.set_style(style);
        }

        // Cursor on top, always visible.
        if cursor_col < area.width {
            let cell = &mut buf[(area.x + cursor_col, area.y)];
            cell.set_symbol("▌");
            cell.set_style(cursor_style);
        }
    }
}
