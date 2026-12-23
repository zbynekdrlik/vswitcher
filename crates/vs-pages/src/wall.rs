use vs_api::SourceId;
use vs_gpu::{Foreign, Size};

/// Where the pictures of the pages go.
pub trait Wall: Send + 'static {
    /// Shows a picture of the page at this address for the slot that starts at `grid_ns`. The one before is gone
    /// then.
    fn show(
        &mut self,
        source: &SourceId,
        address: &str,
        picture: &Shot,
        grid_ns: i64,
    ) -> anyhow::Result<()>;

    /// Nobody wants the other pages any more.
    fn keep_only(&mut self, is_wanted: &dyn Fn(&SourceId) -> bool);
}

/// A picture of a page. Its colours are already multiplied by how much they cover. It can be larger than what
/// was asked for, on the right and at the bottom.
#[derive(Debug)]
pub enum Shot<'a> {
    /// On the graphics card.
    Card(Foreign<'a>),
    /// In ordinary memory, in the order blue, green, red and how much it covers, without gaps.
    Memory { size: Size, bgra: &'a [u8] },
}

impl Shot<'_> {
    pub fn size(&self) -> Size {
        match self {
            Self::Card(foreign) => foreign.size(),
            Self::Memory { size, .. } => *size,
        }
    }
}
