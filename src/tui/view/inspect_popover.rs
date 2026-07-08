//! Cell inspector popover.
//!
//! Opens with Enter; closes with Esc. Renders as a centered block
//! with a border over the middle of the screen, showing:
//!   - Address (decimal + hex)
//!   - Disassembled instruction
//!   - Owner warrior (if any)
//!   - Last-touched cycle (or "never")
//!   - Source reference (warrior + line) if the cell is part of a
//!     loaded warrior's code
//!
//! Keep the popover small (~60×12) — it's a tooltip, not a pane.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use crate::sim::disassemble;

use super::super::app::{App, NEVER_TOUCHED, NO_OWNER};
use super::super::theme::warrior_swatch;

const POPUP_W: u16 = 60;
const POPUP_H: u16 = 12;

pub fn render(frame: &mut Frame, outer: Rect, app: &App) {
    if !app.inspect_open() {
        return;
    }
    // Center the popup inside `outer`. Don't overflow if the
    // terminal is smaller than the popup — shrink to fit.
    let w = POPUP_W.min(outer.width.saturating_sub(2));
    let h = POPUP_H.min(outer.height.saturating_sub(2));
    if w < 10 || h < 4 {
        // Too small to be readable — skip entirely.
        return;
    }
    let x = outer.x + (outer.width - w) / 2;
    let y = outer.y + (outer.height - h) / 2;
    let area = Rect {
        x,
        y,
        width: w,
        height: h,
    };

    // Clear first so underlying core-grid half-blocks don't bleed
    // through the popup's transparent gaps.
    frame.render_widget(Clear, area);

    let addr = app.cursor_addr();
    let battle = app.player.battle();
    let cell = battle.core().get(addr);
    let owners = app.owners();
    let last_touched = app.last_touched();
    let now = app.player.current_tick();

    let owner_wid = *owners.get(addr as usize).unwrap_or(&NO_OWNER);
    let (owner_name, owner_color) = if owner_wid == NO_OWNER {
        ("unowned".to_string(), Color::DarkGray)
    } else {
        let w = &battle.warriors()[owner_wid as usize];
        let name = w.name.clone().unwrap_or_else(|| format!("W{owner_wid}"));
        (name, warrior_swatch(owner_wid as usize))
    };

    let touched = *last_touched.get(addr as usize).unwrap_or(&NEVER_TOUCHED);
    let touched_str = if touched == NEVER_TOUCHED {
        "never".to_string()
    } else {
        let age = now.saturating_sub(touched);
        format!("cycle {touched} ({age} ago)")
    };

    // Source mapping: if the cell is within some warrior's loaded
    // range AND its listing has a source line for that offset,
    // show it. Fall back to "—" if not available.
    let source_ref = source_ref_for(app, addr);

    let lines = vec![
        Line::from(vec![
            Span::styled("Address  ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("{addr}  (0x{addr:04X})"),
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Content  ", Style::default().fg(Color::DarkGray)),
            Span::styled(disassemble(cell), Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("Owner    ", Style::default().fg(Color::DarkGray)),
            Span::styled(owner_name, Style::default().fg(owner_color)),
        ]),
        Line::from(vec![
            Span::styled("Touched  ", Style::default().fg(Color::DarkGray)),
            Span::raw(touched_str),
        ]),
        Line::from(vec![
            Span::styled("Source   ", Style::default().fg(Color::DarkGray)),
            Span::raw(source_ref),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Esc to close",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" inspect ")
        .title_style(
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// Resolve `(warrior, line)` for an arbitrary core address by
/// checking every loaded warrior's range. Returns a formatted
/// string suitable for the popover's "Source" row.
fn source_ref_for(app: &App, addr: u32) -> String {
    let battle = app.player.battle();
    let core_size = battle.core().size() as u64;
    for (wid, w) in battle.warriors().iter().enumerate() {
        let offset = ((addr as u64 + core_size - w.position as u64) % core_size) as usize;
        if offset < w.length as usize {
            if let Some(src) = app.sources().get(wid) {
                let line = src
                    .listing
                    .instructions
                    .get(offset)
                    .and_then(|i| i.source_line);
                let name = w.name.clone().unwrap_or_else(|| format!("W{wid}"));
                return match line {
                    Some(n) => format!("{name}:{n}"),
                    None => format!("{name}:? (no mapping)"),
                };
            }
        }
    }
    "—".into()
}
