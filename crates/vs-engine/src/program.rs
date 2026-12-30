use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::mpsc::Receiver;
use tracing::warn;
use vs_api::{Health, Performance, Reception, Signal, SourceId, State};
use vs_core::{Look, OnAir, Over};
use vs_desk::Desk;
use vs_gpu::{Error, Kept, Layer, Picture, Plan, Share, Side, Size};
use vs_level::Hearing;
use vs_link::Request;

use crate::code::code;
use crate::mixing::Mixing;
use crate::moment::Moment;

/// The most requests served in one slot. The others wait for the next one.
const REQUESTS: usize = 64;

/// When the picture that is made now is shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Due {
    /// So many slots before it had no program.
    pub missed: u64,
    /// All of vswitcher is only being set up.
    pub is_at_start: bool,
    /// The number of its slot on the grid.
    pub slot: u64,
    /// The start of its slot, in nanoseconds since the Unix epoch.
    pub grid_ns: i64,
}

/// What the sources have for the slot that is made now.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub cameras: Vec<Came<Kept>>,
    /// The cameras whose picture was made larger, as they came. `None` when that picture was not kept.
    pub uncut: BTreeMap<SourceId, Option<Kept>>,
    /// The pages and the NDI sources.
    pub layers: Vec<Came<Layer>>,
    /// What is heard of the stream, when its pictures come.
    pub stream: Option<Hearing>,
}

/// What came from one source.
#[derive(Clone, Debug)]
pub struct Came<P> {
    pub source: SourceId,
    pub picture: Option<P>,
    pub signal: Signal,
}

impl<P> Came<P> {
    /// Whether it is a picture of now, and not the last one that is left of a source.
    pub(crate) fn is_live(&self) -> bool {
        matches!(self.signal, Signal::Ok | Signal::Late)
    }
}

impl Shown {
    /// What it looks like now, over `black` when there is no camera. What has no picture is left out;
    /// `None` when that is all of it.
    pub(crate) fn side(&self, look: &Look, black: &Kept) -> Option<Side> {
        let camera = (look.camera.as_ref()).and_then(|id| picture(&self.cameras, id));
        let over: Vec<_> = (look.over.iter())
            .filter_map(|over| {
                let layer = picture(&self.layers, &over.source)?;
                let share = Share::of(over.level.into(), Over::FULL.into());
                Some((layer.clone(), share))
            })
            .collect();
        if camera.is_none() && over.is_empty() {
            return None;
        }
        Some(Side {
            picture: camera.unwrap_or(black).clone(),
            over,
        })
    }
}

fn picture<'a, P>(all: &'a [Came<P>], id: &SourceId) -> Option<&'a P> {
    let came = all.iter().find(|came| came.source == *id)?;
    came.picture.as_ref()
}

/// Makes the program of one slot after another. It knows no clock: the same pictures and the same
/// commands always give the same program.
pub struct Program {
    desk: Desk,
    requests: Receiver<Request>,
    mixing: Mixing,
    size: Size,
    black: Option<Kept>,
    /// Counts the slots from the start. Unlike them it never goes back, also when the clock does.
    frame: u64,
    /// The slots that had no program.
    health: Health,
    /// The last one that was to be made.
    due: Due,
    /// What the last program was made of.
    plan: Option<Plan>,
    /// The state as it was given out last. It is made again only when it changed.
    state: Option<Arc<State>>,
}

impl Program {
    pub fn new(desk: Desk, requests: Receiver<Request>, mixing: Mixing, size: Size) -> Self {
        let mut program = Self {
            desk,
            requests,
            mixing,
            size,
            black: None,
            frame: 0,
            health: Health::default(),
            due: Due::default(),
            plan: None,
            state: None,
        };
        program.tell_about_the_card();
        program
    }

    pub fn mixing(&self) -> &Mixing {
        &self.mixing
    }

    /// Makes the program of the next slot and hands it to `send`.
    pub fn make(
        &mut self,
        due: Due,
        shown: &Shown,
        send: impl FnOnce(&Picture),
    ) -> Result<(), Error> {
        self.frame += 1 + due.missed;
        self.due = due;
        let made = self.mix(shown, send);
        let missed = due.missed + u64::from(made.is_err());
        self.health.missed += missed;
        let at_start = self.health.missed_at_start.get_or_insert(0);
        if due.is_at_start {
            *at_start += missed;
        }
        self.desk.set_health(self.health);
        made
    }

    fn mix(&mut self, shown: &Shown, send: impl FnOnce(&Picture)) -> Result<(), Error> {
        self.desk.set_time(self.due.grid_ns);
        for _ in 0..REQUESTS {
            let Ok(request) = self.requests.try_recv() else {
                break;
            };
            self.desk.serve(request, self.frame, |_| None);
        }
        self.desk.step(self.frame);
        let cameras = shown.cameras.iter().map(|c| (&c.source, c.signal));
        let layers = shown.layers.iter().map(|c| (&c.source, c.signal));
        for (source, signal) in cameras.chain(layers) {
            if let Err(e) = self.desk.set_signal(source, signal) {
                warn!("{e}");
            }
        }
        let black = self.black()?;
        let side = |look: &Look| {
            let side = shown.side(look, &black);
            side.unwrap_or_else(|| black.clone().into())
        };
        let OnAir { program, fade } = self.desk.switcher().on_air();
        let to = side(&program);
        let mut plan = match fade {
            None => Plan::cut(to),
            Some(fade) => {
                let share = Share::of(fade.passed, fade.frames);
                Plan::fade(side(&fade.from), to, share)
            }
        };
        if self.desk.switcher().has_measurement_code() {
            match code(self.size, self.due) {
                Ok(code) => plan.code = Some(Arc::new(code)),
                Err(e) => warn!("no code for measuring: {e}"),
            }
        }
        self.plan = Some(plan.clone());
        self.mixing.make(self.frame, plan, send)?;
        self.tell_about_the_card();
        Ok(())
    }

    /// What the views of the last program are made of. `None` before the first one.
    pub fn moment(&mut self, shown: Shown) -> Option<Moment> {
        Some(Moment {
            frame: self.frame,
            grid_ns: self.due.grid_ns,
            state: self.state(),
            level: self.desk.switcher().level().copied(),
            performance: Arc::clone(self.desk.performance()),
            lut_tables: Arc::clone(self.desk.switcher().lut_tables()),
            program: self.plan.clone()?,
            black: self.black.clone()?,
            shown,
            has_card: self.mixing.has_card(),
        })
    }

    /// The state after the last program.
    pub fn state(&mut self) -> Arc<State> {
        let switcher = self.desk.switcher();
        match &self.state {
            Some(state) if state.rev == switcher.rev() => Arc::clone(state),
            _ => Arc::clone(self.state.insert(Arc::new(self.desk.state()))),
        }
    }

    /// How the pictures of the cameras come, for whoever asks.
    pub fn set_cameras(&mut self, cameras: Vec<Reception>) {
        self.desk.set_cameras(cameras);
    }

    /// Whether vswitcher keeps up, for the views and for whoever asks.
    pub fn set_performance(&mut self, performance: Performance) {
        self.desk.set_performance(performance);
    }

    /// Whether the program goes nowhere, for the alerts.
    pub fn set_unheard(&mut self, unheard: bool) {
        self.desk.set_program_unheard(unheard);
    }

    fn tell_about_the_card(&mut self) {
        self.desk.set_card_failed(!self.mixing.has_card());
    }

    /// What is shown where there is nothing. It stays in its place until the card is another one.
    fn black(&mut self) -> Result<Kept, Error> {
        let inputs = self.mixing.shelf().now();
        match &self.black {
            Some(black) if inputs.has(black) => Ok(black.clone()),
            _ => {
                let black = inputs.keep(&self.size.split(&black(self.size))?)?;
                Ok(self.black.insert(black).clone())
            }
        }
    }
}

/// Black in the limited range that the cameras use.
fn black(size: Size) -> Vec<u8> {
    let mut bytes = vec![128; size.bytes()];
    bytes[..size.bytes() / 2].fill(16);
    bytes
}
