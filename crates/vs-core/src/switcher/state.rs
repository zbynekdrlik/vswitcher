//! What the others see: the state, and what the pictures are made of.

use vs_api::*;

use super::{Entry, Switcher};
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
            views: self.views.clone(),
            previews: self.previews(),
            outputs: self
                .outputs
                .iter()
                .map(|(name, show)| (name.clone(), Output { show: *show }))
                .collect(),
            ndi: self.ndi.state(self.recordings.ndi(self.frame)),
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

    fn look(&self, id: &SourceId) -> Look {
        let kind = self.find(id).map_or(SourceKind::Unknown, |s| s.def.kind);
        Look::new(id, kind, &self.moderatori)
    }

    /// What a source looks like in the program. CG lies over all of it, but never over Moderatori, which
    /// has a layer of its own.
    fn with_cg(&self, id: &SourceId) -> Look {
        let mut look = self.look(id);
        if self.find(id).is_ok_and(|s| !s.def.kind.has_cg()) {
            return look;
        }
        for (layer, source) in CgLayer::SOURCES {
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

    pub(super) fn signal(&self, entry: &Entry) -> Signal {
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
        let stored = self.not_stored.then(|| Alert {
            code: AlertCode::NotStored,
            source: None,
            text: "Zmeny sa neukladajú na disk".into(),
        });
        let card = self.card_failed.then(|| Alert {
            code: AlertCode::CardFailed,
            source: None,
            text: "Grafická karta nefunguje, obraz robí procesor".into(),
        });
        let measured = self.measurement_code.then(|| Alert {
            code: AlertCode::MeasurementCode,
            source: None,
            text: "V programe je meracia značka".into(),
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
