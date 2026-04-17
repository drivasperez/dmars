//! Top-level app state: wraps `Player`, owns the ratatui-visible
//! fields that aren't simulator state (cursor position, focus, modal
//! flags). The render layer reads from here; the input layer dispatches
//! keystrokes to `Player` methods via actions defined in `super::input`
//! (added in M4.1).

use super::input::{Action, InputMode};
use super::player::Player;

/// Special owner value meaning "no warrior has claimed this cell".
pub const NO_OWNER: u8 = u8::MAX;

/// Rate ladder in cycles/sec. `SpeedUp`/`SpeedDown` step through
/// these. Eight rungs covers "one-at-a-time inspection" to "hit play
/// and watch the battle resolve" without overwhelming scrolling at
/// the top end. Default index is the middle rung (100 cps).
pub const RATE_LADDER: &[f64] = &[1.0, 5.0, 25.0, 100.0, 400.0, 1500.0, 6000.0, 25000.0];
pub const DEFAULT_RATE_INDEX: usize = 3; // 100 cps

/// Minimal app state for M3. Later milestones will add a focused
/// warrior index, a cursor cell, an overlay selection, and so on.
#[derive(Debug)]
pub struct App {
    pub player: Player,
    /// Set by the input loop to signal the run loop to exit cleanly.
    pub should_quit: bool,
    /// Per-cell owner (warrior id). `NO_OWNER` for cells nobody has
    /// loaded. Initialised from each warrior's load position +
    /// length; updated on `refresh` to track new writes since the
    /// last frame.
    owners: Vec<u8>,
    /// Cycle tick at which each cell was most recently observed to
    /// change. Combined with `player.current_tick()` this feeds the
    /// recency ramp in `theme::Age`.
    last_touched: Vec<u64>,
    /// Tracks the player's `current_tick` at the end of the previous
    /// `refresh`. If it decreases (user seeked back) we reset the
    /// recency state so stale "freshness" doesn't linger.
    last_refresh_tick: u64,
    /// Index into `RATE_LADDER`. Persists across pause/resume so
    /// pressing space resumes at the rate the user last chose.
    rate_index: usize,
    /// Current input mode — normal vs. mid-way through a modal prompt
    /// (right now only `Goto` for `g<N><enter>`).
    input_mode: InputMode,
    /// Buffered digits while `input_mode == Goto`.
    goto_buffer: String,
}

impl App {
    pub fn new(player: Player) -> Self {
        let core_size = player.battle().core().size();
        let mut owners = vec![NO_OWNER; core_size];
        for (wid, w) in player.battle().warriors().iter().enumerate() {
            let wid8 = wid as u8;
            for i in 0..w.length {
                let addr = (w.position + i) as usize % core_size;
                owners[addr] = wid8;
            }
        }
        Self {
            player,
            should_quit: false,
            owners,
            last_touched: vec![0; core_size],
            last_refresh_tick: 0,
            rate_index: DEFAULT_RATE_INDEX,
            input_mode: InputMode::default(),
            goto_buffer: String::new(),
        }
    }

    pub fn input_mode(&self) -> InputMode {
        self.input_mode
    }

    pub fn goto_buffer(&self) -> &str {
        &self.goto_buffer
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
        }
    }

    pub fn quit(&mut self) {
        self.should_quit = true;
    }

    pub fn owners(&self) -> &[u8] {
        &self.owners
    }

    pub fn last_touched(&self) -> &[u64] {
        &self.last_touched
    }

    /// Called once per frame by the event loop (and explicitly by
    /// tests). Drains the player's per-step event buffer and, for
    /// each recorded write, stamps owner + recency against the
    /// executing warrior. On seek-back the player clears its own
    /// buffer so we just reset recency here.
    pub fn refresh(&mut self) {
        let now = self.player.current_tick();

        // Seek-back detection. Resetting wipes the recency ramp
        // rather than showing stale "future" activity on cells that
        // won't actually be touched again until we play forward.
        if now < self.last_refresh_tick {
            self.last_touched.fill(0);
            self.last_refresh_tick = now;
            // Pending events were cleared in Player::seek; nothing
            // more to do.
            let _ = self.player.drain_step_events();
            return;
        }

        for event in self.player.drain_step_events() {
            for addr in event.writes {
                let i = addr as usize;
                if i < self.owners.len() {
                    self.owners[i] = event.wid;
                    self.last_touched[i] = event.tick;
                }
            }
        }
        self.last_refresh_tick = now;
    }
}
