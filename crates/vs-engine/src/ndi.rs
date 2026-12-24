//! A source of NDI, for a camera and for what lies over the cameras.

use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use av_ndi::ndi::{HeldVideo, NdiReceiver, RecvBandwidth, RecvColor, RecvOptions};
use tracing::info;
use vs_gpu::Size;

/// Without a picture for this long the source is looked for again: it can come back under another name.
const NO_USE: Duration = Duration::from_secs(5);

/// After an error it is of no use any more.
pub(crate) struct Source {
    receiver: NdiReceiver,
    /// When the last picture came.
    useful: Instant,
}

impl Source {
    /// `name` is the name of the source or a part of it, and `whose` is who takes it, for the log. One second is
    /// the shortest search.
    pub fn find(whose: &str, name: &str, color: RecvColor) -> anyhow::Result<Self> {
        let options = RecvOptions {
            color,
            bandwidth: RecvBandwidth::Highest,
            ..RecvOptions::default()
        };
        let receiver = NdiReceiver::connect_with_options(1, name, options, |sources, _| {
            let mut names = sources.iter().map(|source| &source.name);
            names.find(|full| full.contains(name)).cloned()
        })?;
        info!("{whose}: NDI from {}", receiver.source_name());
        Ok(Self {
            receiver,
            useful: Instant::now(),
        })
    }

    /// Waits for the next picture.
    pub fn next(&mut self, within: Duration) -> anyhow::Result<Option<HeldVideo>> {
        let came = (self.receiver).capture_held_video(u32::try_from(within.as_millis())?)?;
        if came.is_some() {
            self.useful = Instant::now();
        } else if self.useful.elapsed() >= NO_USE {
            bail!("no more pictures");
        }
        Ok(came)
    }
}

/// When it was captured, in 100 ns since the Unix epoch.
pub(crate) fn stamp(video: &HeldVideo) -> anyhow::Result<u64> {
    u64::try_from(video.timecode_100ns()).context("a picture from before 1970")
}

pub(crate) fn size(video: &HeldVideo) -> Size {
    Size {
        width: video.width(),
        height: video.height(),
    }
}
