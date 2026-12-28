use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    DeleteLutArgs, Disk, FalseColor, Lut, SceneItem, Settings, Show, Signal, SoundCounts, SourceId,
    SourceKind, StreamArgs, TransitionKind, ViewId, is_false,
};

/// The longest fade vswitcher accepts.
pub const MAX_FADE_MS: u32 = 10_000;

/// Everything a client can ask vswitcher for. Over HTTP each command has its own address with the
/// same arguments as its body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "name", content = "args", rename_all = "kebab-case")]
pub enum Command {
    /// Puts a source in preview.
    Preview(PreviewArgs),
    /// Changes preview to program; the former program goes to preview.
    Take(TakeArgs),
    /// Puts a source straight to program; the former program goes to preview.
    Program(ProgramArgs),
    /// Turns a layer of CG on or off with a fade.
    Cg(CgArgs),
    /// Chooses the camera in Moderatori: it takes the place of the highest one in that scene.
    Moderatori(ModeratoriArgs),
    /// Chooses the picture for shading.
    Grading(GradingArgs),
    /// Sets the picture for the cameramen.
    Crew(CrewArgs),
    /// Shows a field of a view in false colour, or as it is.
    FalseColor(FalseColorArgs),
    /// Deletes an own LUT. The fields that have it show their pictures as they are.
    DeleteLut(DeleteLutArgs),
    /// Chooses what a field of a view shows.
    Field(FieldArgs),
    /// Divides an area of a view into other columns and rows. Every field that is still there keeps its place.
    Divide(DivideArgs),
    /// Says what is in a scene, and makes it when there is none.
    Scene(SceneArgs),
    /// Switches a source in a scene on or off, or moves it.
    SceneItem(SceneItemArgs),
    /// Puts a source over the others in a scene. One that is there already stays as it is.
    AddSceneItem(AddSceneItemArgs),
    /// Takes a source out of a scene.
    DeleteSceneItem(DeleteSceneItemArgs),
    /// Deletes a scene. The sources in it stay.
    DeleteScene(DeleteSceneArgs),
    /// Changes a source, or adds a page or an NDI source.
    Source(SourceArgs),
    /// Deletes a page or an NDI source that is in no scene but its own.
    DeleteSource(DeleteSourceArgs),
    /// Changes the settings, as `PUT /settings` does.
    Settings(Box<Settings>),
    /// Starts or stops the recording of the program.
    Recording(RecordingArgs),
    /// Starts or stops the recording of a camera alone, without CG.
    CameraRecording(CameraRecordingArgs),
    /// Chooses what an output to a screen shows.
    Output(OutputArgs),
    /// Turns an output over NDI on or off.
    Ndi(NdiArgs),
    /// Loads a web page again.
    Reload(ReloadArgs),
    /// Puts a code for measuring over the program, or takes it off. It is for tests, never for a service.
    MeasurementCode(MeasurementCodeArgs),
    /// What the recorder of vswitcher does. Only it sends this, every second.
    Recorder(Report),
    /// Whether the stream is live. Only the server of vswitcher sends this, every second in which it was told.
    Stream(StreamArgs),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewArgs {
    pub source: SourceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TakeArgs {
    pub kind: TransitionKind,
    /// The length of a fade; without it the one from the settings.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub duration_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgramArgs {
    pub source: SourceId,
    pub kind: TransitionKind,
    /// The length of a fade; without it the one from the settings.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub duration_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CgArgs {
    /// The source in CG.
    pub layer: SourceId,
    pub on: Switch,
    /// The length of the fade; without it the one from the settings.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub fade_ms: Option<u32>,
}

/// The body of `POST /cg/{layer}`, where the layer is in the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CgBody {
    pub on: Switch,
    /// The length of the fade; without it the one from the settings.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub fade_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SceneArgs {
    /// The id of a source, or `cg`. A new one, of small letters, digits and `-`, makes a composition.
    pub scene: SourceId,
    /// The name of the source with this id. A new one needs it; left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// From below, each source once.
    pub items: Vec<SceneItem>,
    /// Only when there is no such scene yet, so that two who add one at once do not overwrite each other.
    #[serde(skip_serializing_if = "is_false", default)]
    pub new: bool,
}

/// The body of `PUT /scenes/{id}`, where the scene is in the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SceneBody {
    /// The name of the source with this id. A new one needs it; left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// From below, each source once.
    pub items: Vec<SceneItem>,
    /// Only when there is no such scene yet.
    #[serde(skip_serializing_if = "is_false", default)]
    pub new: bool,
}

/// What is left out stays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SceneItemArgs {
    pub scene: SourceId,
    pub source: SourceId,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub on: Option<Switch>,
    #[serde(rename = "move", skip_serializing_if = "Option::is_none", default)]
    pub step: Option<Step>,
}

/// One place in a scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AddSceneItemArgs {
    pub scene: SourceId,
    pub source: SourceId,
    /// Left out, it is on, but in the scene `cg` off.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub on: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteSceneItemArgs {
    pub scene: SourceId,
    pub source: SourceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteSceneArgs {
    pub scene: SourceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceArgs {
    /// A new one is of small letters, digits and `-`.
    pub source: SourceId,
    #[serde(flatten)]
    pub change: SourceChange,
}

/// What is different about a source. It is the body of `PUT /sources/{id}`. What is left out stays.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceChange {
    /// `page` or `ndi`, and only a new one needs it: a source cannot become another kind.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub kind: Option<SourceKind>,
    /// A new one needs it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// As in the settings, and so are the two below.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub address: Option<String>,
    /// Of a page or a camera.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub zoom: Option<u32>,
    /// Of an NDI source.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub transparent: Option<bool>,
    /// Only when there is no such source yet.
    #[serde(skip_serializing_if = "is_false", default)]
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteSourceArgs {
    pub source: SourceId,
}

/// `true`, `false` or `"toggle"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Switch {
    Set(bool),
    Toggle(ToggleWord),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ToggleWord {
    Toggle,
}

impl Switch {
    pub const TOGGLE: Switch = Switch::Toggle(ToggleWord::Toggle);

    /// The wanted value, given the present one.
    pub fn resolve(self, now: bool) -> bool {
        match self {
            Switch::Set(on) => on,
            Switch::Toggle(_) => !now,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModeratoriArgs {
    pub camera: SourceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GradingArgs {
    /// A camera, or `program`.
    pub source: SourceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CrewArgs {
    pub cam4: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FalseColorArgs {
    pub view: ViewId,
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// The number of the field in the area, from 0.
    pub field: usize,
    pub false_color: FalseColorWish,
}

/// The body of `POST /views/{view}/false-color`, where the view is in the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FalseColorBody {
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// The number of the field in the area, from 0.
    pub field: usize,
    pub false_color: FalseColorWish,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(transform = needs_source)]
pub struct FieldArgs {
    pub view: ViewId,
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// The number of the field in the area, from 0.
    pub field: usize,
    /// The id of a source, or one of `preview`, `program`, `grading` and `cg`. `null` makes the field empty.
    #[serde(deserialize_with = "Option::deserialize")]
    pub source: Option<SourceId>,
}

/// It can be `null`, but it has to be there: a field must not be emptied by a mistake in its name.
fn needs_source(schema: &mut Schema) {
    if let Some(Value::Array(required)) = schema.ensure_object().get_mut("required") {
        required.push("source".into());
    }
}

/// The body of `POST /views/{view}/field`, where the view is in the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(transform = needs_source)]
pub struct FieldBody {
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// The number of the field in the area, from 0.
    pub field: usize,
    /// The id of a source, or one of `preview`, `program`, `grading` and `cg`. `null` makes the field empty.
    #[serde(deserialize_with = "Option::deserialize")]
    pub source: Option<SourceId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DivideArgs {
    pub view: ViewId,
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// 1 to 8, and so are the rows.
    pub cols: u32,
    pub rows: u32,
}

/// The body of `POST /views/{view}/divide`, where the view is in the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DivideBody {
    /// The number of the area in the view, from 0.
    pub area: usize,
    /// 1 to 8, and so are the rows.
    pub cols: u32,
    pub rows: u32,
}

/// A type of false colour, `lut:<id>`, `off`, or `next` for the one after the present one. The own LUTs come after the
/// types.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FalseColorWish {
    // The first, because a type that is not known is read as `Unknown`.
    Next(NextWord),
    Set(FalseColor),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NextWord {
    Next,
}

impl FalseColorWish {
    pub const NEXT: Self = Self::Next(NextWord::Next);

    /// The wanted one, given the present one and the own LUTs.
    pub fn resolve(self, now: &FalseColor, luts: &[Lut]) -> FalseColor {
        match self {
            Self::Set(wanted) => wanted,
            Self::Next(_) => {
                let mut all = FalseColor::all(luts).skip_while(|one| one != now);
                all.nth(1).unwrap_or_default()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordingArgs {
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeasurementCodeArgs {
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CameraRecordingArgs {
    pub source: SourceId,
    pub active: bool,
}

/// What the recorder of vswitcher does now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Everything it was asked to record, also what has no file yet: a camera, or `program`.
    pub wanted: Vec<SourceId>,
    /// The cameras among them that end with the program.
    #[serde(default)]
    pub with_program: Vec<SourceId>,
    /// The files that are being written.
    pub recordings: Vec<Recorded>,
    pub disk: Disk,
    /// Old recordings should make room and do not.
    #[serde(default)]
    pub old_stay: bool,
    /// Of the sound of the program.
    pub sound: Signal,
    /// What came of it. It is not in the state, because it changes all the time.
    #[serde(default)]
    pub sound_counts: Option<SoundCounts>,
    /// Why something that was asked for is not being written.
    #[serde(default)]
    pub troubles: Vec<Trouble>,
    /// What was stopped a moment ago and does not have the end of its file, or lost it.
    #[serde(default)]
    pub cut: Vec<Trouble>,
    /// The outputs over NDI, by their ids.
    #[serde(default)]
    pub ndi: BTreeMap<String, NdiTold>,
}

/// How it goes with an output over NDI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NdiTold {
    /// `ok` also while nobody takes it, and `lost` when its picture does not come or cannot be sent.
    pub signal: Signal,
    pub receivers: u32,
}

/// A file that is being written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Recorded {
    /// A camera, or `program`.
    pub source: SourceId,
    /// When it was begun (RFC 3339 with the offset of the box).
    pub since: String,
    pub file: String,
    /// So many of its pictures are the one before once more, because the right one did not come in time.
    #[serde(default)]
    pub repeated: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Trouble {
    /// A camera, or `program`.
    pub source: SourceId,
    pub reason: TroubleReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TroubleReason {
    DiskFull,
    CannotWrite,
    CannotEncode,
    NoPicture,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutputArgs {
    /// The name of the connector, as the state has it.
    pub output: String,
    pub show: Show,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NdiArgs {
    /// The id of the output, as the state has it.
    pub output: String,
    pub on: Switch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReloadArgs {
    /// A source of the kind `page`.
    pub source: SourceId,
}

/// The answer to a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Outcome {
    Done(Done),
    Failed(Failed),
}

/// vswitcher has done it. A fade has started; its end comes as a change of state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    /// Always `true`.
    pub ok: bool,
    /// The number of the state after the command.
    pub rev: u64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub warning: Option<Warning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    /// The source is in program now, but it has no picture.
    NoSignal,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Failed {
    /// Always `false`.
    pub ok: bool,
    pub error: ErrorInfo,
}

impl Failed {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: ErrorInfo {
                code,
                message: message.into(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    /// For a person reading a log, in English.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request cannot be read or has a wrong value: not JSON, an unknown command, a missing
    /// field, a fade that is too long.
    BadRequest,
    /// No source has this id.
    UnknownSource,
    /// The source exists, but this command needs another kind of source.
    WrongKind,
    /// A web page from another machine may not use vswitcher from a browser.
    ForeignPage,
    /// What was to be deleted is on air or somewhere else in use. It came in 1.6.0.
    InUse,
    /// What was to be added as new is there already. It came in 1.6.0, and so did the next one.
    Exists,
    /// There is no room for another source, scene or LUT, or for another source over the others.
    Full,
    /// Nothing is at this address: no such command, layout, scene or CG layer.
    NotFound,
    /// A fade is running and another one cannot start. A cut can.
    TransitionActive,
    /// This vswitcher does not have what the command needs. It is of no use to send it again.
    NotSupported,
    /// vswitcher does not answer.
    Unavailable,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}
