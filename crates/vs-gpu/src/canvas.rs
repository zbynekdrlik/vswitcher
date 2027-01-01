use std::mem::{ManuallyDrop, forget};
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_compute::{Job, Kit, Mapped, point};
use card_share::vulkan::{CardDevice, CardWriter, DmaBuf, DmaBufImage, Drawing};
use card_share::{MIN_SLOTS, PixelFormat, ShareName, ShareSpec};

use crate::card::{Card, LAST_WORK, Purpose, Work};
use crate::pixels::crop;
use crate::{Choice, Error, Size};

/// A card for a program that has its pictures from somebody else and only passes them on.
pub struct Easel {
    card: Arc<Card>,
    patience: Duration,
}

/// Pictures of somebody else, offered to other programs on this computer as [`Offer`](crate::Offer) does it.
/// They have transparency, and their colours are already multiplied by how much they cover.
pub struct Canvas {
    things: ManuallyDrop<Things>,
    size: Size,
    commands: vk::CommandBuffer,
    system: vk::Buffer,
    bytes: Mapped,
    patience: Duration,
    /// The last one handed to the card.
    submission: u64,
}

/// In the order in which they are given back.
struct Things {
    writer: CardWriter,
    _kit: Kit,
    card: Arc<Card>,
}

/// A finished picture on the card in the memory of another program (DMA-BUF).
#[derive(Debug)]
pub struct Foreign<'a>(Described<'a>);

/// Where such a picture is, as its maker says.
#[derive(Debug, Clone, Copy)]
pub struct Described<'a> {
    pub memory: BorrowedFd<'a>,
    /// DRM's number for how the pixels lie in the memory.
    pub modifier: u64,
    pub offset: u64,
    pub stride: u32,
    /// Everything that lies there.
    pub whole: Size,
    /// The part with the picture: where it starts, and its size.
    pub at: (u32, u32),
    pub size: Size,
    /// The order of the colours is blue, green, red, and not the other way round.
    pub blue_first: bool,
}

impl<'a> Foreign<'a> {
    /// # Safety
    ///
    /// The picture is what its maker says. The maker has finished it, and draws there again only after this
    /// value is gone.
    pub unsafe fn new(picture: Described<'a>) -> Self {
        Self(picture)
    }

    pub fn size(&self) -> Size {
        self.0.size
    }
}

impl Easel {
    /// Opens the card. It may take `patience` for a picture.
    pub fn open(choice: &Choice, patience: Duration) -> Result<Self, Error> {
        let card = Card::open(choice, Purpose::Passing)?;
        if card.sharing.is_none() {
            return Err(Error::CannotShare);
        }
        Ok(Self {
            card: Arc::new(card),
            patience,
        })
    }

    /// The number of the card's maker. Its name does not always say who that is.
    pub fn maker(&self) -> u32 {
        self.card.maker()
    }

    /// The card on which pictures of other programs are opened.
    pub fn sharing(&self) -> Result<&CardDevice, Error> {
        self.card.sharing.as_ref().ok_or(Error::CannotShare)
    }

    /// Whether it can open pictures of other programs at all, which [`Canvas::take`] needs. The driver offers it only
    /// to a user with the right to the card's render node.
    pub fn opens(&self) -> bool {
        self.card.opens
    }

    /// Whether nothing works on it any more, so that it has to be opened again.
    pub fn is_lost(&self) -> bool {
        self.card.is_done(Work::Program, 0).is_err()
    }

    /// Whether it does not get on with the packing of pictures.
    pub fn hangs(&self) -> bool {
        !self.card.finished(Work::Takes, self.patience)
    }

    pub(crate) fn card(&self) -> &Arc<Card> {
        &self.card
    }

    pub(crate) fn patience(&self) -> Duration {
        self.patience
    }

    /// Offers pictures of this size under a name, until it is dropped.
    pub fn canvas(&self, name: &ShareName, size: Size) -> Result<Canvas, Error> {
        let sharing = self.sharing()?;
        let spec = ShareSpec {
            width: size.width,
            height: size.height,
            format: PixelFormat::Rgba,
            slots: MIN_SLOTS,
        };
        let mut kit = self.card.kit();
        let commands = kit.command_buffers(1)?[0];
        let bytes = size.width as usize * size.height as usize * 4;
        let (system, bytes) = kit.system_buffer(bytes, vk::BufferUsageFlags::TRANSFER_SRC)?;
        Ok(Canvas {
            things: ManuallyDrop::new(Things {
                writer: CardWriter::bind(sharing, name, &spec, None)?,
                _kit: kit,
                card: Arc::clone(&self.card),
            }),
            size,
            commands,
            system,
            bytes,
            patience: self.patience,
            submission: 0,
        })
    }
}

impl Canvas {
    /// Copies a picture that lies on the card, and shows it to the programs for the slot that starts at
    /// `grid_ns`. A larger one is cut on the right and at the bottom. The card is done with it afterwards;
    /// only with [`Error::Late`] it is not, and may show something newer.
    pub fn take(&mut self, Foreign(picture): &Foreign, grid_ns: i64) -> Result<(), Error> {
        let fits =
            picture.size.covers(self.size) && picture.whole.has_inside(picture.at, picture.size);
        if !fits {
            return Err(Error::WrongPixels(self.size));
        }
        self.free()?;
        let card = &self.things.card;
        let sharing = card.sharing.as_ref().filter(|_| card.opens);
        let sharing = sharing.ok_or(Error::CannotOpen)?;
        let format = match picture.blue_first {
            true => vk::Format::B8G8R8A8_UNORM,
            false => vk::Format::R8G8B8A8_UNORM,
        };
        let described = DmaBuf {
            width: picture.whole.width,
            height: picture.whole.height,
            format,
            modifier: picture.modifier,
            fd: picture.memory,
            offset: picture.offset,
            stride: picture.stride,
        };
        // SAFETY: the card has the extensions for it, and whoever made the value answers for the picture. The
        // image is dropped after `show`, which says whether the card is done with it.
        let image = unsafe { DmaBufImage::import(sharing, &described)? };
        let corner = |(x, y): (u32, u32), z| vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z,
        };
        let (Size { width, height }, (x, y)) = (self.size, picture.at);
        let part = vk::ImageBlit::default()
            .src_subresource(COLOUR)
            .src_offsets([corner((x, y), 0), corner((x + width, y + height), 1)])
            .dst_subresource(COLOUR)
            .dst_offsets([corner((0, 0), 0), corner((width, height), 1)]);
        let shown = self.show(grid_ns, |job, to| {
            let stage = vk::PipelineStageFlags::TRANSFER;
            let access = vk::AccessFlags::TRANSFER_READ;
            let general = vk::ImageLayout::GENERAL;
            // SAFETY: the commands are for the family of this card, whose queues can draw, and both images
            // are in `GENERAL`. The part lies inside of both.
            unsafe {
                let (card, commands) = (job.card(), job.commands());
                image.record_acquire(commands, card.family(), stage, access);
                card.device().cmd_blit_image(
                    commands,
                    image.plane().image,
                    general,
                    to,
                    general,
                    &[part],
                    vk::Filter::NEAREST,
                );
            }
        });
        if matches!(shown, Err(Error::Late)) {
            forget(image);
        }
        shown
    }

    /// The same for a picture in ordinary memory, with the colours in the order blue, green, red and rows
    /// without gaps.
    pub fn copy(&mut self, size: Size, bgra: &[u8], grid_ns: i64) -> Result<(), Error> {
        self.free()?;
        // SAFETY: the card is open and done with the last picture.
        let bytes = unsafe { self.bytes.bytes_mut() };
        crop(size, bgra, self.size, bytes)?;
        let whole = vk::BufferImageCopy::default()
            .image_subresource(COLOUR)
            .image_extent(vk::Extent3D {
                width: self.size.width,
                height: self.size.height,
                depth: 1,
            });
        let system = self.system;
        // SAFETY: the buffer has all pixels of the image, which is in `GENERAL`.
        self.show(grid_ns, |job, to| unsafe {
            let (device, commands) = (job.card().device(), job.commands());
            let general = vk::ImageLayout::GENERAL;
            device.cmd_copy_buffer_to_image(commands, system, to, general, &[whole]);
        })
    }

    fn show(&mut self, grid_ns: i64, draw: impl Fn(&Job, vk::Image)) -> Result<(), Error> {
        let Things { writer, card, .. } = &mut *self.things;
        let drawing: Drawing = writer.begin();
        // SAFETY: the card is done with the last picture, so the commands are free. The image belongs to this
        // drawing until it is committed, and the value to signal is the one that belongs to it.
        self.submission = unsafe {
            let job = card.begin(self.commands, None)?;
            writer.record_begin(self.commands, &drawing);
            for plane in drawing.planes() {
                draw(&job, plane.image);
            }
            writer.record_end(self.commands, &drawing, job.card().family());
            let signal = point(writer.timeline(), drawing.signal());
            card.submit(Work::Program, job, &[], &[signal])?
        };
        card.wait_for(Work::Program, self.submission, self.patience)?;
        writer.commit(drawing, grid_ns)?;
        Ok(())
    }

    /// Whether the card is done with the last picture.
    fn free(&self) -> Result<(), Error> {
        match (self.things.card).is_done(Work::Program, self.submission)? {
            true => Ok(()),
            false => Err(Error::Late),
        }
    }
}

const COLOUR: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

impl Drop for Canvas {
    fn drop(&mut self) {
        if self.things.card.finished(Work::Program, LAST_WORK) {
            // SAFETY: this is the only place that takes them out, and nobody sees them afterwards.
            unsafe { ManuallyDrop::drop(&mut self.things) };
        } else {
            tracing::error!(
                card = self.things.card.name(),
                "the card hangs, its memory stays taken"
            );
        }
    }
}
