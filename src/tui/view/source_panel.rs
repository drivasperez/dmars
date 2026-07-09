//! Source panel: `.red` source text with the current PC's line
//! highlighted in the focused warrior's color.
//!
//! Width: shared with the warrior panel; we fit as many source chars
//! as possible and truncate with `…`. Vertical scrolling keeps the
//! highlighted line roughly centered so users can see context both
//! above and below the current PC.
//!
//! PC → line mapping: `ListingOutput.instructions[pc_offset].source_line`
//! where `pc_offset = (pc - warrior.position) mod core_size`. Warriors
//! assembled from FOR-bodies report the body's line (see M1.2); fully
//! untracked lines fall back to `None` and the current-line highlight
//! is suppressed rather than pointing at a wrong line.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::asm::listing::ListingOutput;

use super::super::app::{App, WarriorSource};
use super::super::theme::warrior_swatch;

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    if area.height == 0 || area.width == 0 {
        return;
    }

    let n = app.player.battle().warriors().len();
    if n == 0 || app.sources().is_empty() {
        render_placeholder(frame, area);
        return;
    }
    let focus = app.focus_wid().min(n - 1);
    let warrior = &app.player.battle().warriors()[focus];
    let Some(source) = app.sources().get(focus) else {
        render_placeholder(frame, area);
        return;
    };

    // Resolve the current PC to a source line, if possible. Fall
    // back to App's sticky `last_source_line` so the panel keeps
    // showing meaningful position while the warrior runs outside
    // its loaded code (e.g. an aeka launching imps into pspace).
    let core_size = app.player.battle().core().size() as u32;
    let live_line = pc_to_source_line(
        warrior.peek_head_pc(),
        warrior.position,
        core_size,
        &source.listing,
    );
    let stuck = live_line.is_none();
    let current_line = live_line.or_else(|| app.last_source_line(focus));

    render_source(frame, area, source, focus, current_line, stuck);
}

fn render_placeholder(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "(no source available)",
            Style::default().fg(Color::DarkGray),
        ))),
        area,
    );
}

/// Core layout: one line per source row, with a compact gutter
/// containing the 1-indexed line number. We reserve 4 gutter chars
/// (right-aligned up to 999 lines) + 1 space + content.
fn render_source(
    frame: &mut Frame,
    area: Rect,
    source: &WarriorSource,
    wid: usize,
    current_line: Option<u32>,
    stuck: bool,
) {
    let header_rect = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    let body_rect = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: area.height.saturating_sub(1),
    };
    let swatch = warrior_swatch(wid);
    let mut header_spans = vec![
        Span::styled("█ ", Style::default().fg(swatch)),
        Span::styled(
            truncate(&source.path, (area.width as usize).saturating_sub(2)),
            Style::default().fg(swatch).add_modifier(Modifier::BOLD),
        ),
    ];
    if stuck {
        // When the current PC is outside the warrior's loaded
        // code, we're still showing the *last mapped* line so the
        // panel isn't useless. Mark that caveat in the header so
        // the user knows they're not watching live execution.
        header_spans.push(Span::styled(
            "  (off-code)",
            Style::default().fg(Color::DarkGray),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), header_rect);

    if body_rect.height == 0 {
        return;
    }

    let lines: Vec<&str> = source.text.lines().collect();
    let total = lines.len() as u32;

    // Vertical scroll: keep `current_line` near the middle of the
    // body region. Fall back to top-of-file when no PC mapping.
    let body_h = body_rect.height as u32;
    let top = match current_line {
        Some(n) => {
            let center = body_h / 2;
            n.saturating_sub(center)
                .min(total.saturating_sub(body_h).max(0))
        }
        None => 0,
    };

    let gutter_w = 4;
    let content_w = body_rect.width as usize - (gutter_w + 1);

    let mut rendered: Vec<Line> = Vec::with_capacity(body_h as usize);
    for row in 0..body_h {
        let line_no = top + row + 1; // 1-indexed display
        let idx = (line_no as usize).saturating_sub(1);
        if idx >= lines.len() {
            break;
        }
        let is_current = current_line == Some(line_no);
        let text = lines[idx];
        let truncated = truncate(text, content_w);

        let (gutter_style, content_style) = if is_current {
            (
                Style::default().fg(swatch).add_modifier(Modifier::BOLD),
                Style::default()
                    .fg(Color::White)
                    .bg(Color::Rgb(40, 40, 40))
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (
                Style::default().fg(Color::DarkGray),
                Style::default().fg(Color::Gray),
            )
        };

        rendered.push(Line::from(vec![
            Span::styled(
                format!("{line_no:>width$} ", width = gutter_w),
                gutter_style,
            ),
            Span::styled(truncated, content_style),
        ]));
    }
    frame.render_widget(Paragraph::new(rendered), body_rect);
}

fn pc_to_source_line(
    pc: Option<u32>,
    position: u32,
    core_size: u32,
    listing: &ListingOutput,
) -> Option<u32> {
    let pc = pc?;
    // Warrior's in-code offset = (pc - position) mod core_size.
    // Widen to u64 so the subtraction is unambiguous without
    // relying on wrapping-then-mod (which gives the wrong answer
    // when `pc < position` — a wrapped-around warrior).
    let core_size = core_size as u64;
    let offset = ((pc as u64 + core_size - position as u64) % core_size) as u32;
    listing
        .instructions
        .get(offset as usize)
        .and_then(|i| i.source_line)
}

fn truncate(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    if max <= 1 {
        return "…".to_string();
    }
    let head: String = s.chars().take(max - 1).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    #[test]
    fn pc_maps_to_source_line_at_load_position() {
        let listing = assemble("MOV.I $0, $1\nEND\n").unwrap();
        // Warrior loaded at position 200; first instruction is at
        // source line 1.
        let line = pc_to_source_line(Some(200), 200, 8000, &listing);
        assert_eq!(line, Some(1));
    }

    #[test]
    fn pc_handles_wraparound() {
        let listing = assemble("MOV.I $0, $1\nADD.F #1, $2\nEND\n").unwrap();
        // Warrior loaded near end, wrapping to 0. pc=0 should map
        // to the instruction at offset 1.
        let line = pc_to_source_line(Some(0), 7999, 8000, &listing);
        assert_eq!(line, Some(2));
    }

    #[test]
    fn truncate_short_passes_through() {
        assert_eq!(truncate("hello", 10), "hello");
    }

    #[test]
    fn truncate_long_gets_ellipsis() {
        assert_eq!(truncate("abcdefghijk", 5), "abcd…");
    }
}
