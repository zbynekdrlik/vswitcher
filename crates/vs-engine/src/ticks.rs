use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::grid::{Grid, Slot};

/// The moment when a slot is to be served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    pub slot: Slot,
    /// Slots that passed since the last tick without one of their own.
    pub missed: u64,
}

/// Wakes its thread once for every slot of the box's clock, always as long after the start of the slot.
#[derive(Debug)]
pub struct Ticks {
    grid: Grid,
    /// After the start of the slot, in 100 ns.
    delay: u64,
    last: Option<Slot>,
}

impl Ticks {
    pub fn new(grid: Grid) -> Self {
        Self::delayed(grid, Duration::ZERO)
    }

    /// Ticks so long after the start of their slot. It may be more than one slot.
    pub fn delayed(grid: Grid, by: Duration) -> Self {
        Self {
            grid,
            delay: (by.as_nanos() / 100) as u64,
            last: None,
        }
    }

    /// The box's clock, in 100 ns since the Unix epoch.
    pub fn now() -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        // A clock before 1970 is a box without a time; the grid then runs from its start.
        since.map_or(0, |t| (t.as_nanos() / 100) as u64)
    }

    /// Sleeps until the next slot is to be served.
    pub fn wait(&mut self) -> Tick {
        let now = || Self::now().saturating_sub(self.delay);
        let tick = self.after(self.grid.slot_at(now()));
        thread::sleep(self.until(tick.slot, now()));
        self.last = Some(tick.slot);
        tick
    }

    /// Never longer than two slots: the clock may be set back at any moment, and the program must
    /// go on.
    fn until(&self, slot: Slot, now: u64) -> Duration {
        let left = self.grid.start_of(slot).saturating_sub(now);
        Duration::from_nanos(left.min(self.grid.slot_length() * 2) * 100)
    }

    /// The tick that follows when the slot `now` lasts.
    fn after(&self, now: Slot) -> Tick {
        let next = now.next();
        match self.last {
            // A sleep ended a little early, so the slot already served has not started yet.
            Some(last) if last == next => Tick {
                slot: next.next(),
                missed: 0,
            },
            Some(last) => Tick {
                slot: next,
                // Zero also when the clock was set back.
                missed: next.0.saturating_sub(last.0 + 1),
            },
            None => Tick {
                slot: next,
                missed: 0,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    fn after(last: Option<u64>, now: u64) -> (u64, u64) {
        let ticks = Ticks {
            last: last.map(Slot),
            ..Ticks::new(Grid::new(NonZeroU32::new(30).unwrap()))
        };
        let tick = ticks.after(Slot(now));
        (tick.slot.0, tick.missed)
    }

    #[test]
    fn the_next_slot_follows_the_clock() {
        assert_eq!(after(None, 100), (101, 0), "the first tick");
        assert_eq!(after(Some(100), 100), (101, 0));
        assert_eq!(after(Some(101), 100), (102, 0), "woken a little early");
        assert_eq!(after(Some(97), 100), (101, 3), "98, 99 and 100 are gone");
    }

    #[test]
    fn a_clock_set_back_does_not_stop_the_ticks() {
        assert_eq!(after(Some(100_000), 100), (101, 0));
    }

    #[test]
    fn a_sleep_ends_at_the_start_of_the_slot_or_after_two_slots() {
        let grid = Grid::new(NonZeroU32::new(30).unwrap());
        let ticks = Ticks::new(grid);
        let start = grid.start_of(Slot(30_000));
        assert_eq!(
            ticks.until(Slot(30_000), start - 7),
            Duration::from_nanos(700)
        );
        assert_eq!(ticks.until(Slot(30_000), start + 7), Duration::ZERO);
        let hour = 3600 * 10_000_000;
        assert_eq!(
            ticks.until(Slot(30_000_000), hour).as_millis(),
            66,
            "the clock was set back"
        );
    }

    #[test]
    fn the_clock_counts_in_the_unit_of_the_stamps() {
        let seconds = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let before = seconds();
        let now = Ticks::now() / 10_000_000;
        assert!((before..=seconds()).contains(&now), "{now}");
    }

    #[test]
    fn ticks_come_one_after_another_and_not_before_their_slot() {
        let grid = Grid::new(NonZeroU32::new(30).unwrap());
        // 80 ms are two slots and 13 ms.
        for delay in [0, 80] {
            let mut ticks = Ticks::delayed(grid, Duration::from_millis(delay));
            let mut last = ticks.wait();
            for _ in 0..6 {
                let tick = ticks.wait();
                // A sleep is measured by another clock, so allow it 1 ms.
                let served = grid.start_of(tick.slot) + delay * 10_000;
                assert!(Ticks::now() + 10_000 >= served);
                assert_eq!(tick.slot.0, last.slot.0 + 1 + tick.missed);
                last = tick;
            }
        }
    }
}
