//! The pictures for the recorder, for the outputs over NDI and for the pages that show one camera: the program and
//! single sources, every slot of them.
//! The views leave out what comes too fast; here a slot waits for its turn instead.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{SourceId, ViewId};
use vs_gpu::{Colours, Error, Plan};

use crate::gallery::is_ahead;
use crate::idle::Idle;
use crate::mixing::Shelf;
use crate::moment::Moment;
use crate::stand::{Goods, Sharing, Stand};

/// The slots that can wait. It is for a card that has a lot to do at once, and what does not fit is left out.
pub(crate) const WAITING: usize = 3;
/// The pictures that can be on the card at once.
pub(crate) const PLACES: usize = 4;
/// How long the card may take for one. This is for a card that hangs.
const PATIENCE: Duration = Duration::from_secs(1);
/// The time after a failure before it is tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// Gives every picture to those who need them on a thread of its own, so that the program never waits for it.
pub(crate) struct Takes {
    cuts: Option<SyncSender<Cut>>,
    thread: Option<JoinHandle<()>>,
    left_out: u64,
    taken: Taken,
}

/// The names of what other programs take now.
type Taken = Arc<Mutex<BTreeSet<String>>>;

/// All that is taken of a slot.
struct Cut {
    grid_ns: i64,
    has_card: bool,
    /// By the names under which others find them.
    plans: Vec<(String, Plan)>,
}

impl Cut {
    fn of(moment: &Moment) -> Self {
        // The recorder and the page tell when a camera has no picture, so nothing takes its place. The last picture of
        // one that does not come any more is only for a recording, and never for people who take it for a live one.
        let recorded = moment.state.camera_recordings.keys();
        let live = moment.shown.cameras.iter().filter(|came| came.is_live());
        let alone = recorded.chain(live.map(|came| &came.source));
        let alone =
            alone.filter_map(|id| Some((vs_feed::recorded(id.as_str()), moment.camera(id)?)));
        // The views are there for all who want them.
        let outputs = moment.state.ndi.values().filter(|output| output.on);
        let shown = outputs.map(|output| &output.show);
        let shown = shown.filter(|id| ViewId::named(id.as_str()).is_none());
        let black = || Plan::cut(moment.black.clone());
        let shown = shown.map(|id| {
            let picture = moment.picture(id);
            (vs_feed::take(id.as_str()), picture.unwrap_or_else(black))
        });
        let program = (vs_feed::take(SourceId::PROGRAM), moment.program.clone());
        // Two outputs can show the same.
        let plans: BTreeMap<_, _> = [program].into_iter().chain(shown).chain(alone).collect();
        Self {
            grid_ns: moment.grid_ns,
            has_card: moment.has_card,
            plans: plans.into_iter().collect(),
        }
    }
}

impl Takes {
    pub(crate) fn start(shelf: Shelf, sharing: Option<Sharing>) -> std::io::Result<Self> {
        let (cuts, waiting) = sync_channel(WAITING);
        let taken = Taken::default();
        let taking = Taking {
            taken: Arc::clone(&taken),
            shelf,
            stand: Stand::new(sharing, Colours::Cameras),
            open: None,
            idle: Idle::default(),
            rest: None,
        };
        let thread = thread::Builder::new()
            .name("takes".into())
            .spawn(move || taking.run(&waiting))?;
        Ok(Self {
            cuts: Some(cuts),
            thread: Some(thread),
            left_out: 0,
            taken,
        })
    }

    /// Hands over a slot whose program is finished. Never waits.
    pub(crate) fn add(&mut self, moment: &Moment) {
        let cuts = self.cuts.as_ref();
        let sent = cuts.is_some_and(|to| to.try_send(Cut::of(moment)).is_ok());
        self.left_out += u64::from(!sent);
    }

    /// The slots since the start that nobody could take, because too many waited.
    pub(crate) fn left_out(&self) -> u64 {
        self.left_out
    }

    /// Those of `cameras` whose picture alone somebody takes: a recording, or people who have it large before them.
    pub(crate) fn alone(&self, cameras: impl Iterator<Item = SourceId>) -> BTreeSet<SourceId> {
        let taken = lock(&self.taken);
        cameras
            .filter(|camera| taken.contains(&vs_feed::recorded(camera.as_str())))
            .collect()
    }
}

fn lock(taken: &Taken) -> MutexGuard<'_, BTreeSet<String>> {
    taken.lock().unwrap_or_else(PoisonError::into_inner)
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
    taken: Taken,
    shelf: Shelf,
    /// What is offered, by its place among the plans of a slot.
    stand: Stand<usize>,
    open: Option<vs_gpu::Takes>,
    idle: Idle,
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
            lock(&self.taken).clear();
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
        let taken: Vec<_> = self.stand.taken().collect();
        *lock(&self.taken) = (taken.iter())
            .map(|(number, _)| cut.plans[*number].0.clone())
            .collect();
        if taken.is_empty() {
            if self.idle.is_long(Instant::now()) {
                self.open = None;
            }
            return Ok(());
        }
        self.idle.ends();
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
            info!("the recorder and NDI get their pictures again");
        }
        Ok(())
    }

    fn give_up(&mut self, why: &str) {
        warn!("the recorder and NDI get no pictures: {why}");
        self.open = None;
        self.rest = Some(Instant::now() + AGAIN);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use vs_api::{NdiOutput, Recording, Signal, State};
    use vs_core::Switcher;
    use vs_gpu::{Choice, Inputs, Kept, Setup, Share, Size};

    use super::*;
    use crate::Mixing;
    use crate::program::{Came, Shown};

    const SIZE: Size = Size {
        width: 16,
        height: 8,
    };
    const LONG: Duration = Duration::from_secs(20);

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
            level: None,
            performance: Arc::default(),
            lut_tables: Arc::default(),
            program: Plan::fade(grey(inputs, 1), grey(inputs, 2), Share::of(1, 2)),
            black: grey(inputs, 16),
            shown: Shown {
                cameras: vec![
                    came("cam1", Some(grey(inputs, 1))),
                    came("cam2", Some(grey(inputs, 2))),
                    came("cam3", None),
                ],
                ..Shown::default()
            },
            has_card: true,
        }
    }

    #[test]
    fn the_program_the_cameras_and_what_is_wanted_are_taken() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let taken = |recorded: &[&str], ndi: &[&str]| {
            let one = |show: &&str| NdiOutput {
                name: String::new(),
                show: SourceId::from(*show),
                on: true,
                signal: Signal::Off,
                receivers: 0,
            };
            let mut state = state(recorded);
            for output in ndi.iter().map(one) {
                state.ndi.insert(output.show.to_string(), output);
            }
            let cut = Cut::of(&moment(&inputs, state));
            assert_eq!((cut.grid_ns, cut.has_card), (7, true));
            let told = |(name, plan): &(String, Plan)| {
                let level = plan.first.picture.picture().y[0];
                (name.clone(), level, plan.fade.is_some())
            };
            cut.plans.iter().map(told).collect::<Vec<_>>()
        };
        let take = |id: &str, level, is_fade| (format!("vswitcher/take-{id}"), level, is_fade);
        let alone = |id: &str, level| (format!("vswitcher/camera-{id}"), level, false);
        let program = || take("program", 1, true);
        // Every camera that comes, and the third one has no picture. The outputs over NDI are there, but off.
        let cameras = || [alone("cam1", 1), alone("cam2", 2)];
        let with = |others: &[_]| [&cameras()[..], others].concat();
        assert_eq!(taken(&[], &[]), with(&[program()]));
        // A recording takes the same picture, and nobody knows the last one.
        let recorded = ["cam2", "cam3", "cam9"];
        assert_eq!(taken(&recorded, &[]), with(&[program()]));
        let camera = || take("cam2", 2, false);
        let shown = ["program", "multiview", "crew", "shading", "cam2", "cam3"];
        // An output shows black where there is nothing.
        let black = || take("cam3", 16, false);
        assert_eq!(taken(&[], &shown), with(&[camera(), black(), program()]));
        let grading = take("grading", 1, false);
        assert_eq!(taken(&[], &["grading"]), with(&[grading, program()]));
    }

    #[test]
    fn the_last_picture_of_a_camera_that_is_gone_is_only_for_its_recording() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let taken = |signal, recorded: &[&str]| {
            let mut moment = moment(&inputs, state(recorded));
            moment.shown.cameras[1].signal = signal;
            let names = Cut::of(&moment).plans.into_iter().map(|(name, _)| name);
            names
                .collect::<Vec<_>>()
                .contains(&"vswitcher/camera-cam2".to_owned())
        };
        assert!(taken(Signal::Ok, &[]));
        assert!(taken(Signal::Late, &[]));
        assert!(!taken(Signal::Lost, &[]));
        assert!(taken(Signal::Lost, &["cam2"]));
    }

    #[test]
    fn it_is_known_which_cameras_somebody_takes_alone() {
        let mixing = mixing();
        let takes = Takes::start(mixing.shelf(), None).unwrap();
        let names = ["vswitcher/camera-cam2", "vswitcher/take-cam1"];
        *lock(&takes.taken) = names.map(str::to_owned).into();
        let cameras = ["cam1", "cam2", "cam3"].map(SourceId::from);
        assert_eq!(
            takes.alone(cameras.clone().into_iter()),
            ["cam2".into()].into()
        );
        assert_eq!(takes.alone([].into_iter()), [].into());
    }

    #[test]
    fn nobody_takes_them_any_more_when_the_last_one_goes_or_the_card_is_gone() {
        let shelf = mixing().shelf();
        let inputs = shelf.now();
        let mut taking = taking(shelf);
        for has_card in [true, false] {
            *lock(&taking.taken) = ["vswitcher/camera-cam2".to_owned()].into();
            let mut moment = moment(&inputs, state(&[]));
            moment.has_card = has_card;
            taking.take(&Cut::of(&moment)).unwrap();
            assert_eq!(*lock(&taking.taken), [].into(), "{has_card}");
        }
    }

    /// People can put another camera, or a page, over a camera in its scene.
    #[test]
    fn a_recorded_camera_is_alone_whatever_is_in_its_scene() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let mut state = state(&["cam2"]);
        let scene = ["cam2", "cam1"].map(vs_api::SceneItem::on);
        state.scenes.insert("cam2".into(), scene.into());
        let output = NdiOutput {
            name: String::new(),
            show: "cam2".into(),
            on: true,
            signal: Signal::Off,
            receivers: 0,
        };
        state.ndi.insert("clean".into(), output);
        let cut = Cut::of(&moment(&inputs, state));
        let level = |name: &str| {
            let (_, plan) = cut.plans.iter().find(|(it, _)| it == name).unwrap();
            plan.first.picture.picture().y[0]
        };
        assert_eq!(level("vswitcher/camera-cam2"), 2);
        assert_eq!(level("vswitcher/take-cam2"), 1, "the output has the scene");
    }

    #[test]
    fn a_slot_waits_and_too_many_are_left_out() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let (cuts, waiting) = sync_channel(WAITING);
        let mut takes = Takes {
            cuts: Some(cuts),
            thread: None,
            left_out: 0,
            taken: Taken::default(),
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
            taken: Taken::default(),
        });
        assert!(over.load(Ordering::Relaxed));
    }

    fn mixing() -> Mixing {
        let setup = Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 10,
            layers: 0,
            slots: 1,
        };
        Mixing::start(setup, LONG, LONG).unwrap()
    }

    fn taking(shelf: Shelf) -> Taking {
        Taking {
            taken: Taken::default(),
            open: None,
            stand: Stand::new(None, Colours::Cameras),
            idle: Idle::default(),
            rest: None,
            shelf,
        }
    }

    /// One who was killed is still being cleared away by the driver, and whoever lets go of memory of the card
    /// waits for that, together with the program (#46).
    #[test]
    fn the_memory_of_the_card_outlasts_the_last_one_who_took_it() {
        let shelf = mixing().shelf();
        let inputs = shelf.now();
        let mut taking = taking(shelf);
        taking.open = Some(inputs.takes(PLACES).unwrap());
        let cut = Cut::of(&moment(&inputs, state(&[])));
        taking.take(&cut).unwrap();
        assert!(taking.open.is_some());
        taking.idle = Idle::over();
        taking.take(&cut).unwrap();
        assert!(taking.open.is_none());
    }

    #[test]
    fn a_card_that_shares_nothing_does_not_stop_it() {
        let mixing = mixing();
        let nowhere = Some(Sharing::under("/nowhere"));
        let mut takes = Takes::start(mixing.shelf(), nowhere).unwrap();
        let mut moment = moment(&mixing.shelf().now(), state(&["cam1"]));
        // More than can wait, so the thread has to take them.
        for has_card in [true, false, true, true, false, true] {
            moment.has_card = has_card;
            let end = Instant::now() + LONG / 2;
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
