//! The sound of the program for the last seconds, by its time. All recordings take it from here, so the same
//! sound belongs to the same moment in every file.

use std::sync::Mutex;

use crate::held;

/// Samples of a channel in a second.
pub const SAMPLES: u32 = 48_000;
/// How much is kept.
const LENGTH: u64 = 10 * SAMPLES as u64;

/// Left and right, between -1 and 1.
pub type Frame = [f32; 2];

/// The tape. Its places are counted in samples since 1970. A place that nobody wrote to is silent.
pub struct Tape(Mutex<Loop>);

struct Loop {
    frames: Vec<Frame>,
    /// The place after the last one that was written.
    end: u64,
}

impl Default for Tape {
    fn default() -> Self {
        Self(Mutex::new(Loop {
            frames: vec![[0.0; 2]; LENGTH as usize],
            end: 0,
        }))
    }
}

/// The place on the tape of a time in ns since 1970, the nearest one.
pub fn place(ns: i64) -> u64 {
    u64::try_from(length(ns)).unwrap_or(0)
}

/// How many places so many ns are, to the nearest one.
pub fn length(ns: i64) -> i64 {
    let samples = i128::from(ns) * i128::from(SAMPLES);
    // It is less than what it is made from.
    (samples + 500_000_000).div_euclid(1_000_000_000) as i64
}

impl Tape {
    pub fn write(&self, at: u64, frames: &[Frame]) {
        let tape = &mut *held(&self.0);
        if at.abs_diff(tape.end) >= LENGTH {
            // It is the first sound, or the one of another time. Nothing of what is there belongs to it.
            tape.frames.fill([0.0; 2]);
            tape.end = at;
        }
        for silent in tape.end..at {
            tape.frames[index(silent)] = [0.0; 2];
        }
        for (place, frame) in (at..).zip(frames) {
            tape.frames[index(place)] = *frame;
        }
        tape.end = tape.end.max(at + frames.len() as u64);
    }

    /// Whether everything before this place was written, as far as it came.
    pub(crate) fn reaches(&self, place: u64) -> bool {
        held(&self.0).end >= place
    }

    /// All that came from this place on, and the place after it. When the place is of another time, nothing did.
    pub(crate) fn since(&self, place: u64) -> (Vec<Frame>, u64) {
        let tape = held(&self.0);
        let from = match tape.end.abs_diff(place) < LENGTH {
            true => place,
            false => tape.end,
        };
        let places = from..tape.end;
        (
            places.map(|place| tape.frames[index(place)]).collect(),
            tape.end,
        )
    }

    /// The sound of so many places from this one on.
    pub fn read(&self, from: u64, count: usize) -> Vec<Frame> {
        let tape = held(&self.0);
        let is_there = tape.end.saturating_sub(LENGTH)..tape.end;
        let places = (from..).take(count);
        places
            .map(|place| match is_there.contains(&place) {
                true => tape.frames[index(place)],
                false => [0.0; 2],
            })
            .collect()
    }
}

fn index(place: u64) -> usize {
    (place % LENGTH) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 85_000_000_000_123;

    /// Frames that say which they are.
    fn count(from: u16, to: u16) -> Vec<Frame> {
        (from..to).map(|n| [f32::from(n), -f32::from(n)]).collect()
    }

    fn left(tape: &Tape, from: u64, count: usize) -> Vec<f32> {
        tape.read(from, count)
            .iter()
            .map(|frame| frame[0])
            .collect()
    }

    #[test]
    fn a_time_has_its_place() {
        assert_eq!(place(1_000_000_000), 48_000);
        // A slot of the grid begins at a whole number of 100 ns, a little too early.
        assert_eq!(place(1_800_000_000_033_333_300), 86_400_000_001_600);
        assert_eq!(place(10_416), 0);
        assert_eq!(place(10_417), 1);
        assert_eq!(place(-1_000_000_000), 0);
    }

    #[test]
    fn what_was_not_written_is_silent() {
        let tape = Tape::default();
        assert_eq!(left(&tape, NOW, 2), [0.0, 0.0], "nothing yet");
        tape.write(NOW, &count(1, 4));
        tape.write(NOW + 5, &count(6, 8));
        assert_eq!(
            left(&tape, NOW - 1, 9),
            [0.0, 1.0, 2.0, 3.0, 0.0, 0.0, 6.0, 7.0, 0.0]
        );
        assert_eq!(tape.read(NOW + 1, 1), [[2.0, -2.0]], "both sides");
        assert_eq!([7, 8].map(|n| tape.reaches(NOW + n)), [true, false]);
    }

    #[test]
    fn sound_that_comes_again_takes_the_place() {
        let tape = Tape::default();
        tape.write(NOW, &count(1, 6));
        tape.write(NOW + 1, &count(11, 13));
        assert_eq!(left(&tape, NOW, 6), [1.0, 11.0, 12.0, 4.0, 5.0, 0.0]);
    }

    #[test]
    fn it_keeps_ten_seconds() {
        let tape = Tape::default();
        tape.write(NOW, &count(1, 4));
        tape.write(NOW + LENGTH, &count(11, 13));
        assert_eq!(left(&tape, NOW, 4), [0.0, 0.0, 3.0, 0.0]);
        assert_eq!(left(&tape, NOW + LENGTH, 3), [11.0, 12.0, 0.0]);
        // The gap goes over the end of the loop and must not bring anything old back.
        tape.write(NOW + LENGTH + 100, &count(21, 22));
        assert_eq!(left(&tape, NOW + LENGTH + 2, 2), [0.0, 0.0]);
    }

    #[test]
    fn whoever_listens_gets_every_sample_once() {
        let tape = Tape::default();
        assert_eq!(tape.since(0), (vec![], 0));
        tape.write(NOW, &count(1, 4));
        assert_eq!(tape.since(0), (vec![], NOW + 3), "it begins now");
        assert_eq!(tape.since(NOW + 1), (count(2, 4), NOW + 3));
        assert_eq!(tape.since(NOW + 3), (vec![], NOW + 3));
        // It was ahead of a clock that was set back a little.
        assert_eq!(tape.since(NOW + 9), (vec![], NOW + 3));
        tape.write(NOW + LENGTH, &count(7, 8));
        assert_eq!(tape.since(NOW + 1), (vec![], NOW + LENGTH + 1));
        let (kept, _) = tape.since(NOW + 2);
        assert_eq!(kept.len() as u64, LENGTH - 1);
        assert_eq!([kept[0][0], kept[kept.len() - 1][0]], [3.0, 7.0]);
    }

    #[test]
    fn a_clock_that_was_set_begins_a_new_tape() {
        for other in [NOW + 3 * LENGTH, NOW - 3 * LENGTH] {
            let tape = Tape::default();
            tape.write(NOW, &count(1, 4));
            tape.write(other + 1, &count(11, 13));
            assert_eq!(left(&tape, other, 4), [0.0, 11.0, 12.0, 0.0]);
            assert_eq!(left(&tape, NOW, 3), [0.0; 3]);
        }
    }
}
