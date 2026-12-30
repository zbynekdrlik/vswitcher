use std::ptr;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

use crate::grow::Grower;
use crate::kept::Home;
use crate::{Decoded, Error, Inputs, Kept, PictureMut, Size};

/// Makes pictures larger, so that their edges are cut off: some cameras send bars there. It holds what one
/// picture needs, so every camera has one of its own.
pub struct Enlarger {
    processor: Resizer,
    /// For a picture that comes in half size.
    doubled: Vec<u8>,
    /// How long a picture waits for the card.
    pub(crate) patience: Duration,
    card: Option<OnCard>,
}

/// What it has on a card.
struct OnCard {
    /// The card.
    of: Weak<Home>,
    /// Not here when the card did not give it.
    grower: Option<Grower>,
    /// When it last did not do it in time.
    missed: Option<Instant>,
}

/// So long a card is left alone that did not do it in time. Trying it with every picture would cost the camera
/// both ways each time.
pub(crate) const REST: Duration = Duration::from_secs(1);

impl Enlarger {
    /// So long a picture waits for the card, before the processor makes it larger.
    pub fn new(patience: Duration) -> Self {
        Self {
            processor: Resizer::default(),
            doubled: Vec::new(),
            patience,
            card: None,
        }
    }

    /// Keeps a picture so many percent large, at least 100, and the card makes it so. `None` when there is no
    /// card or it does not get on.
    pub(crate) fn keep_by_card(
        &mut self,
        inputs: &Inputs,
        picture: Decoded,
        percent: u32,
    ) -> Result<Option<Kept>, Error> {
        let patience = self.patience;
        let Some(card) = self.on_card(inputs) else {
            return Ok(None);
        };
        let Some(grower) = &mut card.grower else {
            return Ok(None);
        };
        let kept = grower.keep(inputs, picture, percent, patience)?;
        if kept.is_none() {
            card.missed = Some(Instant::now());
        }
        Ok(kept)
    }

    /// Makes ready what it needs on the card, so that the first picture that is made larger does not wait for it: the
    /// driver takes longer for a new shader than a picture has to spare.
    pub(crate) fn prepare(&mut self, inputs: &Inputs) {
        self.on_card(inputs);
    }

    /// What it has on the card of these places. `None` without a card, and while it is left alone. What there was on a
    /// card that is not used any more is given back.
    fn on_card(&mut self, inputs: &Inputs) -> Option<&mut OnCard> {
        let Some(home) = inputs.home() else {
            self.card = None;
            return None;
        };
        let is_of = |card: &OnCard| ptr::eq(card.of.as_ptr(), Arc::as_ptr(home));
        let card = match self.card.take().filter(is_of) {
            Some(card) => self.card.insert(card),
            None => self.card.insert(OnCard {
                of: Arc::downgrade(home),
                grower: None,
                missed: None,
            }),
        };
        let is_resting = |missed: Instant| REST.checked_sub(missed.elapsed()).is_some();
        if card.missed.is_some_and(is_resting) {
            return None;
        }
        if card.grower.is_none() {
            match Grower::new(home, inputs.size()) {
                Ok(grower) => card.grower = Some(grower),
                Err(e) => {
                    // It is tried again every second.
                    if card.missed.is_none() {
                        tracing::error!("nothing on the card enlarges: {e}");
                    }
                    card.missed = Some(Instant::now());
                }
            }
        }
        Some(card)
    }

    /// Writes the picture so many percent large, at least 100, on the processor. It grows from its middle.
    pub(crate) fn enlarge(
        &mut self,
        size: Size,
        percent: u32,
        picture: Decoded,
        into: &mut PictureMut,
    ) -> Result<(), Error> {
        let picture = match picture {
            Decoded::Whole(picture) => picture,
            Decoded::Half(_) => {
                self.doubled.resize(size.bytes(), 0);
                size.split_mut(&mut self.doubled)?.take(size, picture);
                size.split(&self.doubled)?
            }
        };
        let wrong = || Error::WrongPlanes(size);
        // The colours have half of the columns.
        let of_colour = size.width / 2;
        for (width, from, into) in [
            (size.width, picture.y, &mut *into.y),
            (of_colour, picture.u, &mut *into.u),
            (of_colour, picture.v, &mut *into.v),
        ] {
            let height = size.height;
            let from = ImageRef::new(width, height, from, PixelType::U8).map_err(|_| wrong())?;
            let into = Image::from_slice_u8(width, height, into, PixelType::U8);
            let options = seen(width, height, percent);
            let done = self
                .processor
                .resize(&from, &mut into.map_err(|_| wrong())?, &options);
            done.map_err(|_| wrong())?;
        }
        Ok(())
    }
}

/// The part of a plane that is still seen. The filter keeps a picture sharp that grows by a few percent.
fn seen(width: u32, height: u32, percent: u32) -> ResizeOptions {
    let of = |length: u32| f64::from(length) * 100.0 / f64::from(percent);
    let [width, height] = [width, height].map(|length| (f64::from(length), of(length)));
    let before = |(whole, seen): (f64, f64)| (whole - seen) / 2.0;
    ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .crop(before(width), before(height), width.1, height.1)
}
