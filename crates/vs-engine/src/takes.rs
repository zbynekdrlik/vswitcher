//! The pictures for the recorder: the program and single cameras, every slot of them. The views leave out what
//! comes too fast; here a slot waits for its turn instead.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_gpu::{Colours, Error, Plan};

use crate::gallery::{Moment, is_ahead};
use crate::mixing::Shelf;
use crate::stand::{Goods, Sharing, Stand};

/// The slots that can wait. It is for a card that has a lot to do at once, and what does not fit is left out.
pub(crate) const WAITING: usize = 3;
/// The pictures that can be on the card at once.
pub(crate) const PLACES: usize = 4;
/// How long the card may take for one. This is for a card that hangs.
const PATIENCE: Duration = Duration::from_secs(1);
/// The time after a failure before it is tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// Gives the recorder its pictures on a thread of its own, so that the program never waits for it.
pub(crate) struct Takes {
    cuts: Option<SyncSender<Cut>>,
    thread: Option<JoinHandle<()>>,
    left_out: u64,
}

/// All that is taken of a slot.
struct Cut {
    grid_ns: i64,
    has_card: bool,
    /// By the names under which the recorder finds them.
    plans: Vec<(String, Plan)>,
}

impl Cut {
    fn of(moment: &Moment) -> Self {
        let program = (vs_feed::take("program"), moment.program.clone());
        let recordings = moment.state.camera_recordings.keys();
        // A camera is recorded as it is, without what lies over the program.
        let cameras = recordings.filter_map(|id| {
            let mut cameras = moment.shown.cameras.iter();
            let came = cameras.find(|came| came.source == *id)?;
            let plan = Plan::cut(came.picture.clone()?);
            Some((vs_feed::take(id.as_str()), plan))
        });
        Self {
            grid_ns: moment.grid_ns,
            has_card: moment.has_card,
            plans: [program].into_iter().chain(cameras).collect(),
        }
    }
}

impl Takes {
    pub(crate) fn start(shelf: Shelf, sharing: Option<Sharing>) -> std::io::Result<Self> {
        let (cuts, waiting) = sync_channel(WAITING);
        let taking = Taking {
            shelf,
            stand: Stand::new(sharing, Colours::Cameras),
            open: None,
            rest: None,
        };
        let thread = thread::Builder::new()
            .name("takes".into())
            .spawn(move || taking.run(&waiting))?;
        Ok(Self {
            cuts: Some(cuts),
            thread: Some(thread),
            left_out: 0,
        })
    }

    /// Hands over a slot whose program is finished. Never waits.
    pub(crate) fn add(&mut self, moment: &Moment) {
        let cuts = self.cuts.as_ref();
        let sent = cuts.is_some_and(|to| to.try_send(Cut::of(moment)).is_ok());
        self.left_out += u64::from(!sent);
    }

    /// The slots since the start that the recorder did not get, because too many waited.
    pub(crate) fn left_out(&self) -> u64 {
        self.left_out
    }
}

impl Drop for Takes {
    fn drop(&mut self) {
        self.cuts = None;
        if let Some(thread) = self.thread.take() {
            // A panic of the thread is already in the log.
            let _ = thread.join();
        }
    }
}

/// The thread.
struct Taking {
    shelf: Shelf,
    /// What is offered, by its place among the plans of a slot.
    stand: Stand<usize>,
    open: Option<vs_gpu::Takes>,
    /// Until when nothing is tried after a failure.
    rest: Option<Instant>,
}

impl Taking {
    fn run(mut self, cuts: &Receiver<Cut>) {
        while let Ok(cut) = cuts.recv() {
            // The panic itself is in the log already. What it may have left half done goes with `open`.
            match catch_unwind(AssertUnwindSafe(|| self.take(&cut))) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => self.give_up(&e.to_string()),
                Err(_) => self.give_up("it broke"),
            }
        }
    }

    fn take(&mut self, cut: &Cut) -> Result<(), Error> {
        if !cut.has_card {
            self.open = None;
            self.stand.clear();
            return Ok(());
        }
        let inputs = self.shelf.now();
        let goods = cut.plans.iter().enumerate();
        let goods = goods.map(|(number, (name, plan))| Goods {
            name: name.clone(),
            what: number,
            size: plan.first.picture.size(),
        });
        self.stand.set_up(&inputs, &goods.collect::<Vec<_>>());
        let mut taken = self.stand.taken().peekable();
        if taken.peek().is_none() {
            self.open = None;
            return Ok(());
        }
        if self.rest.is_some_and(is_ahead) {
            return Ok(());
        }
        let takes = match self.open.take() {
            Some(open) if open.are_of(&inputs) => self.open.insert(open),
            _ => self.open.insert(inputs.takes(PLACES)?),
        };
        for (number, offer) in taken {
            let plan = inputs.with_own(&cut.plans[number].1)?;
            takes.make(plan, offer, cut.grid_ns, PATIENCE)?;
        }
        if self.rest.take().is_some() {
            info!("the recorder gets its pictures again");
        }
        Ok(())
    }

    fn give_up(&mut self, why: &str) {
        warn!("the recorder gets no pictures: {why}");
        self.open = None;
        self.rest = Some(Instant::now() + AGAIN);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use vs_api::{Recording, Signal, SourceId, State};
    use vs_core::Switcher;
    use vs_gpu::{Choice, Inputs, Kept, Setup, Share, Size};

    use super::*;
    use crate::Mixing;
    use crate::program::{Came, Shown};

    const SIZE: Size = Size {
        width: 16,
        height: 8,
    };

    fn grey(inputs: &Inputs, level: u8) -> Kept {
        inputs
            .keep(&SIZE.split(&[level; 16 * 8 * 2]).unwrap())
            .unwrap()
    }

    fn state(recorded: &[&str]) -> State {
        let state = Switcher::new(vs_desk::strih("test", "0")).unwrap().state();
        let one = |id: &&str| (SourceId::from(*id), Recording::default());
        State {
            camera_recordings: recorded.iter().map(one).collect::<BTreeMap<_, _>>(),
            ..state
        }
    }

    fn moment(inputs: &Inputs, state: State) -> Moment {
        let came = |source: &str, picture| Came {
            source: source.into(),
            picture,
            signal: Signal::Ok,
        };
        Moment {
            frame: 1,
            grid_ns: 7,
            state: Arc::new(state),
            program: Plan::fade(grey(inputs, 1), grey(inputs, 2), Share::of(1, 2)),
            black: grey(inputs, 16),
            shown: Shown {
                cameras: vec![
                    came("cam1", Some(grey(inputs, 1))),
                    came("cam2", Some(grey(inputs, 2))),
                    came("cam3", None),
                ],
                layers: Vec::new(),
            },
            has_card: true,
        }
    }

    #[test]
    fn the_program_and_the_wanted_cameras_are_taken() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let taken = |recorded: &[&str]| {
            let cut = Cut::of(&moment(&inputs, state(recorded)));
            assert_eq!((cut.grid_ns, cut.has_card), (7, true));
            let told = |(name, plan): &(String, Plan)| {
                let level = plan.first.picture.picture().y[0];
                (name.clone(), level, plan.fade.is_some())
            };
            cut.plans.iter().map(told).collect::<Vec<_>>()
        };
        let program = || ("vswitcher/record-program".to_string(), 1, true);
        assert_eq!(taken(&[]), [program()]);
        // The third camera has no picture, and nobody knows the last one.
        let camera = ("vswitcher/record-cam2".to_string(), 2, false);
        assert_eq!(taken(&["cam2", "cam3", "cam9"]), [program(), camera]);
    }

    #[test]
    fn a_slot_waits_and_too_many_are_left_out() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let (cuts, waiting) = sync_channel(WAITING);
        let mut takes = Takes {
            cuts: Some(cuts),
            thread: None,
            left_out: 0,
        };
        let moment = moment(&inputs, state(&[]));
        for _ in 0..WAITING {
            takes.add(&moment);
        }
        assert_eq!(takes.left_out(), 0);
        takes.add(&moment);
        assert_eq!(takes.left_out(), 1);
        waiting.recv().unwrap();
        takes.add(&moment);
        assert_eq!(takes.left_out(), 1);
    }

    #[test]
    fn it_ends_only_after_its_thread() {
        let (cuts, waiting) = sync_channel::<Cut>(WAITING);
        let over = Arc::new(AtomicBool::new(false));
        let thread = thread::spawn({
            let over = Arc::clone(&over);
            move || {
                assert!(waiting.recv().is_err());
                thread::sleep(Duration::from_millis(50));
                over.store(true, Ordering::Relaxed);
            }
        });
        drop(Takes {
            cuts: Some(cuts),
            thread: Some(thread),
            left_out: 0,
        });
        assert!(over.load(Ordering::Relaxed));
    }

    #[test]
    fn a_card_that_shares_nothing_does_not_stop_it() {
        let setup = Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 10,
            layers: 0,
            slots: 1,
        };
        let long = Duration::from_secs(20);
        let mixing = Mixing::start(setup, long, long).unwrap();
        let nowhere = Some(Sharing::under("/nowhere"));
        let mut takes = Takes::start(mixing.shelf(), nowhere).unwrap();
        let mut moment = moment(&mixing.shelf().now(), state(&["cam1"]));
        // More than can wait, so the thread has to take them.
        for has_card in [true, false, true, true, false, true] {
            moment.has_card = has_card;
            let end = Instant::now() + long / 2;
            loop {
                let before = takes.left_out();
                takes.add(&moment);
                if takes.left_out() == before {
                    break;
                }
                assert!(Instant::now() < end, "nobody takes them");
                thread::sleep(Duration::from_millis(5));
            }
        }
        let thread = takes.thread.take().unwrap();
        takes.cuts = None;
        thread.join().expect("the thread goes on");
    }
}
