use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Layout, Lut, OnStream, SceneItem, TroubleReason, ViewId};

/// The fixed id of a source, for example `cam1` or `moderatori`. It never changes; the name shown
/// to people can.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct SourceId(pub String);

impl SourceId {
    /// The program picture itself, where it stands among the sources.
    pub const PROGRAM: &str = "program";
    /// The scene with the layers that lie over the program with a fade.
    pub const CG: &str = "cg";
    /// The scene whose camera has a command of its own.
    pub const MODERATORI: &str = "moderatori";
    /// In a field of a view: how vswitcher keeps up. It is no picture, so nothing else can show it.
    pub const STATUS: &str = "status";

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
    /// The time of the picture of the program from which on all of this holds, in whole ms since 1970, rounded down.
    /// It came in 1.9.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// The source in program. During a fade it is already the new one.
    pub program: SourceId,
    /// The source in preview.
    pub preview: SourceId,
    pub transition: Transition,
    pub fades: Fades,
    pub tally: Tally,
    /// The layers of CG over the program, by the ids of their sources. Until 1.5.0 they were always `presenter` and
    /// `sp-program`; now they are what is in the scene `cg`.
    pub cg: BTreeMap<SourceId, CgState>,
    pub moderatori: Moderatori,
    pub grading: Grading,
    pub crew: Crew,
    /// The recording of the program.
    pub recording: Recording,
    /// The recordings of cameras alone, by the camera. One that nobody asked for is not here. They came in
    /// 0.6.0, and so did `recorder` and `sound`.
    #[serde(default)]
    pub camera_recordings: BTreeMap<SourceId, Recording>,
    #[serde(default)]
    pub recorder: Recorder,
    #[serde(default)]
    pub sound: Sound,
    pub sources: Vec<Source>,
    /// What is seen when a source is in program, by its id: the sources in it, from below. A source that is not here
    /// is seen alone with CG over it. `cg` is here too. They came in 1.6.0.
    #[serde(default)]
    pub scenes: BTreeMap<SourceId, Vec<SceneItem>>,
    /// The pictures put together from fields.
    pub views: BTreeMap<ViewId, Layout>,
    /// The own LUTs that a field can have as its false colour, in the order in which they were given. They came in
    /// 1.9.0.
    #[serde(default)]
    pub luts: Vec<Lut>,
    /// Where each camera is in the picture with all cameras small, each as it comes: without a name, a frame,
    /// false colour and zoom. Nobody changes it. `None` without cameras. It came in 0.13.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previews: Option<Layout>,
    /// The outputs to screens, by the names of their connectors, for example `HDMI-1`. They came in 0.4.0.
    #[serde(default)]
    pub outputs: BTreeMap<String, Output>,
    /// The pictures that go out over NDI, by their ids. A part of the settings. They came in 0.7.0.
    #[serde(default)]
    pub ndi: BTreeMap<String, NdiOutput>,
    /// Which source is the stream, and whether it is live. Only when the settings say it. It came in 1.9.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<OnStream>,
    /// It came in 0.8.0.
    #[serde(default)]
    pub health: Health,
    /// The sources that have a button on the control screen in a browser, in their order. Empty, the cameras and
    /// the compositions have one. A part of the settings. It came in 0.9.0.
    #[serde(default)]
    pub buttons: Vec<SourceId>,
    /// Whether a code for measuring lies over the program. It is off after every start. It came in 0.12.0.
    #[serde(default)]
    pub measurement_code: bool,
    pub alerts: Vec<Alert>,
}

/// How the program is made since the start of vswitcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// The pictures of the program that were not made in their time, so that the one before stayed.
    pub missed: u64,
    /// Those of them in the first ten seconds, when all of it is only being set up. Left out when they are not
    /// counted apart.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub missed_at_start: Option<u64>,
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

impl CgPhase {
    /// Whether the layer is wanted. What fades in counts as on.
    pub fn is_on(self) -> bool {
        matches!(self, Self::On | Self::FadingIn)
    }
}

/// The camera and the page or the NDI source that are the highest in the scene `moderatori`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Moderatori {
    pub camera: SourceId,
    /// What lies over the camera, when it is switched on.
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

/// A picture that goes out over NDI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NdiOutput {
    /// Its name in the network, without the name of the computer.
    pub name: String,
    /// One of `program`, `preview`, `grading`, `cg`, `multiview`, `crew` and `shading`, or the id of a source.
    pub show: SourceId,
    pub on: bool,
    /// `lost` when it is on and does not go out. `off` also while nothing is known of it.
    pub signal: Signal,
    /// How many take it now.
    pub receivers: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    /// It was asked for. Whether it is really being written, says `file`.
    pub active: bool,
    /// When the file was begun (RFC 3339 with the offset of the box).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub since: Option<String>,
    /// The name of the file, only while it is being written.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file: Option<String>,
    /// So many pictures of the file are the one before once more, because the right one did not come in time. Left
    /// out when there are none.
    #[serde(skip_serializing_if = "is_none", default)]
    pub repeated: u64,
    /// Of a camera: it began with the recording of the program and ends with it. Left out when it is not so.
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub with_program: bool,
}

fn is_none(count: &u64) -> bool {
    *count == 0
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// The part of vswitcher that writes the recordings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Recorder {
    /// The rate of the program's recording in Mb/s. A part of the settings.
    pub program_mbps: u32,
    /// The rate of the recording of a camera in Mb/s. A part of the settings.
    pub camera_mbps: u32,
    /// The cameras that are recorded together with the program. A part of the settings.
    #[serde(default)]
    pub with_program: Vec<SourceId>,
    /// Not here while the recorder does not run.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub disk: Option<Disk>,
}

const GB: u64 = 1_000_000_000;

fn whole(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The disk of the recordings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    /// In whole GB (10^9 bytes).
    pub free_gb: u32,
    /// So much of what is there are old recordings that vswitcher deletes when there is too little room, in whole GB.
    /// Left out when there are none.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub may_go_gb: u32,
    /// For how long there is room, until the first of the files ends: of what is recorded now, or when nothing is, of
    /// what the next recording of the program begins with. Together with the room of what may go.
    pub minutes_left: u32,
}

impl Disk {
    /// So many bytes the recordings leave free, for the box itself.
    pub const KEPT: u64 = 2_000_000_000;
    /// The rate of the sound in a recording, which is not compressed, a little rounded up.
    pub const SOUND_MBPS: u32 = 3;

    /// So many hours of the program the cameras leave room for, when nobody says otherwise.
    pub const PROGRAM_HOURS: u32 = 3;
    /// So many minutes of the program they leave room for at least, however long it is recorded already: a service can
    /// take longer than anybody thought.
    const LAST_MINUTES: u32 = 180;

    /// Of a disk with so many bytes free, for files that have `mbps` together and leave `kept` bytes free.
    pub fn of(free: u64, mbps: u32, kept: u64) -> Self {
        Self {
            free_gb: whole(free / GB),
            may_go_gb: 0,
            minutes_left: whole(free.saturating_sub(kept) / Self::in_a_minute(mbps)),
        }
    }

    /// The same time, when only so many bytes of its room are `free` and the rest is of old recordings that may go.
    pub fn with_old(self, free: u64, may_go: u64) -> Self {
        Self {
            free_gb: whole(free / GB),
            may_go_gb: whole(may_go / GB),
            ..self
        }
    }

    /// For so many minutes of the program the cameras leave room, when it may take so many hours and is `recorded` for
    /// so long already.
    pub fn minutes_to_come(hours: u32, recorded: Duration) -> u32 {
        let all = hours.saturating_mul(60);
        let gone = u32::try_from(recorded.as_secs() / 60).unwrap_or(u32::MAX);
        all.saturating_sub(gone).max(all.min(Self::LAST_MINUTES))
    }

    /// So many bytes the recordings of cameras leave free: for the box, and for so many minutes of the program, which
    /// has `mbps` without its sound.
    pub fn kept_by_cameras(minutes: u32, mbps: u32) -> u64 {
        Self::KEPT + u64::from(minutes) * Self::in_a_minute(mbps + Self::SOUND_MBPS)
    }

    /// Of a disk with so many bytes free, for the program with `mbps` without its sound, and for `cameras` that have
    /// so many together with theirs. They leave room for so many `minutes` of the program, and what it takes of that
    /// they need not leave any more, except of its last hours.
    pub fn beside_the_program(free: u64, mbps: u32, cameras: u32, minutes: u32) -> Self {
        let kept = |minutes| Self::kept_by_cameras(minutes, mbps);
        let before_the_last = Self::of(free, cameras, kept(minutes));
        let last = kept(minutes.min(Self::LAST_MINUTES));
        let in_the_last = Self::of(free, mbps + Self::SOUND_MBPS + cameras, last);
        // The shorter one is right: the first forgets that some hours of room stay at the end, and the second that more
        // has to stay before that.
        Self {
            minutes_left: before_the_last.minutes_left.min(in_the_last.minutes_left),
            ..before_the_last
        }
    }

    /// In bytes.
    fn in_a_minute(mbps: u32) -> u64 {
        u64::from(mbps.max(1)) * 125_000 * 60
    }
}

/// The sound of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Sound {
    /// `off` when this vswitcher takes no sound.
    pub signal: Signal,
    /// How much later than it comes the sound belongs to the picture, in ms. A part of the settings.
    pub delay_ms: i32,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            signal: Signal::Off,
            delay_ms: 0,
        }
    }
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
    /// How large a page is drawn or the picture of a camera is made, in percent.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub zoom: Option<u32>,
    /// Whether the camera under an NDI source is seen where its picture covers nothing.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub transparent: Option<bool>,
    /// How many times a page was asked to be loaded again since vswitcher started.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reloads: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Camera,
    /// It has no picture of its own, only a scene, for example Moderatori.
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

/// How the pictures of a camera come. It is asked for apart from the state, because it changes all the time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reception {
    pub camera: SourceId,
    pub way: Way,
    /// Of JPEG XS, where the box waits for it, for example `0.0.0.0:7001`. Of NDI the name of the source or a
    /// part of it.
    pub address: String,
    pub signal: Signal,
    /// Since the start of vswitcher, as the numbers below: the pictures that came and were read.
    pub received: u64,
    /// Those of them that came with a part missing. Not here for NDI, which does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damaged: Option<u64>,
    /// The pictures that never came or could not be read. The camera may have left some of them out itself. Not here
    /// for NDI either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<u64>,
    /// Those of the lost ones that the camera left out itself, so that nothing happened to them on the way. Not here
    /// when it does not say that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<u64>,
    /// Whether the box of the camera gets a picture from it. Without one it sends black. Not here when the box does
    /// not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_signal: Option<bool>,
    /// The slots of the program with a new picture.
    pub shown: u64,
    /// The slots without one, so that the last picture stayed.
    pub repeated: u64,
    /// The pictures that came and were never shown: too late, or another one took their place, or vswitcher did not
    /// manage to read them.
    pub dropped: u64,
    /// Those of them that are no fault: a slot has room for one picture, and the camera sends more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surplus: Option<u64>,
    /// The pictures whose time was far from the clock of the box.
    pub off_clock: u64,
    /// How long after it was captured a picture is mixed, in ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    /// What was asked again. Not here for NDI, which does not say it.
    #[serde(flatten)]
    pub resends: Option<Resends>,
}

/// The parts of the pictures that did not come, and the camera was asked for them again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Resends {
    /// How long a picture waits for what is missing, in ms. With 0 nothing is asked again.
    pub resend_hold_ms: u32,
    /// Since the start of vswitcher, as the numbers below: the packets that were asked for again.
    pub asked: u64,
    /// The slices of a picture of which nothing came, so that nobody knows how many packets they were.
    pub asked_slices: u64,
    /// The packets that came after they were asked for, and in time.
    pub recovered: u64,
    /// The slices that were not whole in time although they were asked for.
    pub too_late: u64,
}

/// The sound of the program with what is counted of it. That is not in the state, because it changes all the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CountedSound {
    #[serde(flatten)]
    pub sound: Sound,
    /// Left out when nobody counts: the recorder does not run, or it takes no sound.
    #[serde(flatten)]
    pub counts: Option<SoundCounts>,
}

/// What came of the sound of the program and what did not, since the recorder started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SoundCounts {
    /// The packets that came.
    pub packets: u64,
    /// The samples, 48,000 for a second, that were not there when they had to be heard: they never came, or too
    /// late. From the first sound on also all the time in which nothing comes.
    pub lost: u64,
    /// The breaks between the packets, and how often the Dante device of the recorder went away while it had sound.
    pub gaps: u64,
    /// How often the sound did not go on where it ended: vswitcher took it from the device too late, a clock was set,
    /// or the latency of the device was.
    pub underruns: u64,
}

/// How a camera sends its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    JpegXs,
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
    /// Why, when it is about a recording and known.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<TroubleReason>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlertCode {
    SourceLost,
    SourceLate,
    /// A part of the stored settings could not be used. It ends when they are set again.
    SettingsIncomplete,
    /// What was changed does not get to the disk, and a restart would bring the old settings back. It is tried again
    /// until the newest ones are there.
    NotStored,
    /// The graphics card does not work and the processor makes the pictures.
    CardFailed,
    /// Nobody takes the program: the one it goes to does not answer, or it does not leave vswitcher.
    ProgramUnheard,
    /// A recording was asked for and is not being written: of the camera in `source`, or of the program.
    NotRecording,
    /// The end of a recording that was stopped is not in its file: of the camera in `source`, or of the program.
    /// Told until it is there, or for a minute when it is lost.
    RecordingCut,
    /// There is room for less than an hour of what is being recorded. Never while nothing is.
    DiskLow,
    /// The old recordings that should make room cannot be deleted, or nothing got free when they were, or nobody could
    /// say for a minute what is there.
    OldRecordingsStay,
    /// The sound of the program does not come.
    SoundLost,
    /// An NDI output is on and does not go out.
    NdiLost,
    /// A code for measuring lies over the program.
    MeasurementCode,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}
