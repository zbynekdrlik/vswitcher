//! Pictures made of fields: the operator's multiview, the picture for the cameramen, the one for shading.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;

use crate::card::{Card, Mapped, SETTINGS, Work};
use crate::in_use::InUse;
use crate::job::{DOWNLOADING, DRAWING, DRAWN, Job, READING, STAMPS, Stamps, UPLOADED};
use crate::kept::Home;
use crate::kit::Kit;
use crate::layer::{Over, finished};
use crate::pass::Pass;
use crate::renderer::place;
use crate::{CardTimes, Error, Inputs, Kept, Offer, Plan, Size};

const FIELD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/field.spv"));
const OVER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/over.spv"));

/// Pixels of a view that one work group makes, in each direction, as written in the shaders.
const GROUP: u32 = 8;
/// The bytes of a scale on the card.
const SCALE: usize = size_of::<Scale>() / 3 * 4;
/// How many points of red, of green and of blue a LUT has, as written in the shader.
pub const LUT_SIDE: usize = 33;
/// The bytes of a LUT on the card.
const LUT: usize = LUT_SIDE.pow(3) * 4;
/// The most that commands can carry in themselves, by the rules of Vulkan.
const MOST_INLINE: usize = 65536;
/// Black that covers everything, as the card stores it.
const BLACK: u32 = 0xFF00_0000;

/// The settings of the shader for one field, in the order in which it has them.
type FieldSettings = [u32; OWN + size_of::<Over>() / 4 + 2];
/// Those before the layers. After them come the scale and the LUT.
const OWN: usize = 10;
const _: () = assert!(size_of::<FieldSettings>() <= SETTINGS as usize);
/// The place of what lies over a view, its size, and the width of the view.
type OverSettings = [u32; 5];

/// What the views need room for.
#[derive(Debug, Clone)]
pub struct ViewsSetup {
    /// The size of each view.
    pub views: Vec<Size>,
    /// How many different pictures all views of one slot can show together.
    pub pictures: usize,
    /// How many slots can be on the card at once.
    pub slots: usize,
    /// The scales that a field can have.
    pub scales: Vec<Scale>,
    /// How many different LUTs all views of one slot can have together.
    pub luts: usize,
}

/// Red, green and blue for each level of the brightness, as it is in the pictures. A field with a scale is
/// painted with them in the place of its own colours.
pub type Scale = [[u8; 3]; 256];

/// A colour for each of [`LUT_SIDE`]³ colours, where red changes the fastest. Red, green and blue have 10 bits each, red
/// the lowest, in quarters of a step of 8 bits, so 1020 is the most. The colours between them are mixed.
pub type Lut = Arc<[u32]>;

/// What a field makes of the colours of its picture.
#[derive(Debug, Clone, Default)]
pub enum Tint {
    /// They stay as they are.
    #[default]
    Own,
    /// The number of a scale among those of the [`ViewsSetup`].
    Scale(usize),
    /// It goes to the card once and stays there for as long as the scenes have the same one.
    Lut(Lut),
}

/// What one view shows.
#[derive(Debug, Clone)]
pub struct Scene {
    /// A later one lies over an earlier one. Where there is none, the view is black.
    pub fields: Vec<Field>,
    pub over: Arc<Overlay>,
    /// They lie over all the rest, a later one over an earlier one. At most [`Patch::MOST`].
    pub patches: Vec<Patch>,
    /// Whether the processor reads it, with [`Drawn::view`].
    pub is_read: bool,
}

/// A view that other programs get too.
pub struct Offering<'a> {
    /// The number of the view.
    pub view: usize,
    pub offer: &'a mut Offer,
    /// When the slot starts. The programs are told.
    pub grid_ns: i64,
}

/// A picture somewhere in a view.
#[derive(Debug, Clone)]
pub struct Field {
    pub x: u32,
    pub y: u32,
    pub size: Size,
    /// The picture or the two of a fade, as in the program.
    pub plan: Plan,
    pub tint: Tint,
}

/// What lies over the fields of a view. It goes to the card once and stays there for as long as the scenes
/// have the same one.
#[derive(Debug)]
pub struct Overlay {
    size: Size,
    pixels: Box<[u8]>,
}

/// A small picture somewhere in a view that can be another one in every slot: an [`Overlay`] of the whole view is
/// too much for that.
#[derive(Debug, Clone)]
pub struct Patch {
    pub x: u32,
    pub y: u32,
    pub over: Arc<Overlay>,
}

/// Draws the views. It belongs to one thread, and the card lets the program go first.
pub struct Views {
    home: Arc<Home>,
    kit: Kit,
    sizes: Vec<Size>,
    /// The size of the pictures in the fields.
    picture: Size,
    /// How many of them the views of a slot can show.
    pictures: usize,
    /// All scales, one after another, as the card has them.
    scales: Vec<u8>,
    /// How many LUTs the views of a slot can have.
    luts: usize,
    places: Vec<Place>,
    field: Pass,
    over: Pass,
    stamps: Option<vk::QueryPool>,
}

/// The finished views of a slot.
#[derive(Debug)]
pub struct Drawn<'a> {
    views: Vec<Option<&'a [u8]>>,
    /// `None` when the card cannot tell.
    pub times: Option<CardTimes>,
}

/// What one slot needs on the card. The slots take turns in the places.
struct Place {
    /// The slot that was drawn here last.
    slot: Option<u64>,
    /// Its pictures. The card may read them until it is done with the slot.
    plans: Vec<Plan>,
    submission: u64,
    commands: vk::CommandBuffer,
    /// Its pictures on the card, one after another.
    pictures: vk::Buffer,
    scales: vk::Buffer,
    luts: Luts,
    canvases: Vec<Canvas>,
}

/// The room for the LUTs of a slot.
struct Luts {
    /// Those that are in the memory of the computer, each at its place.
    there: Vec<Option<Lut>>,
    bytes: Mapped,
    system: vk::Buffer,
    /// From here the card reads them, thousands of times for each field.
    card: vk::Buffer,
}

/// One view of one slot.
struct Canvas {
    /// The one that is on the card.
    over: Option<Arc<Overlay>>,
    over_bytes: Mapped,
    over_system: vk::Buffer,
    over_card: vk::Buffer,
    small: [Small; Patch::MOST],
    view: vk::Buffer,
    /// For the processor. Made when it wants the view for the first time.
    result: Option<(vk::Buffer, Mapped)>,
    /// Whether the processor gets the last one.
    is_read: bool,
}

/// The room for a small picture of a view. The card reads it from the memory of the computer.
struct Small {
    /// The one that is there.
    over: Option<Arc<Overlay>>,
    bytes: Mapped,
    buffer: vk::Buffer,
}

impl Overlay {
    /// One that covers nothing.
    pub fn clear(size: Size) -> Self {
        Self {
            size,
            pixels: vec![0; pixels(size)].into(),
        }
    }

    /// `pixels` are red, green, blue and how much the pixel covers, row by row. The colours are already
    /// multiplied by how much it covers.
    pub fn new(size: Size, pixels: Vec<u8>) -> Result<Self, Error> {
        if pixels.len() != self::pixels(size) {
            return Err(Error::WrongPixels(size));
        }
        Ok(Self {
            size,
            pixels: pixels.into(),
        })
    }
}

impl Drawn<'_> {
    /// The pixels of a view: red, green, blue and 255, row by row. `None` when the slot had no scene for
    /// it, or not for the processor.
    pub fn view(&self, number: usize) -> Option<&[u8]> {
        self.views.get(number).copied().flatten()
    }
}

impl Inputs {
    /// Prepares views of the pictures that are kept here. It takes a while, and may be done on any thread.
    /// The card must be done with all views that were drawn before.
    pub fn views(&self, setup: &ViewsSetup) -> Result<Views, Error> {
        let home = self.home().ok_or(Error::WithoutCard)?;
        Views::new(home, self.size(), setup)
    }
}

impl Views {
    fn new(home: &Arc<Home>, picture: Size, setup: &ViewsSetup) -> Result<Self, Error> {
        if setup.views.is_empty() || setup.pictures == 0 || setup.slots == 0 {
            return Err(Error::NothingToOpen);
        }
        let card = &home.card;
        // What was let go before the card was done with it still has its memory and its pictures. On a card
        // that hangs, more and more of that would be gone.
        if !card.finished(Work::Views, Duration::ZERO) {
            return Err(Error::Hanging);
        }
        let pictures = picture.bytes().saturating_mul(setup.pictures);
        if !summable(picture) || pictures > card.can_bind() {
            return Err(Error::UnusableSize(picture));
        }
        for size in &setup.views {
            check(card, *size)?;
        }

        let scales: Vec<u8> = (setup.scales.iter().flatten())
            .flat_map(|[red, green, blue]| [*red, *green, *blue, 255])
            .collect();
        if scales.len() > MOST_INLINE {
            return Err(Error::Full);
        }
        let mut kit = Kit::new(card);
        let stamps = kit.stamp_pool(setup.slots * STAMPS)?;
        let places = kit
            .command_buffers(setup.slots)?
            .into_iter()
            .map(|commands| {
                let bytes = [pictures, scales.len()];
                Place::new(&mut kit, commands, bytes, setup.luts, &setup.views)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut of_fields = Vec::new();
        let mut of_overs = Vec::new();
        let mut of_patches = Vec::new();
        for place in &places {
            for canvas in &place.canvases {
                let Place {
                    pictures,
                    scales,
                    luts,
                    ..
                } = place;
                of_fields.push([*pictures, home.layers, canvas.view, *scales, luts.card]);
                of_overs.push([canvas.over_card, canvas.view]);
                of_patches.extend(canvas.small.iter().map(|small| [small.buffer, canvas.view]));
            }
        }
        of_overs.append(&mut of_patches);
        let settings = size_of::<FieldSettings>() as u32;
        let field = Pass::new(&mut kit, FIELD, settings, &of_fields)?;
        let settings = size_of::<OverSettings>() as u32;
        let over = Pass::new(&mut kit, OVER, settings, &of_overs)?;
        Ok(Self {
            home: Arc::clone(home),
            kit,
            sizes: setup.views.clone(),
            picture,
            pictures: setup.pictures,
            scales,
            luts: setup.luts,
            places,
            field,
            over,
            stamps,
        })
    }

    /// Whether they were prepared on the card of these pictures.
    pub fn are_of(&self, inputs: &Inputs) -> bool {
        inputs
            .home()
            .is_some_and(|home| Arc::ptr_eq(home, &self.home))
    }

    /// Starts the views of a slot and does not wait for them. There is a scene or none for each view. The
    /// card holds the pictures until the place of the slot is used again.
    pub fn draw(
        &mut self,
        slot: u64,
        scenes: &[Option<Scene>],
        offers: Vec<Offering<'_>>,
    ) -> Result<(), Error> {
        let index = place(slot, self.places.len());
        let card = &self.home.card;
        if !card.is_done(Work::Views, self.places[index].submission)? {
            return Err(Error::Busy { slot });
        }
        let recipe = self.recipe(scenes)?;
        if !offers.iter().all(|offering| self.fits(offering, scenes)) {
            return Err(Error::WrongScene);
        }
        let turns = offers
            .into_iter()
            .map(|o| (o.view, o.offer.turn(o.grid_ns)));
        let turns: Vec<_> = turns.collect();
        let signals: Vec<_> = turns.iter().map(|(_, turn)| turn.signal()).collect();

        let sets_of_all = self.places.len() * self.sizes.len();
        let place = &mut self.places[index];
        place.slot = None;
        for (canvas, scene) in place.shown(scenes) {
            if scene.is_read && canvas.result.is_none() {
                canvas.result = Some(canvas.make_result(&mut self.kit)?);
            }
        }
        let commands = place.commands;
        let device = &card.device;
        let job = Job {
            card,
            commands,
            stamps: self.stamps.map(|pool| Stamps::of(pool, index)),
        };
        // SAFETY: the card is done with this place, so its commands and buffers are free. All handles are of
        // this card, and `recipe` made sure that all copies and fields stay inside the buffers and the
        // offers. The place holds the pictures until the submission is done, so nobody writes there. A turn
        // has a higher value than all before it.
        let submission = unsafe {
            job.begin()?;
            for (n, from) in recipe.pictures.iter().enumerate() {
                let bytes = self.picture.bytes();
                let copy = vk::BufferCopy::default()
                    .src_offset(*from)
                    .dst_offset((n * bytes) as u64)
                    .size(bytes as u64);
                device.cmd_copy_buffer(commands, self.home.buffer, place.pictures, &[copy]);
            }
            if !self.scales.is_empty() {
                device.cmd_update_buffer(commands, place.scales, 0, &self.scales);
            }
            place.luts.lay(&recipe.luts);
            if let Some(whole) = place.luts.whole(recipe.luts.len()) {
                device.cmd_copy_buffer(commands, place.luts.system, place.luts.card, &[whole]);
            }
            for (canvas, scene) in place.shown(scenes) {
                canvas.lay(&scene.over);
                for (small, patch) in canvas.small.iter_mut().zip(&scene.patches) {
                    small.lay(&patch.over);
                }
                if canvas.over.is_none() {
                    let whole = [canvas.whole()];
                    device.cmd_copy_buffer(commands, canvas.over_system, canvas.over_card, &whole);
                }
                device.cmd_fill_buffer(commands, canvas.view, 0, vk::WHOLE_SIZE, BLACK);
            }
            job.stamp(1);

            job.barrier(UPLOADED, DRAWING);
            for field in &recipe.fields {
                if field.lies_over {
                    job.barrier(DRAWN, DRAWING);
                }
                let set = index * self.sizes.len() + field.view;
                let settings = field.settings.map(u32::to_ne_bytes);
                let settings = settings.as_flattened();
                self.field
                    .record(card, commands, set, settings, groups(field.size));
            }
            job.barrier(DRAWN, DRAWING);
            let over = |set, [x, y]: [u32; 2], size: Size, view: Size| {
                let settings: OverSettings = [x, y, size.width, size.height, view.width];
                let settings = settings.map(u32::to_ne_bytes);
                let settings = settings.as_flattened();
                self.over
                    .record(card, commands, set, settings, groups(size));
            };
            let first = index * self.sizes.len();
            for (view, size) in self.sizes.iter().enumerate() {
                if scenes[view].is_some() {
                    over(first + view, [0, 0], *size, *size);
                }
            }
            // Their sets come after all the others.
            let first = sets_of_all + first * Patch::MOST;
            for number in 0..Patch::MOST {
                job.barrier(DRAWN, DRAWING);
                for (view, size) in self.sizes.iter().enumerate() {
                    let patches = scenes[view].iter().flat_map(|scene| &scene.patches);
                    for Patch { x, y, over: small } in patches.skip(number).take(1) {
                        let set = first + view * Patch::MOST + number;
                        over(set, [*x, *y], small.size, *size);
                    }
                }
            }
            job.stamp(2);

            job.barrier(DRAWN, DOWNLOADING);
            for (canvas, scene) in place.shown(scenes) {
                if let Some((result, _)) = canvas.result.as_ref().filter(|_| scene.is_read) {
                    let whole = [canvas.whole()];
                    device.cmd_copy_buffer(commands, canvas.view, *result, &whole);
                }
            }
            for (view, turn) in &turns {
                turn.record(commands, &[(place.canvases[*view].view, 0)]);
            }
            job.barrier(UPLOADED, READING);
            job.stamp(3);
            device.end_command_buffer(commands)?;
            let layers = finished(card, recipe.layers);
            card.submit(Work::Views, commands, &[layers], &signals)?
        };
        for (canvas, scene) in place.shown(scenes) {
            canvas.over = Some(Arc::clone(&scene.over));
        }
        for (canvas, scene) in place.canvases.iter_mut().zip(scenes) {
            canvas.is_read = scene.as_ref().is_some_and(|scene| scene.is_read);
        }
        place.plans = recipe.plans;
        place.submission = submission;
        place.slot = Some(slot);
        turns.into_iter().try_for_each(|(_, turn)| turn.show())
    }

    /// Waits for the views of a slot, at most for `timeout`. They can be read until the next
    /// [`draw`](Self::draw).
    pub fn finish(&self, slot: u64, timeout: Duration) -> Result<Drawn<'_>, Error> {
        let index = place(slot, self.places.len());
        let place = &self.places[index];
        if place.slot != Some(slot) {
            return Err(Error::NotRendered { slot });
        }
        let card = &self.home.card;
        if !card.wait(Work::Views, place.submission, timeout)? {
            return Err(Error::TimedOut { slot });
        }
        let times = match self.stamps {
            Some(pool) => Stamps::of(pool, index).read(card)?,
            None => None,
        };
        Ok(Drawn {
            views: place.canvases.iter().map(Canvas::finished).collect(),
            times: times.map(CardTimes::new),
        })
    }

    /// Whether the view is drawn, on the card of the offer and in its size.
    fn fits(&self, offering: &Offering<'_>, scenes: &[Option<Scene>]) -> bool {
        let Offering { view, offer, .. } = offering;
        matches!(scenes.get(*view), Some(Some(_)))
            && offer.is_on(&self.home)
            && !offer.is_of_cameras()
            && offer.size() == self.sizes[*view]
    }

    /// Checks the scenes and says what the card has to do for them.
    fn recipe(&self, scenes: &[Option<Scene>]) -> Result<Recipe, Error> {
        if scenes.len() != self.sizes.len() {
            return Err(Error::WrongScene);
        }
        let mut recipe = Recipe::default();
        for (view, (scene, size)) in scenes.iter().zip(&self.sizes).enumerate() {
            let Some(scene) = scene else { continue };
            let scales = self.scales.len() / SCALE;
            let fits = |f: &Field| {
                let is_there = match &f.tint {
                    Tint::Own => true,
                    Tint::Scale(scale) => *scale < scales,
                    Tint::Lut(lut) => size_of_val(&**lut) == LUT,
                };
                is_there && f.is_inside(*size)
            };
            let patches_fit = scene.patches.len() <= Patch::MOST
                && scene.patches.iter().all(|patch| patch.fits(*size));
            if scene.over.size != *size || !patches_fit || !scene.fields.iter().all(fits) {
                return Err(Error::WrongScene);
            }
            for (n, field) in scene.fields.iter().enumerate() {
                let first = &field.plan.first.picture;
                let (second, share) = match &field.plan.fade {
                    None => (first, 0),
                    Some((second, share)) => (&second.picture, share.raw()),
                };
                let mut start = |kept: &Kept| -> Result<u32, Error> {
                    let number = recipe.picture(kept.offset_on(&self.home)?, self.pictures)?;
                    Ok((number * self.picture.bytes()) as u32)
                };
                let own: [u32; OWN] = [
                    start(first)?,
                    start(second)?,
                    share,
                    self.picture.width,
                    self.picture.height,
                    field.x,
                    field.y,
                    field.size.width,
                    field.size.height,
                    size.width,
                ];
                let (over, layers) = field.plan.over_on(&self.home)?;
                recipe.layers = recipe.layers.max(layers);
                let mut settings: FieldSettings = [0; _];
                settings[..OWN].copy_from_slice(&own);
                let over = over.as_flattened();
                settings[OWN..OWN + over.len()].copy_from_slice(over);
                let (scale, lut) = match &field.tint {
                    Tint::Own => (0, 0),
                    Tint::Scale(scale) => (scale + 1, 0),
                    Tint::Lut(lut) => (0, recipe.lut(lut, self.luts)? + 1),
                };
                settings[OWN + over.len()..].copy_from_slice(&[scale as u32, lut as u32]);
                recipe.plans.push(field.plan.clone());
                recipe.fields.push(FieldWork {
                    view,
                    size: field.size,
                    settings,
                    lies_over: scene.fields[..n].iter().any(|under| field.touches(under)),
                });
            }
        }
        Ok(recipe)
    }
}

impl Drop for Views {
    fn drop(&mut self) {
        let plans = self.places.iter_mut().flat_map(|p| p.plans.drain(..));
        let plans: Vec<Plan> = plans.collect();
        InUse::new(Work::Views, self.kit.take(), plans, &self.home).let_go();
    }
}

/// What the card has to do for the views of one slot.
#[derive(Default)]
struct Recipe {
    /// Where the pictures are in the buffer of the kept ones, each of them once.
    pictures: Vec<u64>,
    /// Each of them once, too.
    luts: Vec<Lut>,
    fields: Vec<FieldWork>,
    /// Those whose pictures are used.
    plans: Vec<Plan>,
    /// The last work on the layers in them.
    layers: u64,
}

struct FieldWork {
    view: usize,
    size: Size,
    settings: FieldSettings,
    /// A field before it in the same view must be finished first.
    lies_over: bool,
}

impl Recipe {
    /// The number of a picture on the card.
    fn picture(&mut self, at: u64, places: usize) -> Result<usize, Error> {
        if let Some(number) = self.pictures.iter().position(|other| *other == at) {
            return Ok(number);
        }
        if self.pictures.len() == places {
            return Err(Error::Full);
        }
        self.pictures.push(at);
        Ok(self.pictures.len() - 1)
    }

    /// The same for a LUT.
    fn lut(&mut self, lut: &Lut, places: usize) -> Result<usize, Error> {
        if let Some(number) = self.luts.iter().position(|other| Arc::ptr_eq(other, lut)) {
            return Ok(number);
        }
        if self.luts.len() == places {
            return Err(Error::Full);
        }
        self.luts.push(Arc::clone(lut));
        Ok(self.luts.len() - 1)
    }
}

/// Whether something at this place is there and whole inside a view.
fn is_inside([x, y]: [u32; 2], size: Size, view: Size) -> bool {
    let fits = |start: u32, length: u32, whole: u32| {
        length > 0 && start.checked_add(length).is_some_and(|end| end <= whole)
    };
    fits(x, size.width, view.width) && fits(y, size.height, view.height)
}

impl Patch {
    /// The most of them in a view.
    pub const MOST: usize = 2;

    /// The most bytes of its pixels: a quarter of the view, or what a small one can have too. The card has so much
    /// room for each of them.
    pub fn most_bytes(view: Size) -> usize {
        (pixels(view) / 4).max(5 << 19)
    }

    fn fits(&self, view: Size) -> bool {
        is_inside([self.x, self.y], self.over.size, view)
            && self.over.pixels.len() <= Self::most_bytes(view)
    }
}

impl Field {
    fn is_inside(&self, view: Size) -> bool {
        is_inside([self.x, self.y], self.size, view)
    }

    /// Whether the two have a pixel in common. Both are inside a view.
    fn touches(&self, other: &Self) -> bool {
        let meet =
            |a: u32, a_length: u32, b: u32, b_length: u32| a < b + b_length && b < a + a_length;
        meet(self.x, self.size.width, other.x, other.size.width)
            && meet(self.y, self.size.height, other.y, other.size.height)
    }
}

/// Whether the card can make a view of this size.
pub(crate) fn check(card: &Card, size: Size) -> Result<(), Error> {
    card.check_view(size, GROUP)
}

/// The bytes of a view.
fn pixels(size: Size) -> usize {
    (size.width as usize)
        .saturating_mul(size.height as usize)
        .saturating_mul(4)
}

fn groups(size: Size) -> [u32; 2] {
    [size.width.div_ceil(GROUP), size.height.div_ceil(GROUP)]
}

/// Whether the sum of a whole picture fits the 32 bits of the shader.
fn summable(picture: Size) -> bool {
    u64::from(picture.width) * u64::from(picture.height) <= u64::from(u32::MAX / 256)
}

impl Place {
    fn new(
        kit: &mut Kit,
        commands: vk::CommandBuffer,
        [pictures, scales]: [usize; 2],
        luts: usize,
        views: &[Size],
    ) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        Ok(Self {
            slot: None,
            plans: Vec::new(),
            submission: 0,
            commands,
            pictures: kit.card_buffer(pictures, input)?,
            // Without a scale nobody looks into it, but a shader has to have one.
            scales: kit.card_buffer(scales.max(SCALE), input)?,
            luts: Luts::new(kit, luts)?,
            canvases: views
                .iter()
                .map(|size| Canvas::new(kit, *size))
                .collect::<Result<_, _>>()?,
        })
    }

    /// The canvases that have a scene, with it.
    fn shown<'a>(
        &'a mut self,
        scenes: &'a [Option<Scene>],
    ) -> impl Iterator<Item = (&'a mut Canvas, &'a Scene)> {
        let all = self.canvases.iter_mut().zip(scenes);
        all.filter_map(|(canvas, scene)| Some((canvas, scene.as_ref()?)))
    }
}

impl Luts {
    fn new(kit: &mut Kit, count: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        // As with the scales.
        let bytes = count.max(1) * LUT;
        let (system, mapped) = kit.system_buffer(bytes, Usage::TRANSFER_SRC)?;
        Ok(Self {
            there: vec![None; count],
            bytes: mapped,
            system,
            card: kit.card_buffer(bytes, Usage::STORAGE_BUFFER | Usage::TRANSFER_DST)?,
        })
    }

    /// Writes the LUTs of a slot for the card, unless they are there already. All of them have a place.
    ///
    /// # Safety
    ///
    /// The card is open and does not use this place.
    unsafe fn lay(&mut self, luts: &[Lut]) {
        // SAFETY: the caller answers for it.
        let bytes = unsafe { self.bytes.bytes_mut() };
        let places = self.there.iter_mut().zip(bytes.as_chunks_mut::<LUT>().0);
        for (lut, (there, bytes)) in luts.iter().zip(places) {
            if there.as_ref().is_some_and(|own| Arc::ptr_eq(own, lut)) {
                continue;
            }
            for (bytes, colour) in bytes.as_chunks_mut().0.iter_mut().zip(&**lut) {
                *bytes = colour.to_ne_bytes();
            }
            *there = Some(Arc::clone(lut));
        }
    }

    /// The first of them, so many. Nothing to copy when there are none.
    fn whole(&self, count: usize) -> Option<vk::BufferCopy> {
        (count > 0).then(|| vk::BufferCopy::default().size((count * LUT) as u64))
    }
}

impl Canvas {
    fn new(kit: &mut Kit, view: Size) -> Result<Self, Error> {
        let bytes = pixels(view);
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        let (over_system, over_bytes) = kit.system_buffer(bytes, Usage::TRANSFER_SRC)?;
        let room = Patch::most_bytes(view);
        let mut small = || -> Result<Small, Error> {
            let (buffer, bytes) = kit.system_buffer(room, Usage::STORAGE_BUFFER)?;
            Ok(Small {
                over: None,
                bytes,
                buffer,
            })
        };
        let small = [small()?, small()?];
        Ok(Self {
            over: None,
            over_bytes,
            over_system,
            over_card: kit.card_buffer(bytes, input)?,
            small,
            view: kit.card_buffer(bytes, input | Usage::TRANSFER_SRC)?,
            result: None,
            is_read: false,
        })
    }

    fn make_result(&self, kit: &mut Kit) -> Result<(vk::Buffer, Mapped), Error> {
        kit.system_buffer(self.over_bytes.len, vk::BufferUsageFlags::TRANSFER_DST)
    }

    /// Writes the overlay for the card, unless the card has it already.
    ///
    /// # Safety
    ///
    /// The card is open and does not use this canvas.
    unsafe fn lay(&mut self, over: &Arc<Overlay>) {
        if self.over.as_ref().is_some_and(|own| Arc::ptr_eq(own, over)) {
            return;
        }
        // Until the card has the new one.
        self.over = None;
        // SAFETY: the caller answers for it.
        let bytes = unsafe { self.over_bytes.bytes_mut() };
        bytes.copy_from_slice(&over.pixels);
    }

    /// The pixels, once the card is done with the slot.
    fn finished(&self) -> Option<&[u8]> {
        let (_, bytes) = self.result.as_ref().filter(|_| self.is_read)?;
        // SAFETY: the card is open, and `finish` waited for it. The next work for this place needs the
        // views for itself.
        Some(unsafe { bytes.bytes() })
    }

    fn whole(&self) -> vk::BufferCopy {
        vk::BufferCopy::default().size(self.over_bytes.len as u64)
    }
}

impl Small {
    /// Writes a small picture for the card, which fits, unless it is there already.
    ///
    /// # Safety
    ///
    /// The card is open and does not use this canvas.
    unsafe fn lay(&mut self, over: &Arc<Overlay>) {
        if self.over.as_ref().is_some_and(|own| Arc::ptr_eq(own, over)) {
            return;
        }
        // SAFETY: the caller answers for it.
        let bytes = unsafe { self.bytes.bytes_mut() };
        bytes[..over.pixels.len()].copy_from_slice(&over.pixels);
        self.over = Some(Arc::clone(over));
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::gate::Gate;
    use crate::{Choice, Renderer, Setup};

    const SIZE: Size = Size {
        width: 16,
        height: 8,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    fn opened(pictures: usize) -> (Inputs, Renderer, Views) {
        let (inputs, renderer) = crate::open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures,
            layers: 0,
            slots: 1,
        })
        .expect("Vulkan on the processor");
        let views = inputs
            .views(&ViewsSetup {
                views: vec![SIZE],
                pictures: 1,
                slots: 1,
                scales: vec![],
                luts: 0,
            })
            .unwrap();
        (inputs, renderer, views)
    }

    fn grey(inputs: &Inputs) -> Result<Kept, Error> {
        inputs.keep(&SIZE.split(&vec![128; SIZE.bytes()]).unwrap())
    }

    fn scene(picture: Kept) -> [Option<Scene>; 1] {
        let whole = Field {
            x: 0,
            y: 0,
            size: SIZE,
            plan: Plan::cut(picture),
            tint: Tint::Own,
        };
        [Some(Scene {
            fields: vec![whole],
            over: Arc::new(Overlay::new(SIZE, vec![0; pixels(SIZE)]).unwrap()),
            patches: Vec::new(),
            is_read: true,
        })]
    }

    #[test]
    fn views_that_are_late_are_told_and_hold_their_pictures() {
        let (inputs, renderer, mut views) = opened(2);
        let gate = Gate::close(&renderer.home, Work::Views);
        views
            .draw(0, &scene(grey(&inputs).unwrap()), vec![])
            .unwrap();
        let late = views.finish(0, SHORT);
        assert!(matches!(late, Err(Error::TimedOut { slot: 0 })));
        let last = grey(&inputs).unwrap();
        assert!(matches!(grey(&inputs), Err(Error::Full)));
        let next = views.draw(1, &scene(last.clone()), vec![]);
        assert!(matches!(next, Err(Error::Busy { slot: 1 })));

        drop(gate);
        let level = |views: &Views, slot| {
            let drawn = views.finish(slot, PATIENCE).unwrap();
            drawn.view(0).unwrap()[0]
        };
        assert_eq!(level(&views, 0), 130);
        views.draw(1, &scene(last), vec![]).unwrap();
        assert_eq!(level(&views, 1), 130);
        assert!(grey(&inputs).is_ok());
    }

    #[test]
    fn a_view_takes_memory_for_reading_when_it_is_first_read() {
        let (inputs, _renderer, mut views) = opened(1);
        let mut scenes = scene(grey(&inputs).unwrap());
        let empty = views.kit.count();
        let mut more = |slot, is_read| {
            scenes[0].as_mut().unwrap().is_read = is_read;
            views.draw(slot, &scenes, vec![]).unwrap();
            views.finish(slot, PATIENCE).unwrap();
            views.kit.count() - empty
        };
        assert_eq!(more(0, false), 0);
        // A buffer and its memory.
        assert_eq!(more(1, true), 2);
        assert_eq!(more(2, true), 2);
        assert_eq!(more(3, false), 2);
    }

    #[test]
    fn a_card_that_hangs_keeps_the_pictures_of_the_views() {
        let (inputs, renderer, mut views) = opened(1);
        let gate = Gate::close(&renderer.home, Work::Views);
        views
            .draw(0, &scene(grey(&inputs).unwrap()), vec![])
            .unwrap();
        let started = Instant::now();
        drop(views);
        assert!(started.elapsed() < PATIENCE);
        assert!(matches!(grey(&inputs), Err(Error::Full)));

        drop(gate);
        while grey(&inputs).is_err() {
            assert!(started.elapsed() < PATIENCE, "the picture is lost for ever");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whoever tried again and again would take more and more of the pictures' places.
    #[test]
    fn a_card_that_hangs_gets_no_more_views() {
        let (inputs, renderer, mut views) = opened(1);
        let setup = ViewsSetup {
            views: vec![SIZE],
            pictures: 1,
            slots: 1,
            scales: vec![],
            luts: 0,
        };
        let gate = Gate::close(&renderer.home, Work::Views);
        views
            .draw(0, &scene(grey(&inputs).unwrap()), vec![])
            .unwrap();
        drop(views);
        assert!(matches!(inputs.views(&setup), Err(Error::Hanging)));

        drop(gate);
        assert!(inputs.views(&setup).is_ok());
    }

    #[test]
    fn fields_touch_when_they_share_a_pixel() {
        let (inputs, _renderer, _views) = opened(1);
        let plan = Plan::cut(grey(&inputs).unwrap());
        let field = |x, y, width, height| Field {
            x,
            y,
            size: Size { width, height },
            plan: plan.clone(),
            tint: Tint::Own,
        };
        let middle = field(10, 20, 30, 40);
        for (other, touches) in [
            (field(39, 59, 5, 5), true),
            (field(40, 59, 5, 5), false),
            (field(39, 60, 5, 5), false),
            (field(5, 15, 6, 6), true),
            (field(5, 15, 5, 6), false),
            (field(5, 15, 6, 5), false),
            (field(15, 25, 1, 1), true),
            (field(0, 0, 100, 100), true),
            (field(0, 30, 100, 1), true),
        ] {
            assert_eq!(middle.touches(&other), touches, "{other:?}");
            assert_eq!(other.touches(&middle), touches, "{other:?}");
        }
    }

    #[test]
    fn a_picture_must_fit_the_sums_of_the_shader() {
        let summable = |width, height| summable(Size { width, height });
        assert!(summable(4096, 4095));
        assert!(!summable(4096, 4096));
        assert!(!summable(u32::MAX, u32::MAX));
    }
}
