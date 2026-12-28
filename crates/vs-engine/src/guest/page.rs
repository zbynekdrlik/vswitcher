//! The pictures of a web page. `vswitcher-pages` draws it and offers it on the graphics card.

use std::path::{Path, PathBuf};

use anyhow::Context;
use vs_api::SourceId;
use vs_feed::{Follower, Turn};
use vs_gpu::{Error, Layers};

use super::{Fed, Feed, TURN};

pub(crate) struct Page {
    id: SourceId,
    /// The directory in which programs on this computer find each other's pictures.
    share: PathBuf,
    /// With the address of the page.
    open: Option<(String, Follower)>,
}

impl Page {
    pub(crate) fn new(share: &Path, id: &SourceId) -> Self {
        Self {
            id: id.clone(),
            share: share.into(),
            open: None,
        }
    }
}

impl Feed for Page {
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        let card = layers.sharing().cloned().ok_or(Error::CannotShare)?;
        let (_, follower) = match self.open.take() {
            Some(open) if open.0 == address => self.open.insert(open),
            _ => {
                let name = vs_feed::page(&self.share, self.id.as_str(), address)?;
                self.open.insert((address.into(), Follower::new(name)))
            }
        };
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
                Ok(Some(Fed::Picture(layer, stamp)))
            }
            Turn::Same | Turn::Gone => Ok(None),
        }
    }

    fn leave(&mut self) {
        self.open = None;
    }
}
