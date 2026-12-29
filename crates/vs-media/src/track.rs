//! The sound that belongs to pictures: which part of the tape it is, and when it is there.

use std::ops::Range;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use dlink::tape::{self, Tape};
use rig_core::slots::{Grid, Slot, Ticks};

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
        let (due, end) = (self.due_ns(slot), self.places(slot).end);
        thread::sleep(until(due, now_ns()));
        while !self.tape.reaches(end) && !until(due + late, now_ns()).is_zero() {
            thread::sleep(LOOK);
        }
    }

    /// When the sound of the slot is on the tape, in ns since 1970.
    pub fn due_ns(&self, slot: Slot) -> i64 {
        self.grid.start_ns(slot.next()) - self.delay() + SETTLED
    }

    fn delay(&self) -> i64 {
        i64::from(self.delay_ms) * 1_000_000
    }
}

/// How long it is until then.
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
        let slot = Slot(30 * 100);
        let end = track(0).grid.start_ns(slot.next());
        let after = |delay_ms| (track(delay_ms).due_ns(slot) - end) / 1_000_000;
        // What belongs to a later picture is there sooner.
        assert_eq!([0, 31, 60, -100].map(after), [50, 19, -10, 150]);

        let ms = |n: i64| n * 1_000_000;
        let wait = |time, now| until(ms(time), ms(now)).as_millis();
        assert_eq!(wait(1050, 990), 60);
        assert_eq!(wait(1050, 1049), 1);
        assert_eq!(wait(1050, 1051), 0);
        assert_eq!(wait(2000, 1000), 1000);
        assert_eq!(wait(2001, 1000), 0, "a clock that was set holds up nothing");
        assert_eq!(until(ms(1000), i64::MAX), Duration::ZERO);
    }

    #[test]
    fn late_sound_is_waited_for_and_lost_sound_is_not_for_long() {
        let track = track(0);
        let slot_of = |ns: i64| track.grid.slot_at((ns / 100) as u64);
        // The last one whose sound is due.
        let slot = slot_of(now_ns() - SETTLED).back(1);
        let end = track.places(slot).end;
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                track.tape.write(end - 1, &[[0.5; 2]]);
            });
            track.settle(slot, LATE);
        });
        assert_eq!(track.of(slot).last(), Some(&[0.5; 2]));

        let slot = slot_of(now_ns() - SETTLED).back(1);
        track.tape.write(track.places(slot).end - 1, &[[0.5; 2]]);
        let start = Instant::now();
        track.settle(slot, LATE);
        assert!(start.elapsed() < Duration::from_millis(200), "it is there");

        let lost = slot_of(now_ns() + 250_000_000);
        track.settle(lost, LATE);
        let late = now_ns() - track.due_ns(lost);
        assert!(late >= LATE, "it was not waited for");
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
}
