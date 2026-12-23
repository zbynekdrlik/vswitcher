//! A camera that sends NDI.

use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use av_ndi::ndi::{HeldVideo, NdiReceiver, RecvBandwidth, RecvColor, RecvOptions};
use tracing::info;
use vs_gpu::Size;

use super::planes::Planes;
use super::{Arrivals, Arrived};

/// Without a picture for this long the source is looked for again: it can come back at another address.
const NO_USE: Duration = Duration::from_secs(5);

pub(super) struct Ndi {
    receiver: NdiReceiver,
    planes: Planes,
    /// When the last picture came.
    useful: Instant,
}

impl Ndi {
    /// `source` is the name of the source or a part of it. One second is the shortest search.
    pub fn open(name: &str, source: &str) -> anyhow::Result<Self> {
        let options = RecvOptions {
            // As NDI has them inside, so nothing is counted from one kind to another.
            color: RecvColor::UyvyBgra,
            bandwidth: RecvBandwidth::Highest,
        };
        let receiver = NdiReceiver::connect_with_options(1, source, options, |sources, _| {
            let mut names = sources.iter().map(|it| &it.name);
            names.find(|it| it.contains(source)).cloned()
        })?;
        info!("{name}: NDI from {}", receiver.source_name());
        Ok(Self {
            receiver,
            planes: Planes::default(),
            useful: Instant::now(),
        })
    }
}

impl Arrivals for Ndi {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Arrived<'_>>> {
        let within = u32::try_from(within.as_millis())?;
        let Some(video) = self.receiver.capture_held_video(within)? else {
            if self.useful.elapsed() >= NO_USE {
                bail!("no more pictures");
            }
            return Ok(None);
        };
        self.useful = Instant::now();
        take(&video, &mut self.planes).map(Some)
    }
}

fn take<'a>(video: &HeldVideo, planes: &'a mut Planes) -> anyhow::Result<Arrived<'a>> {
    match &video.fourcc().to_le_bytes() {
        b"UYVY" => {}
        other => bail!("pictures of the kind {}", other.escape_ascii()),
    }
    let size = Size {
        width: video.width(),
        height: video.height(),
    };
    Ok(Arrived {
        stamp: u64::try_from(video.timecode_100ns()).context("a picture from before 1970")?,
        size,
        picture: planes.unpack(size, video.stride() as usize, video.data())?,
    })
}
