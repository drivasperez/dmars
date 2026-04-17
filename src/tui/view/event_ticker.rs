//! Event ticker: a 1-row strip showing the most recent notable
//! events (deaths, splits, round end). Renders oldest-first, left-
//! to-right, with per-warrior swatch colors so events are easy to
//! attribute at a glance.
//!
//! When no events have fired yet the strip is blank (no filler) so
//! it disappears into the gap between grid and scrubber.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::super::app::App;
use super::super::player::EventKind;
use super::super::theme::warrior_swatch;

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    // Show the tail of the event ring: most recent last, since the
    // eye reads left-to-right and the newest event deserves the
    // rightmost "just happened" position.
    let events: Vec<_> = app.player.events().collect();
    if events.is_empty() {
        return;
    }
    let mut spans: Vec<Span> = Vec::new();
    // Budget: ~20 chars per event; show as many as fit.
    let budget = area.width as usize;
    let mut used = 0;
    for ev in events.iter().rev() {
        let (label, color) = match ev.kind {
            EventKind::Death => ("died".to_string(), Color::Red),
            EventKind::Split => ("split".to_string(), Color::Green),
            EventKind::RoundEnd => ("round end".to_string(), Color::White),
            EventKind::PcBreak(addr) => (format!("pc break @{addr}"), Color::Magenta),
            EventKind::WriteBreak(addr) => (format!("write break @{addr}"), Color::Magenta),
        };
        let who = ev.wid.map(|w| {
            let name = app
                .player
                .battle()
                .warriors()
                .get(w as usize)
                .and_then(|w| w.name.clone())
                .unwrap_or_else(|| format!("W{w}"));
            (name, warrior_swatch(w as usize))
        });
        let tick = ev.tick;
        let piece: Vec<Span> = match who {
            Some((name, swatch)) => vec![
                Span::styled(format!("c{tick} "), Style::default().fg(Color::DarkGray)),
                Span::styled(name, Style::default().fg(swatch)),
                Span::raw(" "),
                Span::styled(label, Style::default().fg(color)),
                Span::raw("   "),
            ],
            None => vec![
                Span::styled(format!("c{tick} "), Style::default().fg(Color::DarkGray)),
                Span::styled(label, Style::default().fg(color)),
                Span::raw("   "),
            ],
        };
        let len: usize = piece.iter().map(|s| s.content.chars().count()).sum();
        if used + len > budget {
            break;
        }
        used += len;
        // Prepend so oldest sits on the left.
        let mut new = piece;
        new.extend(spans);
        spans = new;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
