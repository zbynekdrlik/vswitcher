use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SourceId;

/// Whether vswitcher keeps up. It is asked for apart from the state, because it changes every second.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Performance {
    /// How long a picture of the program may take, in ms.
    pub slot_ms: f64,
    /// The last minute second by second, the newest one at the end. Shorter right after the start.
    pub seconds: Vec<Second>,
    /// The pictures of the program since the start of vswitcher that were not made in their time. The one before
    /// stayed for them.
    pub missed: u64,
    /// When the last of them was (RFC 3339 with the offset of the box).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub missed_at: Option<String>,
    pub cameras: Vec<CameraReserve>,
    pub computer: Computer,
}

/// The pictures of the program that were made in one second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Second {
    /// The time that the longest of them took, in ms.
    pub longest_ms: f64,
    /// So many were not made in their time.
    pub missed: u64,
}

/// How well a camera comes in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CameraReserve {
    pub camera: SourceId,
    /// How long before they are mixed its pictures are ready, in ms: the shortest of the last ten seconds, and
    /// under 0 when one was late. Left out when none came.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reserve_ms: Option<i64>,
    /// The pictures of the last hour that never came, came with a part missing or were never shown.
    pub lost_in_hour: u64,
}

/// The computer that vswitcher runs on. What cannot be read is left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    /// Whether its clock goes with the one that all cameras go by.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub clock_locked: Option<bool>,
    /// How busy the graphics card is.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub card_percent: Option<u32>,
    /// How busy all cores of the processor are together.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub processor_percent: Option<u32>,
}
