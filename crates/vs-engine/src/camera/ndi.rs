//! A camera that sends NDI.

use std::time::Duration;

use anyhow::bail;
use av_ndi::ndi::RecvColor;

use super::planes::Planes;
use super::{Arrivals, Arrived};
use crate::ndi::{Source, size, stamp};

pub(super) struct Ndi {
    source: Source,
    planes: Planes,
}

impl Ndi {
    pub fn open(name: &str, source: &str) -> anyhow::Result<Self> {
        Ok(Self {
            // As NDI has them inside, so nothing is counted from one kind to another.
            source: Source::find(name, source, RecvColor::UyvyBgra)?,
            planes: Planes::default(),
        })
    }
}

impl Arrivals for Ndi {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Arrived<'_>>> {
        let Some(video) = self.source.next(within)? else {
            return Ok(None);
        };
        match &video.fourcc().to_le_bytes() {
            b"UYVY" => {}
            other => bail!("pictures of the kind {}", other.escape_ascii()),
        }
        let (size, stride) = (size(&video), video.stride() as usize);
        Ok(Some(Arrived {
            stamp: stamp(&video)?,
            size,
            picture: self.planes.unpack(size, stride, video.data())?,
        }))
    }
}
