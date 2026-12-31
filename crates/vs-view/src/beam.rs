//! When the window gives a picture away, for a panel that another card drives than the one that draws.
//!
//! Nothing between the two cards waits for such a panel (vswitcher#142): a picture that comes while the panel is
//! being sent one is torn, new above and old below. So it has to come while nothing of it is sent.

use std::time::{Duration, Instant};

/// With less than this to spare, a picture may come too late for a blank. They are not all ready equally soon.
const SPARE: Duration = Duration::from_millis(4);

/// The time of a panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Blank {
    /// When a vertical blank of it began that is over: since then nothing of the picture before is sent.
    pub(crate) began: Instant,
    /// From one to the next.
    pub(crate) period: Duration,
}

/// Picks the moment for each picture.
pub(crate) struct Beam {
    /// How long a picture is on its way from the window to the memory that the panel is sent from.
    way: Duration,
    /// The picture before: its slot in nanoseconds, and when it reaches the panel.
    before: Option<(i64, Instant)>,
}

impl Beam {
    pub(crate) fn new(way: Duration) -> Self {
        Self { way, before: None }
    }

    /// When the picture of this slot has to go, which is ready now.
    pub(crate) fn goes(&mut self, _grid_ns: i64, now: Instant, _panel: Blank) -> Instant {
        now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY: Duration = Duration::from_millis(6);
    /// A panel of 1000 refreshes in 10 seconds, so that the numbers are round.
    const PERIOD: Duration = Duration::from_millis(10);
    const SLOT_NS: i64 = 20_000_000;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// How long after `began` each picture reaches the panel, when they are ready at these times after it.
    fn arrive(ready: &[(i64, u64)]) -> Vec<u64> {
        let began = Instant::now();
        let mut beam = Beam::new(WAY);
        let period = PERIOD;
        let goes = ready.iter().map(|(slot, ready)| {
            let now = began + ms(*ready);
            let goes = beam.goes(slot * SLOT_NS, now, Blank { began, period });
            assert!(goes >= now, "it is not there yet");
            (goes + WAY).duration_since(began).as_millis() as u64
        });
        goes.collect()
    }

    #[test]
    fn a_picture_reaches_the_panel_when_a_blank_begins() {
        assert_eq!(arrive(&[(0, 0)]), [10]);
        assert_eq!(arrive(&[(0, 3)]), [10]);
        // It just makes it.
        assert_eq!(arrive(&[(0, 4)]), [10]);
        assert_eq!(arrive(&[(0, 5)]), [20]);
        // The panel was asked long ago.
        assert_eq!(arrive(&[(0, 12_345)]), [12_360]);
    }

    /// The panel and the program have clocks of their own, so for a while in each round the pictures are ready just
    /// when they still reach a blank or not.
    #[test]
    fn pictures_that_are_ready_now_sooner_and_now_later_come_evenly() {
        // One missed the blank at 10. The next ones could just reach those at 30 and 50, but would come unevenly.
        assert_eq!(
            arrive(&[(0, 5), (1, 23), (2, 41), (3, 65)]),
            [20, 40, 60, 80]
        );
        // With 4 ms to spare it is worth it, and from then on nobody waits longer.
        assert_eq!(arrive(&[(0, 5), (1, 20), (2, 43)]), [20, 30, 50]);
        // Without one before that waited longer, nothing is lost.
        assert_eq!(arrive(&[(0, 3), (1, 23), (2, 43)]), [10, 30, 50]);
    }

    #[test]
    fn a_picture_long_after_the_last_one_starts_anew() {
        // A second between them, in which the view was away.
        assert_eq!(arrive(&[(0, 5), (50, 1003)]), [20, 1010]);
        // The clock of the slots was set back.
        assert_eq!(arrive(&[(9, 5), (0, 23)]), [20, 30]);
    }
}
