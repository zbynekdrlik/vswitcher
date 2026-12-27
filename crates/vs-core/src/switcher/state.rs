//! What the others see: the state, and what the pictures are made of.

use vs_api::*;

use super::{Entry, Switcher};
use crate::cg::Layer;
use crate::scenes::{Scenes, usual};
use crate::{Fading, Look, OnAir, Over, layouts};

impl Switcher {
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

    /// The sound of the program, as the recorder said it last.
    pub fn heard(&self) -> CountedSound {
        CountedSound {
            sound: Sound {
                signal: self.recordings.sound(self.frame),
                delay_ms: self.sound_delay_ms,
            },
            counts: self.recordings.sound_counts(self.frame),
        }
    }

    pub fn state(&self) -> State {
        State {
            api: API_VERSION,
            version: self.version.clone(),
            box_name: self.box_name.clone(),
            rev: self.rev,
            // It knows no clock.
            at_ms: None,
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
                    (id.clone(), state)
                })
                .collect(),
            moderatori: self.moderatori(),
            grading: Grading {
                source: self.grading.clone(),
            },
            crew: self.crew,
            recording: self.recordings.of_program(self.frame),
            camera_recordings: self.recordings.of_cameras(self.frame),
            recorder: Recorder {
                program_mbps: self.program_mbps,
                camera_mbps: self.camera_mbps,
                with_program: self.record_with_program.clone(),
                disk: self.recordings.disk(self.frame),
            },
            sound: self.heard().sound,
            sources: self
                .sources
                .iter()
                .map(|s| Source {
                    id: s.def.id.clone(),
                    name: s.def.name.clone(),
                    kind: s.def.kind,
                    signal: self.signal(s),
                    address: (!s.def.address.is_empty()).then(|| s.def.address.clone()),
                    zoom: (s.def.is_page() || s.def.is_camera()).then_some(s.def.zoom),
                    transparent: s.def.is_ndi().then_some(s.def.transparent),
                    reloads: s.def.is_page().then_some(s.reloads),
                })
                .collect(),
            scenes: self.all_scenes(),
            views: self.views.clone(),
            luts: self.luts.clone(),
            previews: self.previews(),
            outputs: self
                .outputs
                .iter()
                .map(|(name, show)| (name.clone(), Output { show: *show }))
                .collect(),
            ndi: self.ndi.state(self.recordings.ndi(self.frame)),
            stream: self.stream.state(self.frame),
            health: self.health,
            buttons: self.buttons.clone(),
            measurement_code: self.measurement_code,
            alerts: self.alerts(),
        }
    }

    fn previews(&self) -> Option<Layout> {
        let cameras = self.sources.iter().filter(|s| s.def.is_camera());
        let ids: Vec<_> = cameras.map(|s| s.def.id.as_str()).collect();
        layouts::previews(&ids)
    }

    pub(super) fn all_scenes(&self) -> Scenes {
        let mut scenes = self.scenes.clone();
        scenes.insert(SourceId::CG.into(), self.cg_items());
        scenes
    }

    fn moderatori(&self) -> Moderatori {
        let look = self.look(&SourceId::MODERATORI.into());
        Moderatori {
            camera: look.camera.unwrap_or_else(|| self.moderatori.clone()),
            over: look.over.last().map(|over| over.source.clone()),
        }
    }

    /// What is seen of the scene of a source, without CG.
    fn look(&self, id: &SourceId) -> Look {
        self.look_with(id, &[])
    }

    /// What a source looks like in the program, where CG lies over it.
    fn with_cg(&self, id: &SourceId) -> Look {
        let level = |(source, layer): &(SourceId, Layer)| Over {
            source: source.clone(),
            level: layer.share(self.frame),
        };
        let cg = self.cg.iter().map(level).filter(|over| over.level > 0);
        self.look_with(id, &cg.collect::<Vec<_>>())
    }

    fn look_with(&self, id: &SourceId, cg: &[Over]) -> Look {
        let kind = |id: &SourceId| self.find(id).ok().map(|s| s.def.kind);
        match self.scenes.get(id) {
            Some(items) => Look::seen(items, kind, cg),
            None => Look::seen(&usual(id), kind, cg),
        }
    }

    /// How the pictures come of what is seen of a scene: those of the camera, or of the highest source without one.
    pub(super) fn seen_signal(&self, id: &SourceId) -> Signal {
        let look = self.look(id);
        let over = look.over.last().map(|over| &over.source);
        let source = look.camera.as_ref().or(over);
        let source = source.and_then(|id| self.find(id).ok());
        source.map_or(Signal::Off, Entry::signal)
    }

    /// The camera that is seen in the scene of a source.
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
        match entry.def.kind {
            SourceKind::Composition => self.seen_signal(&entry.def.id),
            _ => entry.signal(),
        }
    }

    fn alerts(&self) -> Vec<Alert> {
        let settings = self.settings_incomplete.then(|| Alert {
            code: AlertCode::SettingsIncomplete,
            source: None,
            text: "Časť uložených nastavení sa nedala použiť, skontroluj ich".into(),
            reason: None,
        });
        let stored = self.not_stored.then(|| Alert {
            code: AlertCode::NotStored,
            source: None,
            text: "Zmeny sa neukladajú na disk".into(),
            reason: None,
        });
        let card = self.card_failed.then(|| Alert {
            code: AlertCode::CardFailed,
            source: None,
            text: "Grafická karta nefunguje, obraz robí procesor".into(),
            reason: None,
        });
        let measured = self.measurement_code.then(|| Alert {
            code: AlertCode::MeasurementCode,
            source: None,
            text: "V programe je meracia značka".into(),
            reason: None,
        });
        let unheard = self.program_unheard.then(|| Alert {
            code: AlertCode::ProgramUnheard,
            source: None,
            text: "Program nikto neprijíma".into(),
            reason: None,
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
                reason: None,
            })
        });
        let name = |id: &SourceId| self.find(id).map_or(id.to_string(), |s| s.def.name.clone());
        let ours = [unheard, card, measured, settings, stored]
            .into_iter()
            .flatten();
        let told = self.recordings.ndi(self.frame);
        let ndi = self.ndi.alerts(told, self.recordings.is_silent(self.frame));
        ours.chain(self.recordings.alerts(self.frame, name))
            .chain(ndi)
            .chain(sources)
            .collect()
    }
}
