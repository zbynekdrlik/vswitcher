use std::ops::RangeInclusive;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{SourceId, StreamSetting, stream::said};

/// The rates a recording can have, in Mb/s. The highest is `HIGHEST_RATE` of vstack's encoder.
pub const RECORDING_MBPS: RangeInclusive<u32> = 1..=120;

/// How much later than it comes the sound can belong to the picture.
pub const SOUND_DELAY_MS: RangeInclusive<i32> = -500..=1000;

/// How large Chromium can draw a page, in percent.
pub const PAGE_ZOOM: RangeInclusive<u32> = 25..=500;

/// How large a camera can be made, in percent.
pub const CAMERA_ZOOM: RangeInclusive<u32> = 100..=200;

/// How many letters a name of a source or of an output over NDI can have.
pub const LONGEST_NAME: usize = 64;

/// How long the id of a source or a scene can be. The names of the pictures of a page are made of it, and the system
/// has little room for them.
pub const LONGEST_ID: usize = 32;

/// What stays the same between two starts of vswitcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The length of a fade between two sources.
    pub fade_ms: u32,
    /// The length of the fade of a CG layer.
    pub cg_fade_ms: u32,
    /// The names shown to people. A source left out keeps the name it has.
    pub names: Vec<SourceName>,
    /// Where the pages and the NDI sources come from. A source left out keeps the address it has.
    #[serde(default)]
    pub addresses: Vec<SourceAddress>,
    /// How the pictures of the cameras are taken. A camera left out keeps what it has.
    #[serde(default)]
    pub cameras: Vec<CameraSetting>,
    /// The page or the NDI source that lies over the camera in Moderatori. Left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub moderatori_over: Option<SourceId>,
    /// The rate of the program's recording, 1 to 120 Mb/s. Left out, it stays, and so do the two below.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub program_mbps: Option<u32>,
    /// The rate of the recording of a camera, 1 to 120 Mb/s.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub camera_mbps: Option<u32>,
    /// The cameras whose recordings begin and end with the one of the program. Left out, they stay.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub record_with_program: Option<Vec<SourceId>>,
    /// How much later than it comes the sound belongs to the picture, -500 to 1000 ms.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sound_delay_ms: Option<i32>,
    /// All outputs over NDI: one that is not in the list is gone. Left out, they stay as they are.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ndi: Option<Vec<NdiSetting>>,
    /// The picture of the stream and who says whether it is live. Left out, it stays; `null` takes it away. It came
    /// in 1.9.0.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "said"
    )]
    pub stream: Option<Option<StreamSetting>>,
    /// The sources that have a button on the control screen in a browser, in their order. Empty, the cameras and
    /// the compositions have one. Left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub buttons: Option<Vec<SourceId>>,
}

/// An output over NDI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NdiSetting {
    /// Of small letters, digits and `-`. It never changes; the name can.
    pub id: String,
    /// Its name in the network, without the name of the computer, for example `2ME PGM`.
    pub name: String,
    /// One of `program`, `preview`, `grading`, `cg`, `multiview`, `crew` and `shading`, or the id of a source.
    pub show: SourceId,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceName {
    pub id: SourceId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceAddress {
    pub id: SourceId,
    /// Of a page `http://...` or `https://...`, without a password: everybody can read it here. Of an
    /// NDI source its name, or a part of it. Empty, the source is not used.
    pub address: String,
    /// Of a page: how large it is drawn, in percent, as a browser does it. Left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub zoom: Option<u32>,
    /// Of an NDI source: whether the camera under it is seen where its picture covers nothing. Without it the
    /// picture covers the whole camera. Left out, it stays. It came in 1.5.0.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub transparent: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CameraSetting {
    pub id: SourceId,
    /// How large its picture is made, 100 to 200 percent. It grows from the middle and its edges are cut off, such
    /// as the bars that some cameras send.
    pub zoom: u32,
}
