//! The pictures for the outputs over NDI: from the engine over the card, packed there.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, ensure};
use card_share::ShareName;
use ndi_output::{PictureForm, Pictures, SentPicture};
use tracing::warn;
use vs_api::{SourceId, ViewId};
use vs_feed::{Follower, Turn};
use vs_gpu::{Choice, Colours, Easel, Packer, Size};

use crate::held;
use crate::ndi::Feeds;

/// How long the card may take for a picture. This is for a card that hangs.
const PATIENCE: Duration = Duration::from_secs(1);

/// One open card for all outputs.
pub struct CardFeeds {
    choice: Choice,
    share: PathBuf,
    easel: Mutex<Option<Arc<Easel>>>,
}

impl CardFeeds {
    /// `card` is a part of its name, and `share` where the engine offers its pictures.
    pub fn new(card: Option<String>, share: PathBuf) -> Self {
        let feeds = Self {
            choice: card.map_or(Choice::Best, Choice::Named),
            share,
            easel: Mutex::default(),
        };
        // A recording that runs loses pictures while a card is opened, so it is opened now.
        if let Err(why) = feeds.easel() {
            warn!("the card for NDI does not open: {why:#}");
        }
        feeds
    }

    fn easel(&self) -> anyhow::Result<Arc<Easel>> {
        let mut open = held(&self.easel);
        if let Some(easel) = open.as_ref().filter(|easel| !easel.is_lost()) {
            ensure!(!easel.hangs(), "the card hangs");
            return Ok(Arc::clone(easel));
        }
        *open = None;
        let easel = Arc::new(Easel::open(&self.choice, PATIENCE)?);
        Ok(Arc::clone(open.insert(easel)))
    }
}

impl Feeds for CardFeeds {
    fn feed(&self, show: &SourceId) -> anyhow::Result<Box<dyn Pictures>> {
        let name = |path: String| ShareName::under(&self.share, &path);
        // The views have the colours of a screen, and everything else those of the cameras.
        let (follower, colours) = match ViewId::named(show.as_str()) {
            Some(view) => (Follower::new(name(vs_feed::view(view))?), Colours::Screen),
            None => {
                let name = name(vs_feed::take(show.as_str()))?;
                (Follower::of_cameras(name), Colours::Cameras)
            }
        };
        Ok(Box::new(CardFeed {
            follower,
            packer: None,
            colours,
            easel: self.easel()?,
        }))
    }
}

struct CardFeed {
    // Both of them use the card.
    follower: Follower,
    packer: Option<Packer>,
    colours: Colours,
    easel: Arc<Easel>,
}

impl Pictures for CardFeed {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<SentPicture<'_>>> {
        ensure!(!self.easel.is_lost(), "the card is lost");
        let (easel, packer) = (&self.easel, &mut self.packer);
        let mut failed = None;
        let turn = self.follower.turn(easel.sharing()?, within, |offered| {
            let size = Size {
                width: offered.width,
                height: offered.height,
            };
            let Some(packer) = packer.as_mut().filter(|packer| packer.size() == size) else {
                return Ok((size, None));
            };
            let packed = packer.take(offered.pictures, offered.picture);
            packed.inspect_err(|why| failed = Some(why.to_string()))?;
            Ok((size, Some(offered.picture.grid_ns)))
        });
        if let Some(why) = failed {
            bail!("{why}");
        }
        let (Size { width, height }, grid_ns) = match turn {
            Turn::New((size, Some(grid_ns))) => (size, grid_ns),
            Turn::New((size, None)) => {
                // It is the first picture, or the first of this size. The next one goes out.
                *packer = None;
                *packer = Some(easel.packer(size, self.colours)?);
                return Ok(None);
            }
            Turn::Same | Turn::Gone => return Ok(None),
        };
        let pixels = packer.as_ref().and_then(Packer::packed);
        Ok(pixels.map(|pixels| SentPicture {
            form: PictureForm::Uyvy,
            width,
            height,
            pixels,
            timecode_100ns: grid_ns / 100,
        }))
    }
}
