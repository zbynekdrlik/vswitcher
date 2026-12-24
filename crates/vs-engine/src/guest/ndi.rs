//! The pictures of an NDI source.

use anyhow::{Context, bail};
use av_ndi::ndi::{HeldVideo, RecvColor};
use vs_gpu::{Error, Form, Layer, Layers};

use super::{Feed, TURN};
use crate::ndi::{Library, Source, size, stamp};

pub(crate) struct Ndi {
    library: Library,
    /// With the address it was looked for with.
    open: Option<(String, Source)>,
}

impl Ndi {
    pub fn new(library: Library) -> Self {
        Self {
            library,
            open: None,
        }
    }
}

impl Feed for Ndi {
    /// The address is the name of the source or a part of it.
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<(Layer, u64)>> {
        if (self.open.as_ref()).is_none_or(|(sought, _)| sought != address) {
            // The old one goes first.
            self.open = None;
            let whose = "over the cameras";
            let source = Source::find(self.library, whose, address, RecvColor::BgrxBgra)?;
            self.open = Some((address.to_owned(), source));
        }
        let Some((_, source)) = &mut self.open else {
            return Ok(None);
        };
        let Some(video) = source.next(TURN)? else {
            return Ok(None);
        };
        let stamp = stamp(&video)?;
        Ok(layer(&video, layers)?.map(|layer| (layer, stamp)))
    }

    fn leave(&mut self) {
        self.open = None;
    }
}

/// `None` when the card is too busy for this one. The next one is there soon, and to look for the source anew
/// would take much longer.
fn layer(video: &HeldVideo, layers: &mut Layers) -> anyhow::Result<Option<Layer>> {
    let form = match &video.fourcc().to_le_bytes() {
        b"BGRA" => Form::BgraStraight,
        b"BGRX" => Form::Bgrx,
        other => bail!("pictures of the kind {}", other.escape_ascii()),
    };
    let size = size(video);
    match layers.make(size, form, video.stride() as usize, video.data()) {
        Err(Error::Late) => Ok(None),
        made => Ok(Some(made.with_context(|| format!("a picture of {size}"))?)),
    }
}
