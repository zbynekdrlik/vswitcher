use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value};
use vs_api::*;

use crate::LutTables;
use crate::aside::PutAside;
use crate::cg::Layer;
use crate::layouts;
use crate::ndi::Outputs;
use crate::outcome::{Applied, CommandError, Effect};
use crate::recordings::{PROGRAM, Recordings};
use crate::scenes::{Scenes, usual};
use crate::setup::Setup;
use crate::stream::Stream;

mod luts;
mod scenes;
mod settings;
mod sources;
mod state;

pub(crate) use luts::{fields, without_lost};
use sources::Entry;

#[derive(Clone, Debug)]
struct Fade {
    from: SourceId,
    start: u64,
    end: u64,
}

/// The switcher: what is in program and preview, which layers lie over it, who is seen.
#[derive(Clone)]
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
    /// The sources of CG, from below.
    cg: Vec<(SourceId, Layer)>,
    /// Those that people can change, without CG.
    scenes: Scenes,
    /// The camera that was in Moderatori last.
    moderatori: SourceId,
    grading: SourceId,
    crew: Crew,
    recordings: Recordings,
    /// How loud the program is, and the frame in which it was told. It is no part of the state: it changes many times
    /// a second.
    level: Option<(Level, u64)>,
    fade_ms: u32,
    cg_fade_ms: u32,
    /// The rates of the recordings.
    program_mbps: u32,
    camera_mbps: u32,
    /// The cameras that are recorded together with the program.
    record_with_program: Vec<SourceId>,
    sound_delay_ms: i32,
    /// The sources with a button in a browser.
    buttons: Vec<SourceId>,
    views: BTreeMap<ViewId, Layout>,
    /// The own LUTs, in the order in which they were given, and the colours of each.
    luts: Vec<Lut>,
    lut_tables: Arc<LutTables>,
    /// The fields for which their grids have no place now.
    aside: Vec<PutAside>,
    outputs: BTreeMap<String, Show>,
    ndi: Outputs,
    stream: Stream,
    /// A part of the stored settings could not be used and nobody has set them again yet.
    settings_incomplete: bool,
    /// What was changed does not get to the disk.
    not_stored: bool,
    measurement_code: bool,
    /// The graphics card does not work and the processor makes the pictures.
    card_failed: bool,
    /// Nobody takes the program.
    program_unheard: bool,
    health: Health,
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
            sources: setup.sources.into_iter().map(Entry::new).collect(),
            program: setup.program,
            preview: setup.preview,
            kind: TransitionKind::Cut,
            duration_ms: None,
            fade: None,
            cg: Vec::new(),
            scenes: Scenes::new(),
            moderatori: setup.moderatori,
            grading: setup.grading,
            crew: Crew { cam4: false },
            recordings: Recordings::new(setup.rate),
            level: None,
            fade_ms: 500,
            cg_fade_ms: 500,
            // As OBS records it (22.12.2026).
            program_mbps: 20,
            camera_mbps: 100,
            record_with_program: Vec::new(),
            // Measured in a recording of strih-snv with the marker of camera-box (24.12.2026, camera-box#1656).
            sound_delay_ms: 64,
            buttons: Vec::new(),
            views: layouts::defaults(),
            luts: Vec::new(),
            lut_tables: Arc::default(),
            aside: Vec::new(),
            outputs: setup.outputs,
            ndi: Outputs::default(),
            stream: Stream::new(setup.rate),
            settings_incomplete: false,
            card_failed: false,
            not_stored: false,
            measurement_code: false,
            program_unheard: false,
            health: Health::default(),
            frame: 0,
            rev: 0,
            known: Map::new(),
        };
        switcher.find(&switcher.program)?;
        switcher.find(&switcher.preview)?;
        switcher.camera(&switcher.moderatori)?;
        switcher.check_over(&setup.moderatori_over)?;
        let cg = setup
            .cg
            .into_iter()
            .map(|source| SceneItem { source, on: false });
        let moderatori = [&switcher.moderatori, &setup.moderatori_over];
        let moderatori = moderatori.map(|id| SceneItem::on(id.clone()));
        let cameras = switcher.sources.iter().filter(|s| s.def.is_camera());
        let own = cameras.map(|s| s.def.id.clone()).chain(setup.scenes);
        let own = own.map(|id| (id.clone(), usual(&id)));
        // CG first: the others count its sources.
        let scenes = [(SourceId::CG.into(), cg.collect())].into_iter();
        let scenes = scenes.chain([(SourceId::MODERATORI.into(), moderatori.into())]);
        for (scene, items) in scenes.chain(own).collect::<Vec<_>>() {
            switcher.check_items(&scene, &items)?;
            switcher.put_items(scene, items);
        }
        switcher.check_grading(&switcher.grading)?;
        for layout in switcher.views.values() {
            switcher.check_layout(layout)?;
        }
        switcher.check_ndi(&setup.ndi)?;
        switcher.ndi.set(setup.ndi);
        switcher.known = parts(&switcher.state());
        Ok(switcher)
    }

    /// The number of the state.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Moves to a frame of the grid. A fade that has reached its end stops here.
    pub fn step(&mut self, frame: u64) -> Option<Change> {
        // Between two commands only a fade, a recorder that is silent and a stream of which nobody hears change
        // the state, so an idle vswitcher costs nothing.
        let moves =
            |l: &Layer| matches!(l.phase(self.frame), CgPhase::FadingIn | CgPhase::FadingOut);
        let moving = self.fade.is_some()
            || self.cg.iter().any(|(_, layer)| moves(layer))
            || self.recordings.changes(self.frame, frame)
            || self.stream.changes(self.frame, frame);
        self.move_to(frame);
        if moving { self.commit() } else { None }
    }

    pub fn set_level(&mut self, level: Level) {
        self.level = Some((level.in_limits(), self.frame));
    }

    /// How loud the program is. `None` when nobody has said it for a second.
    pub fn level(&self) -> Option<&Level> {
        let (level, at) = self.level.as_ref()?;
        (self.frame < at + u64::from(self.rate)).then_some(level)
    }

    /// Does a command in this frame.
    pub fn apply(&mut self, command: Command, frame: u64) -> Result<Applied, CommandError> {
        self.apply_each([command], frame)
    }

    /// Does all of them as one change of the state, or none when one is refused.
    pub fn apply_all(
        &mut self,
        commands: Vec<Command>,
        frame: u64,
    ) -> Result<Applied, CommandError> {
        let mut new = self.clone();
        let applied = new.apply_each(commands, frame)?;
        *self = new;
        Ok(applied)
    }

    fn apply_each(
        &mut self,
        commands: impl IntoIterator<Item = Command>,
        frame: u64,
    ) -> Result<Applied, CommandError> {
        self.move_to(frame);
        let before = (self.chosen(), self.all_scenes());
        let mut on_air = None;
        let mut effects = Vec::new();
        for command in commands {
            let (signal, own) = self.work(command)?;
            on_air = signal.or(on_air);
            effects.extend(own);
        }
        // It is stored once, however many of them want it.
        let is_changed = (self.chosen(), self.all_scenes()) != before;
        let is_stored = is_changed || effects.contains(&Effect::Store);
        effects.retain(|effect| *effect != Effect::Store);
        effects.extend(is_stored.then_some(Effect::Store));
        Ok(self.applied(on_air, effects))
    }

    /// The work of a command, without telling anybody.
    fn work(&mut self, command: Command) -> Result<(Option<Signal>, Vec<Effect>), CommandError> {
        let mut effects = Vec::new();
        // How the pictures come of what this puts on air.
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
                on_air = Some(self.seen_signal(&self.program));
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
                on_air = Some(self.seen_signal(&self.program));
            }
            Command::Cg(a) => {
                let ms = a.fade_ms.unwrap_or(self.cg_fade_ms);
                check_fade(ms)?;
                let frames = self.frames(ms);
                let layer = self.cg.iter_mut().find(|(source, _)| *source == a.layer);
                let (_, layer) = layer.ok_or(CommandError::NotFound("layer of CG"))?;
                let on = a.on.resolve(layer.is_on());
                // Asked for the same again, only a length that was said changes the fade.
                if on != layer.is_on() || a.fade_ms.is_some() {
                    layer.switch(on, self.frame, frames, ms);
                }
                if on {
                    on_air = Some(self.find(&a.layer)?.signal());
                }
            }
            Command::Moderatori(a) => {
                self.camera(&a.camera)?;
                self.put_in_moderatori(&a.camera);
                if self.program.as_str() == SourceId::MODERATORI {
                    on_air = Some(self.seen_signal(&self.program));
                }
            }
            Command::Scene(a) => {
                self.set_scene(a)?;
                effects.push(self.repaired());
            }
            Command::SceneItem(a) => {
                effects.push(self.change_items(|own| own.switch_item(a))?);
            }
            Command::AddSceneItem(a) => {
                effects.push(self.change_items(|own| own.add_item(a))?);
            }
            Command::DeleteSceneItem(a) => {
                self.delete_item(a)?;
                effects.push(self.repaired());
            }
            Command::DeleteScene(a) => {
                self.delete_scene(&a.scene)?;
                effects.push(self.repaired());
            }
            Command::Source(a) => {
                self.set_source(a)?;
                effects.push(self.repaired());
            }
            Command::DeleteSource(a) => {
                self.delete_source(&a.source)?;
                effects.push(self.repaired());
            }
            Command::Grading(a) => {
                self.check_grading(&a.source)?;
                self.grading = a.source;
            }
            Command::Crew(a) => self.crew = Crew { cam4: a.cam4 },
            Command::MeasurementCode(a) => self.measurement_code = a.active,
            Command::FalseColor(a) => {
                let layout = self.views.get_mut(&a.view);
                let layout = layout.ok_or(CommandError::NotFound("layout"))?;
                let field = layouts::field(layout, a.area, a.field)?;
                let wanted = a.false_color.resolve(&field.false_color, &self.luts);
                layouts::check_false_color(&wanted, &self.luts)?;
                field.false_color = wanted;
                effects.push(Effect::Store);
            }
            Command::DeleteLut(a) => {
                self.delete_lut(&a.lut)?;
                effects.push(self.repaired());
            }
            Command::Field(a) => effects.push(self.set_field(a)?),
            Command::Divide(a) => effects.push(self.divide(a)?),
            Command::Settings(settings) => effects.push(self.change_settings(*settings)?),
            Command::Recording(a) => {
                let cameras = &self.record_with_program;
                self.recordings.ask_program(a.active, cameras, self.frame);
            }
            Command::CameraRecording(a) => {
                self.camera(&a.source)?;
                self.recordings.ask(a.source, a.active, self.frame);
            }
            Command::Recorder(report) => {
                let sources = &self.sources;
                let known = |id: &SourceId| {
                    id.as_str() == PROGRAM || sources.iter().any(|s| s.def.id == *id)
                };
                self.recordings.tell(report, self.frame, known);
            }
            Command::Stream(a) => self.stream.tell(&a, self.frame)?,
            Command::Ndi(a) => {
                let output = self.ndi.get(&a.output);
                let output = output.ok_or(CommandError::NotFound("output over NDI"))?;
                output.on = a.on.resolve(output.on);
                effects.push(Effect::Store);
            }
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
        Ok((on_air, effects))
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

    /// Whether a code for measuring lies over the program.
    pub fn has_measurement_code(&self) -> bool {
        self.measurement_code
    }

    /// The one who stores the settings says whether they get to the disk.
    pub fn set_not_stored(&mut self, not_stored: bool) -> Option<Change> {
        if self.not_stored == not_stored {
            return None;
        }
        self.not_stored = not_stored;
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

    /// The one who makes the program says how it goes.
    pub fn set_health(&mut self, health: Health) -> Option<Change> {
        if self.health == health {
            return None;
        }
        self.health = health;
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

    fn applied(&mut self, on_air: Option<Signal>, effects: Vec<Effect>) -> Applied {
        let change = self.commit();
        let warning = on_air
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
        let changed = new
            .iter()
            .filter(|(key, value)| self.known.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), value.clone()));
        // A part that is there only sometimes. Without a word its last value would stay with the clients.
        let gone = self.known.keys().filter(|key| !new.contains_key(*key));
        let gone = gone.map(|key| (key.clone(), Value::Null));
        let set: Map<String, Value> = changed.chain(gone).collect();
        if set.is_empty() {
            return None;
        }
        self.known = new;
        self.rev += 1;
        Some(Change {
            rev: self.rev,
            at_ms: None,
            set,
        })
    }
}

fn unknown_transition() -> CommandError {
    CommandError::BadValue("the kind of the change is not cut or fade".into())
}

fn check_mbps(mbps: u32) -> Result<(), CommandError> {
    if !RECORDING_MBPS.contains(&mbps) {
        let (least, most) = RECORDING_MBPS.into_inner();
        let text = format!("a recording with {mbps} Mb/s is not between {least} and {most}");
        return Err(CommandError::BadValue(text));
    }
    Ok(())
}

fn check_delay(ms: i32) -> Result<(), CommandError> {
    if !SOUND_DELAY_MS.contains(&ms) {
        let (least, most) = SOUND_DELAY_MS.into_inner();
        let text = format!("a sound {ms} ms later is not between {least} and {most}");
        return Err(CommandError::BadValue(text));
    }
    Ok(())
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
