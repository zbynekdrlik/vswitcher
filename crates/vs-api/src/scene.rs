use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{SourceId, Step};

/// How many pages and NDI sources can lie over a camera, those of CG counted too.
pub const MAX_LAYERS: usize = 6;

/// How many pages and NDI sources there can be together. The graphics card has room for so many.
pub const MAX_GUESTS: usize = 12;

/// How many scenes people can add. They are a part of the state that goes to every client.
pub const MAX_SCENES: usize = 32;

/// A source in a scene.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SceneItem {
    /// A camera, a page or an NDI source, always the source itself and never its scene. Or `cg`: all of CG lies
    /// here.
    pub source: SourceId,
    /// Switched off, it keeps its place and is not seen. In the scene `cg` it is the switch of CG.
    pub on: bool,
}

impl SceneItem {
    pub fn on(source: impl Into<SourceId>) -> Self {
        Self {
            source: source.into(),
            on: true,
        }
    }
}

/// What the command `scene-item` does with the place of a source: one higher or lower, and at the end it stays. A
/// client that shows it before the answer uses the same.
pub fn move_item(items: &mut [SceneItem], source: &SourceId, step: Step) {
    let from = items.iter().position(|item| item.source == *source);
    let to = from.and_then(|from| match step {
        Step::Up => Some(from + 1),
        Step::Down => from.checked_sub(1),
    });
    if let Some((from, to)) = from.zip(to).filter(|(_, to)| *to < items.len()) {
        items.swap(from, to);
    }
}

/// What `add-scene-item` does: the source lies over the others. One that is there already stays as it is. In CG it
/// is off when nothing is said, because CG is seen in the program at once.
pub fn add_item(items: &mut Vec<SceneItem>, scene: &SourceId, source: &SourceId, on: Option<bool>) {
    if items.iter().all(|item| item.source != *source) {
        items.push(SceneItem {
            source: source.clone(),
            on: on.unwrap_or(scene.as_str() != SourceId::CG),
        });
    }
}
