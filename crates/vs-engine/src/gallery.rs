//! The pictures for people: the operator's multiview, the one for the cameramen and the one for shading, and
//! the program for screens.

use std::collections::BTreeMap;
use std::iter;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{Layout, Show, SourceId, State, ViewId};
use vs_core::Look;
use vs_gpu::{
    Colours, Error, Field, Inputs, Kept, Offering, Overlay, Plan, Scene, Size, Views, ViewsSetup,
};
use vs_look::{Face, Fill, faces, paint, spots};

use crate::mixing::Shelf;
use crate::program::{Came, Shown};
use crate::stand::{Goods, Sharing, Stand};

/// The time after a failure before the views are tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// All that the views of a slot are made of.
pub struct Moment {
    pub frame: u64,
    /// When the slot of the program starts, in nanoseconds since the Unix epoch.
    pub grid_ns: i64,
    pub state: Arc<State>,
    pub program: Plan,
    /// What is shown where there is nothing.
    pub black: Kept,
    pub shown: Shown,
    /// False while the processor makes the program. The views need a card.
    pub has_card: bool,
}

/// What a picture for people shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// The program as it is, without a name and a frame.
    Program,
    View(ViewId),
}

impl From<ViewId> for Subject {
    fn from(view: ViewId) -> Self {
        Self::View(view)
    }
}

/// A finished picture for people.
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
    places: Mutex<BTreeMap<Subject, Place>>,
    /// Something new is there.
    fresh: Condvar,
}

/// A picture that somebody takes.
#[derive(Default)]
struct Place {
    takers: usize,
    newest: Option<Arc<Drawing>>,
}

/// Somebody in this process who takes a picture. It is drawn for as long as there is one.
pub struct Taker {
    wall: Wall,
    subject: Subject,
    /// The frame it had last.
    seen: Option<u64>,
}

impl Gallery {
    /// `patience` is how long the views of a slot may take before they are prepared again. Other programs on
    /// this computer find the views where `sharing` says, `None` offers them nothing.
    pub fn start(
        shelf: Shelf,
        patience: Duration,
        sharing: Option<Sharing>,
    ) -> std::io::Result<Self> {
        // No moment waits: it would be drawn at any time, also together with the next program. The thread
        // gets one only while it has nothing else to do, right after a program.
        let (moments, waiting) = sync_channel(0);
        let wall = Wall::default();
        let painting = Painting {
            shelf,
            patience,
            wall: wall.clone(),
            stand: Stand::new(sharing, Colours::Screen),
            open: None,
            rest: None,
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
    /// Asks for a picture from now on.
    pub fn take(&self, subject: impl Into<Subject>) -> Taker {
        let subject = subject.into();
        self.places().entry(subject).or_default().takers += 1;
        Taker {
            wall: self.clone(),
            subject,
            seen: None,
        }
    }

    /// What somebody takes.
    fn taken(&self) -> Vec<Subject> {
        self.places().keys().copied().collect()
    }

    fn hang(&self, subject: Subject, drawing: Drawing) {
        if let Some(place) = self.places().get_mut(&subject) {
            place.newest = Some(Arc::new(drawing));
        }
        self.0.fresh.notify_all();
    }

    fn places(&self) -> MutexGuard<'_, BTreeMap<Subject, Place>> {
        self.0.places.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Taker {
    /// The newest drawing that this taker has not had yet. Waits for one at most for `timeout`.
    pub fn next(&mut self, timeout: Duration) -> Option<Arc<Drawing>> {
        let fresh = |places: &BTreeMap<Subject, Place>| {
            let newest = places.get(&self.subject)?.newest.as_ref()?;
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
        if let Some(place) = places.get_mut(&self.subject) {
            place.takers -= 1;
            if place.takers == 0 {
                places.remove(&self.subject);
            }
        }
    }
}

/// The thread of the gallery.
struct Painting {
    shelf: Shelf,
    patience: Duration,
    wall: Wall,
    stand: Stand<Subject>,
    open: Option<Open>,
    rest: Option<Rest>,
}

/// After a failure, so that nothing is tried and told in every slot.
#[derive(Clone, Copy)]
struct Rest {
    until: Instant,
    /// Whether the program for screens could not be drawn alone either.
    is_whole: bool,
}

/// Views that are prepared on the card.
struct Open {
    views: Views,
    /// What each of them is, in the order in which the card has them.
    canvases: Vec<Canvas>,
}

struct Canvas {
    subject: Subject,
    size: Size,
    /// What lies over the pictures, and what it was painted for.
    over: Option<(Vec<Face>, Arc<Overlay>)>,
}

/// A picture and who takes it. All of them are prepared, so that nobody's picture stands still when somebody
/// begins to take another one.
struct Wanted<'a> {
    subject: Subject,
    size: Size,
    /// The program has none.
    layout: Option<&'a Layout>,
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
            let rest = self.rest();
            // The panic itself is in the log already. What it may have left half done goes with `open`.
            if catch_unwind(AssertUnwindSafe(|| self.paint(&moment, rest))).is_err() {
                self.give_up("they broke", rest);
            }
        }
    }

    /// `rest` is the one that lasts now.
    fn paint(&mut self, moment: &Moment, rest: Option<Rest>) {
        if !moment.has_card {
            self.open = None;
            self.stand.clear();
            return;
        }
        let inputs = self.shelf.now();
        let program = moment.program.first.picture.size();
        self.stand.set_up(&inputs, &goods(&moment.state, program));
        let mut wanted = self.wanted(&moment.state.views, program);
        if rest.is_some() {
            // A layout that the card cannot draw does not take the program from the screens.
            wanted.truncate(1);
        }
        if !wanted.iter().any(Wanted::is_drawn) {
            self.open = None;
            return;
        }
        if rest.is_some_and(|rest| rest.is_whole) {
            return;
        }
        match self.draw(&inputs, moment, &wanted) {
            Ok(()) => {
                if rest.is_none() && self.rest.take().is_some() {
                    info!("the views are drawn again");
                }
            }
            Err(e) => self.give_up(&e.to_string(), rest),
        }
    }

    /// The one that is not over yet.
    fn rest(&self) -> Option<Rest> {
        self.rest.filter(|rest| is_ahead(rest.until))
    }

    /// `rest` is the one that lasted when the drawing began. It can be over by now.
    fn give_up(&mut self, why: &str, rest: Option<Rest>) {
        // During a rest only the program was tried.
        let is_whole = rest.is_some();
        let what = if is_whole {
            "the program for screens is"
        } else {
            "the views are"
        };
        warn!("{what} not drawn: {why}");
        self.open = None;
        self.rest = Some(Rest {
            until: Instant::now() + AGAIN,
            is_whole,
        });
    }

    /// The program is the first.
    fn wanted<'a>(&self, views: &'a BTreeMap<ViewId, Layout>, program: Size) -> Vec<Wanted<'a>> {
        let taken = self.wall.taken();
        let wanted = |subject, size, layout| Wanted {
            subject,
            size,
            layout,
            is_read: taken.contains(&subject),
            is_shared: self.stand.is_taken(subject),
        };
        let views = views
            .iter()
            .map(|(view, layout)| wanted(Subject::View(*view), size(layout), Some(layout)));
        iter::once(wanted(Subject::Program, program, None))
            .chain(views)
            .collect()
    }

    fn draw(
        &mut self,
        inputs: &Inputs,
        moment: &Moment,
        wanted: &[Wanted<'_>],
    ) -> Result<(), Error> {
        let fits = |open: &Open| {
            let same = |(canvas, wanted): (&Canvas, &Wanted<'_>)| {
                canvas.subject == wanted.subject && canvas.size == wanted.size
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
        let offers = self.stand.taken().filter_map(|(subject, offer)| {
            Some(Offering {
                view: place_of(wanted, subject)?,
                offer,
                grid_ns: moment.grid_ns,
            })
        });
        let offers = offers.collect();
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
            self.wall.hang(canvas.subject, drawing);
        }
        Ok(())
    }
}

/// Where something is among the views, if it is drawn now.
fn place_of(wanted: &[Wanted<'_>], subject: Subject) -> Option<usize> {
    (wanted.iter()).position(|wanted| wanted.subject == subject && wanted.is_drawn())
}

impl Open {
    fn new(inputs: &Inputs, moment: &Moment, wanted: &[Wanted<'_>]) -> Result<Self, Error> {
        let canvases: Vec<_> = wanted
            .iter()
            .map(|wanted| Canvas {
                subject: wanted.subject,
                size: wanted.size,
                over: None,
            })
            .collect();
        let views = inputs.views(&ViewsSetup {
            views: canvases.iter().map(|canvas| canvas.size).collect(),
            pictures: moment.shown.cameras.len() + SPARE,
            slots: 1,
        })?;
        Ok(Self { views, canvases })
    }
}

/// Black, and the two pictures of the program: when they are from a card that was open before, they are taken
/// over once more.
const SPARE: usize = 3;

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
        let Some(layout) = wanted.layout else {
            return Ok(Some(self.program(wanted, pictures)));
        };
        let spots = spots(layout);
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

    /// Nothing lies over it.
    fn program(&mut self, wanted: &Wanted<'_>, pictures: &Pictures) -> Scene {
        let over = match self.over.take() {
            Some((_, over)) => over,
            None => Arc::new(Overlay::clear(self.size)),
        };
        self.over = Some((Vec::new(), Arc::clone(&over)));
        Scene {
            fields: vec![Field {
                x: 0,
                y: 0,
                size: self.size,
                plan: pictures.program.clone(),
            }],
            over,
            is_read: wanted.is_read,
        }
    }
}

/// The pictures of a slot by the ids that a field can have.
struct Pictures<'a> {
    state: &'a State,
    program: Plan,
    black: Kept,
    shown: Shown,
}

impl<'a> Pictures<'a> {
    /// A camera that is off keeps its last picture, which can be from a card that was open before. Such a
    /// picture is taken over to this one. A layer cannot be taken over, but a new one comes soon.
    fn new(moment: &'a Moment, inputs: &Inputs) -> Result<Self, Error> {
        let mut shown = moment.shown.clone();
        for Came { picture, .. } in &mut shown.cameras {
            let own = picture.as_ref().map(|picture| inputs.own(picture));
            *picture = own.transpose()?;
        }
        for Came { picture, .. } in &mut shown.layers {
            picture.take_if(|layer| !inputs.has_layer(layer));
        }
        Ok(Self {
            state: &moment.state,
            program: inputs.with_own(&moment.program)?,
            black: inputs.own(&moment.black)?,
            shown,
        })
    }

    /// `None` when the source has no picture.
    fn of(&self, source: &SourceId) -> Option<Plan> {
        match source.as_str() {
            "program" => Some(self.program.clone()),
            "preview" => self.look(&self.state.preview),
            "grading" if self.state.grading.source.as_str() == "program" => {
                Some(self.program.clone())
            }
            "grading" => self.look(&self.state.grading.source),
            "cg" => self.cut(&Look::cg()),
            _ => self.look(source),
        }
    }

    fn look(&self, id: &SourceId) -> Option<Plan> {
        self.cut(&Look::of(id, self.state)?)
    }

    fn cut(&self, look: &Look) -> Option<Plan> {
        self.shown.side(look, &self.black).map(Plan::cut)
    }
}

/// What other programs can take, and under which names.
fn goods(state: &State, program: Size) -> Vec<Goods<Subject>> {
    let named = |name: &str, subject| {
        let size = match subject {
            Subject::Program => program,
            Subject::View(view) => size(state.views.get(&view)?),
        };
        Some(Goods {
            name: format!("vswitcher/{name}"),
            what: subject,
            size,
        })
    };
    let outputs = state.outputs.iter().filter_map(|(connector, output)| {
        let subject = match output.show {
            Show::Program => Subject::Program,
            Show::Multiview => Subject::View(ViewId::Multiview),
            Show::Unknown => return None,
        };
        named(&connector.to_lowercase(), subject)
    });
    [
        named("program", Subject::Program),
        named("multiview", Subject::View(ViewId::Multiview)),
        named("crew", Subject::View(ViewId::Crew)),
        named("shading", Subject::View(ViewId::Shading)),
    ]
    .into_iter()
    .flatten()
    .chain(outputs)
    .collect()
}

pub(crate) fn is_ahead(moment: Instant) -> bool {
    Instant::now().checked_duration_since(moment).is_none()
}

fn size(layout: &Layout) -> Size {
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

    #[test]
    fn a_view_is_offered_from_its_own_place() {
        let wanted = |subject, is_shared| Wanted {
            subject,
            size: SIZE,
            layout: None,
            is_read: false,
            is_shared,
        };
        let [crew, multiview] = [ViewId::Crew, ViewId::Multiview].map(Subject::View);
        let all = [
            wanted(Subject::Program, false),
            wanted(crew, true),
            wanted(multiview, true),
        ];
        let places = [Subject::Program, crew, multiview].map(|subject| place_of(&all, subject));
        assert_eq!(places, [None, Some(1), Some(2)]);
    }

    /// What is over the picture for the cameramen, after a moment was drawn for these takers.
    fn over(painting: &mut Painting, frame: u64, state: &State, takers: &[ViewId]) -> Arc<Overlay> {
        let picture = SIZE.split(&[128; 16 * 8 * 2]).unwrap();
        let picture = painting.shelf.keep(&picture).unwrap();
        let moment = Moment {
            frame,
            grid_ns: 0,
            state: Arc::new(state.clone()),
            program: Plan::cut(picture.clone()),
            black: picture.clone(),
            shown: Shown {
                cameras: vec![Came {
                    source: "cam1".into(),
                    picture: Some(picture),
                    signal: Signal::Ok,
                }],
                layers: Vec::new(),
            },
            has_card: true,
        };
        let _takers: Vec<_> = takers.iter().map(|v| painting.wall.take(*v)).collect();
        painting.paint(&moment, None);
        let mut canvases = painting.open.as_ref().unwrap().canvases.iter();
        let canvas = canvases.find(|c| c.subject == ViewId::Crew.into()).unwrap();
        Arc::clone(&canvas.over.as_ref().unwrap().1)
    }

    fn painting() -> Painting {
        let setup = Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 4,
            layers: 0,
            slots: 1,
        };
        Painting {
            shelf: Mixing::start(setup, LONG, LONG).unwrap().shelf(),
            patience: LONG,
            wall: Wall::default(),
            stand: Stand::new(None, Colours::Screen),
            open: None,
            rest: None,
        }
    }

    #[test]
    fn a_program_that_takes_longer_than_the_rest_was_still_tried_alone() {
        let mut painting = painting();
        painting.give_up("a layout is too large", None);
        assert!(!painting.rest().unwrap().is_whole);
        // It began during this rest, and that is over when it is given up.
        let rest = Rest {
            until: Instant::now(),
            is_whole: false,
        };
        painting.rest = Some(rest);
        painting.give_up("the card is late", Some(rest));
        assert!(painting.rest().unwrap().is_whole);
    }

    #[test]
    fn what_is_prepared_is_used_again() {
        let mut painting = painting();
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
    fn an_output_has_the_name_of_its_connector_and_what_is_chosen_for_it() {
        let mut setup = vs_desk::strih("test", "0.0.0");
        let outputs = [
            ("DP-1-2", Show::Unknown),
            ("HDMI-0", Show::Multiview),
            ("HDMI-1", Show::Program),
        ];
        setup.outputs = outputs.map(|(name, show)| (name.into(), show)).into();
        let state = Switcher::new(setup).unwrap().state();
        let size = |width, height| Size { width, height };
        let goods = goods(&state, SIZE);
        let goods: Vec<_> = goods
            .iter()
            .map(|goods| (goods.name.as_str(), goods.what, goods.size))
            .collect();
        let view = Subject::View;
        let multiview = size(2560, 1440);
        let wanted = [
            ("vswitcher/program", Subject::Program, SIZE),
            ("vswitcher/multiview", view(ViewId::Multiview), multiview),
            ("vswitcher/crew", view(ViewId::Crew), size(1920, 1080)),
            ("vswitcher/shading", view(ViewId::Shading), multiview),
            ("vswitcher/hdmi-0", view(ViewId::Multiview), multiview),
            ("vswitcher/hdmi-1", Subject::Program, SIZE),
        ];
        assert_eq!(goods, wanted);
    }

    #[test]
    fn a_time_is_ahead_until_it_comes() {
        assert!(is_ahead(Instant::now() + LONG));
        assert!(!is_ahead(Instant::now()));
    }
}
