use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SourceId;

/// How many pages and NDI sources can lie over a camera, those of CG counted too.
pub const MAX_LAYERS: usize = 6;

/// How many pages and NDI sources there can be together. The graphics card has room for so many.
pub const MAX_GUESTS: usize = 12;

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
