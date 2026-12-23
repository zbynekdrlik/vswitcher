use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Layout, ViewId};

/// The fixed id of a source, for example `cam1` or `moderatori`. It never changes; the name shown
/// to people can.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct SourceId(pub String);

impl SourceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SourceId {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The whole state of vswitcher.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// The version of the API, see [`crate::API_VERSION`].
    pub api: u32,
    /// The version of the program.
    pub version: String,
    /// The box vswitcher runs on, for example `strih-snv`.
    #[serde(rename = "box")]
    pub box_name: String,
    /// Grows by one with every change.
    pub rev: u64,
    /// The source in program. During a fade it is already the new one.
    pub program: SourceId,
    /// The source in preview.
    pub preview: SourceId,
    pub transition: Transition,
    pub fades: Fades,
    pub tally: Tally,
    /// The layers over the program, by their id.
    pub cg: BTreeMap<CgLayer, CgState>,
    pub moderatori: Moderatori,
    pub grading: Grading,
    pub crew: Crew,
    pub recording: Recording,
    pub sources: Vec<Source>,
    /// The pictures put together from fields.
    pub views: BTreeMap<ViewId, Layout>,
    /// The outputs to screens, by the names of their connectors, for example `HDMI-1`. They came in 0.4.0.
    #[serde(default)]
    pub outputs: BTreeMap<String, Output>,
    pub alerts: Vec<Alert>,
}

/// The change between two sources in program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    /// True from the first to the last frame of a fade.
    pub active: bool,
    /// What the last change was, or the running one is.
    pub kind: TransitionKind,
    /// The length of the running fade or the last one; before the first, the usual length.
    pub duration_ms: u32,
    /// The source that is fading out, only during a fade.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub from: Option<SourceId>,
}

/// How long a fade takes when a command does not say it. It is a part of the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Fades {
    /// Between two sources.
    pub sources_ms: u32,
    /// Of a layer of CG.
    pub cg_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TransitionKind {
    Cut,
    Fade,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// The cameras really seen. A composition counts as the camera in it, and during a fade both
/// pictures count.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Tally {
    pub program: Vec<SourceId>,
    pub preview: Vec<SourceId>,
}

/// One of the two layers of CG.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum CgLayer {
    /// The page of presenter. It lies above SP-program.
    Presenter,
    /// The NDI picture of Resolume.
    SpProgram,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

impl CgLayer {
    pub const ALL: [CgLayer; 2] = [CgLayer::Presenter, CgLayer::SpProgram];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CgState {
    pub state: CgPhase,
    /// The length of the running fade or the last one; before the first, the usual length.
    pub fade_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CgPhase {
    Off,
    FadingIn,
    On,
    FadingOut,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// The composition for the moderators: a camera with a page or an NDI picture on top.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Moderatori {
    pub camera: SourceId,
    /// What lies over the camera.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub over: Option<SourceId>,
}

/// The picture shading looks at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grading {
    /// A camera, or `program`.
    pub source: SourceId,
}

/// The picture for the cameramen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Crew {
    /// Camera 4 is shown over Ableset.
    pub cam4: bool,
}

/// An output to a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Output {
    pub show: Show,
}

/// What an output can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// The program without anything over it.
    Program,
    Multiview,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Recording {
    pub active: bool,
    /// When the running recording started (RFC 3339 with the offset of the box).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Source {
    pub id: SourceId,
    /// The name shown to people. It can change.
    pub name: String,
    pub kind: SourceKind,
    pub signal: Signal,
    /// Where a page is loaded from, or the name of an NDI source. Without it the source is not used.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub address: Option<String>,
    /// How large a page is drawn, in percent.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub zoom: Option<u32>,
    /// How many times a page was asked to be loaded again since vswitcher started.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reloads: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Camera,
    /// A picture put together from other sources, for example Moderatori.
    Composition,
    /// A web page.
    Page,
    /// A picture that comes over NDI.
    Ndi,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    Ok,
    /// Pictures come, but too late for their place on the grid.
    Late,
    /// Pictures came and stopped.
    Lost,
    /// Nothing has come yet: since vswitcher started, and of a page or an NDI source also since it has another
    /// address or the graphics card was opened again.
    Off,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// Something the operator should know now. It disappears by itself when it is over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alert {
    pub code: AlertCode,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source: Option<SourceId>,
    /// A sentence for the operator, in Slovak.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlertCode {
    SourceLost,
    SourceLate,
    /// A part of the stored settings could not be used. It ends when they are set again.
    SettingsIncomplete,
    /// The graphics card does not work and the processor makes the pictures.
    CardFailed,
    /// Nobody takes the program: the one it goes to does not answer, or it does not leave vswitcher.
    ProgramUnheard,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}
