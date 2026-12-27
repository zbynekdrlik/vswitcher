//! The list of what was on air in one recording, as it is written.

use serde::Serialize;
use vs_api::{SourceId, TransitionKind};

use crate::time_code::TimeCode;

/// How the list is read, for one who has nothing but the list.
pub(super) const ABOUT: &str = "What was on air in the recording `program.file`, as vswitcher, which cuts the \
    cameras, wrote it down. That recording is what the viewers saw: it is cut already and has the graphics and the \
    sound. `cameras` are the cameras that were recorded alone at the same time, without graphics and with the same \
    sound. All files are in the folder of this one. Every time counts from the first picture of `program.file`: \
    `from` and `to` in seconds, `fromPicture` and `toPicture` in pictures, `rate` of which are a second. What is at \
    `to` does not belong to it any more. `timecode` is the time of the day in hours, minutes, seconds and pictures. \
    The picture n of `program.file` is the picture n - `startsAtPicture` in the file of a camera. The time of a \
    picture in any of the files is its number divided by `rate`, rounded down to whole milliseconds; `startsAt` is \
    `startsAtPicture` in seconds. `onAir` says without a gap what was seen: `scene` is what was cut, with the `name` \
    that people see, and `camera` is the camera in it, the `source` of one of the `cameras` if it was recorded \
    alone; without `camera` none was seen. `by` says how it came, with a `cut` or with a `fade`, and then the one \
    before is seen too during `fadeSeconds`. The first one was on air before the recording began. `cg` says from \
    when to when each of the graphics was switched on, with its fades; a scene can be made so that they are not seen \
    in it. `exact` is false where the connection to vswitcher was away or the clock was set back: the times there \
    can be wrong and something can be missing. While it is being recorded, and after a crash, the list can end ten \
    seconds before the files. A camera that was recorded for longer than the program can have more `pictures` than \
    it says here.";

/// What was on air in one recording of the program. As JSON it is for programs that edit, and for an AI.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct List {
    pub about: &'static str,
    pub made_by: &'static str,
    /// Pictures a second.
    pub rate: u64,
    pub program: Recording,
    pub cameras: Vec<Camera>,
    pub on_air: Vec<OnAir>,
    pub cg: Vec<Cg>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Recording {
    pub file: String,
    pub start: String,
    pub timecode: TimeCode,
    pub pictures: u64,
    #[serde(skip)]
    pub size: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Camera {
    pub source: SourceId,
    pub name: String,
    #[serde(flatten)]
    pub recording: Recording,
    /// Below zero, when it was recorded before the program was.
    pub starts_at: f64,
    pub starts_at_picture: i64,
}

/// From its first picture to the one after its last.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Span {
    pub from: f64,
    pub to: f64,
    pub from_picture: u64,
    pub to_picture: u64,
    #[serde(skip_serializing_if = "is_usual")]
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnAir {
    #[serde(flatten)]
    pub span: Span,
    pub timecode: TimeCode,
    pub scene: SourceId,
    pub name: String,
    /// The name, with the one of the camera in it when that is another one.
    #[serde(skip)]
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<SourceId>,
    pub by: TransitionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Cg {
    pub source: SourceId,
    pub name: String,
    #[serde(flatten)]
    pub span: Span,
}

/// Only what is not exact says so.
fn is_usual(exact: &bool) -> bool {
    *exact
}
