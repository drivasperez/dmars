//! Right-hand warrior panel: one block per warrior showing the
//! swatch color, name, process count, current PC, and the disassembly
//! of the instruction at that PC. Drawn stacked top-to-bottom; the
//! panel is expected to be ~24-30 chars wide.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::sim::disassemble;

use super::super::app::App;
use super::super::theme::warrior_swatch;

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    let battle = app.player.battle();
    let n = battle.warriors().len();
    if n == 0 || area.height == 0 {
        return;
    }

    // 5 lines per warrior + a 1-line gap = 6 rows.
    //   row 1: swatch + name
    //   row 2: PC + pool
    //   row 3: current insn
    //   row 4: queue ribbon (next few PCs)
    //   row 5: pos / len
    //   row 6: gap
    const LINES_PER_WARRIOR: u16 = 6;
    let y_start = area.y;
    for (wid, w) in battle.warriors().iter().enumerate() {
        let base_y = y_start + wid as u16 * LINES_PER_WARRIOR;
        if base_y >= area.y + area.height {
            break;
        }
        let block_h = LINES_PER_WARRIOR.min(area.y + area.height - base_y);
        let rect = Rect::new(area.x, base_y, area.width, block_h);

        let alive = w.is_alive();
        let swatch = warrior_swatch(wid);
        let name = w.name.clone().unwrap_or_else(|| format!("W{wid}"));
        let name_style = if alive {
            Style::default().fg(swatch).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::CROSSED_OUT)
        };

        let current_pc = w.peek_head_pc();
        let pc_line = match current_pc {
            Some(pc) => format!("PC {pc}  pool {}", w.processes()),
            None => format!("(dead)  pool {}", w.processes()),
        };
        let disasm_line = match current_pc {
            Some(pc) => disassemble(battle.core().get(pc)),
            None => String::new(),
        };
        let pos_line = format!("pos {}  len {}", w.position, w.length);

        // Queue ribbon: the first few upcoming PCs as comma-
        // separated text. If the queue is big, show a "+N"
        // overflow. Dim style because this is secondary detail —
        // the main PC is called out on row 2.
        let queue = w.queue_snapshot();
        let ribbon = if queue.len() <= 1 {
            "(only process)".to_string()
        } else {
            // Skip the head PC — that's already shown as "PC N"
            // above. Show the next 3 then indicate overflow.
            let remaining: Vec<String> = queue
                .iter()
                .skip(1)
                .take(3)
                .map(|p| p.to_string())
                .collect();
            let tail = queue.len().saturating_sub(4);
            let head_str = remaining.join(", ");
            if tail > 0 {
                format!("next: {head_str}, +{tail}")
            } else {
                format!("next: {head_str}")
            }
        };

        let lines = vec![
            Line::from(vec![
                Span::styled("█ ", Style::default().fg(swatch)),
                Span::styled(
                    truncate(&name, area.width.saturating_sub(2) as usize),
                    name_style,
                ),
            ]),
            Line::from(Span::styled(
                truncate(&pc_line, area.width as usize),
                Style::default().fg(Color::Gray),
            )),
            Line::from(Span::styled(
                truncate(&disasm_line, area.width as usize),
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                truncate(&ribbon, area.width as usize),
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(Span::styled(
                truncate(&pos_line, area.width as usize),
                Style::default().fg(Color::DarkGray),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), rect);
    }
}

/// Truncate with an ellipsis if `s.chars().count() > max`. Keeps
/// ratatui from wrapping long names mid-word into the next row.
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

    #[test]
    fn truncate_shorter_unchanged() {
        assert_eq!(truncate("hi", 10), "hi");
    }

    #[test]
    fn truncate_longer_ellipsised() {
        assert_eq!(truncate("warriors/flashpaper.red", 10), "warriors/…");
    }
}
