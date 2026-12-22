use std::sync::Arc;

use ash::vk;
use card_share::vulkan::{CardWriter, Drawing};
use card_share::{PixelFormat, ShareName, ShareSpec};

use crate::card::counted;
use crate::kept::Home;
use crate::views::check;
use crate::{Error, Inputs, Size};

/// One is written, one is the newest, and one is what a program took just before.
const SLOTS: usize = card_share::MIN_SLOTS;

/// A view for other programs on this computer: they take it straight from the card.
pub struct Offer {
    // Waits for the last picture before it lets the memory go, so the card must still be there.
    writer: CardWriter,
    size: Size,
    home: Arc<Home>,
}

/// The next picture of an offer, from the first command to the end of the slot.
pub(crate) struct Turn<'a> {
    offer: &'a mut Offer,
    drawing: Drawing,
    grid_ns: i64,
}

impl Inputs {
    /// Offers views of this size under a name. It ends when the offer is dropped, and then the name is
    /// free again.
    pub fn offer(&self, name: &ShareName, size: Size) -> Result<Offer, Error> {
        let home = self.home().ok_or(Error::WithoutCard)?;
        let sharing = home.card.sharing.as_ref().ok_or(Error::CannotShare)?;
        check(&home.card, size)?;
        let spec = ShareSpec {
            width: size.width,
            height: size.height,
            format: PixelFormat::Rgba,
            slots: SLOTS,
        };
        Ok(Offer {
            writer: CardWriter::bind(sharing, name, &spec, None)?,
            size,
            home: Arc::clone(home),
        })
    }

    /// Whether other programs can see pictures of this card.
    pub fn can_share(&self) -> bool {
        self.home().is_some_and(|home| home.card.sharing.is_some())
    }
}

impl Offer {
    /// How many programs take it now. For none it need not be drawn.
    pub fn takers(&self) -> usize {
        self.writer.readers()
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Whether it is on the card of these pictures.
    pub fn is_of(&self, inputs: &Inputs) -> bool {
        inputs.home().is_some_and(|home| self.is_on(home))
    }

    pub(crate) fn is_on(&self, home: &Arc<Home>) -> bool {
        Arc::ptr_eq(home, &self.home)
    }

    /// Begins the picture for the slot that starts at `grid_ns`.
    pub(crate) fn turn(&mut self, grid_ns: i64) -> Turn<'_> {
        let drawing = self.writer.begin();
        Turn {
            offer: self,
            drawing,
            grid_ns,
        }
    }
}

impl Turn<'_> {
    /// Copies a finished view into the picture.
    ///
    /// # Safety
    ///
    /// The commands are being recorded for the card of the offer, `view` has all pixels of its size, and
    /// what comes later in the transfer stage sees them.
    pub(crate) unsafe fn record(&self, commands: vk::CommandBuffer, view: vk::Buffer) {
        let Size { width, height } = self.offer.size;
        let whole = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            });
        let card = &self.offer.home.card;
        let writer = &self.offer.writer;
        // SAFETY: the image has the size of the offer and is in `GENERAL` between the two calls of the
        // writer. The caller answers for the commands and the view.
        unsafe {
            writer.record_begin(commands, &self.drawing);
            for plane in self.drawing.planes() {
                card.device.cmd_copy_buffer_to_image(
                    commands,
                    view,
                    plane.image,
                    vk::ImageLayout::GENERAL,
                    &[whole],
                );
            }
            writer.record_end(commands, &self.drawing, card.family);
        }
    }

    /// What the card has to signal when the picture is finished.
    pub(crate) fn signal(&self) -> vk::SemaphoreSubmitInfo<'static> {
        counted(self.offer.writer.timeline(), self.drawing.signal())
    }

    /// Shows the picture to the programs. The card has its work already.
    pub(crate) fn show(self) -> Result<(), Error> {
        self.offer.writer.commit(self.drawing, self.grid_ns)?;
        Ok(())
    }
}
