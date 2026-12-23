//! The pictures of a web page. `vswitcher-pages` draws it and offers it on the graphics card.

use std::path::{Path, PathBuf};

use anyhow::Context;
use vs_api::SourceId;
use vs_feed::{Follower, Turn};
use vs_gpu::{Error, Layer, Layers, ShareName};

use super::{Feed, TURN};

pub(crate) struct Page {
    name: ShareName,
    follower: Option<Follower>,
}

impl Page {
    /// `share` is the directory in which programs on this computer find each other's pictures.
    pub(crate) fn new(share: &Path, id: &SourceId) -> anyhow::Result<Self> {
        let share = PathBuf::from(share);
        Ok(Self {
            name: ShareName::under(&share, &format!("vswitcher/page-{id}"))?,
            follower: None,
        })
    }
}

impl Feed for Page {
    /// Who draws the page knows its address by itself.
    fn next(&mut self, _: &str, layers: &mut Layers) -> anyhow::Result<Option<(Layer, u64)>> {
        let card = layers.sharing().cloned().ok_or(Error::CannotShare)?;
        let follower = self
            .follower
            .get_or_insert_with(|| Follower::new(self.name.clone()));
        let turn = follower.turn(&card, TURN, |offered| {
            let stamp = offered.picture.grid_ns / 100;
            match layers.take(offered.pictures, offered.picture) {
                Ok(layer) => Ok(Ok((layer, stamp))),
                // Only then does the card still work with the picture.
                Err(late @ Error::Late) => Err(late.into()),
                Err(e) => Ok(Err(e)),
            }
        });
        match turn {
            Turn::New(taken) => {
                let (layer, stamp) = taken?;
                let stamp = u64::try_from(stamp).context("a picture from before 1970")?;
                Ok(Some((layer, stamp)))
            }
            Turn::Same | Turn::Gone => Ok(None),
        }
    }

    fn leave(&mut self) {
        self.follower = None;
    }
}
