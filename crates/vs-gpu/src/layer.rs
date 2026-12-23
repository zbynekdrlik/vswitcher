//! Pictures with transparency, on the card: web pages and NDI pictures that lie over a camera.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use ash::vk;

use crate::card::{Card, Mapped, Work, counted, groups};
use crate::in_use::InUse;
use crate::job::{Access, Job};
use crate::kept::{Home, Places};
use crate::kit::Kit;
use crate::pass::Pass;
use crate::{Error, Inputs, Plan, Side, Size};

const LAYER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/layer.spv"));

/// The settings of the shader, in the order in which it has them.
type Settings = [u32; 3];

const WRITTEN: Access = (
    vk::PipelineStageFlags2::ALL_TRANSFER,
    vk::AccessFlags2::TRANSFER_WRITE,
);
const DRAWING: Access = (
    vk::PipelineStageFlags2::COMPUTE_SHADER,
    vk::AccessFlags2::SHADER_STORAGE_READ,
);

/// A picture with transparency in a place on the card. It stays there until the last clone is dropped.
#[derive(Clone)]
pub struct Layer(Arc<Made>);

struct Made {
    room: Room,
    /// The work that made it.
    submission: u64,
}

/// A place for a layer. Nobody else has the same one.
struct Room {
    /// Where it starts in the card's buffer.
    start: u64,
    places: Arc<Places>,
}

/// Makes layers. Each source of them has one, on a thread of its own.
pub struct Layers {
    pub(crate) home: Arc<Home>,
    pub(crate) places: Arc<Places>,
    kit: Kit,
    pass: Pass,
    commands: vk::CommandBuffer,
    /// The picture as it came, on the card.
    pub(crate) pixels: vk::Buffer,
    system: vk::Buffer,
    bytes: Mapped,
    /// The last submission, and the place that it writes to.
    submission: u64,
    writes: Option<Room>,
    /// How long the card may take for one.
    patience: Duration,
}

/// How the pixels of a picture are written. Each has four bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Red, green, blue and how much the pixel covers, by which the colours are already multiplied.
    Rgba,
    /// Blue, green, red and how much the pixel covers. The colours are not multiplied by it. As NDI sends
    /// them.
    BgraStraight,
    /// Blue, green, red and a byte without a meaning.
    Bgrx,
}

impl Form {
    /// As in `layer.wgsl`.
    fn flags(self) -> u32 {
        match self {
            Self::Rgba => 0,
            Self::BgraStraight => 1 + 2,
            Self::Bgrx => 1 + 4,
        }
    }
}

impl Room {
    fn take(places: &Arc<Places>) -> Result<Self, Error> {
        let start = places.rooms().pop().ok_or(Error::Full)?;
        Ok(Self {
            start,
            places: Arc::clone(places),
        })
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.places.rooms().push(self.start);
    }
}

impl Inputs {
    /// Prepares the making of layers. The card may take `patience` for one.
    pub fn layers(&self, patience: Duration) -> Result<Layers, Error> {
        use vk::BufferUsageFlags as Usage;
        let places = self.places();
        let home = self.home().ok_or(Error::WithoutCard)?;
        // As with the views: on a card that hangs, each new one would leave its memory there. Others may be at
        // work here, so it is waited for them.
        if !home.card.finished(Work::Layers, patience) {
            return Err(Error::Hanging);
        }
        let bytes = pixels(places.size);
        let mut kit = Kit::new(&home.card);
        let commands = kit.command_buffers(1)?[0];
        let pixels = kit.card_buffer(bytes, Usage::STORAGE_BUFFER | Usage::TRANSFER_DST)?;
        let (system, bytes) = kit.system_buffer(bytes, Usage::TRANSFER_SRC)?;
        let settings = size_of::<Settings>() as u32;
        let pass = Pass::new(&mut kit, LAYER, settings, &[[pixels, home.layers]])?;
        Ok(Layers {
            home: Arc::clone(home),
            places: Arc::clone(places),
            kit,
            pass,
            commands,
            pixels,
            system,
            bytes,
            submission: 0,
            writes: None,
            patience,
        })
    }

    /// Whether the layer was made for this card, and not for one that was open before.
    pub fn has_layer(&self, layer: &Layer) -> bool {
        Arc::ptr_eq(self.places(), &layer.0.room.places)
    }
}

impl Layers {
    /// Whether they are made on the card of these pictures.
    pub fn are_of(&self, inputs: &Inputs) -> bool {
        Arc::ptr_eq(&self.places, inputs.places())
    }

    /// Makes a layer from `pixels`, whose rows are `stride` bytes apart, and waits for the card.
    pub fn make(
        &mut self,
        size: Size,
        form: Form,
        stride: usize,
        pixels: &[u8],
    ) -> Result<Layer, Error> {
        let own = self.places.size;
        let row = own.width as usize * 4;
        let rows = own.height as usize;
        if size != own || stride < row || pixels.len() < stride * (rows - 1) + row {
            return Err(Error::WrongPixels(own));
        }
        self.free()?;
        // SAFETY: the card is open and done with the last work, so it does not read here.
        let bytes = unsafe { self.bytes.bytes_mut() };
        for (to, from) in bytes.chunks_exact_mut(row).zip(pixels.chunks(stride)) {
            to.copy_from_slice(&from[..row]);
        }
        let whole = vk::BufferCopy::default().size(bytes.len() as u64);
        // SAFETY: both buffers have room for all pixels of a picture.
        self.made(form, |layers, commands| unsafe {
            let device = &layers.home.card.device;
            device.cmd_copy_buffer(commands, layers.system, layers.pixels, &[whole]);
        })
    }

    /// Makes a layer from what `fill` copies into `pixels` in the transfer stage. The commands are free.
    pub(crate) fn made(
        &mut self,
        form: Form,
        fill: impl FnOnce(&Self, vk::CommandBuffer),
    ) -> Result<Layer, Error> {
        self.free()?;
        let room = Room::take(&self.places)?;
        let size = self.places.size;
        let commands = self.commands;
        let card = &self.home.card;
        let job = Job {
            card,
            commands,
            stamps: None,
        };
        let settings: Settings = [room.start as u32, size.bytes() as u32, form.flags()];
        let settings = settings.map(u32::to_ne_bytes);
        // SAFETY: the card is done with the last work, so the commands and the buffers are free. The room
        // belongs to nobody else, and it is inside the buffer.
        self.submission = unsafe {
            job.begin()?;
            fill(self, commands);
            job.barrier(WRITTEN, DRAWING);
            let groups = [groups(size), 1];
            (self.pass).record(card, commands, 0, settings.as_flattened(), groups);
            card.device.end_command_buffer(commands)?;
            card.submit(Work::Layers, commands, &[], &[])?
        };
        self.writes = Some(room);
        card.wait_for(Work::Layers, self.submission, self.patience)?;
        let room = self.writes.take().ok_or(Error::Late)?;
        Ok(Layer(Arc::new(Made {
            room,
            submission: self.submission,
        })))
    }

    /// Whether the card is done with the last work. The place that a late one wrote to is free then.
    fn free(&mut self) -> Result<(), Error> {
        if !self.home.card.is_done(Work::Layers, self.submission)? {
            return Err(Error::Late);
        }
        self.writes = None;
        Ok(())
    }
}

impl Drop for Layers {
    fn drop(&mut self) {
        InUse::new(
            Work::Layers,
            self.kit.take(),
            self.writes.take(),
            &self.home,
        )
        .let_go();
    }
}

impl fmt::Debug for Layer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Layer(at {})", self.0.room.start)
    }
}

/// The bytes of the pixels of a picture.
pub(crate) fn pixels(size: Size) -> usize {
    size.bytes() * 2
}

/// The bytes of a layer: its colours and how much each of them covers.
pub(crate) fn bytes(size: Size) -> usize {
    size.bytes() * 2
}

/// What lies over the pictures of a plan, as the shaders have it: where each layer starts and how much of it
/// there is, first those over the first picture.
pub(crate) type Over = [[u32; 2]; 2 * Side::OVER];

impl Plan {
    /// The layers that are seen, and the last work on them.
    pub(crate) fn over_on(&self, home: &Arc<Home>) -> Result<(Over, u64), Error> {
        let mut over = Over::default();
        let mut last = 0;
        let second = self.fade.as_ref().map(|(side, _)| side);
        for (n, side) in [&self.first].into_iter().chain(second).enumerate() {
            let seen = side.over.iter().filter(|(_, share)| share.raw() > 0);
            let mut to = over[n * Side::OVER..][..Side::OVER].iter_mut();
            for (layer, share) in seen {
                let Made { room, submission } = &*layer.0;
                if !matches!(room.places.home(), Some(own) if Arc::ptr_eq(own, home)) {
                    return Err(Error::OtherCard);
                }
                *to.next().ok_or(Error::TooManyLayers)? = [room.start as u32, share.raw()];
                last = last.max(*submission);
            }
        }
        Ok((over, last))
    }
}

/// What a program or a view has to wait for before it reads the layers. The one who made them has waited for
/// it already, so it takes no time; it says to the card that their bytes are to be seen.
pub(crate) fn finished(card: &Card, submission: u64) -> vk::SemaphoreSubmitInfo<'static> {
    counted(card.lane(Work::Layers).timeline, submission)
}

/// What happens when the card does not get on with its work.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::Gate;
    use crate::in_use::LAST_WORK;
    use crate::{Choice, Setup};

    const SIZE: Size = Size {
        width: 16,
        height: 8,
    };
    const SHORT: Duration = Duration::from_millis(30);

    fn made(layers: &mut Layers) -> Result<Layer, Error> {
        layers.make(SIZE, Form::Rgba, 64, &[9; 64 * 8])
    }

    #[test]
    fn a_late_layer_is_told_and_its_place_is_not_used_before_the_card_is_done() {
        let (inputs, _renderer) = crate::open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 1,
            layers: 1,
            slots: 1,
        })
        .expect("Vulkan on the processor");
        let mut late = inputs.layers(SHORT).unwrap();
        let mut other = inputs.layers(Duration::from_secs(20)).unwrap();
        let gate = Gate::close(&late.home, Work::Layers);
        assert!(matches!(made(&mut late), Err(Error::Late)));
        assert!(matches!(made(&mut late), Err(Error::Late)));
        assert!(matches!(made(&mut other), Err(Error::Full)));
        drop(gate);
        assert!(late.home.card.finished(Work::Layers, LAST_WORK));
        // Its own next work takes the place back. On a busy computer that can be late too.
        while let Err(why) = made(&mut late) {
            assert!(matches!(why, Error::Late), "{why}");
            assert!(late.home.card.finished(Work::Layers, LAST_WORK));
        }
        drop(made(&mut other).unwrap());

        let gate = Gate::close(&late.home, Work::Layers);
        assert!(matches!(made(&mut late), Err(Error::Late)));
        drop(late);
        assert!(matches!(made(&mut other), Err(Error::Full)));
        // Each new one would leave its memory on the card too.
        assert!(matches!(inputs.layers(SHORT), Err(Error::Hanging)));
        drop(gate);
        let started = std::time::Instant::now();
        while made(&mut other).is_err() {
            assert!(started.elapsed() < Duration::from_secs(20), "it is lost");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
