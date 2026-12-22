use std::collections::BTreeMap;

use jiff::ZonedDateTime;
use serde_json::{Map, Value};
use vs_api::*;

use crate::cg::Layer;
use crate::layouts::{self, LayoutError};
use crate::store::Stored;

/// The id that means the program picture itself.
const PROGRAM: &str = "program";

/// A source the mixer knows from its start.
#[derive(Clone, Debug)]
pub struct SourceDef {
    pub id: SourceId,
    pub name: String,
    pub kind: SourceKind,
}

impl SourceDef {
    pub fn new(id: &str, name: &str, kind: SourceKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
        }
    }
}

/// What the mixer starts with.
#[derive(Clone, Debug)]
pub struct Setup {
    pub box_name: String,
    pub version: String,
    /// Frames per second of the grid.
    pub rate: u32,
    pub sources: Vec<SourceDef>,
    pub program: SourceId,
    pub preview: SourceId,
    /// The camera in Moderatori.
    pub moderatori: SourceId,
    pub grading: SourceId,
}

/// The moment of a command: the frame of the grid, and the clock on the wall for names of files.
#[derive(Clone, Debug)]
pub struct Now {
    pub frame: u64,
    pub clock: ZonedDateTime,
}

/// What somebody else has to do after a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    StartRecording {
        file: String,
    },
    StopRecording,
    ReloadPage(SourceId),
    /// The settings or a layout changed and belong on disk.
    Store,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub done: Done,
    pub change: Option<Change>,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("no source '{0}'")]
    UnknownSource(SourceId),
    #[error("'{source_id}' is not {wanted}")]
    WrongKind {
        source_id: SourceId,
        wanted: &'static str,
    },
    #[error("a fade is running; a cut ends it")]
    TransitionActive,
    #[error("{0}")]
    BadValue(String),
}

impl From<CommandError> for Failed {
    fn from(e: CommandError) -> Self {
        let code = match e {
            CommandError::UnknownSource(_) => ErrorCode::UnknownSource,
            CommandError::WrongKind { .. } => ErrorCode::WrongKind,
            CommandError::TransitionActive => ErrorCode::TransitionActive,
            CommandError::BadValue(_) => ErrorCode::BadRequest,
        };
        Failed::new(code, e.to_string())
    }
}

#[derive(Clone, Debug)]
struct Fade {
    from: SourceId,
    end: u64,
}

#[derive(Clone, Debug)]
struct Entry {
    def: SourceDef,
    signal: Signal,
}

/// The mixer: what is in program and preview, which layers lie over it, who is seen.
pub struct Mixer {
    box_name: String,
    version: String,
    rate: u32,
    sources: Vec<Entry>,
    program: SourceId,
    preview: SourceId,
    kind: TransitionKind,
    duration_ms: u32,
    fade: Option<Fade>,
    cg: BTreeMap<CgLayer, Layer>,
    moderatori: SourceId,
    grading: SourceId,
    crew: Crew,
    recording: Recording,
    fade_ms: u32,
    cg_fade_ms: u32,
    views: BTreeMap<ViewId, Layout>,
    frame: u64,
    rev: u64,
    /// The state as the clients know it.
    known: Map<String, Value>,
}

impl Mixer {
    pub fn new(setup: Setup) -> Result<Self, CommandError> {
        let mut mixer = Self {
            box_name: setup.box_name,
            version: setup.version,
            rate: setup.rate,
            sources: setup
                .sources
                .into_iter()
                .map(|def| Entry {
                    def,
                    signal: Signal::Off,
                })
                .collect(),
            program: setup.program,
            preview: setup.preview,
            kind: TransitionKind::Cut,
            duration_ms: 500,
            fade: None,
            cg: CgLayer::ALL.map(|l| (l, Layer::off())).into(),
            moderatori: setup.moderatori,
            grading: setup.grading,
            crew: Crew { cam4: false },
            recording: Recording::default(),
            fade_ms: 500,
            cg_fade_ms: 500,
            views: layouts::defaults(),
            frame: 0,
            rev: 0,
            known: Map::new(),
        };
        mixer.find(&mixer.program)?;
        mixer.find(&mixer.preview)?;
        mixer.camera(&mixer.moderatori)?;
        mixer.check_grading(&mixer.grading)?;
        for layout in mixer.views.values() {
            mixer.check_layout(layout)?;
        }
        mixer.known = parts(&mixer.state());
        Ok(mixer)
    }

    /// Takes over what was stored before the last stop.
    pub fn restore(&mut self, stored: Stored) -> Result<(), CommandError> {
        for layout in stored.views.values() {
            self.check_layout(layout)?;
        }
        self.check_settings(&stored.settings)?;
        self.use_settings(stored.settings);
        self.views.extend(stored.views);
        self.commit();
        Ok(())
    }

    pub fn stored(&self) -> Stored {
        Stored {
            settings: self.settings(),
            views: self.views.clone(),
        }
    }

    pub fn state(&self) -> State {
        State {
            api: API_VERSION,
            version: self.version.clone(),
            box_name: self.box_name.clone(),
            rev: self.rev,
            program: self.program.clone(),
            preview: self.preview.clone(),
            transition: Transition {
                active: self.fade.is_some(),
                kind: self.kind,
                duration_ms: self.duration_ms,
                from: self.fade.as_ref().map(|f| f.from.clone()),
            },
            tally: self.tally(),
            cg: self
                .cg
                .iter()
                .map(|(id, layer)| {
                    let state = CgState {
                        state: layer.phase(self.frame),
                        fade_ms: self.cg_fade_ms,
                    };
                    (*id, state)
                })
                .collect(),
            moderatori: Moderatori {
                camera: self.moderatori.clone(),
            },
            grading: Grading {
                source: self.grading.clone(),
            },
            crew: self.crew,
            recording: self.recording.clone(),
            sources: self
                .sources
                .iter()
                .map(|s| Source {
                    id: s.def.id.clone(),
                    name: s.def.name.clone(),
                    kind: s.def.kind,
                    signal: self.signal(s),
                })
                .collect(),
            views: self.views.clone(),
            alerts: self.alerts(),
        }
    }

    /// Moves to a frame of the grid. A fade that has reached its end stops here.
    pub fn step(&mut self, frame: u64) -> Option<Change> {
        self.move_to(frame);
        self.commit()
    }

    pub fn apply(&mut self, command: Command, now: &Now) -> Result<Applied, CommandError> {
        self.move_to(now.frame);
        let mut effects = Vec::new();
        let mut on_air = None;
        match command {
            Command::Preview(a) => {
                self.find(&a.source)?;
                self.preview = a.source;
            }
            Command::Take(a) => {
                match a.kind {
                    TransitionKind::Cut if self.fade.is_some() => self.fade = None,
                    TransitionKind::Cut => self.change_to(self.preview.clone(), None),
                    TransitionKind::Fade => {
                        let ms = self.fade_length(a.duration_ms)?;
                        self.change_to(self.preview.clone(), Some(ms));
                    }
                }
                on_air = Some(self.program.clone());
            }
            Command::Program(a) => {
                self.find(&a.source)?;
                match a.kind {
                    TransitionKind::Cut => {
                        self.fade = None;
                        self.change_to(a.source, None);
                    }
                    TransitionKind::Fade => {
                        let ms = self.fade_length(a.duration_ms)?;
                        self.change_to(a.source, Some(ms));
                    }
                }
                on_air = Some(self.program.clone());
            }
            Command::Cg(a) => {
                let ms = a.fade_ms.unwrap_or(self.cg_fade_ms);
                check_fade(ms)?;
                let frames = self.frames(ms);
                let frame = self.frame;
                if let Some(layer) = self.cg.get_mut(&a.layer) {
                    layer.switch(a.on.resolve(layer.is_on()), frame, frames);
                }
            }
            Command::Moderatori(a) => {
                self.camera(&a.camera)?;
                self.moderatori = a.camera;
            }
            Command::Grading(a) => {
                self.check_grading(&a.source)?;
                self.grading = a.source;
            }
            Command::Crew(a) => self.crew = Crew { cam4: a.cam4 },
            Command::Recording(a) => effects.extend(self.record(a.active, now)),
            Command::Reload(a) => {
                if self.find(&a.source)?.def.kind != SourceKind::Page {
                    return Err(CommandError::WrongKind {
                        source_id: a.source,
                        wanted: "a page",
                    });
                }
                effects.push(Effect::ReloadPage(a.source));
            }
        }
        Ok(self.applied(on_air, effects))
    }

    pub fn settings(&self) -> Settings {
        Settings {
            fade_ms: self.fade_ms,
            cg_fade_ms: self.cg_fade_ms,
            names: self
                .sources
                .iter()
                .map(|s| SourceName {
                    id: s.def.id.clone(),
                    name: s.def.name.clone(),
                })
                .collect(),
        }
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<Applied, CommandError> {
        self.check_settings(&settings)?;
        self.use_settings(settings);
        Ok(self.applied(None, vec![Effect::Store]))
    }

    pub fn set_view(&mut self, view: ViewId, layout: Layout) -> Result<Applied, CommandError> {
        self.check_layout(&layout)?;
        self.views.insert(view, layout);
        Ok(self.applied(None, vec![Effect::Store]))
    }

    /// The receiver of a source says how its pictures come.
    pub fn set_signal(
        &mut self,
        source: &SourceId,
        signal: Signal,
    ) -> Result<Option<Change>, CommandError> {
        let entry = self
            .sources
            .iter_mut()
            .find(|s| s.def.id == *source)
            .ok_or_else(|| CommandError::UnknownSource(source.clone()))?;
        if entry.def.kind == SourceKind::Composition {
            return Err(CommandError::WrongKind {
                source_id: source.clone(),
                wanted: "a camera or a page",
            });
        }
        entry.signal = signal;
        Ok(self.commit())
    }

    fn move_to(&mut self, frame: u64) {
        self.frame = self.frame.max(frame);
        if self.fade.as_ref().is_some_and(|f| self.frame >= f.end) {
            self.fade = None;
        }
    }

    /// Program becomes `source` and the former program goes to preview. `fade_ms` is none for a cut.
    fn change_to(&mut self, source: SourceId, fade_ms: Option<u32>) {
        if source == self.program {
            return;
        }
        let from = std::mem::replace(&mut self.program, source);
        self.preview = from.clone();
        let frames = fade_ms.map_or(0, |ms| self.frames(ms));
        if frames == 0 {
            self.kind = TransitionKind::Cut;
            return;
        }
        self.kind = TransitionKind::Fade;
        self.duration_ms = fade_ms.unwrap_or_default();
        self.fade = Some(Fade {
            from,
            end: self.frame + frames,
        });
    }

    fn fade_length(&self, wanted: Option<u32>) -> Result<u32, CommandError> {
        if self.fade.is_some() {
            return Err(CommandError::TransitionActive);
        }
        let ms = wanted.unwrap_or(self.fade_ms);
        check_fade(ms)?;
        Ok(ms)
    }

    fn frames(&self, ms: u32) -> u64 {
        (u64::from(ms) * u64::from(self.rate) + 500) / 1000
    }

    fn record(&mut self, active: bool, now: &Now) -> Option<Effect> {
        if active == self.recording.active {
            return None;
        }
        if !active {
            self.recording = Recording::default();
            return Some(Effect::StopRecording);
        }
        let file = now.clock.strftime("%Y-%m-%d_%H-%M-%S.mkv").to_string();
        self.recording = Recording {
            active: true,
            since: Some(now.clock.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()),
            file: Some(file.clone()),
        };
        Some(Effect::StartRecording { file })
    }

    fn find(&self, id: &SourceId) -> Result<&Entry, CommandError> {
        self.sources
            .iter()
            .find(|s| s.def.id == *id)
            .ok_or_else(|| CommandError::UnknownSource(id.clone()))
    }

    fn camera(&self, id: &SourceId) -> Result<&Entry, CommandError> {
        let entry = self.find(id)?;
        if entry.def.kind != SourceKind::Camera {
            return Err(CommandError::WrongKind {
                source_id: id.clone(),
                wanted: "a camera",
            });
        }
        Ok(entry)
    }

    fn check_grading(&self, id: &SourceId) -> Result<(), CommandError> {
        if id.as_str() == PROGRAM {
            return Ok(());
        }
        self.camera(id).map(|_| ())
    }

    fn check_layout(&self, layout: &Layout) -> Result<(), CommandError> {
        layouts::check(layout, |id| self.find(id).is_ok()).map_err(|e| match e {
            LayoutError::Wrong(text) => CommandError::BadValue(text),
            LayoutError::UnknownSource(id) => CommandError::UnknownSource(id),
        })
    }

    fn check_settings(&self, settings: &Settings) -> Result<(), CommandError> {
        check_fade(settings.fade_ms)?;
        check_fade(settings.cg_fade_ms)?;
        for n in &settings.names {
            self.find(&n.id)?;
            if n.name.trim().is_empty() {
                return Err(CommandError::BadValue(format!("'{}' has no name", n.id)));
            }
        }
        Ok(())
    }

    fn use_settings(&mut self, settings: Settings) {
        self.fade_ms = settings.fade_ms;
        self.cg_fade_ms = settings.cg_fade_ms;
        for n in settings.names {
            if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == n.id) {
                s.def.name = n.name;
            }
        }
    }

    /// The camera a source shows: itself, or the one inside Moderatori.
    fn camera_in(&self, id: &SourceId) -> Option<SourceId> {
        match self.find(id).ok()?.def.kind {
            SourceKind::Camera => Some(id.clone()),
            SourceKind::Composition => Some(self.moderatori.clone()),
            SourceKind::Page => None,
        }
    }

    fn tally(&self) -> Tally {
        let mut program: Vec<SourceId> = self.camera_in(&self.program).into_iter().collect();
        if let Some(from) = self.fade.as_ref().and_then(|f| self.camera_in(&f.from))
            && !program.contains(&from)
        {
            program.push(from);
        }
        Tally {
            program,
            preview: self.camera_in(&self.preview).into_iter().collect(),
        }
    }

    fn signal(&self, entry: &Entry) -> Signal {
        if entry.def.kind != SourceKind::Composition {
            return entry.signal;
        }
        self.find(&self.moderatori)
            .map_or(Signal::Off, |c| c.signal)
    }

    fn alerts(&self) -> Vec<Alert> {
        self.sources
            .iter()
            .filter_map(|s| {
                let (code, text) = match s.signal {
                    Signal::Lost => (AlertCode::SourceLost, format!("{} nemá obraz", s.def.name)),
                    Signal::Late => (AlertCode::SourceLate, format!("{} mešká", s.def.name)),
                    Signal::Ok | Signal::Off => return None,
                };
                Some(Alert {
                    code,
                    source: Some(s.def.id.clone()),
                    text,
                })
            })
            .collect()
    }

    fn applied(&mut self, on_air: Option<SourceId>, effects: Vec<Effect>) -> Applied {
        let change = self.commit();
        let warning = on_air
            .and_then(|id| self.find(&id).ok())
            .map(|entry| self.signal(entry))
            .filter(|signal| matches!(signal, Signal::Lost | Signal::Off))
            .map(|_| Warning::NoSignal);
        Applied {
            done: Done {
                ok: true,
                rev: self.rev,
                warning,
            },
            change,
            effects,
        }
    }

    /// Compares the state with the one the clients know and numbers the difference.
    fn commit(&mut self) -> Option<Change> {
        let new = parts(&self.state());
        let set: Map<String, Value> = new
            .iter()
            .filter(|(key, value)| self.known.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if set.is_empty() {
            return None;
        }
        self.known = new;
        self.rev += 1;
        Some(Change { rev: self.rev, set })
    }
}

fn check_fade(ms: u32) -> Result<(), CommandError> {
    if ms > MAX_FADE_MS {
        return Err(CommandError::BadValue(format!(
            "a fade of {ms} ms is longer than {MAX_FADE_MS} ms"
        )));
    }
    Ok(())
}

/// The top-level parts of the state without its number.
fn parts(state: &State) -> Map<String, Value> {
    match serde_json::to_value(state) {
        Ok(Value::Object(mut map)) => {
            map.remove("rev");
            map
        }
        // `State` is a struct of plain data with string keys, which always becomes an object.
        other => unreachable!("the state is not a JSON object: {other:?}"),
    }
}
