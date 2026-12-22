//! The views: the operator's multiview, the picture for the cameramen and the one for shading.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{Layout, SourceId, State, ViewId};
use vs_gpu::{Error, Field, Inputs, Kept, Overlay, Plan, Scene, Size, Views, ViewsSetup};
use vs_look::{Face, Fill, faces, paint, spots};

use crate::mixing::Shelf;
use crate::program::Shown;
use crate::stand::Stand;

/// The time after a failure before the views are tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// All that the views of a slot are made of.
pub struct Moment {
    pub frame: u64,
    /// When the slot of the program starts, in nanoseconds since the Unix epoch.
    pub grid_ns: i64,
    pub state: Arc<State>,
    pub program: Plan,
    pub shown: Vec<Shown>,
    /// False while the processor makes the program. The views need a card.
    pub has_card: bool,
}

/// A finished view.
#[derive(Debug)]
pub struct Drawing {
    /// The frame of the program that it belongs to.
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and 255 of every pixel, row by row.
    pub pixels: Vec<u8>,
}

/// Draws the views on a thread of its own, so that the program never waits for them.
pub struct Gallery {
    moments: Option<SyncSender<Moment>>,
    thread: Option<JoinHandle<()>>,
    wall: Wall,
    left_out: u64,
}

/// Where the finished views are. Clones lead to the same one.
#[derive(Clone, Default)]
pub struct Wall(Arc<Shared>);

#[derive(Default)]
struct Shared {
    places: Mutex<BTreeMap<ViewId, Place>>,
    /// Something new is there.
    fresh: Condvar,
}

/// A view that somebody takes.
#[derive(Default)]
struct Place {
    takers: usize,
    newest: Option<Arc<Drawing>>,
}

/// Somebody in this process who takes a view. It is drawn for as long as there is one.
pub struct Taker {
    wall: Wall,
    view: ViewId,
    /// The frame it had last.
    seen: Option<u64>,
}

impl Gallery {
    /// `patience` is how long the views of a slot may take before they are prepared again. Other programs on
    /// this computer find the views under `share`, `None` offers them nothing.
    pub fn start(
        shelf: Shelf,
        patience: Duration,
        share: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        // No moment waits: it would be drawn at any time, also together with the next program. The thread
        // gets one only while it has nothing else to do, right after a program.
        let (moments, waiting) = sync_channel(0);
        let wall = Wall::default();
        let painting = Painting {
            shelf,
            patience,
            wall: wall.clone(),
            stand: Stand::new(share),
            open: None,
            not_before: None,
        };
        let thread = thread::Builder::new()
            .name("views".into())
            .spawn(move || painting.run(&waiting))?;
        Ok(Self {
            moments: Some(moments),
            thread: Some(thread),
            wall,
            left_out: 0,
        })
    }

    pub fn wall(&self) -> &Wall {
        &self.wall
    }

    /// Hands over a slot whose program is finished. Never waits.
    pub fn show(&mut self, moment: Moment) {
        let sent = (self.moments.as_ref()).is_some_and(|to| to.try_send(moment).is_ok());
        self.left_out += u64::from(!sent);
    }

    /// The slots since the start whose views were left out, because those before took too long.
    pub fn left_out(&self) -> u64 {
        self.left_out
    }
}

impl Drop for Gallery {
    fn drop(&mut self) {
        self.moments = None;
        if let Some(thread) = self.thread.take() {
            // A panic of the thread is already in the log.
            let _ = thread.join();
        }
    }
}

impl Wall {
    /// Asks for a view from now on.
    pub fn take(&self, view: ViewId) -> Taker {
        self.places().entry(view).or_default().takers += 1;
        Taker {
            wall: self.clone(),
            view,
            seen: None,
        }
    }

    /// The views that somebody takes.
    fn taken(&self) -> Vec<ViewId> {
        self.places().keys().copied().collect()
    }

    fn hang(&self, view: ViewId, drawing: Drawing) {
        if let Some(place) = self.places().get_mut(&view) {
            place.newest = Some(Arc::new(drawing));
        }
        self.0.fresh.notify_all();
    }

    fn places(&self) -> MutexGuard<'_, BTreeMap<ViewId, Place>> {
        self.0.places.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Taker {
    /// The newest drawing that this taker has not had yet. Waits for one at most for `timeout`.
    pub fn next(&mut self, timeout: Duration) -> Option<Arc<Drawing>> {
        let fresh = |places: &BTreeMap<ViewId, Place>| {
            let newest = places.get(&self.view)?.newest.as_ref()?;
            (self.seen != Some(newest.frame)).then(|| Arc::clone(newest))
        };
        let places = self.wall.places();
        let (places, _) = self
            .wall
            .0
            .fresh
            .wait_timeout_while(places, timeout, |places| fresh(places).is_none())
            .unwrap_or_else(PoisonError::into_inner);
        let drawing = fresh(&places)?;
        drop(places);
        self.seen = Some(drawing.frame);
        Some(drawing)
    }
}

impl Drop for Taker {
    fn drop(&mut self) {
        let mut places = self.wall.places();
        if let Some(place) = places.get_mut(&self.view) {
            place.takers -= 1;
            if place.takers == 0 {
                places.remove(&self.view);
            }
        }
    }
}

/// The thread of the gallery.
struct Painting {
    shelf: Shelf,
    patience: Duration,
    wall: Wall,
    stand: Stand,
    open: Option<Open>,
    /// After a failure.
    not_before: Option<Instant>,
}

/// Views that are prepared on the card.
struct Open {
    views: Views,
    /// What each of them is, in the order in which the card has them.
    canvases: Vec<Canvas>,
}

struct Canvas {
    view: ViewId,
    size: Size,
    /// What lies over the pictures, and what it was painted for.
    over: Option<(Vec<Face>, Arc<Overlay>)>,
}

/// A view and who takes it. All of them are prepared, so that nobody's picture stands still when somebody
/// begins to take another one.
struct Wanted<'a> {
    view: ViewId,
    layout: &'a Layout,
    /// Whether somebody in this process takes it.
    is_read: bool,
    /// Whether another program takes it.
    is_shared: bool,
}

impl Wanted<'_> {
    fn is_drawn(&self) -> bool {
        self.is_read || self.is_shared
    }
}

impl Painting {
    fn run(mut self, moments: &Receiver<Moment>) {
        while let Ok(moment) = moments.recv() {
            // The panic itself is in the log already. What it may have left half done goes with `open`.
            if catch_unwind(AssertUnwindSafe(|| self.paint(&moment))).is_err() {
                self.give_up("they broke");
            }
        }
    }

    fn paint(&mut self, moment: &Moment) {
        if !moment.has_card {
            self.open = None;
            self.stand.clear();
            return;
        }
        let inputs = self.shelf.now();
        self.stand.set_up(&inputs, &moment.state.views);
        let wanted = self.wanted(&moment.state.views);
        if !wanted.iter().any(Wanted::is_drawn) {
            self.open = None;
            return;
        }
        if self.not_before.is_some_and(is_ahead) {
            return;
        }
        match self.draw(&inputs, moment, &wanted) {
            Ok(()) => {
                if self.not_before.take().is_some() {
                    info!("the views are drawn again");
                }
            }
            Err(e) => self.give_up(&e.to_string()),
        }
    }

    fn give_up(&mut self, why: &str) {
        warn!("the views are not drawn: {why}");
        self.open = None;
        self.not_before = Some(Instant::now() + AGAIN);
    }

    fn wanted<'a>(&self, views: &'a BTreeMap<ViewId, Layout>) -> Vec<Wanted<'a>> {
        let taken = self.wall.taken();
        let wanted = views.iter().map(|(view, layout)| Wanted {
            view: *view,
            layout,
            is_read: taken.contains(view),
            is_shared: self.stand.is_taken(*view),
        });
        wanted.collect()
    }

    fn draw(
        &mut self,
        inputs: &Inputs,
        moment: &Moment,
        wanted: &[Wanted<'_>],
    ) -> Result<(), Error> {
        let fits = |open: &Open| {
            let same = |(canvas, wanted): (&Canvas, &Wanted<'_>)| {
                canvas.view == wanted.view && canvas.size == size(wanted.layout)
            };
            open.views.are_of(inputs)
                && open.canvases.len() == wanted.len()
                && open.canvases.iter().zip(wanted).all(same)
        };
        let open = match self.open.take() {
            Some(open) if fits(&open) => self.open.insert(open),
            _ => self.open.insert(Open::new(inputs, moment, wanted)?),
        };

        let pictures = Pictures::new(moment, inputs)?;
        let scenes = open
            .canvases
            .iter_mut()
            .zip(wanted)
            .map(|(canvas, wanted)| canvas.scene(wanted, moment, &pictures));
        let scenes = scenes.collect::<Result<Vec<_>, _>>()?;
        let shared = wanted.iter().map(|w| w.is_shared.then_some(w.view));
        let offers = self.stand.offerings(shared, moment.grid_ns);
        open.views.draw(moment.frame, &scenes, offers)?;
        let drawn = open.views.finish(moment.frame, self.patience)?;
        for (number, canvas) in open.canvases.iter().enumerate() {
            let Some(pixels) = drawn.view(number) else {
                continue;
            };
            let drawing = Drawing {
                frame: moment.frame,
                width: canvas.size.width,
                height: canvas.size.height,
                pixels: pixels.to_vec(),
            };
            self.wall.hang(canvas.view, drawing);
        }
        Ok(())
    }
}

impl Open {
    fn new(inputs: &Inputs, moment: &Moment, wanted: &[Wanted<'_>]) -> Result<Self, Error> {
        let canvases: Vec<_> = wanted
            .iter()
            .map(|wanted| Canvas {
                view: wanted.view,
                size: size(wanted.layout),
                over: None,
            })
            .collect();
        let views = inputs.views(&ViewsSetup {
            views: canvases.iter().map(|canvas| canvas.size).collect(),
            pictures: moment.shown.len() + BLACK,
            slots: 1,
        })?;
        Ok(Self { views, canvases })
    }
}

/// The black pictures of a program that fades between two sources without a picture.
const BLACK: usize = 2;

impl Canvas {
    fn scene(
        &mut self,
        wanted: &Wanted<'_>,
        moment: &Moment,
        pictures: &Pictures,
    ) -> Result<Option<Scene>, Error> {
        if !wanted.is_drawn() {
            return Ok(None);
        }
        let spots = spots(wanted.layout);
        let faces = faces(&spots, &moment.state, |source| match pictures.of(source) {
            Some(_) => Fill::Picture,
            None => Fill::Missing,
        });
        let fields = faces
            .iter()
            .filter(|face| face.fill == Fill::Picture)
            .filter_map(|face| {
                let spot = &face.spot;
                Some(Field {
                    x: spot.x,
                    y: spot.y,
                    size: Size {
                        width: spot.width,
                        height: spot.height,
                    },
                    plan: pictures.of(spot.source.as_ref()?)?,
                })
            })
            .collect();
        let over = match self.over.take() {
            Some((painted, over)) if painted == faces => over,
            _ => {
                let Size { width, height } = self.size;
                let pixels = paint(width, height, &faces);
                Arc::new(Overlay::new(self.size, pixels)?)
            }
        };
        self.over = Some((faces, Arc::clone(&over)));
        Ok(Some(Scene {
            fields,
            over,
            is_read: wanted.is_read,
        }))
    }
}

/// The pictures of a slot by the ids that a field can have.
struct Pictures<'a> {
    state: &'a State,
    program: Plan,
    cameras: Vec<(&'a SourceId, Kept)>,
}

impl<'a> Pictures<'a> {
    /// A camera that is off keeps its last picture, which can be from a card that was open before. Such a
    /// picture is taken over to this one.
    fn new(moment: &'a Moment, inputs: &Inputs) -> Result<Self, Error> {
        let here = |picture: &Kept| {
            if inputs.has(picture) {
                Ok(picture.clone())
            } else {
                inputs.keep(&picture.picture())
            }
        };
        let Plan { picture, fade } = &moment.program;
        let fade = match fade {
            Some((second, share)) => Some((here(second)?, *share)),
            None => None,
        };
        let program = Plan {
            picture: here(picture)?,
            fade,
        };
        let with_picture = |shown: &'a Shown| {
            let picture = shown.picture.as_ref()?;
            Some(here(picture).map(|picture| (&shown.camera, picture)))
        };
        let cameras = moment.shown.iter().filter_map(with_picture);
        Ok(Self {
            state: &moment.state,
            program,
            cameras: cameras.collect::<Result<_, _>>()?,
        })
    }

    /// `None` when the source has no picture.
    fn of(&self, source: &SourceId) -> Option<Plan> {
        match source.as_str() {
            "program" => Some(self.program.clone()),
            "preview" => self.camera(&self.state.preview),
            "grading" if self.state.grading.source.as_str() == "program" => {
                Some(self.program.clone())
            }
            "grading" => self.camera(&self.state.grading.source),
            _ => self.camera(source),
        }
    }

    fn camera(&self, id: &SourceId) -> Option<Plan> {
        let found = self.cameras.iter().find(|(camera, _)| *camera == id);
        found.map(|(_, picture)| Plan::cut(picture.clone()))
    }
}

pub(crate) fn is_ahead(moment: Instant) -> bool {
    Instant::now().checked_duration_since(moment).is_none()
}

pub(crate) fn size(layout: &Layout) -> Size {
    Size {
        width: layout.width,
        height: layout.height,
    }
}

#[cfg(test)]
mod tests {
    use vs_api::Signal;
    use vs_core::Switcher;
    use vs_gpu::{Choice, Setup};

    use super::*;
    use crate::Mixing;

    const SIZE: Size = Size {
        width: 16,
        height: 8,
    };
    const LONG: Duration = Duration::from_secs(20);

    /// What is over the picture for the cameramen, after a moment was drawn for these takers.
    fn over(painting: &mut Painting, frame: u64, state: &State, takers: &[ViewId]) -> Arc<Overlay> {
        let picture = SIZE.split(&[128; 16 * 8 * 2]).unwrap();
        let picture = painting.shelf.keep(&picture).unwrap();
        let moment = Moment {
            frame,
            grid_ns: 0,
            state: Arc::new(state.clone()),
            program: Plan::cut(picture.clone()),
            shown: vec![Shown {
                camera: "cam1".into(),
                picture: Some(picture),
                signal: Signal::Ok,
            }],
            has_card: true,
        };
        let _takers: Vec<_> = takers.iter().map(|v| painting.wall.take(*v)).collect();
        painting.paint(&moment);
        let mut canvases = painting.open.as_ref().unwrap().canvases.iter();
        let canvas = canvases.find(|c| c.view == ViewId::Crew).unwrap();
        Arc::clone(&canvas.over.as_ref().unwrap().1)
    }

    #[test]
    fn what_is_prepared_is_used_again() {
        let setup = Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 4,
            slots: 1,
        };
        let mixing = Mixing::start(setup, LONG, LONG).unwrap();
        let mut painting = Painting {
            shelf: mixing.shelf(),
            patience: LONG,
            wall: Wall::default(),
            stand: Stand::new(None),
            open: None,
            not_before: None,
        };
        let switcher = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
        let mut state = switcher.state();
        for layout in state.views.values_mut() {
            layout.areas.truncate(2);
            for (n, area) in layout.areas.iter_mut().enumerate() {
                (area.x, area.y, area.width, area.height) = (n as u32 * 40, 0, 40, 30);
            }
            (layout.width, layout.height) = (80, 30);
        }

        let crew = [ViewId::Crew];
        let first = over(&mut painting, 1, &state, &crew);
        // Nothing changed, so neither the card nor the painter has to do it again.
        assert!(Arc::ptr_eq(&first, &over(&mut painting, 2, &state, &crew)));
        // Also when somebody takes another view: nobody's picture may stand still for that.
        let both = [ViewId::Multiview, ViewId::Crew];
        assert!(Arc::ptr_eq(&first, &over(&mut painting, 3, &state, &both)));
        assert!(Arc::ptr_eq(&first, &over(&mut painting, 4, &state, &crew)));
        state.preview = "cam5".into();
        let second = over(&mut painting, 5, &state, &crew);
        assert!(!Arc::ptr_eq(&first, &second), "another name is shown");
        assert!(Arc::ptr_eq(&second, &over(&mut painting, 6, &state, &crew)));
    }

    #[test]
    fn a_time_is_ahead_until_it_comes() {
        assert!(is_ahead(Instant::now() + LONG));
        assert!(!is_ahead(Instant::now()));
    }
}
