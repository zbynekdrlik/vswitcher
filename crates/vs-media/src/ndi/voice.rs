//! The sound of an output. It has a thread of its own: a picture can take long, and the sound must not wait.

use std::ops::Range;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dlink::tape::Frame;
use rig_core::slots::Slot;
use tracing::warn;

use super::SoundSender;
use crate::track::{Track, now_ns};

/// The shortest wait. A clock that was set says nothing of how long to wait.
const SHORT: Duration = Duration::from_millis(1);
/// So many ns the sound may come too late. It has its time with it, so a receiver knows where it belongs.
const LATE: i64 = 200_000_000;

/// It ends when it is dropped.
pub(super) struct Voice {
    /// Another delay in ms.
    delays: Option<Sender<i32>>,
    thread: Option<JoinHandle<()>>,
}

impl Voice {
    /// Sends the sound of the track from now on, slot after slot.
    pub fn start(name: &str, track: Track, sender: Box<dyn SoundSender>) -> std::io::Result<Self> {
        let (delays, waiting) = channel();
        let name = name.to_owned();
        let thread = thread::Builder::new()
            .name("ndi-sound".into())
            .spawn(move || {
                if let Err(why) = speak(track, sender, &waiting) {
                    warn!("the sound of {name} does not go out over NDI: {why:#}");
                }
            })?;
        Ok(Self {
            delays: Some(delays),
            thread: Some(thread),
        })
    }

    pub fn delay(&self, ms: i32) {
        // When it has ended, the output sees it.
        let _ = self.delays.as_ref().map(|to| to.send(ms));
    }

    /// Whether it ended by itself. The log says why.
    pub fn has_ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.delays = None;
        if let Some(thread) = self.thread.take() {
            // A panic is in the log already.
            let _ = thread.join();
        }
    }
}

fn speak(
    mut track: Track,
    mut sender: Box<dyn SoundSender>,
    delays: &Receiver<i32>,
) -> anyhow::Result<()> {
    let mut next = None;
    loop {
        let due = due(next, track.newest(now_ns()), track.grid.rate());
        for slot in due.clone().map(Slot) {
            track.settle(slot, LATE);
            sender.sound(track.grid.start_ns(slot), &planes(&track.of(slot)))?;
        }
        let following = Slot(due.end);
        next = Some(following);
        let wait = track.wait(following, now_ns()).max(SHORT);
        match delays.recv_timeout(wait) {
            Ok(ms) => track.delay_ms = ms,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// The slots whose sound is to be sent, from the `next` one to the `newest`. There is none while the `next` one
/// is still to come, as after a change of the delay. When the two are more than `most` slots from each other, the
/// computer was held up or its clock was set, and it begins anew with the newest.
fn due(next: Option<Slot>, newest: Slot, most: u64) -> Range<u64> {
    let near = |next: &Slot| next.0.abs_diff(newest.0) <= most;
    let next = next.filter(near).unwrap_or(newest).0;
    next..next.max(newest.0 + 1)
}

/// All of the left side, and then all of the right one.
fn planes(frames: &[Frame]) -> Vec<f32> {
    let side = |n: usize| frames.iter().map(move |frame| frame[n]);
    side(0).chain(side(1)).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rig_core::slots::Grid;

    use super::*;

    #[test]
    fn sound_goes_slot_after_slot_and_never_from_long_ago() {
        let due = |next: Option<u64>, newest| due(next.map(Slot), Slot(newest), 30);
        assert_eq!(due(None, 100), 100..101);
        assert_eq!(due(Some(100), 100), 100..101);
        assert_eq!(due(Some(98), 100), 98..101);
        assert_eq!(due(Some(101), 100), 101..101, "not twice");
        assert_eq!(due(Some(130), 100), 130..130, "it comes later");
        assert_eq!(due(Some(131), 100), 100..101, "the clock was set back");
        assert_eq!(due(Some(70), 100), 70..101);
        assert_eq!(due(Some(69), 100), 100..101, "it was held up");
    }

    /// The network, slow with every sound.
    struct Slow(Sender<()>, Arc<AtomicBool>);

    impl SoundSender for Slow {
        fn sound(&mut self, _: i64, _: &[f32]) -> anyhow::Result<()> {
            self.0.send(())?;
            thread::sleep(Duration::from_millis(100));
            Ok(())
        }
    }

    impl Drop for Slow {
        fn drop(&mut self) {
            self.1.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn its_end_waits_for_the_sound_that_goes_out() {
        let track = Track {
            tape: Arc::default(),
            grid: Grid::new(30.try_into().unwrap()),
            delay_ms: 0,
        };
        let (began, begins) = channel();
        let is_gone = Arc::new(AtomicBool::new(false));
        let slow = Slow(began, Arc::clone(&is_gone));
        let voice = Voice::start("a name", track, Box::new(slow)).unwrap();
        begins.recv().unwrap();
        assert!(!voice.has_ended());
        drop(voice);
        assert!(is_gone.load(Ordering::Relaxed));
    }

    /// The network, which only listens.
    struct Listens(Sender<Vec<f32>>);

    impl SoundSender for Listens {
        fn sound(&mut self, _: i64, sound: &[f32]) -> anyhow::Result<()> {
            Ok(self.0.send(sound.into())?)
        }
    }

    #[test]
    fn sound_that_comes_late_on_a_busy_computer_goes_out_whole() {
        let track = Track {
            tape: Arc::default(),
            grid: Grid::new(30.try_into().unwrap()),
            delay_ms: 0,
        };
        let place = || dlink::tape::place(now_ns() - 100_000_000);
        let (heard, sounds) = channel();
        let tape = Arc::clone(&track.tape);
        let is_over = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut next = place() - 48_000;
                while !is_over.load(Ordering::Relaxed) {
                    let until = place();
                    tape.write(next, &vec![[0.5; 2]; (until - next) as usize]);
                    next = until;
                    thread::sleep(Duration::from_millis(5));
                }
            });
            let voice = Voice::start("a name", track, Box::new(Listens(heard))).unwrap();
            let is_whole = |sound: &Vec<f32>| sound.iter().all(|it| *it == 0.5);
            let whole = sounds.iter().take(20).filter(is_whole).count();
            is_over.store(true, Ordering::Relaxed);
            drop(voice);
            assert_eq!(whole, 20);
        });
    }

    #[test]
    fn the_sides_of_the_sound_follow_each_other() {
        assert_eq!(planes(&[[1.0, -1.0], [2.0, -2.0]]), [1.0, 2.0, -1.0, -2.0]);
    }
}
