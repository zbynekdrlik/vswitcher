use std::collections::BTreeMap;

use serde_json::{Map, Value};
use vs_api::*;

use crate::cg::Layer;
use crate::layouts;
use crate::looks::CG;
use crate::outcome::{Applied, CommandError, Effect, Now};
use crate::setup::Setup;

mod settings;
mod sources;
mod state;

use sources::Entry;

/// The id that means the program picture itself.
const PROGRAM: &str = "program";

#[derive(Clone, Debug)]
struct Fade {
    from: SourceId,
    start: u64,
    end: u64,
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

    /// The number of the state.
    pub fn rev(&self) -> u64 {
        self.rev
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
