//! Top-level app state: wraps `Player`, owns the ratatui-visible
//! fields that aren't simulator state (cursor position, focus, modal
//! flags). The render layer reads from here; the input layer dispatches
//! keystrokes to `Player` methods via actions defined in `super::input`
//! (added in M4.1).

use std::cell::Cell;

use ratatui::layout::Rect;

use crate::asm::listing::ListingOutput;

use super::input::{Action, InputMode};
use super::player::{self, Player};

/// Per-warrior source-file info the TUI keeps alongside the Player.
/// Threaded in via [`App::with_sources`] so the source panel can
/// show each warrior's `.red` text and map the current PC to a
/// specific line via [`ListingOutput::instructions`].
#[derive(Debug, Clone)]
pub struct WarriorSource {
    /// Display path — the filename passed on the CLI.
    pub path: String,
    /// Verbatim `.red` source text.
    pub text: String,
    /// Assembled listing. Lookup: the instruction at address
    /// `(pc - warrior.position) mod core_size` inside
    /// `listing.instructions` carries the `source_line` we want.
    pub listing: ListingOutput,
}

/// Re-exports so render code (and tests) can refer to one canonical
/// pair of sentinel constants instead of threading which module
/// declares them.
pub use player::{NEVER_TOUCHED, NO_OWNER};

/// Rate ladder in cycles/sec. `SpeedUp`/`SpeedDown` step through
/// these. Eight rungs covers "one-at-a-time inspection" to "hit play
/// and watch the battle resolve" without overwhelming scrolling at
/// the top end. Default index is the middle rung (100 cps).
pub const RATE_LADDER: &[f64] = &[1.0, 5.0, 25.0, 100.0, 400.0, 1500.0, 6000.0, 25000.0];
pub const DEFAULT_RATE_INDEX: usize = 3; // 100 cps

/// Minimal app state for M3. Later milestones will add a focused
/// warrior index, a cursor cell, an overlay selection, and so on.
///
/// Owner / recency state now lives on `Player` so it can be
/// snapshotted alongside Battle (required for correct seek-back
/// repaints). App just re-exposes the accessors for rendering.
#[derive(Debug)]
pub struct App {
    pub player: Player,
    /// Set by the input loop to signal the run loop to exit cleanly.
    pub should_quit: bool,
    /// Index into `RATE_LADDER`. Persists across pause/resume so
    /// pressing space resumes at the rate the user last chose.
    rate_index: usize,
    /// Current input mode — normal vs. mid-way through a modal prompt
    /// (right now only `Goto` for `g<N><enter>`).
    input_mode: InputMode,
    /// Buffered digits while `input_mode == Goto`.
    goto_buffer: String,
    /// Buffered command while `input_mode == Palette`. Starts
    /// empty on `:`; commit parses and dispatches.
    palette_buffer: String,
    /// Most recent palette status message ("goto: unknown") — shown
    /// above the status bar briefly. `None` if no pending feedback.
    palette_feedback: Option<String>,
    /// Parallel to `player.battle().warriors()`. Populated via
    /// [`App::with_sources`]; empty if the caller didn't provide
    /// sources (the source panel then shows a placeholder).
    sources: Vec<WarriorSource>,
    /// Warrior currently highlighted in the source panel. Cycled
    /// by Tab.
    focus_wid: usize,
    /// Per-warrior "last source line the warrior's PC resolved to".
    /// Updated by `refresh` whenever the current PC is inside the
    /// warrior's loaded code; left alone otherwise so the source
    /// panel keeps showing the most recent known position during
    /// the long stretches when aeka/flashpaper-style warriors jump
    /// into pspace or vector territory outside their listing.
    last_source_line: Vec<Option<u32>>,
    /// Core address under the interactive cursor. hjkl / arrows
    /// move it; `Enter` opens the inspector at this cell.
    cursor_addr: u32,
    /// Whether the cursor is visible. Stays `false` from launch
    /// until the user presses a movement key or opens the
    /// inspector — keeps the grid uncluttered for users who just
    /// want to watch the sim play.
    cursor_visible: bool,
    /// Whether the inspector popover is currently open. Toggled
    /// by `Enter` (open) and `Esc` (close).
    inspect_open: bool,
    /// Columns-per-row in the last rendered core grid. `Cell` gives
    /// us interior mutability so the render path (which only holds
    /// `&App`) can stash it for the next `MoveCursor` action.
    grid_cols_hint: Cell<u16>,
    /// Screen rect of the core grid's drawn region (after the
    /// vertical-centering `y_offset`) in `char` coordinates. Used
    /// by mouse handlers to map click (col,row) back to a cell
    /// address. Default is zero-rect, meaning "no grid drawn yet".
    grid_rect_hint: Cell<Rect>,
    /// Cells-per-row (= char cols) in the last-rendered grid.
    grid_cells_per_row: Cell<u16>,
    /// Screen rect of the scrubber row — single row in which a
    /// click should seek to that position along the timeline.
    scrubber_rect_hint: Cell<Rect>,
    /// Focus mode hides the right-hand panel column so the core
    /// grid takes the whole body. Toggled by `f`.
    focus_mode: bool,
    /// Which palette the core grid paints cells with.
    overlay: Overlay,
}

/// Core-grid color schemes. Cycled with `v`.
///
///   Owner (default): warrior color, brightness = recency.
///   Heat: single-hue gradient by recency (hot → cold), ignoring
///     warrior identity. Good for spotting activity at a glance
///     without being distracted by team colors.
///   Queue: purple intensity proportional to how many queued PCs
///     currently land on each cell — highlights where imminent
///     execution is piling up, especially for SPL-heavy warriors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overlay {
    #[default]
    Owner,
    Heat,
    Queue,
}

impl Overlay {
    pub fn label(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Heat => "heat",
            Self::Queue => "queue",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Owner => Self::Heat,
            Self::Heat => Self::Queue,
            Self::Queue => Self::Owner,
        }
    }
}

impl App {
    pub fn new(player: Player) -> Self {
        let n_warriors = player.battle().warriors().len();
        Self {
            player,
            should_quit: false,
            rate_index: DEFAULT_RATE_INDEX,
            input_mode: InputMode::default(),
            goto_buffer: String::new(),
            palette_buffer: String::new(),
            palette_feedback: None,
            sources: Vec::new(),
            focus_wid: 0,
            last_source_line: vec![None; n_warriors],
            cursor_addr: 0,
            cursor_visible: false,
            inspect_open: false,
            grid_cols_hint: Cell::new(0),
            grid_rect_hint: Cell::new(Rect::default()),
            grid_cells_per_row: Cell::new(0),
            scrubber_rect_hint: Cell::new(Rect::default()),
            focus_mode: false,
            overlay: Overlay::default(),
        }
    }

    /// Stamp grid layout info for later mouse translation. Called
    /// by the core-grid renderer each frame.
    pub fn set_grid_layout(&self, rect: Rect, cells_per_row: u16) {
        self.grid_rect_hint.set(rect);
        self.grid_cells_per_row.set(cells_per_row);
    }

    pub fn set_scrubber_rect(&self, rect: Rect) {
        self.scrubber_rect_hint.set(rect);
    }

    /// Translate a click at `(col, row)` (terminal coords) to an
    /// action the event loop can apply. Scrubber click → seek;
    /// core-grid click → move cursor + open inspector.
    pub fn click(&mut self, col: u16, row: u16) {
        let s = self.scrubber_rect_hint.get();
        if row == s.y && col >= s.x && col < s.x + s.width && s.width > 0 {
            let frac = (col - s.x) as u64;
            let denom = (s.width - 1).max(1) as u64;
            let target =
                (frac * self.player.max_ticks()) / denom;
            self.player.pause();
            self.player.seek(target);
            return;
        }

        let g = self.grid_rect_hint.get();
        let cells_per_row = self.grid_cells_per_row.get();
        if cells_per_row > 0
            && row >= g.y
            && row < g.y + g.height
            && col >= g.x
            && col < g.x + g.width
        {
            let cx = (col - g.x) as usize;
            let cy_char = (row - g.y) as usize;
            // One terminal char = 2 stacked cells. A single mouse
            // click can't distinguish which half the user meant, so
            // we pick the top half — matches what the eye would
            // call out as the "clicked row".
            let addr = cy_char * 2 * cells_per_row as usize + cx;
            let core_size = self.player.battle().core().size();
            if addr < core_size {
                self.cursor_visible = true;
                self.cursor_addr = addr as u32;
                self.inspect_open = true;
            }
        }
    }

    pub fn focus_mode(&self) -> bool {
        self.focus_mode
    }

    pub fn overlay(&self) -> Overlay {
        self.overlay
    }

    pub fn cursor_addr(&self) -> u32 {
        self.cursor_addr
    }

    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    pub fn inspect_open(&self) -> bool {
        self.inspect_open
    }

    /// Called by the core-grid renderer so `MoveCursor` j/k knows
    /// how many cells sit on one visual row.
    pub fn set_grid_cols_hint(&self, cols: u16) {
        self.grid_cols_hint.set(cols);
    }

    pub fn grid_cols_hint(&self) -> u16 {
        self.grid_cols_hint.get()
    }

    /// Builder-style: attach per-warrior source info so the source
    /// panel can render. Called by `dmars watch` after assembly.
    pub fn with_sources(mut self, sources: Vec<WarriorSource>) -> Self {
        self.sources = sources;
        self
    }

    pub fn sources(&self) -> &[WarriorSource] {
        &self.sources
    }

    pub fn focus_wid(&self) -> usize {
        self.focus_wid
    }

    /// Cycle focus to the next warrior (wrapping).
    pub fn cycle_focus(&mut self) {
        let n = self.player.battle().warriors().len();
        if n > 0 {
            self.focus_wid = (self.focus_wid + 1) % n;
        }
    }

    pub fn quit(&mut self) {
        self.should_quit = true;
    }

    pub fn owners(&self) -> &[u8] {
        self.player.owners()
    }

    pub fn last_touched(&self) -> &[u64] {
        self.player.last_touched()
    }

    pub fn input_mode(&self) -> InputMode {
        self.input_mode
    }

    pub fn goto_buffer(&self) -> &str {
        &self.goto_buffer
    }

    pub fn palette_buffer(&self) -> &str {
        &self.palette_buffer
    }

    pub fn palette_feedback(&self) -> Option<&str> {
        self.palette_feedback.as_deref()
    }

    pub fn current_rate(&self) -> f64 {
        RATE_LADDER[self.rate_index]
    }

    pub fn snapshot_ticks_iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.player.snapshot_ticks()
    }

    /// Apply one `Action`, mutating player + app state as needed.
    /// Returns nothing — the caller re-renders regardless.
    pub fn apply(&mut self, action: Action) {
        use super::player::Mode;
        match action {
            Action::Quit => self.should_quit = true,
            Action::TogglePlay => self.player.toggle_play(self.current_rate()),
            Action::StepForward(n) => {
                // Explicit step pauses any ongoing playback so the
                // next frame doesn't race ahead past the intended
                // cycle — matches vim-like "discrete action
                // dominates".
                self.player.pause();
                self.player.step_forward(n);
            }
            Action::StepBackward(n) => {
                self.player.pause();
                self.player.step_backward(n);
            }
            Action::SpeedUp => {
                if self.rate_index + 1 < RATE_LADDER.len() {
                    self.rate_index += 1;
                }
                let r = self.current_rate();
                if matches!(self.player.mode(), Mode::Playing { .. }) {
                    self.player.set_rate(r);
                }
            }
            Action::SpeedDown => {
                if self.rate_index > 0 {
                    self.rate_index -= 1;
                }
                let r = self.current_rate();
                if matches!(self.player.mode(), Mode::Playing { .. }) {
                    self.player.set_rate(r);
                }
            }
            Action::Restart => {
                self.player.restart();
                self.cursor_visible = false;
                self.cursor_addr = 0;
                self.inspect_open = false;
            }
            Action::JumpPercent(pct) => {
                self.player.pause();
                let delta = (self.player.max_ticks() as i128 * pct as i128 / 100) as i64;
                let cur = self.player.current_tick() as i64;
                let target = (cur + delta).max(0) as u64;
                self.player.seek(target);
            }
            Action::BeginGoto => {
                self.player.pause();
                self.input_mode = InputMode::Goto;
                self.goto_buffer.clear();
            }
            Action::GotoDigit(c) => {
                if self.goto_buffer.len() < 12 {
                    self.goto_buffer.push(c);
                }
            }
            Action::GotoBackspace => {
                self.goto_buffer.pop();
            }
            Action::GotoCommit => {
                if let Ok(target) = self.goto_buffer.parse::<u64>() {
                    self.player.seek(target);
                }
                self.input_mode = InputMode::Normal;
                self.goto_buffer.clear();
            }
            Action::GotoCancel => {
                self.input_mode = InputMode::Normal;
                self.goto_buffer.clear();
            }
            Action::CycleFocus => {
                self.cycle_focus();
            }
            Action::MoveCursor { dx, dy } => {
                let core_size = self.player.battle().core().size() as i64;
                let cols = self.grid_cols_hint.get().max(1) as i64;
                // If the cursor was hidden, the first keystroke
                // just surfaces it at its current address (0 by
                // default) without a delta — otherwise pressing
                // `l` from a fresh session jumps to cell 1
                // unexpectedly.
                if !self.cursor_visible {
                    self.cursor_visible = true;
                } else {
                    let delta = dx as i64 + dy as i64 * cols;
                    let next = (self.cursor_addr as i64 + delta).rem_euclid(core_size);
                    self.cursor_addr = next as u32;
                }
            }
            Action::OpenInspector => {
                // Opening the inspector implicitly reveals the
                // cursor — the popover shows details for the
                // cell under it, so hiding the cursor while the
                // popover is open would be confusing.
                self.cursor_visible = true;
                self.inspect_open = true;
            }
            Action::Escape => {
                // Context-dependent close: inspector > palette >
                // goto prompt > quit. `q` is the unambiguous exit.
                if self.inspect_open {
                    self.inspect_open = false;
                } else if self.input_mode == InputMode::Palette {
                    self.cancel_palette();
                } else if self.input_mode == InputMode::Goto {
                    self.input_mode = InputMode::Normal;
                    self.goto_buffer.clear();
                } else {
                    self.should_quit = true;
                }
            }
            Action::BeginPalette => {
                self.player.pause();
                self.input_mode = InputMode::Palette;
                self.palette_buffer.clear();
                self.palette_feedback = None;
            }
            Action::PaletteChar(c) => {
                if self.palette_buffer.len() < 128 {
                    self.palette_buffer.push(c);
                }
            }
            Action::PaletteBackspace => {
                self.palette_buffer.pop();
            }
            Action::PaletteCommit => {
                let cmd = std::mem::take(&mut self.palette_buffer);
                self.input_mode = InputMode::Normal;
                self.dispatch_palette_cmd(&cmd);
            }
            Action::PaletteCancel => {
                self.cancel_palette();
            }
            Action::ToggleFocusMode => {
                self.focus_mode = !self.focus_mode;
            }
            Action::ToggleBreakAtCursor => {
                let addr = self.cursor_addr;
                let on = self.player.toggle_pc_breakpoint(addr);
                self.palette_feedback = Some(format!(
                    "pc break @ {addr} {}",
                    if on { "set" } else { "cleared" }
                ));
            }
            Action::CycleOverlay => {
                self.overlay = self.overlay.next();
                self.palette_feedback = Some(format!("overlay: {}", self.overlay.label()));
            }
        }
    }

    fn cancel_palette(&mut self) {
        self.input_mode = InputMode::Normal;
        self.palette_buffer.clear();
        self.palette_feedback = None;
    }

    /// Parse & execute a palette command. Sets
    /// `palette_feedback` with a user-readable error on bad input.
    /// Recognised syntax (leading `:` is stripped by `BeginPalette`
    /// convention — the dispatcher strips one if present so both
    /// `goto 5` and `:goto 5` work):
    ///
    ///   goto N    | g N    seek to cycle N
    ///   focus N   | f N    focus warrior id N
    ///   restart   | r      restart round
    ///   quit      | q      exit
    fn dispatch_palette_cmd(&mut self, raw: &str) {
        let cmd = raw.trim().trim_start_matches(':').trim();
        if cmd.is_empty() {
            return;
        }
        let mut parts = cmd.split_whitespace();
        let head = parts.next().unwrap_or("");
        let args: Vec<&str> = parts.collect();
        match (head, args.as_slice()) {
            ("goto" | "g", [n]) => match n.parse::<u64>() {
                Ok(t) => self.player.seek(t),
                Err(_) => self.palette_feedback = Some(format!("goto: not a number: {n}")),
            },
            ("goto" | "g", _) => {
                self.palette_feedback = Some("usage: goto <cycle>".into());
            }
            ("focus" | "f", [n]) => match n.parse::<usize>() {
                Ok(wid) if wid < self.player.battle().warriors().len() => {
                    self.focus_wid = wid;
                }
                Ok(wid) => {
                    self.palette_feedback = Some(format!("focus: no warrior {wid}"));
                }
                Err(_) => {
                    self.palette_feedback = Some(format!("focus: not a number: {n}"));
                }
            },
            ("focus" | "f", _) => {
                self.palette_feedback = Some("usage: focus <warrior-id>".into());
            }
            ("restart" | "r", []) => self.apply(Action::Restart),
            ("quit" | "q", []) => self.should_quit = true,
            ("break" | "b", ["clear"]) => {
                self.player.clear_breakpoints();
                self.palette_feedback = Some("breakpoints cleared".into());
            }
            ("break" | "b", [kind, addr]) => match (*kind, addr.parse::<u32>()) {
                ("pc", Ok(a)) => {
                    let on = self.player.toggle_pc_breakpoint(a);
                    self.palette_feedback = Some(format!(
                        "pc break @ {a} {}",
                        if on { "set" } else { "cleared" }
                    ));
                }
                ("write" | "w", Ok(a)) => {
                    let on = self.player.toggle_write_breakpoint(a);
                    self.palette_feedback = Some(format!(
                        "write break @ {a} {}",
                        if on { "set" } else { "cleared" }
                    ));
                }
                (_, Err(_)) => {
                    self.palette_feedback = Some(format!("break: not a number: {addr}"));
                }
                _ => {
                    self.palette_feedback =
                        Some(format!("break: unknown kind {kind} (try pc or write)"));
                }
            },
            ("break" | "b", _) => {
                self.palette_feedback =
                    Some("usage: break pc|write <addr>  |  break clear".into());
            }
            _ => {
                self.palette_feedback = Some(format!("unknown: {cmd}"));
            }
        }
    }

    /// Per-warrior sticky "last source line the PC resolved to".
    /// `None` until the warrior first executes inside its loaded
    /// code. The source panel uses this as a fallback when the
    /// current PC is outside the warrior's `instructions` slice —
    /// e.g. after a jump into pspace territory.
    pub fn last_source_line(&self, wid: usize) -> Option<u32> {
        self.last_source_line.get(wid).and_then(|v| *v)
    }

    /// Called once per frame by the event loop. Updates the
    /// sticky per-warrior `last_source_line` cache so the source
    /// panel has a fallback when a PC leaves the warrior's loaded
    /// region.
    pub fn refresh(&mut self) {
        let core_size = self.player.battle().core().size() as u64;
        for (wid, w) in self.player.battle().warriors().iter().enumerate() {
            let Some(pc) = w.peek_head_pc() else {
                continue;
            };
            let Some(src) = self.sources.get(wid) else {
                continue;
            };
            let offset =
                ((pc as u64 + core_size - w.position as u64) % core_size) as usize;
            if let Some(line) = src
                .listing
                .instructions
                .get(offset)
                .and_then(|i| i.source_line)
            {
                if let Some(slot) = self.last_source_line.get_mut(wid) {
                    *slot = Some(line);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::Battle;
    use crate::tui::player::Player;

    fn two_imp_app() -> App {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(Some("a".into()), &imp, 0, 100).unwrap();
        b.load(Some("b".into()), &imp, 100, 100).unwrap();
        App::new(Player::new(b, 0, 10_000, 128, 32))
    }

    /// Regression: scrubbing back to tick 0 must repaint the grid
    /// in its initial state — only the load-time owners set, and
    /// no `last_touched` values carried over from the played
    /// timeline. Prior to the fix, the entire core showed up as
    /// bright warrior colors because owners stayed at their
    /// post-play values and `last_touched` was zeroed (which maps
    /// to Age::Fresh rather than Age::Dead).
    #[test]
    fn scrub_back_to_zero_restores_initial_state() {
        let mut app = two_imp_app();
        // Play forward, which advances owners/last_touched far
        // beyond the load regions.
        app.player.step_forward(500);
        app.refresh();
        let touched_after_play = app
            .last_touched()
            .iter()
            .filter(|&&t| t != NEVER_TOUCHED)
            .count();
        assert!(touched_after_play > 0, "play did not populate last_touched");

        // Scrub back to 0 and refresh.
        app.player.seek(0);
        app.refresh();
        assert_eq!(app.player.current_tick(), 0);

        // Every cell must be NEVER_TOUCHED again — nothing has
        // happened yet on this timeline.
        let still_touched = app
            .last_touched()
            .iter()
            .filter(|&&t| t != NEVER_TOUCHED)
            .count();
        assert_eq!(
            still_touched, 0,
            "{still_touched} cells still report last_touched != NEVER_TOUCHED \
             after seek to 0 + refresh — the scrub-back reset is broken"
        );

        // Owners must match the load-time baseline exactly.
        let initial_owners = {
            let mut o = vec![NO_OWNER; app.player.battle().core().size()];
            for (wid, w) in app.player.battle().warriors().iter().enumerate() {
                for i in 0..w.length {
                    let addr = (w.position + i) as usize % o.len();
                    o[addr] = wid as u8;
                }
            }
            o
        };
        assert_eq!(app.owners(), initial_owners);
    }

    #[test]
    fn scrub_back_to_midpoint_reconstructs_that_moment() {
        // Play forward 500, scrub back to 200, assert owners at
        // 200 match a fresh run to 200.
        let mut played = two_imp_app();
        played.player.step_forward(500);
        played.refresh();
        played.player.seek(200);
        played.refresh();

        let mut fresh = two_imp_app();
        fresh.player.step_forward(200);
        fresh.refresh();

        assert_eq!(played.owners(), fresh.owners());
    }
}
