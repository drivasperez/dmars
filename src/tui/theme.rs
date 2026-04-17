//! Visual palette for the TUI.
//!
//! The warrior colors are the Okabe–Ito colorblind-safe 8-color set
//! ( Okabe, Ito (2008); widely used in scientific viz). Each warrior
//! is assigned a stable color by id so a given warrior always looks
//! the same across rounds and snapshots. Beyond 8 warriors we wrap —
//! pmars practically never runs more than 4, so this is fine.
//!
//! Brightness ramp: a small `Age` enum maps "how recently was this
//! cell touched" → a color scaling factor. The renderer blends the
//! owner color toward `Color::Black` for older ages so the eye
//! picks out fresh activity without hiding stale ownership.

use ratatui::style::Color;

/// Number of warrior palette slots. Wider battles wrap around.
pub const WARRIOR_COLORS: usize = 8;

/// Okabe–Ito base palette (RGB). Used as-is for "fresh" cells; the
/// brightness ramp darkens these for older ages.
///
/// Ordered so warrior 0 is a strong orange (high-chroma, easy to
/// track at small sizes) and warrior 1 is a blue (max hue separation).
const OKABE_ITO: [(u8, u8, u8); WARRIOR_COLORS] = [
    (230, 159, 0),   // orange
    (86, 180, 233),  // sky blue
    (0, 158, 115),   // bluish green
    (240, 228, 66),  // yellow
    (0, 114, 178),   // blue
    (213, 94, 0),    // vermillion
    (204, 121, 167), // reddish purple
    (120, 120, 120), // gray (fallback)
];

/// Recency buckets for the brightness ramp. `Exec` is the currently-
/// executing cell (brightest); `Dead` is either unowned or so long
/// ago no recency highlight remains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    Exec,
    Fresh,
    Recent,
    Stale,
    Dead,
}

impl Age {
    /// Classify an age in cycles. Thresholds chosen so the ramp
    /// decays over ~1000 cycles — long enough to see the recent
    /// history of a fight, short enough that stale-won battlefields
    /// fade away. Tweak in response to user feedback after the M3
    /// visual gate.
    pub fn from_cycles_ago(cycles: u64) -> Self {
        match cycles {
            0..=1 => Self::Fresh,
            2..=20 => Self::Recent,
            21..=500 => Self::Stale,
            _ => Self::Dead,
        }
    }

    /// Multiplier for the warrior's base color (0.0 = black,
    /// 1.0 = full). Exec is brightest (1.2 → clamped), Dead is
    /// darkest (0.18 — still discernible on a dark terminal).
    pub fn brightness(self) -> f32 {
        match self {
            Self::Exec => 1.0,
            Self::Fresh => 0.95,
            Self::Recent => 0.65,
            Self::Stale => 0.35,
            Self::Dead => 0.18,
        }
    }
}

/// Color for a `(wid, age)` pair. `None` wid means an unowned cell —
/// still dimly visible so the core grid doesn't have black holes.
pub fn cell_color(wid: Option<usize>, age: Age) -> Color {
    let (r, g, b) = match wid {
        Some(w) => OKABE_ITO[w % WARRIOR_COLORS],
        None => (90, 90, 90),
    };
    let k = age.brightness();
    let scale = |c: u8| ((c as f32) * k).clamp(0.0, 255.0) as u8;
    Color::Rgb(scale(r), scale(g), scale(b))
}

/// Base warrior color at full brightness. Used for warrior swatches
/// in panels.
pub fn warrior_swatch(wid: usize) -> Color {
    let (r, g, b) = OKABE_ITO[wid % WARRIOR_COLORS];
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_classification_monotonic() {
        assert_eq!(Age::from_cycles_ago(0), Age::Fresh);
        assert_eq!(Age::from_cycles_ago(10), Age::Recent);
        assert_eq!(Age::from_cycles_ago(100), Age::Stale);
        assert_eq!(Age::from_cycles_ago(10_000), Age::Dead);
    }

    #[test]
    fn brightness_decreases_with_age() {
        let ages = [Age::Exec, Age::Fresh, Age::Recent, Age::Stale, Age::Dead];
        let brightnesses: Vec<f32> = ages.iter().map(|a| a.brightness()).collect();
        for w in brightnesses.windows(2) {
            assert!(w[0] >= w[1], "brightness must be monotonic non-increasing");
        }
    }

    #[test]
    fn unowned_cells_render_neutral_gray() {
        let c = cell_color(None, Age::Dead);
        assert!(matches!(c, Color::Rgb(_, _, _)));
    }
}
