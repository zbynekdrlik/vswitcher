//! A camera that sends NDI.

use std::time::Duration;

use anyhow::bail;
use av_ndi::ndi::RecvColor;
use grid_source::{Arrivals, Arrived, Decoded, Origin, Picture, Size, Traffic};

use super::planes::Planes;
use crate::ndi::{Library, Source, size, stamp};

pub(super) struct Ndi {
    /// The name of the source or a part of it.
    pub source: String,
    pub library: Library,
}

impl Origin for Ndi {
    fn open(&self, name: &str) -> anyhow::Result<Box<dyn Arrivals>> {
        Ok(Box::new(Open {
            // As NDI has them inside, so nothing is counted from one kind to another.
            source: Source::find(self.library, name, &self.source, RecvColor::UyvyBgra)?,
            planes: Planes::default(),
            received: 0,
        }))
    }

    fn has_to_open(&self) -> bool {
        false
    }

    /// It may send less than one picture for each slot, and says nothing of those that are lost.
    fn fills_every_slot(&self) -> bool {
        false
    }
}

struct Open {
    source: Source,
    planes: Planes,
    received: u64,
}

impl Arrivals for Open {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Arrived<'_>>> {
        let Some(video) = self.source.next(within)? else {
            return Ok(None);
        };
        match &video.fourcc().to_le_bytes() {
            b"UYVY" => {}
            other => bail!("pictures of the kind {}", other.escape_ascii()),
        }
        self.received += 1;
        let (size, stride) = (size(&video), video.stride() as usize);
        let planes = self.planes.unpack(size, stride, video.data())?;
        Ok(Some(Arrived {
            stamp: stamp(&video)?,
            size: Size {
                width: size.width,
                height: size.height,
            },
            picture: Decoded::Whole(Picture {
                y: planes.y,
                u: planes.u,
                v: planes.v,
            }),
        }))
    }

    fn traffic(&mut self) -> Traffic {
        Traffic {
            received: self.received,
            ..Traffic::default()
        }
    }
}
