//! When memory of the card is let go that nobody needs any more.

use std::time::Instant;

use vs_feed::CLEARED;

/// Since when nobody has taken anything. The last one who did may have been killed.
#[derive(Default)]
pub(crate) struct Idle(Option<Instant>);

impl Idle {
    /// Nobody takes anything now. Says whether that has been so for long.
    pub(crate) fn is_long(&mut self, now: Instant) -> bool {
        now.duration_since(*self.0.get_or_insert(now)) >= CLEARED
    }

    /// Somebody takes something.
    pub(crate) fn ends(&mut self) {
        self.0 = None;
    }

    /// Nobody has taken anything for very long.
    #[cfg(test)]
    pub(crate) fn over() -> Self {
        Self(Instant::now().checked_sub(CLEARED))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn it_is_long_only_when_nobody_came_meanwhile() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut idle = Idle::default();
        assert!(!idle.is_long(after(0)));
        assert!(!idle.is_long(after(4_999)));
        assert!(idle.is_long(after(5_000)));
        assert!(idle.is_long(after(5_033)));
        idle.ends();
        assert!(!idle.is_long(after(5_066)));
        assert!(!idle.is_long(after(10_065)));
        assert!(idle.is_long(after(10_066)));
    }
}
