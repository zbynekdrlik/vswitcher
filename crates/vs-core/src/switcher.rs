use std::collections::BTreeMap;

use jiff::ZonedDateTime;
use serde_json::{Map, Value};
use vs_api::*;

use crate::address;
use crate::cg::Layer;
use crate::layouts::{self, LayoutError};
use crate::looks::{CG, Look, Over};
use crate::store::Stored;

/// The id that means the program picture itself.
const PROGRAM: &str = "program";
const MAX_NAME: usize = 64;

/// A source vswitcher knows from its start.
#[derive(Clone, Debug)]
pub struct SourceDef {
    pub id: SourceId,
    pub name: String,
    pub kind: SourceKind,
    /// Of a page or an NDI source. Empty, it is not used.
    pub address: String,
    /// How large a page is drawn, in percent.
    pub zoom: u32,
}

impl SourceDef {
    pub fn new(id: &str, name: &str, kind: SourceKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            address: String::new(),
            zoom: 100,
        }
    }

    fn is_page(&self) -> bool {
        self.kind == SourceKind::Page
    }

    /// Whether it comes from an address that can be set.
    fn has_address(&self) -> bool {
        matches!(self.kind, SourceKind::Page | SourceKind::Ndi)
    }
}

/// What vswitcher starts with.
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
    /// The page or the NDI source over that camera.
    pub moderatori_over: SourceId,
    pub grading: SourceId,
    /// The outputs to screens by their connectors, and what they show at the first start.
    pub outputs: BTreeMap<String, Show>,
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
    /// For one who only pretends. The real pages see it in the state, as another number of `reloads`.
    ReloadPage(SourceId),
    /// The settings, a layout or an output changed and belong on disk.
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
    #[error("vswitcher has no such {0}")]
    NotFound(&'static str),
    #[error("{0}")]
    BadValue(String),
}

impl From<CommandError> for Failed {
    fn from(e: CommandError) -> Self {
        let code = match e {
            CommandError::UnknownSource(_) => ErrorCode::UnknownSource,
            CommandError::WrongKind { .. } => ErrorCode::WrongKind,
            CommandError::TransitionActive => ErrorCode::TransitionActive,
            CommandError::NotFound(_) => ErrorCode::NotFound,
            CommandError::BadValue(_) => ErrorCode::BadRequest,
        };
        Failed::new(code, e.to_string())
    }
}

/// What the program picture of a frame is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnAir {
    pub program: Look,
    pub fade: Option<Fading>,
}

/// The source that is just leaving the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fading {
    pub from: Look,
    /// Frames since the start of the fade, out of all its `frames`.
    pub passed: u64,
    pub frames: u64,
}

#[derive(Clone, Debug)]
struct Fade {
    from: SourceId,
    start: u64,
    end: u64,
}

#[derive(Clone, Debug)]
struct Entry {
    def: SourceDef,
    signal: Signal,
    /// How many times it was asked to be loaded again.
    reloads: u32,
}

impl Entry {
    /// What is not used has no signal, whatever came before.
    fn signal(&self) -> Signal {
        match self.def.has_address() && self.def.address.is_empty() {
            true => Signal::Off,
            false => self.signal,
        }
    }
}

/// The switcher: what is in program and preview, which layers lie over it, who is seen.
pub struct Switcher {
    box_name: String,
    version: String,
    rate: u32,
    sources: Vec<Entry>,
    program: SourceId,
    preview: SourceId,
    kind: TransitionKind,
    /// The length of the last fade. None before the first.
    duration_ms: Option<u32>,
    fade: Option<Fade>,
    cg: BTreeMap<CgLayer, Layer>,
    moderatori: Moderatori,
    grading: SourceId,
    crew: Crew,
    recording: Recording,
    /// The start of the name of the last recording, and how many recordings have it.
    last_recording: (String, u32),
    fade_ms: u32,
    cg_fade_ms: u32,
    views: BTreeMap<ViewId, Layout>,
    outputs: BTreeMap<String, Show>,
    /// A part of the stored settings could not be used and nobody has set them again yet.
    settings_incomplete: bool,
    /// The graphics card does not work and the processor makes the pictures.
    card_failed: bool,
    /// Nobody takes the program.
    program_unheard: bool,
    frame: u64,
    rev: u64,
    /// The state as the clients know it.
    known: Map<String, Value>,
}

impl Switcher {
    pub fn new(setup: Setup) -> Result<Self, CommandError> {
        let mut switcher = Self {
            box_name: setup.box_name,
            version: setup.version,
            rate: setup.rate,
            sources: setup
                .sources
                .into_iter()
                .map(|def| Entry {
                    def,
                    signal: Signal::Off,
                    reloads: 0,
                })
                .collect(),
            program: setup.program,
            preview: setup.preview,
            kind: TransitionKind::Cut,
            duration_ms: None,
            fade: None,
            cg: CgLayer::ALL.map(|l| (l, Layer::off())).into(),
            moderatori: Moderatori {
                camera: setup.moderatori,
                over: Some(setup.moderatori_over),
            },
            grading: setup.grading,
            crew: Crew { cam4: false },
            recording: Recording::default(),
            last_recording: Default::default(),
            fade_ms: 500,
            cg_fade_ms: 500,
            views: layouts::defaults(),
            outputs: setup.outputs,
            settings_incomplete: false,
            card_failed: false,
            program_unheard: false,
            frame: 0,
            rev: 0,
            known: Map::new(),
        };
        switcher.find(&switcher.program)?;
        switcher.find(&switcher.preview)?;
        switcher.camera(&switcher.moderatori.camera)?;
        if let Some(over) = &switcher.moderatori.over {
            switcher.check_over(over)?;
        }
        for (_, id) in CG {
            switcher.check_over(&id.into())?;
        }
        switcher.check_grading(&switcher.grading)?;
        for layout in switcher.views.values() {
            switcher.check_layout(layout)?;
        }
        switcher.known = parts(&switcher.state());
        Ok(switcher)
    }

    /// Takes over what was stored before the last stop. What does not fit any more, for example the
    /// name of a source that is gone, is left out and returned: a vswitcher must start.
    pub fn restore(&mut self, stored: Stored) -> Vec<CommandError> {
        let mut left_out = Vec::new();
        let Settings {
            fade_ms,
            cg_fade_ms,
            names,
            addresses,
            moderatori_over,
        } = stored.settings;
        match check_fade(fade_ms) {
            Ok(()) => self.fade_ms = fade_ms,
            Err(e) => left_out.push(e),
        }
        match check_fade(cg_fade_ms) {
            Ok(()) => self.cg_fade_ms = cg_fade_ms,
            Err(e) => left_out.push(e),
        }
        for name in names {
            match self.check_name(&name) {
                Ok(()) => self.rename(name),
                Err(e) => left_out.push(e),
            }
        }
        for address in addresses {
            match self.check_address(&address) {
                Ok(()) => self.move_source(address),
                Err(e) => left_out.push(e),
            }
        }
        if let Some(over) = moderatori_over {
            match self.check_over(&over) {
                Ok(_) => self.moderatori.over = Some(over),
                Err(e) => left_out.push(e),
            }
        }
        for (view, layout) in stored.views {
            match self.check_view(view, &layout) {
                Ok(()) => drop(self.views.insert(view, layout)),
                Err(e) => left_out.push(e),
            }
        }
        for (name, show) in stored.outputs {
            // Nobody misses an output that this start does not have.
            if let Some(shown) = self.outputs.get_mut(&name)
                && show != Show::Unknown
            {
                *shown = show;
            }
        }
        if left_out.is_empty() {
            self.commit();
        } else {
            self.settings_lost();
        }
        left_out
    }

    /// Tells the operator that a part of the stored settings could not be used.
    pub fn settings_lost(&mut self) {
        self.settings_incomplete = true;
        self.commit();
    }

    pub fn stored(&self) -> Stored {
        Stored {
            settings: self.settings(),
            views: self.views.clone(),
            outputs: self.outputs.clone(),
        }
    }

    /// What the program shows in the current frame.
    pub fn on_air(&self) -> OnAir {
        OnAir {
            program: self.with_cg(&self.program),
            fade: self.fade.as_ref().map(|fade| Fading {
                from: self.with_cg(&fade.from),
                passed: self.frame - fade.start,
                frames: fade.end - fade.start,
            }),
        }
    }

    /// The number of the state.
    pub fn rev(&self) -> u64 {
        self.rev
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
                duration_ms: self.duration_ms.unwrap_or(self.fade_ms),
                from: self.fade.as_ref().map(|f| f.from.clone()),
            },
            fades: Fades {
                sources_ms: self.fade_ms,
                cg_ms: self.cg_fade_ms,
            },
            tally: self.tally(),
            cg: self
                .cg
                .iter()
                .map(|(id, layer)| {
                    let state = CgState {
                        state: layer.phase(self.frame),
                        fade_ms: layer.fade_ms.unwrap_or(self.cg_fade_ms),
                    };
                    (*id, state)
                })
                .collect(),
            moderatori: self.moderatori.clone(),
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
                    address: (!s.def.address.is_empty()).then(|| s.def.address.clone()),
                    zoom: s.def.is_page().then_some(s.def.zoom),
                    reloads: s.def.is_page().then_some(s.reloads),
                })
                .collect(),
            views: self.views.clone(),
            outputs: self
                .outputs
                .iter()
                .map(|(name, show)| (name.clone(), Output { show: *show }))
                .collect(),
            alerts: self.alerts(),
        }
    }

    /// Moves to a frame of the grid. A fade that has reached its end stops here.
    pub fn step(&mut self, frame: u64) -> Option<Change> {
        // Between two commands only a fade changes the state, so an idle vswitcher costs nothing.
        let moves =
            |l: &Layer| matches!(l.phase(self.frame), CgPhase::FadingIn | CgPhase::FadingOut);
        let moving = self.fade.is_some() || self.cg.values().any(moves);
        self.move_to(frame);
        if moving { self.commit() } else { None }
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
                    TransitionKind::Unknown => return Err(unknown_transition()),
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
                    TransitionKind::Unknown => return Err(unknown_transition()),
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
                let layer = self.cg.get_mut(&a.layer);
                let layer = layer.ok_or(CommandError::NotFound("layer of CG"))?;
                let on = a.on.resolve(layer.is_on());
                // Asked for the same again, only a length that was said changes the fade.
                if on != layer.is_on() || a.fade_ms.is_some() {
                    layer.switch(on, self.frame, frames, ms);
                }
                if on {
                    let source = CG.iter().find(|(layer, _)| *layer == a.layer);
                    on_air = source.map(|(_, id)| SourceId::from(*id));
                }
            }
            Command::Moderatori(a) => {
                self.camera(&a.camera)?;
                self.moderatori.camera = a.camera;
                if self.find(&self.program)?.def.kind == SourceKind::Composition {
                    on_air = Some(self.program.clone());
                }
            }
            Command::Grading(a) => {
                self.check_grading(&a.source)?;
                self.grading = a.source;
            }
            Command::Crew(a) => self.crew = Crew { cam4: a.cam4 },
            Command::Recording(a) => effects.extend(self.record(a.active, now)),
            Command::Output(a) => {
                let shown = self.outputs.get_mut(&a.output);
                let shown = shown.ok_or(CommandError::NotFound("output"))?;
                if a.show == Show::Unknown {
                    let text = "an output shows the program or the multiview";
                    return Err(CommandError::BadValue(text.into()));
                }
                *shown = a.show;
                effects.push(Effect::Store);
            }
            Command::Reload(a) => {
                let page = self.entry(&a.source)?;
                if page.def.kind != SourceKind::Page {
                    return Err(CommandError::WrongKind {
                        source_id: a.source,
                        wanted: "a page",
                    });
                }
                page.reloads += 1;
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
            addresses: self
                .sources
                .iter()
                .filter(|s| s.def.has_address())
                .map(|s| SourceAddress {
                    id: s.def.id.clone(),
                    address: s.def.address.clone(),
                    zoom: s.def.is_page().then_some(s.def.zoom),
                })
                .collect(),
            moderatori_over: self.moderatori.over.clone(),
        }
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<Applied, CommandError> {
        check_fade(settings.fade_ms)?;
        check_fade(settings.cg_fade_ms)?;
        for name in &settings.names {
            self.check_name(name)?;
        }
        for address in &settings.addresses {
            self.check_address(address)?;
        }
        if let Some(over) = &settings.moderatori_over {
            self.check_over(over)?;
        }
        self.fade_ms = settings.fade_ms;
        self.cg_fade_ms = settings.cg_fade_ms;
        for name in settings.names {
            self.rename(name);
        }
        for address in settings.addresses {
            self.move_source(address);
        }
        if settings.moderatori_over.is_some() {
            self.moderatori.over = settings.moderatori_over;
        }
        self.settings_incomplete = false;
        Ok(self.applied(None, vec![Effect::Store]))
    }

    pub fn set_view(&mut self, view: ViewId, layout: Layout) -> Result<Applied, CommandError> {
        self.check_view(view, &layout)?;
        self.views.insert(view, layout);
        self.settings_incomplete = false;
        Ok(self.applied(None, vec![Effect::Store]))
    }

    /// The receiver of a source says how its pictures come.
    pub fn set_signal(
        &mut self,
        source: &SourceId,
        signal: Signal,
    ) -> Result<Option<Change>, CommandError> {
        let entry = self.entry(source)?;
        if entry.def.kind == SourceKind::Composition {
            return Err(CommandError::WrongKind {
                source_id: source.clone(),
                wanted: "a source with a picture of its own",
            });
        }
        // This comes for every source in every frame, and comparing the whole state is not free.
        if entry.signal == signal {
            return Ok(None);
        }
        entry.signal = signal;
        Ok(self.commit())
    }

    /// The one who makes the pictures says whether the graphics card works.
    pub fn set_card_failed(&mut self, failed: bool) -> Option<Change> {
        if self.card_failed == failed {
            return None;
        }
        self.card_failed = failed;
        self.commit()
    }

    /// The one who sends the program says whether anybody takes it.
    pub fn set_program_unheard(&mut self, unheard: bool) -> Option<Change> {
        if self.program_unheard == unheard {
            return None;
        }
        self.program_unheard = unheard;
        self.commit()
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
        self.duration_ms = fade_ms;
        self.fade = Some(Fade {
            from,
            start: self.frame,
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
        let start = now.clock.strftime("%Y-%m-%d_%H-%M-%S").to_string();
        let count = match &self.last_recording {
            (last, count) if *last == start => count + 1,
            _ => 1,
        };
        let file = match count {
            1 => format!("{start}.mkv"),
            _ => format!("{start}_{count}.mkv"),
        };
        self.last_recording = (start, count);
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

    fn entry(&mut self, id: &SourceId) -> Result<&mut Entry, CommandError> {
        self.sources
            .iter_mut()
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

    /// Only what has an address can lie over a camera. Gives its kind.
    fn check_over(&self, id: &SourceId) -> Result<SourceKind, CommandError> {
        let entry = self.find(id)?;
        if !entry.def.has_address() {
            return Err(CommandError::WrongKind {
                source_id: id.clone(),
                wanted: "a page or an NDI source",
            });
        }
        Ok(entry.def.kind)
    }

    fn check_address(
        &self,
        SourceAddress { id, address, zoom }: &SourceAddress,
    ) -> Result<(), CommandError> {
        let kind = self.check_over(id)?;
        address::check(kind, address)
            .map_err(|why| CommandError::BadValue(format!("the address of '{id}' {why}")))?;
        zoom.map_or(Ok(()), |zoom| address::check_zoom(kind, zoom))
            .map_err(|why| CommandError::BadValue(format!("'{id}' {why}")))
    }

    fn check_layout(&self, layout: &Layout) -> Result<(), CommandError> {
        layouts::check(layout, |id| self.find(id).is_ok()).map_err(|e| match e {
            LayoutError::Wrong(text) => CommandError::BadValue(text),
            LayoutError::UnknownSource(id) => CommandError::UnknownSource(id),
        })
    }

    fn check_view(&self, view: ViewId, layout: &Layout) -> Result<(), CommandError> {
        if !self.views.contains_key(&view) {
            return Err(CommandError::NotFound("layout"));
        }
        self.check_layout(layout)
    }

    fn check_name(&self, SourceName { id, name }: &SourceName) -> Result<(), CommandError> {
        self.find(id)?;
        if name.trim().is_empty() {
            return Err(CommandError::BadValue(format!("'{id}' has no name")));
        }
        if name.chars().count() > MAX_NAME {
            let text = format!("the name of '{id}' is longer than {MAX_NAME}");
            return Err(CommandError::BadValue(text));
        }
        Ok(())
    }

    fn rename(&mut self, SourceName { id, name }: SourceName) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.name = name;
        }
    }

    fn move_source(&mut self, SourceAddress { id, address, zoom }: SourceAddress) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.address = address;
            s.def.zoom = zoom.unwrap_or(s.def.zoom);
        }
    }

    fn look(&self, id: &SourceId) -> Look {
        let kind = self.find(id).map_or(SourceKind::Unknown, |s| s.def.kind);
        Look::new(id, kind, &self.moderatori)
    }

    /// What a source looks like in the program. CG lies over all of it, but never over Moderatori, which
    /// has a layer of its own.
    fn with_cg(&self, id: &SourceId) -> Look {
        let mut look = self.look(id);
        if self
            .find(id)
            .is_ok_and(|s| s.def.kind == SourceKind::Composition)
        {
            return look;
        }
        for (layer, source) in CG {
            let level = self.cg.get(&layer).map_or(0, |l| l.share(self.frame));
            if level > 0 {
                look.over.push(Over {
                    source: source.into(),
                    level,
                });
            }
        }
        look
    }

    /// The camera a source shows: itself, or the one inside Moderatori.
    fn camera_in(&self, id: &SourceId) -> Option<SourceId> {
        self.look(id).camera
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
            return entry.signal();
        }
        self.find(&self.moderatori.camera)
            .map_or(Signal::Off, |c| c.signal)
    }

    fn alerts(&self) -> Vec<Alert> {
        let settings = self.settings_incomplete.then(|| Alert {
            code: AlertCode::SettingsIncomplete,
            source: None,
            text: "Časť uložených nastavení sa nedala použiť, skontroluj ich".into(),
        });
        let card = self.card_failed.then(|| Alert {
            code: AlertCode::CardFailed,
            source: None,
            text: "Grafická karta nefunguje, obraz robí procesor".into(),
        });
        let unheard = self.program_unheard.then(|| Alert {
            code: AlertCode::ProgramUnheard,
            source: None,
            text: "Program nikto neprijíma".into(),
        });
        let sources = self.sources.iter().filter_map(|s| {
            let (code, text) = match s.signal() {
                Signal::Lost => (AlertCode::SourceLost, "nemá obraz"),
                // A camera may be left at home, but what has an address is wanted.
                Signal::Off if !s.def.address.is_empty() => (AlertCode::SourceLost, "nemá obraz"),
                Signal::Late => (AlertCode::SourceLate, "mešká"),
                Signal::Ok | Signal::Off | Signal::Unknown => return None,
            };
            Some(Alert {
                code,
                source: Some(s.def.id.clone()),
                text: format!("{} {text}", s.def.name),
            })
        });
        let ours = [unheard, card, settings].into_iter().flatten();
        ours.chain(sources).collect()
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

fn unknown_transition() -> CommandError {
    CommandError::BadValue("the kind of the change is not cut or fade".into())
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
