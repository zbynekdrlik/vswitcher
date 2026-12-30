//! The pictures for people: the operator's multiview, the one for the cameramen and the one for shading, the
//! program for screens, and all cameras small.

use std::collections::BTreeMap;
use std::iter;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{FalseColor, Layout, MAX_LUTS, Show, SourceId, State, ViewId};
use vs_core::{LutTable, LutTables};
use vs_gpu::{
    Colours, Error, Field, Inputs, LUT_SIDE, Offering, Overlay, Patch, Plan, Scene, Size, Tint,
    Views, ViewsSetup,
};
use vs_look::{
    Caption, FALSE_COLOURS, Face, Fill, Meter, Panel, Plate, SmallMeter, Spot, bare, faces, paint,
    scale, spots, spots_now,
};

use crate::idle::Idle;
use crate::mixing::Shelf;
use crate::moment::Moment;
use crate::stand::{Goods, Sharing, Stand};

/// The time after a failure before the views are tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// The previews are drawn in every so many slots, five times a second. They are for small pictures and for
/// measuring, and nobody looks at how something moves in them.
const PREVIEWS_EVERY: u64 = 6;

/// What a picture for people shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// The program as it is, without a name and a frame.
    Program,
    View(ViewId),
    /// All cameras small, each as it comes.
    Previews,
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
    /// What other programs take now, from the card.
    lent: Mutex<Vec<Subject>>,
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
            idle: Idle::default(),
            rest: None,
            previewed: None,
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

    /// What somebody in this process takes.
    fn taken(&self) -> Vec<Subject> {
        self.places().keys().copied().collect()
    }

    /// Whether anybody takes it, here or in another program.
    pub(crate) fn is_taken(&self, subject: impl Into<Subject>) -> bool {
        let subject = subject.into();
        self.lent().contains(&subject) || self.taken().contains(&subject)
    }

    fn lent(&self) -> MutexGuard<'_, Vec<Subject>> {
        self.0.lent.lock().unwrap_or_else(PoisonError::into_inner)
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
    idle: Idle,
    rest: Option<Rest>,
    /// The frame in which the previews were drawn last.
    previewed: Option<u64>,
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
    /// The same of the panel that says whether vswitcher keeps up. `None` when no field has room for it.
    panel: Option<(Panel, Vec<Spot>, Option<Patch>)>,
}

/// A picture and who takes it. All of them are prepared, so that nobody's picture stands still when somebody
/// begins to take another one.
struct Wanted {
    subject: Subject,
    size: Size,
    /// Whether somebody in this process takes it.
    is_read: bool,
    /// Whether another program takes it.
    is_shared: bool,
    /// Whether it is its turn in this slot.
    is_due: bool,
}

impl Wanted {
    fn is_taken(&self) -> bool {
        self.is_read || self.is_shared
    }

    fn is_drawn(&self) -> bool {
        self.is_due && self.is_taken()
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
            self.wall.lent().clear();
            return;
        }
        let inputs = self.shelf.now();
        let program = moment.program.first.picture.size();
        self.stand.set_up(&inputs, &goods(&moment.state, program));
        let mut wanted = self.wanted(moment, program);
        *self.wall.lent() = shared(&wanted);
        if rest.is_some() {
            // A layout that the card cannot draw does not take the program from the screens.
            wanted.truncate(1);
        }
        if !wanted.iter().any(Wanted::is_taken) {
            if self.idle.is_long(Instant::now()) {
                self.open = None;
            }
            return;
        }
        self.idle.ends();
        if rest.is_some_and(|rest| rest.is_whole) {
            return;
        }
        if !wanted.iter().any(Wanted::is_drawn) {
            return;
        }
        match self.draw(&inputs, moment, &wanted) {
            Ok(()) => {
                if place_of(&wanted, Subject::Previews).is_some() {
                    self.previewed = Some(moment.frame);
                }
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
    fn wanted(&self, moment: &Moment, program: Size) -> Vec<Wanted> {
        let taken = self.wall.taken();
        let wanted = |subject, size| Wanted {
            subject,
            size,
            is_read: taken.contains(&subject),
            is_shared: self.stand.is_taken(subject),
            is_due: true,
        };
        let views = (moment.state.views.iter())
            .map(|(view, layout)| wanted(Subject::View(*view), size(layout)));
        let previews = moment.state.previews.iter().map(|layout| Wanted {
            is_due: is_turn(self.previewed, moment.frame),
            ..wanted(Subject::Previews, size(layout))
        });
        iter::once(wanted(Subject::Program, program))
            .chain(views)
            .chain(previews)
            .collect()
    }

    fn draw(&mut self, inputs: &Inputs, moment: &Moment, wanted: &[Wanted]) -> Result<(), Error> {
        let fits = |open: &Open| {
            let same = |(canvas, wanted): (&Canvas, &Wanted)| {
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

        let moment = moment.with_own(inputs)?;
        let scenes = open
            .canvases
            .iter_mut()
            .zip(wanted)
            .map(|(canvas, wanted)| canvas.scene(wanted, &moment));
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

/// Whether the previews are drawn in this frame, when they were drawn last in that one.
fn is_turn(last: Option<u64>, frame: u64) -> bool {
    last.is_none_or(|last| frame.saturating_sub(last) >= PREVIEWS_EVERY)
}

/// What other programs take.
fn shared(wanted: &[Wanted]) -> Vec<Subject> {
    let shared = wanted.iter().filter(|wanted| wanted.is_shared);
    shared.map(|wanted| wanted.subject).collect()
}

/// Where something is among the views, if it is drawn now.
fn place_of(wanted: &[Wanted], subject: Subject) -> Option<usize> {
    (wanted.iter()).position(|wanted| wanted.subject == subject && wanted.is_drawn())
}

impl Open {
    fn new(inputs: &Inputs, moment: &Moment, wanted: &[Wanted]) -> Result<Self, Error> {
        let canvases: Vec<_> = wanted
            .iter()
            .map(|wanted| Canvas {
                subject: wanted.subject,
                size: wanted.size,
                over: None,
                panel: None,
            })
            .collect();
        let views = inputs.views(&ViewsSetup {
            views: canvases.iter().map(|canvas| canvas.size).collect(),
            // A camera that is made larger can be there as it came too.
            pictures: moment.shown.cameras.len() * 2 + SPARE,
            slots: 1,
            scales: FALSE_COLOURS.iter().filter_map(scale).collect(),
            luts: MAX_LUTS,
        })?;
        Ok(Self { views, canvases })
    }
}

/// Black, and the two pictures of the program: when they are from a card that was open before, they are taken
/// over once more.
const SPARE: usize = 3;

impl Canvas {
    fn scene(&mut self, wanted: &Wanted, moment: &Moment) -> Result<Option<Scene>, Error> {
        if !wanted.is_drawn() {
            return Ok(None);
        }
        let view = match wanted.subject {
            Subject::Program => return Ok(Some(self.program(wanted, moment))),
            Subject::Previews => return Ok(Some(self.previews(wanted, moment))),
            Subject::View(view) => view,
        };
        let spots = spots_now(view, &moment.state);
        let faces = faces(&spots, &moment.state, |source| {
            match moment.picture(source) {
                Some(_) => Fill::Picture,
                None => Fill::Missing,
            }
        });
        let faces = match view {
            ViewId::ShadingBig => bare(faces, &moment.state, |source| moment.seen(source)),
            _ => faces,
        };
        let fields = faces
            .iter()
            .filter(|face| face.fill == Fill::Picture)
            .filter_map(|Face { spot, .. }| {
                let tint = tint(&spot.false_color, &moment.lut_tables);
                let plan = moment.picture(spot.source.as_ref()?)?;
                Some(field(spot, plan, tint))
            })
            .collect();
        let over = match self.over.take() {
            Some((painted, over)) if painted == faces => over,
            _ => {
                let Size { width, height } = self.size;
                let pixels = paint(view, width, height, &faces);
                Arc::new(Overlay::new(self.size, pixels)?)
            }
        };
        let meter = match view {
            ViewId::Multiview => meter(self.size, moment, &faces)?,
            _ => None,
        };
        let of_stream = match view {
            ViewId::Multiview => small_meter(self.size, moment, &faces)?,
            _ => None,
        };
        let patches = self.panel(moment, &spots)?.into_iter();
        let patches = patches.chain(meter).chain(of_stream);
        self.over = Some((faces, Arc::clone(&over)));
        Ok(Some(Scene {
            fields,
            over,
            patches: patches.collect(),
            is_read: wanted.is_read,
        }))
    }

    /// Whether vswitcher keeps up, in the first field for it that has room. It is painted again when it says
    /// something else.
    fn panel(&mut self, moment: &Moment, spots: &[Spot]) -> Result<Option<Patch>, Error> {
        let fields = spots.iter().filter(|spot| spot.shows_status());
        let fields: Vec<_> = fields.map(|spot| with_room(self.size, spot)).collect();
        if fields.is_empty() {
            return Ok(None);
        }
        let panel = Panel::of(&moment.state, &moment.performance);
        let patch = match self.panel.take() {
            Some((before, places, patch)) if before == panel && places == fields => patch,
            _ => {
                let mut fields = fields.iter();
                let plate = fields.find_map(|spot| panel.paint(self.size.width, spot));
                plate.map(patch).transpose()?
            }
        };
        self.panel = Some((panel, fields, patch.clone()));
        Ok(patch)
    }

    fn program(&mut self, wanted: &Wanted, moment: &Moment) -> Scene {
        let field = Field {
            x: 0,
            y: 0,
            size: self.size,
            plan: moment.program.clone(),
            tint: Tint::Own,
        };
        self.clean(wanted, vec![field])
    }

    fn previews(&mut self, wanted: &Wanted, moment: &Moment) -> Scene {
        let spots = moment.state.previews.as_ref().map(spots);
        let fields = (spots.iter().flatten())
            .filter_map(|spot| Some(field(spot, moment.uncut(spot.source.as_ref()?)?, Tint::Own)))
            .collect();
        self.clean(wanted, fields)
    }

    /// Nothing lies over these fields.
    fn clean(&mut self, wanted: &Wanted, fields: Vec<Field>) -> Scene {
        let over = match self.over.take() {
            Some((_, over)) => over,
            None => Arc::new(Overlay::clear(self.size)),
        };
        self.over = Some((Vec::new(), Arc::clone(&over)));
        Scene {
            fields,
            over,
            patches: Vec::new(),
            is_read: wanted.is_read,
        }
    }
}

/// The tables are those that the card takes.
const _: () = assert!(LutTable::SIDE == LUT_SIDE);

fn tint(of: &FalseColor, luts: &LutTables) -> Tint {
    if let FalseColor::Lut(id) = of {
        let table = luts.get(id).map(|table| Arc::clone(table.colours()));
        return table.map_or(Tint::Own, Tint::Lut);
    }
    let scale = FALSE_COLOURS.iter().position(|one| one == of);
    scale.map_or(Tint::Own, Tint::Scale)
}

fn field(spot: &Spot, plan: Plan, tint: Tint) -> Field {
    Field {
        x: spot.x,
        y: spot.y,
        size: Size {
            width: spot.width,
            height: spot.height,
        },
        plan,
        tint,
    }
}

/// The meter of the sound, in the first field with the program that has room for it.
fn meter(view: Size, moment: &Moment, faces: &[Face]) -> Result<Option<Patch>, Error> {
    let spots = faces.iter().map(|face| &face.spot);
    let shows_program = |source: &SourceId| source.as_str() == SourceId::PROGRAM;
    let mut programs = spots.filter(|spot| spot.source.as_ref().is_some_and(shows_program));
    let meter = Meter::of(&moment.state, moment.level.as_ref());
    let plate = meter.and_then(|meter| programs.find_map(|spot| meter.paint(view.width, spot)));
    plate.map(patch).transpose()
}

/// The meter of the stream, in the first field with its picture that has room for it.
fn small_meter(view: Size, moment: &Moment, faces: &[Face]) -> Result<Option<Patch>, Error> {
    let shows_stream = |face: &&Face| matches!(face.caption, Some(Caption::Stream(..)));
    let mut streams = faces.iter().filter(shows_stream);
    let meter = moment.shown.stream.map(SmallMeter);
    let plate =
        meter.and_then(|meter| streams.find_map(|face| meter.paint(view.width, &face.spot)));
    plate.map(patch).transpose()
}

/// The middle of a field that is higher than a small picture as wide as it can be.
fn with_room(view: Size, field: &Spot) -> Spot {
    let row = (field.width as usize * 4).max(1);
    let height = (Patch::most_bytes(view) / row).min(field.height as usize) as u32;
    Spot {
        y: field.y + (field.height - height) / 2,
        height,
        ..field.clone()
    }
}

fn patch(plate: Plate) -> Result<Patch, Error> {
    let size = Size {
        width: plate.width,
        height: plate.height,
    };
    Ok(Patch {
        x: plate.x,
        y: plate.y,
        over: Arc::new(Overlay::new(size, plate.pixels)?),
    })
}

/// What other programs can take, and under which names.
fn goods(state: &State, program: Size) -> Vec<Goods<Subject>> {
    let named = |name: String, subject| {
        let size = match subject {
            Subject::Program => program,
            Subject::View(view) => size(state.views.get(&view)?),
            Subject::Previews => size(state.previews.as_ref()?),
        };
        Some(Goods {
            name,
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
        named(vs_feed::screen(connector), subject)
    });
    let views = ViewId::ALL.map(|view| named(vs_feed::view(view), Subject::View(view)));
    let program = named(vs_feed::screen("program"), Subject::Program);
    let previews = named(vs_feed::screen("previews"), Subject::Previews);
    let all = [program]
        .into_iter()
        .chain(views)
        .chain([previews])
        .flatten();
    all.chain(outputs).collect()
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
    use vs_api::Performance;
    use vs_api::Signal;
    use vs_core::Switcher;
    use vs_gpu::{Choice, Setup};

    use super::*;
    use crate::{Came, Mixing, Shown};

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
            is_read: false,
            is_shared,
            is_due: true,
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

    fn moment(painting: &Painting, frame: u64, state: &State) -> Moment {
        let picture = SIZE.split(&[128; 16 * 8 * 2]).unwrap();
        let picture = painting.shelf.keep(&picture).unwrap();
        Moment {
            frame,
            grid_ns: 0,
            state: Arc::new(state.clone()),
            level: None,
            performance: Arc::default(),
            lut_tables: Arc::default(),
            program: Plan::cut(picture.clone()),
            black: picture.clone(),
            shown: Shown {
                cameras: vec![Came {
                    source: "cam1".into(),
                    picture: Some(picture),
                    signal: Signal::Ok,
                }],
                ..Shown::default()
            },
            has_card: true,
        }
    }

    /// What is over the picture for the cameramen, after a moment was drawn for these takers.
    fn over(painting: &mut Painting, frame: u64, state: &State, takers: &[ViewId]) -> Arc<Overlay> {
        let moment = moment(painting, frame, state);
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
            idle: Idle::default(),
            rest: None,
            previewed: None,
        }
    }

    /// One who was killed is still being cleared away by the driver, and whoever lets go of memory of the card
    /// waits for that, together with the program (#46).
    #[test]
    fn the_memory_of_the_card_outlasts_the_last_one_who_took_it() {
        let mut painting = painting();
        let state = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
        let moment = moment(&painting, 1, &state.state());
        let taker = painting.wall.take(ViewId::Crew);
        painting.paint(&moment, None);
        assert!(painting.open.is_some());
        drop(taker);
        painting.paint(&moment, None);
        assert!(painting.open.is_some());
    }

    #[test]
    fn a_page_is_seen_where_no_camera_is() {
        let state = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
        let mut state = state.state();
        state.preview = "bible".into();
        let moment = moment(&painting(), 1, &state);
        for source in ["bible", "preview"] {
            assert_eq!(moment.seen(&source.into()), Some("bible".into()));
        }
        assert_eq!(moment.seen(&"status".into()), None);
    }

    #[test]
    fn what_is_shared_is_what_other_programs_take() {
        let wanted = |view: ViewId, is_shared| Wanted {
            subject: view.into(),
            size: SIZE,
            is_read: !is_shared,
            is_shared,
            is_due: false,
        };
        let all = [
            wanted(ViewId::Crew, false),
            wanted(ViewId::ShadingBig, true),
        ];
        assert_eq!(shared(&all), [ViewId::ShadingBig.into()]);
    }

    #[test]
    fn it_is_known_what_somebody_takes_here_and_in_other_programs() {
        let mut painting = painting();
        let wall = painting.wall.clone();
        assert!(!wall.is_taken(ViewId::ShadingBig));
        let taker = wall.take(ViewId::ShadingBig);
        assert!(wall.is_taken(ViewId::ShadingBig));
        assert!(!wall.is_taken(ViewId::Shading));
        drop(taker);
        assert!(!wall.is_taken(ViewId::ShadingBig));

        let state = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
        let mut moment = moment(&painting, 1, &state.state());
        for has_card in [true, false] {
            *wall.lent() = vec![ViewId::ShadingBig.into()];
            assert!(wall.is_taken(ViewId::ShadingBig));
            moment.has_card = has_card;
            painting.paint(&moment, None);
            let is_taken = wall.is_taken(ViewId::ShadingBig);
            assert!(!is_taken, "nobody takes it, {has_card}");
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
    fn the_panel_is_painted_again_only_for_something_else() {
        let painting = painting();
        let mut switcher = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
        let mut moment = moment(&painting, 1, &switcher.state());
        let layout = &switcher.state().views[&ViewId::Multiview];
        let (size, all) = (size(layout), spots(layout));
        let mut canvas = Canvas {
            subject: ViewId::Multiview.into(),
            size,
            over: None,
            panel: None,
        };
        let mut paint = |moment: &Moment, spots: &[Spot]| {
            let patch = canvas.panel(moment, spots).unwrap().unwrap();
            patch.over
        };
        let first = paint(&moment, &all);
        assert!(Arc::ptr_eq(&first, &paint(&moment, &all)));
        moment.performance = Arc::new(Performance {
            missed: 1,
            ..Performance::default()
        });
        let missed = paint(&moment, &all);
        assert!(!Arc::ptr_eq(&first, &missed));
        switcher.set_signal(&"cam2".into(), Signal::Ok).unwrap();
        moment.state = Arc::new(switcher.state());
        let came = paint(&moment, &all);
        assert!(!Arc::ptr_eq(&missed, &came));
        let mut lower = all.clone();
        lower.iter_mut().for_each(|spot| spot.y += 2);
        assert!(!Arc::ptr_eq(&came, &paint(&moment, &lower)));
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
            (
                "vswitcher/shading-big",
                view(ViewId::ShadingBig),
                size(1920, 1080),
            ),
            ("vswitcher/previews", Subject::Previews, size(3840, 1080)),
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

    /// Otherwise no view would be drawn at all.
    #[test]
    fn the_meter_of_the_biggest_view_has_room_on_the_card() {
        let field = vs_look::Spot {
            x: 0,
            y: 0,
            width: 7680,
            height: 7680,
            source: None,
            false_color: vs_api::FalseColor::Off,
            is_alone: true,
        };
        let plate = Meter::Lost.paint(7680, &field).unwrap();
        let whole = Size {
            width: 7680,
            height: 7680,
        };
        assert!(plate.pixels.len() <= Patch::most_bytes(whole));
    }
}
