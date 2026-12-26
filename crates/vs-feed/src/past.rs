//! When memory of the card is let go that another program gave.

use std::time::{Duration, Instant};

/// NVIDIA's driver needs about 0.2 s to clear away after a program that was killed. Whoever lets go of memory of the
/// card meanwhile waits for that, and everybody who uses the same device with it (#46, #67).
pub const CLEARED: Duration = Duration::from_secs(5);

/// What came from programs that went.
pub(crate) struct Past<T>(Vec<(Instant, T)>);

impl<T> Default for Past<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Past<T> {
    /// The one that gave it went now.
    pub(crate) fn keep(&mut self, what: T, now: Instant) {
        self.0.push((now, what));
        self.0.clear();
    }

    /// Lets go of what may go by now.
    pub(crate) fn let_go(&mut self, now: Instant) {
        self.0
            .retain(|(since, _)| now.duration_since(*since) < CLEARED);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn what_a_killed_program_gave_is_let_go_only_when_the_driver_has_cleared_away() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let [first, second] = [Rc::new(()), Rc::new(())];
        let there = || {
            [
                Rc::strong_count(&first) == 2,
                Rc::strong_count(&second) == 2,
            ]
        };
        let mut past = Past::default();
        past.keep(Rc::clone(&first), after(0));
        past.let_go(after(200));
        // It came back and went again.
        past.keep(Rc::clone(&second), after(2_000));
        past.let_go(after(4_999));
        assert_eq!(there(), [true, true]);
        past.let_go(after(5_000));
        assert_eq!(there(), [false, true]);
        past.let_go(after(6_999));
        assert_eq!(there(), [false, true]);
        past.let_go(after(7_000));
        assert_eq!(there(), [false, false]);
    }
}
