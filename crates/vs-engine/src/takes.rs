//! The pictures for the recorder, for the outputs over NDI and for the pages that show one camera: the program and
//! single sources, every slot of them.
//! The views leave out what comes too fast; here a slot waits for its turn instead.

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{SourceId, ViewId};
use vs_gpu::{Colours, Error, Plan};

use crate::gallery::is_ahead;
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
    /// The program is the first: when the card fails with another one, it has got its picture already.
    wares: Vec<Ware>,
}

/// What others can take.
struct Ware {
    /// Under which they find it.
    name: String,
    plan: Plan,
    /// Whether they get a new picture of it now.
    is_new: bool,
}

impl Cut {
    fn of(moment: &Moment) -> Self {
        // The recorder and the page tell when a camera has no picture, so nothing takes its place. When one does not
        // come any more, only a recording gets its last picture again. It is still offered: a camera that is silent for
        // a moment would cost the card its memory and new one each time, and the program can wait for that (#46).
        let alone = moment.shown.cameras.iter().filter_map(|came| {
            let is_recorded = moment.state.camera_recordings.contains_key(&came.source);
            Some(Ware {
                name: vs_feed::recorded(came.source.as_str()),
                plan: moment.camera(&came.source)?,
                is_new: came.is_live() || is_recorded,
            })
        });
        // The views are there for all who want them.
        let outputs = moment.state.ndi.values().filter(|output| output.on);
        let shown = outputs.map(|output| &output.show);
        let shown = shown.filter(|id| ViewId::named(id.as_str()).is_none());
        let black = || Plan::cut(moment.black.clone());
        // Two outputs can show the same, and one the program.
        let shown: BTreeSet<_> = shown
            .filter(|id| id.as_str() != SourceId::PROGRAM)
            .collect();
        let shown = shown.into_iter().map(|id| Ware {
            name: vs_feed::take(id.as_str()),
            plan: moment.picture(id).unwrap_or_else(black),
            is_new: true,
        });
        let program = Ware {
            name: vs_feed::take(SourceId::PROGRAM),
            plan: moment.program.clone(),
            is_new: true,
        };
        Self {
            grid_ns: moment.grid_ns,
            has_card: moment.has_card,
            wares: [program].into_iter().chain(shown).chain(alone).collect(),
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
    /// What is offered, by its place among the wares of a slot.
    stand: Stand<usize>,
    /// It stays while there is a card, whether somebody takes anything or not. Whoever comes first or goes last has work
    /// for the driver just then, and what is made or let go here meanwhile waits for that, together with the program.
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
            lock(&self.taken).clear();
            return Ok(());
        }
        let inputs = self.shelf.now();
        let goods = cut.wares.iter().enumerate();
        let goods = goods.map(|(number, ware)| Goods {
            name: ware.name.clone(),
            what: number,
            size: ware.plan.first.picture.size(),
        });
        self.stand.set_up(&inputs, &goods.collect::<Vec<_>>());
        let taken = self.stand.taken();
        let mut taken: Vec<_> = taken
            .map(|(number, offer)| (number, &cut.wares[number], offer))
            .collect();
        taken.sort_by_key(|(number, ..)| *number);
        *lock(&self.taken) = (taken.iter())
            .map(|(_, ware, _)| ware.name.clone())
            .collect();
        if self.rest.is_some_and(is_ahead) {
            return Ok(());
        }
        let takes = match self.open.take() {
            Some(open) if open.are_of(&inputs) => self.open.insert(open),
            _ => self.open.insert(inputs.takes(PLACES)?),
        };
        for (_, ware, offer) in taken {
            if ware.is_new {
                let plan = inputs.with_own(&ware.plan)?;
                takes.make(plan, offer, cut.grid_ns, PATIENCE)?;
            }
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
    use std::collections::BTreeMap;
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
            let told = |ware: &Ware| {
                let level = ware.plan.first.picture.picture().y[0];
                assert!(ware.is_new, "{}", ware.name);
                (ware.name.clone(), level, ware.plan.fade.is_some())
            };
            cut.wares.iter().map(told).collect::<Vec<_>>()
        };
        let take = |id: &str, level, is_fade| (format!("vswitcher/take-{id}"), level, is_fade);
        let alone = |id: &str, level| (format!("vswitcher/camera-{id}"), level, false);
        // The program is the first, and then every camera that comes. The third one has no picture. The outputs over
        // NDI are there, but off.
        let with = |others: &[_]| {
            let cameras = [alone("cam1", 1), alone("cam2", 2)];
            [&[take("program", 1, true)], others, &cameras].concat()
        };
        assert_eq!(taken(&[], &[]), with(&[]));
        // A recording takes the same picture, and nobody knows the last one.
        let recorded = ["cam2", "cam3", "cam9"];
        assert_eq!(taken(&recorded, &[]), with(&[]));
        let camera = || take("cam2", 2, false);
        let shown = ["program", "multiview", "crew", "shading", "cam2", "cam3"];
        // An output shows black where there is nothing.
        let black = || take("cam3", 16, false);
        assert_eq!(taken(&[], &shown), with(&[camera(), black()]));
        let grading = take("grading", 1, false);
        assert_eq!(taken(&[], &["grading"]), with(&[grading]));
    }

    #[test]
    fn a_camera_that_is_gone_stays_offered_and_only_its_recording_gets_the_last_picture_again() {
        let inputs = Inputs::without_card(SIZE, 10).unwrap();
        let is_new = |signal, recorded: &[&str]| {
            let mut moment = moment(&inputs, state(recorded));
            moment.shown.cameras[1].signal = signal;
            let wares = Cut::of(&moment).wares;
            let name = "vswitcher/camera-cam2";
            let ware = wares.iter().find(|ware| ware.name == name);
            ware.expect("it is offered").is_new
        };
        assert!(is_new(Signal::Ok, &[]));
        assert!(is_new(Signal::Late, &[]));
        assert!(!is_new(Signal::Lost, &[]));
        assert!(!is_new(Signal::Lost, &["cam1"]));
        assert!(is_new(Signal::Lost, &["cam2"]));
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
            let ware = cut.wares.iter().find(|ware| ware.name == name).unwrap();
            ware.plan.first.picture.picture().y[0]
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
            rest: None,
            shelf,
        }
    }

    /// The driver is busy with whoever comes first, and also with one who was killed (#46). Whoever wants memory of the
    /// card or lets go of it meanwhile waits for that, together with the program.
    #[test]
    fn what_the_pictures_need_on_the_card_is_there_before_anybody_takes_them() {
        let shelf = mixing().shelf();
        let inputs = shelf.now();
        let mut taking = taking(shelf);
        let mut moment = moment(&inputs, state(&[]));
        taking.take(&Cut::of(&moment)).unwrap();
        assert!(taking.open.as_ref().is_some_and(|it| it.are_of(&inputs)));
        assert_eq!(*lock(&taking.taken), [].into(), "nobody takes them");
        moment.has_card = false;
        taking.take(&Cut::of(&moment)).unwrap();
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
