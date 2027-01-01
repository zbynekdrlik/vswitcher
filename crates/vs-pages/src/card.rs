use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use tracing::info;
use vs_gpu::{Canvas, Choice, Described, Easel, Foreign, Size};
use web_source::{CardPicture, Shot, Wall};

use crate::Seen;

/// How long the card may take for one picture. It has only to copy it.
const PATIENCE: Duration = Duration::from_millis(500);

/// Offers the pictures on the graphics card under the names of [`vs_feed::page`]. The engine takes them there.
pub struct CardWall {
    easel: Easel,
    share: PathBuf,
    size: Size,
    /// By the names of the sources, with the address of each.
    canvases: HashMap<String, (String, Canvas)>,
}

impl CardWall {
    /// `share` is the directory in which programs on this computer find each other's pictures. It has to be
    /// the same card as that of the engine.
    pub fn open(choice: &Choice, share: PathBuf, size: Size) -> anyhow::Result<Self> {
        Ok(Self {
            easel: Easel::open(choice, PATIENCE)?,
            share,
            size,
            canvases: HashMap::new(),
        })
    }

    /// Which card it is, and whether it can take what Chromium has drawn on it.
    pub fn seen(&self) -> Seen {
        Seen {
            is_nvidia: self.easel.is_nvidia(),
            opens: self.easel.opens(),
        }
    }
}

impl Wall for CardWall {
    fn show(
        &mut self,
        source: &str,
        address: &str,
        picture: &Shot,
        grid_ns: i64,
    ) -> anyhow::Result<()> {
        let open = self.canvases.get(source);
        if open.is_none_or(|(of, _)| of != address) {
            let name = vs_feed::page(&self.share, source, address)?;
            let canvas = self.easel.canvas(&name, self.size)?;
            let by = match picture {
                Shot::Card(_) => "the card",
                Shot::Memory { .. } => "the processor",
            };
            // `scripts/rig_release.py` reads it.
            info!("{} is offered, drawn by {by}", name.as_str());
            let open = (address.to_owned(), canvas);
            self.canvases.insert(source.to_owned(), open);
        }
        let open = self.canvases.get_mut(source);
        let shown = open.map_or(Ok(()), |(_, canvas)| match picture {
            Shot::Card(picture) => {
                // SAFETY: the picture is what `web-source` says. It is finished, and the browser draws there again only
                // when this function has ended. The value does not live longer.
                let foreign = unsafe { Foreign::new(described(picture)) };
                canvas.take(&foreign, grid_ns)
            }
            Shot::Memory { size, bgra } => canvas.copy(ours(*size), bgra, grid_ns),
        });
        Ok(shown?)
    }

    fn keep_only(&mut self, is_wanted: &dyn Fn(&str) -> bool) {
        self.canvases.retain(|source, _| is_wanted(source));
    }
}

fn described<'a>(picture: &CardPicture<'a>) -> Described<'a> {
    Described {
        memory: picture.memory,
        modifier: picture.modifier,
        offset: picture.offset,
        stride: picture.stride,
        whole: ours(picture.whole),
        at: picture.at,
        size: ours(picture.size),
        blue_first: picture.blue_first,
    }
}

fn ours(size: web_source::Size) -> Size {
    let web_source::Size { width, height } = size;
    Size { width, height }
}
