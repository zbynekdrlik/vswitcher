use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use tracing::info;
use vs_api::SourceId;
use vs_gpu::{Canvas, Choice, Easel, Size};

use crate::{Shot, Wall};

/// How long the card may take for one picture. It has only to copy it.
const PATIENCE: Duration = Duration::from_millis(500);

/// Offers the pictures on the graphics card under the names of [`vs_feed::page`]. The engine takes them there.
pub struct CardWall {
    easel: Easel,
    share: PathBuf,
    size: Size,
    /// With the address of each.
    canvases: HashMap<SourceId, (String, Canvas)>,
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
}

impl Wall for CardWall {
    fn show(
        &mut self,
        source: &SourceId,
        address: &str,
        picture: &Shot,
        grid_ns: i64,
    ) -> anyhow::Result<()> {
        let open = self.canvases.get(source);
        if open.is_none_or(|(of, _)| of != address) {
            let name = vs_feed::page(&self.share, source.as_str(), address)?;
            let canvas = self.easel.canvas(&name, self.size)?;
            info!("{} is offered", name.as_str());
            let open = (address.to_owned(), canvas);
            self.canvases.insert(source.clone(), open);
        }
        let open = self.canvases.get_mut(source);
        let shown = open.map_or(Ok(()), |(_, canvas)| match picture {
            Shot::Card(foreign) => canvas.take(foreign, grid_ns),
            Shot::Memory { size, bgra } => canvas.copy(*size, bgra, grid_ns),
        });
        Ok(shown?)
    }

    fn keep_only(&mut self, is_wanted: &dyn Fn(&SourceId) -> bool) {
        self.canvases.retain(|source, _| is_wanted(source));
    }
}
