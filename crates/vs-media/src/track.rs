//! The sound that belongs to pictures: which part of the tape it is, and when it is there.

use std::ops::Range;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rig_core::slots::{Grid, Slot, Ticks};

use crate::tape::{self, Tape};

/// Sound is on the tape no later than this after it was to be heard, unless the computer is very busy.
const SETTLED: i64 = 50_000_000;
/// How often it is looked whether it has come.
const LOOK: Duration = Duration::from_millis(5);
/// The longest wait for sound. Whoever waited longer would wait for a clock that was set.
const LONGEST: i64 = 1_000_000_000;

/// The box's clock in ns since 1970.
pub(crate) fn now_ns() -> i64 {
    i64::try_from(Ticks::now() * 100).unwrap_or(i64::MAX)
}

/// The sound of the program beside its pictures.
#[derive(Clone)]
pub(crate) struct Track {
    pub tape: Arc<Tape>,
    pub grid: Grid,
    /// How much later than it comes the sound belongs to the picture.
    pub delay_ms: i32,
}

impl Track {
    /// All of it for the picture of this slot.
    pub fn of(&self, slot: Slot) -> Vec<tape::Frame> {
        let Range { start, end } = self.places(slot);
        self.tape.read(start, (end - start) as usize)
    }

    fn places(&self, slot: Slot) -> Range<u64> {
        // The delay is taken off the places and not off the times, so that no sample comes twice or is left out.
        let delay = tape::length(self.delay());
        let start = |slot| tape::place(self.grid.start_ns(slot)).saturating_add_signed(-delay);
        start(slot)..start(slot.next())
    }

    /// Waits until the sound of the slot is on the tape, also when it comes by so many ns too late. What has not
    /// come then is silent.
    pub fn settle(&self, slot: Slot, late: i64) {
        thread::sleep(self.wait(slot, now_ns()));
        let end = self.places(slot).end;
        let is_time = || !self.wait_late(slot, now_ns(), late).is_zero();
        while !self.tape.reaches(end) && is_time() {
            thread::sleep(LOOK);
        }
    }

    /// How long the sound of the slot can still come.
    fn wait_late(&self, slot: Slot, now_ns: i64, late: i64) -> Duration {
        until_heard(self.grid.start_ns(slot.next()), self.delay(), now_ns - late)
    }

    /// How long to wait until the sound of the slot is on the tape and the slot has begun.
    pub fn wait(&self, slot: Slot, now_ns: i64) -> Duration {
        let heard = until_heard(self.grid.start_ns(slot.next()), self.delay(), now_ns);
        heard.max(until(self.grid.start_ns(slot), now_ns))
    }

    /// The last slot that has begun and whose sound is on the tape.
    pub fn newest(&self, now_ns: i64) -> Slot {
        let at = |ns: i64| self.grid.slot_at(u64::try_from(ns / 100).unwrap_or(0));
        let heard = at(now_ns - SETTLED + self.delay()).back(1);
        heard.min(at(now_ns))
    }

    fn delay(&self) -> i64 {
        i64::from(self.delay_ms) * 1_000_000
    }
}

/// How long to wait until the sound that belongs to the pictures up to the time `end` is on the tape.
fn until_heard(end: i64, delay: i64, now: i64) -> Duration {
    until(end - delay + SETTLED, now)
}

fn until(time: i64, now: i64) -> Duration {
    let wait = time.saturating_sub(now);
    match wait {
        0..=LONGEST => Duration::from_nanos(wait.unsigned_abs()),
        _ => Duration::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const SECOND: i64 = 1_000_000_000;
    const LATE: i64 = SECOND / 2;

    fn track(delay_ms: i32) -> Track {
        Track {
            tape: Arc::default(),
            grid: Grid::new(30.try_into().unwrap()),
            delay_ms,
        }
    }

    #[test]
    fn sound_gets_the_time_to_come() {
        let ms = |n: i64| n * 1_000_000;
        let wait = |end, now| until_heard(ms(end), 0, ms(now)).as_millis();
        assert_eq!(wait(1000, 1000), 50);
        assert_eq!(wait(1000, 990), 60);
        assert_eq!(wait(1000, 1049), 1);
        assert_eq!(wait(1000, 1051), 0);
        assert_eq!(wait(1900, 1000), 950);
        assert_eq!(wait(1951, 1000), 0, "a clock that was set holds up nothing");
        assert_eq!(until_heard(ms(1000), 0, i64::MAX), Duration::ZERO);
        // What belongs to a later picture is there sooner.
        let delayed = |by| until_heard(ms(1000), ms(by), ms(1000)).as_millis();
        assert_eq!([31, 60, -100].map(delayed), [19, 0, 150]);
    }

    #[test]
    fn late_sound_is_waited_for_and_lost_sound_is_not_for_long() {
        let track = track(0);
        // The newest slot has just ended, and its sound is due.
        let slot = track.newest(now_ns());
        let end = track.places(slot).end;
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                track.tape.write(end - 1, &[[0.5; 2]]);
            });
            track.settle(slot, LATE);
        });
        assert_eq!(track.of(slot).last(), Some(&[0.5; 2]));

        let slot = track.newest(now_ns());
        track.tape.write(track.places(slot).end - 1, &[[0.5; 2]]);
        let start = Instant::now();
        track.settle(slot, LATE);
        assert!(start.elapsed() < Duration::from_millis(200), "it is there");

        let lost = track.newest(now_ns() + 300_000_000);
        track.settle(lost, LATE);
        let due = track.grid.start_ns(lost.next()) + SETTLED + LATE;
        assert!(now_ns() >= due, "it was not waited for");
        let wait = |ms: i64| track.wait_late(lost, due - ms * 1_000_000, LATE);
        let wait = |ms: i64| wait(ms).as_millis();
        assert_eq!([500, 1, 0, -1].map(wait), [500, 1, 0, 0]);
    }

    #[test]
    fn a_slot_has_its_part_of_the_tape() {
        // At 48 kHz a millisecond has 48 samples, and a slot has 1600.
        let first = Slot(30 * 100);
        let place = tape::place(100 * SECOND);
        for (delay, begins) in [(0, 0), (31, -1488), (-10, 480)] {
            let track = track(delay);
            let from = place.checked_add_signed(begins).unwrap();
            let count = |n: u32| [n as f32, -(n as f32)];
            track
                .tape
                .write(from - 1, &(0..3202).map(count).collect::<Vec<_>>());
            let sound = [first, first.next()].map(|slot| track.of(slot));
            let expected = |from| (from..from + 1600).map(count).collect::<Vec<_>>();
            assert!(sound == [1, 1601].map(expected), "{delay}");
        }
    }

    #[test]
    fn the_newest_slot_is_the_last_one_that_is_due() {
        for delay in [0, 31, -100, 600] {
            let track = track(delay);
            for passed in [0, 7, 33, 34, 500, 999] {
                let now = 100 * SECOND + passed * 1_000_000;
                let newest = track.newest(now);
                let wait = |slot| track.wait(slot, now);
                assert!(track.grid.start_ns(newest) <= now, "{delay} {passed}");
                assert_eq!(wait(newest), Duration::ZERO, "{delay} {passed}");
                assert!(!wait(newest.next()).is_zero(), "{delay} {passed}");
            }
        }
    }
}
