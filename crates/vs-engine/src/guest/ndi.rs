//! The pictures of an NDI source.

use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use av_ndi::ndi::{HeldVideo, NdiReceiver};
use tracing::info;
use vs_gpu::{Error, Form, Layer, Layers, Size};

use super::{Feed, TURN};

/// Without a picture for this long the source is looked for again: it can come back under another name.
const NO_USE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Ndi(Option<Open>);

struct Open {
    /// The address it was looked for with.
    address: String,
    receiver: NdiReceiver,
    /// When the last picture came.
    useful: Instant,
}

impl Feed for Ndi {
    /// The address is the name of the source or a part of it. One second is the shortest search.
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<(Layer, u64)>> {
        let is_right = |open: &Open| open.address == address && open.useful.elapsed() < NO_USE;
        let open = match self.0.take() {
            Some(open) if is_right(&open) => self.0.insert(open),
            _ => {
                let receiver = NdiReceiver::connect(address, 1)?;
                info!("NDI: {} for {address}", receiver.source_name());
                self.0.insert(Open {
                    address: address.to_owned(),
                    receiver,
                    useful: Instant::now(),
                })
            }
        };
        let Some(video) = open.receiver.capture_held_video(TURN.as_millis() as u32)? else {
            return Ok(None);
        };
        open.useful = Instant::now();
        let stamp = u64::try_from(video.timecode_100ns()).context("a picture from before 1970")?;
        Ok(layer(&video, layers)?.map(|layer| (layer, stamp)))
    }

    fn leave(&mut self) {
        self.0 = None;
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
    let size = Size {
        width: video.width(),
        height: video.height(),
    };
    match layers.make(size, form, video.stride() as usize, video.data()) {
        Err(Error::Late) => Ok(None),
        made => Ok(Some(made.with_context(|| format!("a picture of {size}"))?)),
    }
}
