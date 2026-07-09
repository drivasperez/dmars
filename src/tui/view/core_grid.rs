//! Half-block core memory grid.
//!
//! Each terminal cell renders two simulator cells stacked vertically:
//! the "upper half" via ratatui's foreground color on `▀` (upper-half
//! block), and the "lower half" via its background color. This gets
//! us 2× vertical density while keeping one independently-colored
//! slot per simulator cell.
//!
//! Grid sizing rule: pack `cols = available_width` cells per visual
//! row, using `chars_high = ceil(core_size / cols / 2)` character
//! rows. If the available height is smaller than that, the grid is
//! clipped — the status bar will note "core truncated" in a later
//! milestone. For default `-s 8000` the natural fit is ~80 chars
//! wide × 50 chars high.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::Widget;

use super::super::app::{App, NEVER_TOUCHED, NO_OWNER, Overlay};
use super::super::theme::{Age, cell_color};

/// Thin wrapper around `&App` so this remains usable as a ratatui
/// `Widget` while still reading app-level state. Stateless by
/// construction — one of these per `render` call.
pub struct CoreGrid<'a> {
    app: &'a App,
}

impl<'a> CoreGrid<'a> {
    pub fn new(app: &'a App) -> Self {
        Self { app }
    }
}

/// Layout metrics for the grid given a rect and a core size.
#[derive(Debug, Clone, Copy)]
pub struct GridLayout {
    /// Cells per row.
    pub cols: u16,
    /// Character rows drawn (2 cells each).
    pub char_rows: u16,
    /// Rows to skip from the top of the rect before drawing — pushes
    /// the grid down so it appears vertically centered when the
    /// available height exceeds what's needed.
    pub y_offset: u16,
    /// True if the rect can't display all cells.
    pub truncated: bool,
}

impl GridLayout {
    /// Given an area and the target core size, return a layout.
    /// Policy: use all available columns, compute rows to fit
    /// core_size, then vertically center within the rect so large
    /// terminals don't leave a gaping black margin below the grid.
    /// If more rows are needed than available, truncate and flag.
    pub fn for_area(area: Rect, core_size: usize) -> Self {
        let cols = area.width.max(1);
        let cells_per_char_col = cols as usize * 2;
        let needed_char_rows = core_size.div_ceil(cells_per_char_col) as u16;
        let char_rows = needed_char_rows.min(area.height);
        let truncated = needed_char_rows > area.height;
        let y_offset = (area.height - char_rows) / 2;
        Self {
            cols,
            char_rows,
            y_offset,
            truncated,
        }
    }

    /// Number of cells actually visible under this layout.
    pub fn visible_cells(&self) -> usize {
        self.cols as usize * self.char_rows as usize * 2
    }
}

impl Widget for CoreGrid<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let battle = self.app.player.battle();
        let core = battle.core();
        let cells = core.cells();
        let core_size = cells.len();
        let owners = self.app.owners();
        let last_touched = self.app.last_touched();
        let now = self.app.player.current_tick();

        // PCs about to execute, for the `Exec` brightness slot.
        // Collected into a tiny array — at most `warriors.len()`,
        // realistically ≤ 4.
        let mut exec_pcs: [(u32, u8); 8] = [(u32::MAX, NO_OWNER); 8];
        let mut exec_n = 0;
        for (wid, w) in battle.warriors().iter().enumerate() {
            if let Some(pc) = w.peek_head_pc() {
                if exec_n < exec_pcs.len() {
                    exec_pcs[exec_n] = (pc, wid as u8);
                    exec_n += 1;
                }
            }
        }

        let layout = GridLayout::for_area(area, core_size);
        // Stash cols so the next `MoveCursor` action can translate
        // j/k into a correct PC delta.
        self.app.set_grid_cols_hint(layout.cols);
        // Stash the drawn rect so mouse clicks can map back to
        // cell addresses. Uses `char_rows` since each char row
        // holds two cells — the mouse gives us a char-row, not a
        // cell-row.
        self.app.set_grid_layout(
            Rect {
                x: area.x,
                y: area.y + layout.y_offset,
                width: layout.cols,
                height: layout.char_rows,
            },
            layout.cols,
        );

        let cursor_addr = if self.app.cursor_visible() {
            Some(self.app.cursor_addr() as usize)
        } else {
            None
        };
        let start_y = area.y + layout.y_offset;
        // Bright magenta stays clearly distinct from the Okabe–Ito
        // warrior palette (orange / blue / green / yellow / …) and
        // from the `Color::White` used for an executing cell, so
        // the cursor reads as "UI chrome" rather than a new
        // warrior or a hot exec pointer.
        const CURSOR_COLOR: ratatui::style::Color = ratatui::style::Color::Rgb(255, 80, 210);

        // Precompute anything the overlay path needs that's the
        // same for every cell — queue-density in particular is
        // O(total_queued_pcs) to build and we don't want it inside
        // the per-cell loop.
        let overlay = self.app.overlay();
        let queue_density: Vec<u8> = if matches!(overlay, Overlay::Queue) {
            let mut d = vec![0u8; core_size];
            for w in battle.warriors() {
                for pc in w.queue_snapshot() {
                    let i = pc as usize;
                    if i < d.len() {
                        d[i] = d[i].saturating_add(1);
                    }
                }
            }
            d
        } else {
            Vec::new()
        };
        for cy in 0..layout.char_rows {
            for cx in 0..layout.cols {
                // Two simulator cells per terminal cell.
                let top_addr = (cy as usize * 2) * layout.cols as usize + cx as usize;
                let bot_addr = top_addr + layout.cols as usize;
                let mut fg = overlay_color(
                    overlay,
                    top_addr,
                    owners,
                    last_touched,
                    now,
                    &exec_pcs[..exec_n],
                    &queue_density,
                );
                let mut bg = overlay_color(
                    overlay,
                    bot_addr,
                    owners,
                    last_touched,
                    now,
                    &exec_pcs[..exec_n],
                    &queue_density,
                );

                // The `▀` half-block renders fg as the top pixel,
                // bg as the bottom pixel, so the cursor highlight
                // only touches the half that corresponds to its
                // address — press j once and you see the cursor
                // jump from the top half to the bottom half of
                // the same character, which is what the user
                // expects at 2 cells per char.
                if cursor_addr == Some(top_addr) {
                    fg = CURSOR_COLOR;
                } else if cursor_addr == Some(bot_addr) {
                    bg = CURSOR_COLOR;
                }

                let cell = &mut buf[(area.x + cx, start_y + cy)];
                cell.set_symbol("▀");
                cell.set_style(Style::default().fg(fg).bg(bg));
            }
        }
    }
}

fn overlay_color(
    overlay: Overlay,
    addr: usize,
    owners: &[u8],
    last_touched: &[u64],
    now: u64,
    exec_pcs: &[(u32, u8)],
    queue_density: &[u8],
) -> ratatui::style::Color {
    use ratatui::style::Color;
    if addr >= owners.len() {
        return Color::Black;
    }
    let exec = exec_pcs.iter().any(|(pc, _)| *pc as usize == addr);
    let touched = last_touched[addr];
    let age = if exec {
        Age::Exec
    } else if touched == NEVER_TOUCHED {
        Age::Dead
    } else if now == touched {
        Age::Exec
    } else {
        Age::from_cycles_ago(now.saturating_sub(touched))
    };
    match overlay {
        Overlay::Owner => {
            let owner = owners[addr];
            let wid = if owner == NO_OWNER {
                None
            } else {
                Some(owner as usize)
            };
            cell_color(wid, age)
        }
        Overlay::Heat => {
            // Single-hue heatmap: cold = near-black, hot = orange-
            // red. Skip warrior identity entirely. Brightness maps
            // from Age.
            let k = age.brightness();
            let r = (255.0 * k) as u8;
            let g = (80.0 * k) as u8;
            let b = (20.0 * k) as u8;
            Color::Rgb(r, g, b)
        }
        Overlay::Queue => {
            // Purple ramp: 0 queued = dark, more = brighter. Cap
            // visual growth at 8 queued PCs per cell — beyond that
            // it's just "very crowded".
            let d = queue_density.get(addr).copied().unwrap_or(0);
            if d == 0 {
                // Fall back to a dim owner tint so the grid isn't
                // featureless when nothing's queued.
                let owner = owners[addr];
                let wid = if owner == NO_OWNER {
                    None
                } else {
                    Some(owner as usize)
                };
                return cell_color(wid, Age::Dead);
            }
            let k = ((d as f32).min(8.0) / 8.0).clamp(0.2, 1.0);
            let r = (180.0 * k) as u8;
            let g = (60.0 * k) as u8;
            let b = (220.0 * k) as u8;
            Color::Rgb(r, g, b)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fits_default_core_in_80x50() {
        let area = Rect::new(0, 0, 80, 50);
        let lay = GridLayout::for_area(area, 8000);
        assert_eq!(lay.cols, 80);
        assert_eq!(lay.char_rows, 50);
        assert_eq!(lay.y_offset, 0);
        assert!(!lay.truncated);
        assert!(lay.visible_cells() >= 8000);
    }

    #[test]
    fn layout_truncates_when_too_short() {
        let area = Rect::new(0, 0, 80, 10);
        let lay = GridLayout::for_area(area, 8000);
        assert_eq!(lay.cols, 80);
        assert_eq!(lay.char_rows, 10);
        assert_eq!(lay.y_offset, 0);
        assert!(lay.truncated);
    }

    #[test]
    fn layout_handles_tiny_rect() {
        let lay = GridLayout::for_area(Rect::new(0, 0, 4, 4), 8000);
        assert_eq!(lay.cols, 4);
        assert_eq!(lay.char_rows, 4);
        assert!(lay.truncated);
    }

    #[test]
    fn layout_centers_vertically_when_rect_has_slack() {
        // 150 cols × 89 rows on default 8000 core. Needed rows ≈ 27.
        // Excess 89 - 27 = 62, half (31) pushes the grid down.
        let lay = GridLayout::for_area(Rect::new(0, 0, 150, 89), 8000);
        assert_eq!(lay.cols, 150);
        assert_eq!(lay.char_rows, 27);
        assert_eq!(lay.y_offset, 31);
        assert!(!lay.truncated);
    }
}
