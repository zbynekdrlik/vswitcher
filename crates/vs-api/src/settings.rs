use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SourceId;

/// What stays the same between two starts of the mixer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The length of a fade between two sources.
    pub fade_ms: u32,
    /// The length of the fade of a CG layer.
    pub cg_fade_ms: u32,
    /// The names shown to people. A source left out keeps the name it has.
    pub names: Vec<SourceName>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceName {
    pub id: SourceId,
    pub name: String,
}
