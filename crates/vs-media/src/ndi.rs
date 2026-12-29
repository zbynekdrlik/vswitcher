//! The outputs over NDI: what vswitcher wants of them, what they show and hear, and how it goes with them. The outputs
//! themselves are `ndi-output` of vstack.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

use dlink::tape::Tape;
use ndi_output::{How, Network, Pictures, Sound, Source, Told, Wanted};
use rig_core::slots::{Grid, Slot};
use vs_api::{NdiTold, Signal, SourceId, State};

use crate::track::Track;

/// The outputs that every strih has, in the order of the ports on which receivers know them.
const KNOWN: [&str; 5] = ["program", "crew", "multiview", "grading", "preview"];
/// So many ns the sound may come too late. It has its time with it, so a receiver knows where it belongs.
const LATE: i64 = 200_000_000;

/// Gives the pictures that go out.
pub trait Feeds: Send + Sync {
    /// The pictures of a source or a view from now on, by the names that an output can have.
    fn feed(&self, show: &SourceId) -> anyhow::Result<Box<dyn Pictures>>;
}

/// What the outputs show, and the sound of the program.
struct Studio {
    feeds: Arc<dyn Feeds>,
    heard: Heard,
}

impl Source for Studio {
    fn pictures(&self, show: &str) -> anyhow::Result<Box<dyn Pictures>> {
        self.feeds.feed(&show.into())
    }

    fn sound(&self, show: &str) -> Option<Box<dyn Sound>> {
        (show == SourceId::PROGRAM).then(|| Box::new(self.heard.clone()) as Box<dyn Sound>)
    }
}

/// The sound of the program for the outputs.
#[derive(Clone)]
struct Heard {
    tape: Arc<Tape>,
    grid: Grid,
    /// How much later than it comes the sound belongs to the picture. It changes while the sound goes out.
    delay_ms: Arc<AtomicI32>,
}

impl Heard {
    fn track(&self) -> Track {
        Track {
            tape: Arc::clone(&self.tape),
            grid: self.grid,
            delay_ms: self.delay_ms.load(Ordering::Relaxed),
        }
    }
}

impl Sound for Heard {
    fn due_ns(&self, slot: Slot) -> i64 {
        self.track().due_ns(slot)
    }

    fn of(&mut self, slot: Slot) -> anyhow::Result<Vec<[f32; 2]>> {
        let track = self.track();
        track.settle(slot, LATE);
        Ok(track.of(slot))
    }
}

/// All outputs that vswitcher has.
pub(crate) struct Outputs {
    outputs: ndi_output::Outputs,
    delay_ms: Arc<AtomicI32>,
}

impl Outputs {
    pub fn new(
        feeds: Arc<dyn Feeds>,
        network: Arc<dyn Network>,
        tape: Arc<Tape>,
        rate: NonZeroU32,
    ) -> Self {
        let delay_ms = Arc::<AtomicI32>::default();
        let heard = Heard {
            tape,
            grid: Grid::new(rate),
            delay_ms: Arc::clone(&delay_ms),
        };
        let studio = Arc::new(Studio { feeds, heard });
        Self {
            outputs: ndi_output::Outputs::new(studio, network, rate, &KNOWN),
            delay_ms,
        }
    }

    /// Takes over what vswitcher wants.
    pub fn follow(&mut self, state: &State) {
        self.delay_ms.store(state.sound.delay_ms, Ordering::Relaxed);
        let wanted = state.ndi.iter().map(|(id, output)| {
            let mut sources = state.sources.iter();
            let source = sources.find(|source| source.id == output.show);
            let wanted = Wanted {
                name: output.name.clone(),
                show: output.show.to_string(),
                on: output.on,
                may_be_dark: source.is_some_and(|source| source.signal == Signal::Off),
            };
            (id.clone(), wanted)
        });
        self.outputs.follow(&wanted.collect());
    }

    /// How it goes with those that are on.
    pub fn report(&mut self) -> BTreeMap<String, NdiTold> {
        let told = self.outputs.report().into_iter();
        told.map(|(id, told)| (id, to_tell(&told))).collect()
    }

    /// Begins to end all of them.
    pub fn stop(&mut self) {
        self.outputs.stop();
    }

    /// Waits until all of them are gone from the network, at most `until` then.
    pub fn end(self, until: Instant) {
        self.outputs.end(until);
    }
}

/// Why one is lost is in the log.
fn to_tell(told: &Told) -> NdiTold {
    let signal = match told.how {
        How::Well => Signal::Ok,
        How::Lost(_) | How::Still => Signal::Lost,
    };
    NdiTold {
        signal,
        receivers: told.receivers,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::thread;
    use std::time::Duration;

    use super::*;
    use crate::track::now_ns;

    #[test]
    fn an_output_that_stands_still_is_as_lost_as_one_that_failed() {
        let tell = |how| to_tell(&Told { receivers: 2, how });
        let told = |signal| NdiTold {
            signal,
            receivers: 2,
        };
        assert_eq!(tell(How::Well), told(Signal::Ok));
        assert_eq!(tell(How::Lost("no picture".into())), told(Signal::Lost));
        assert_eq!(tell(How::Still), told(Signal::Lost));
    }

    fn heard() -> Heard {
        Heard {
            tape: Arc::default(),
            grid: Grid::new(30.try_into().unwrap()),
            delay_ms: Arc::default(),
        }
    }

    #[test]
    fn sound_is_awaited_by_the_delay_that_is_set_now() {
        let heard = heard();
        let slot = Slot(30 * 100);
        let end = heard.grid.start_ns(slot.next());
        for (delay, after) in [(0, 50), (64, -14), (-100, 150)] {
            heard.delay_ms.store(delay, Ordering::Relaxed);
            assert_eq!(heard.due_ns(slot) - end, after * 1_000_000, "{delay}");
        }
    }

    /// On a busy computer the tape is filled later than usual.
    #[test]
    fn sound_that_comes_late_goes_out_whole() {
        let mut heard = heard();
        let place = || dlink::tape::place(now_ns() - 100_000_000);
        let tape = Arc::clone(&heard.tape);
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
            let mut slot = heard.grid.slot_at(rig_core::slots::Ticks::now());
            let mut whole = 0;
            for _ in 0..20 {
                let left = heard.due_ns(slot) - now_ns();
                thread::sleep(Duration::from_nanos(left.max(0) as u64));
                let sound = heard.of(slot).unwrap();
                whole += usize::from(sound.len() == 1600 && sound.iter().all(|it| *it == [0.5; 2]));
                slot = slot.next();
            }
            is_over.store(true, Ordering::Relaxed);
            assert_eq!(whole, 20);
        });
    }
}
