//! A sound that says of each sample which one it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rig_core::slots::Ticks;
use vs_media::{Tape, place};

/// The loudest value of a sample.
const LOUDEST: f32 = 8_388_607.0;

/// The sample that is at a place of the tape, as whole steps of 24 bits.
pub fn sample(place: u64) -> i32 {
    (place % 1_000_000) as i32
}

/// The same as it is on the tape.
pub fn value(place: u64) -> f32 {
    sample(place) as f32 / LOUDEST
}

/// Writes it to the tape `every` so often while time goes on, until it `ends`.
pub fn hum(ends: &Arc<AtomicBool>, every: Duration) -> Arc<Tape> {
    play(ends, every, |at| [value(at), -value(at)])
}

/// The same with another sound: `left_and_right` are the samples at a place of the tape.
pub fn play(
    ends: &Arc<AtomicBool>,
    every: Duration,
    left_and_right: fn(u64) -> [f32; 2],
) -> Arc<Tape> {
    let tape = Arc::new(Tape::default());
    thread::spawn({
        let (tape, ends) = (Arc::clone(&tape), Arc::clone(ends));
        move || {
            let now = || place((Ticks::now() * 100) as i64);
            // It was there for a second already.
            let mut at = now() - 48_000;
            while !ends.load(Ordering::Relaxed) {
                let to = now();
                let sound: Vec<_> = (at..to).map(left_and_right).collect();
                tape.write(at, &sound);
                at = to;
                thread::sleep(every);
            }
        }
    });
    tape
}
