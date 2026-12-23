use vs_api::CgPhase;

use crate::looks::Over;

/// A CG layer whose level moves between 0 (not seen) and 1 (fully seen).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layer {
    on: bool,
    /// The level at `start`.
    level: f64,
    start: u64,
    /// The length of a whole fade in frames.
    frames: u64,
    /// The same as it was asked for. None before the first fade.
    pub fade_ms: Option<u32>,
}

impl Layer {
    /// On or off since ever.
    pub fn still(on: bool) -> Self {
        Self {
            on,
            level: if on { 1.0 } else { 0.0 },
            start: 0,
            frames: 0,
            fade_ms: None,
        }
    }

    /// Where the layer is going.
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn level(&self, frame: u64) -> f64 {
        let moved = if self.frames == 0 {
            1.0
        } else {
            frame.saturating_sub(self.start) as f64 / self.frames as f64
        };
        if self.on {
            (self.level + moved).min(1.0)
        } else {
            (self.level - moved).max(0.0)
        }
    }

    /// The same out of [`Over::FULL`].
    pub fn share(&self, frame: u64) -> u32 {
        (self.level(frame) * f64::from(Over::FULL)).round() as u32
    }

    /// Moves on or off from where the layer is now. The length is the one of a whole fade.
    pub fn switch(&mut self, on: bool, frame: u64, frames: u64, fade_ms: u32) {
        *self = Self {
            on,
            level: self.level(frame),
            start: frame,
            frames,
            fade_ms: Some(fade_ms),
        };
    }

    pub fn phase(&self, frame: u64) -> CgPhase {
        let level = self.level(frame);
        match self.on {
            true if level >= 1.0 => CgPhase::On,
            true => CgPhase::FadingIn,
            false if level <= 0.0 => CgPhase::Off,
            false => CgPhase::FadingOut,
        }
    }
}
