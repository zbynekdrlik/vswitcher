//! What was on air, by the states of vswitcher, and the list of it for a recording of the program. It knows no files and
//! no clock: a state says from which picture on it holds, and a recording which pictures are in it.

mod list;

use std::collections::BTreeMap;

use jiff::ZonedDateTime;
use vs_api::{CgPhase, SourceId, State, TransitionKind};
use vs_core::Look;
use vs_grid::{Grid, Slot};

use crate::time_code::TimeCode;
use list::ABOUT;
pub(crate) use list::{Camera, Cg, List, OnAir, Recording, Span};

/// What is in the file of a recording so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Footage {
    pub source: SourceId,
    pub file: String,
    /// The slot of its first picture. It has one for every slot from there on.
    pub first: Slot,
    /// When that slot begins.
    pub start: ZonedDateTime,
    /// Width and height.
    pub size: (u32, u32),
    pub pictures: u64,
}

impl Footage {
    /// The slot after its last picture.
    pub fn end(&self) -> Slot {
        self.first.later(self.pictures)
    }

    /// Whether both have a picture of the same slot.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.first.max(other.first) < self.end().min(other.end())
    }
}

/// What was in program from a slot on, until the next one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shot {
    from: Slot,
    scene: SourceId,
    /// The one that is seen in it.
    camera: Option<SourceId>,
    by: TransitionKind,
    /// In so many slots the one before is seen, too.
    fade: u64,
}

/// A layer of CG that was switched on, from the first slot of its fade to the first without it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Layer {
    source: SourceId,
    from: Slot,
    to: Option<Slot>,
}

/// All that was on air, in its order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Past {
    shots: Vec<Shot>,
    layers: Vec<Layer>,
    /// From when to when something can have been missed.
    gaps: Vec<(Slot, Slot)>,
    /// The connection is away since the state that holds from here.
    away_since: Option<Slot>,
}

impl Past {
    /// Whether everything is known of what was there in these slots. What came with the end of a gap can have been
    /// there sooner.
    fn is_exact(&self, from: Slot, to: Slot) -> bool {
        let away = self.away_since.map(|since| (since, to));
        let mut gaps = self.gaps.iter().copied().chain(away);
        !gaps.any(|gap| gap.0 < to && from <= gap.1)
    }
}

/// Follows the states as long as the clock of the box is not set.
#[derive(Clone, Debug)]
pub(crate) struct Cuts {
    grid: Grid,
    past: Past,
    /// The number and the slot of the last state.
    last: Option<(u64, Slot)>,
    /// The names that people see, also of what is deleted already.
    names: BTreeMap<SourceId, String>,
}

impl Cuts {
    pub fn new(grid: Grid) -> Self {
        Self {
            grid,
            past: Past::default(),
            last: None,
            names: BTreeMap::new(),
        }
    }

    pub fn past(&self) -> &Past {
        &self.past
    }

    /// The slot from which on a state holds. An older vswitcher does not say it.
    fn slot(&self, state: &State) -> Option<Slot> {
        // The stamps count in units of 100 ns.
        Some(self.grid.slot_of_stamp(state.at_ms? * 10_000))
    }

    /// Whether the clock was set back before this state, by so much that the recordings begin new files. They do it after
    /// a second, but can be a second behind the states themselves. For what lies between, the new file says it.
    pub fn goes_back(&self, state: &State) -> bool {
        let last = self.last.map(|(_, slot)| slot);
        let is_before =
            |slot: Slot| last.is_some_and(|last| slot.later(2 * self.grid.rate()) < last);
        self.slot(state).is_some_and(is_before)
    }

    /// Whether a state of the last picture before this slot was heard, or of a later one. One who does not say the times
    /// is not waited for.
    pub fn has_heard_to(&self, end: Slot) -> bool {
        self.last.is_none_or(|(_, slot)| slot.later(1) >= end)
    }

    /// The connection is away. What holds is known again with the next state.
    pub fn lose(&mut self) {
        self.past.away_since = self.last.map(|(_, slot)| slot);
    }

    /// The slots `from` here to the last state, when that is not before them.
    pub fn heard_since(&self, from: Slot) -> Option<(Slot, Slot)> {
        let (_, last) = self.last?;
        (from <= last).then_some((from, last))
    }

    /// What was heard in these slots can be of another time.
    pub fn doubt(&mut self, slots: (Slot, Slot)) {
        self.past.gaps.push(slots);
    }

    /// Takes in a state. They have to come in their order.
    pub fn hear(&mut self, state: &State) {
        let Some(slot) = self.slot(state) else {
            return;
        };
        let names = state.sources.iter();
        let names = names.map(|source| (source.id.clone(), source.name.clone()));
        self.names.extend(names);
        let (slot, from) = match self.last {
            // It was on air before that, too.
            None => (slot, Slot(0)),
            Some((rev, last)) => {
                let is_same = (state.rev, slot) == (rev, last);
                // A clock that was set back a little breaks no file.
                let slot = slot.max(last);
                if !is_same && state.rev != rev + 1 {
                    self.past.gaps.push((last, slot));
                }
                (slot, slot)
            }
        };
        self.last = Some((state.rev, slot));
        self.past.away_since = None;
        self.hear_program(state, slot, from);
        self.hear_cg(state, slot, from);
    }

    fn hear_program(&mut self, state: &State, slot: Slot, from: Slot) {
        let (scene, transition) = (&state.program, &state.transition);
        let camera = Look::of(scene, state).and_then(|look| look.camera);
        // Of several commands in one picture only the last is seen.
        self.past.shots.pop_if(|shot| shot.from == slot);
        let mut fade = match transition.active {
            true => self.slots(transition.duration_ms),
            false => 0,
        };
        if let Some(shot) = self.past.shots.last_mut() {
            let since = slot.0 - shot.from.0;
            if !transition.active {
                // A cut ends a fade at once.
                shot.fade = shot.fade.min(since);
            }
            if shot.scene == *scene {
                if shot.camera == camera {
                    return;
                }
                // Another camera in the same scene is there at once, and a fade to the scene goes on.
                fade = shot.fade.saturating_sub(since);
            }
        }
        let by = match fade {
            0 => TransitionKind::Cut,
            _ => transition.kind,
        };
        self.past.shots.push(Shot {
            from,
            scene: scene.clone(),
            camera,
            by,
            fade,
        });
    }

    fn hear_cg(&mut self, state: &State, slot: Slot, from: Slot) {
        let is_on = |source: &SourceId| {
            let layer = state.cg.get(source);
            layer.is_some_and(|layer| layer.state != CgPhase::Off)
        };
        let layers = &mut self.past.layers;
        for layer in layers.iter_mut().filter(|layer| layer.to.is_none()) {
            layer.to = (!is_on(&layer.source)).then_some(slot);
        }
        for source in state.cg.keys().filter(|source| is_on(source)) {
            let runs = |layer: &Layer| layer.source == *source && layer.to.is_none();
            if !layers.iter().any(runs) {
                layers.push(Layer {
                    source: source.clone(),
                    from,
                    to: None,
                });
            }
        }
    }

    /// How many slots a fade of this length has, counted as vswitcher does.
    fn slots(&self, ms: u32) -> u64 {
        (u64::from(ms) * self.grid.rate() + 500) / 1000
    }

    /// Keeps only what is on air now. Nobody needs the rest any more.
    pub fn forget(&mut self) {
        let Past {
            shots,
            layers,
            gaps,
            ..
        } = &mut self.past;
        shots.drain(..shots.len().saturating_sub(1));
        layers.retain(|layer| layer.to.is_none());
        gaps.clear();
    }

    /// The same for the time after the clock was set. What is on air now was there before all that comes.
    pub fn after_the_clock_was_set(&self) -> Self {
        let mut after = self.clone();
        after.forget();
        for shot in &mut after.past.shots {
            (shot.from, shot.fade) = (Slot(0), 0);
        }
        for layer in &mut after.past.layers {
            layer.from = Slot(0);
        }
        after.past.away_since = after.past.away_since.and(Some(Slot(0)));
        after.last = after.last.map(|(rev, _)| (rev, Slot(0)));
        after
    }

    /// What was on air in a recording of the program, and which `cameras` were recorded meanwhile.
    pub fn list<'a>(
        &self,
        program: &Footage,
        cameras: impl IntoIterator<Item = &'a Footage>,
    ) -> List {
        let shots = &self.past.shots;
        let ends = shots.iter().skip(1).map(|next| next.from);
        let shots = shots.iter().zip(ends.chain([program.end()]));
        let on_air = shots.filter_map(|(shot, to)| {
            let span = self.span(program, shot.from, to)?;
            let faded = shot.from.0 + shot.fade;
            // Of a fade that ran when the recording began only the rest is in it.
            let fade = faded.saturating_sub(program.first.0 + span.from_picture);
            let fade = fade.min(span.to_picture - span.from_picture);
            Some(OnAir {
                timecode: self.time_code(program).later(span.from_picture),
                span,
                scene: shot.scene.clone(),
                name: self.name(&shot.scene),
                title: self.title(shot),
                camera: shot.camera.clone(),
                by: if fade == 0 {
                    TransitionKind::Cut
                } else {
                    shot.by
                },
                fade_seconds: (fade > 0).then(|| self.seconds(fade)),
            })
        });
        let cg = self.past.layers.iter().filter_map(|layer| {
            let to = layer.to.unwrap_or(program.end());
            Some(Cg {
                source: layer.source.clone(),
                name: self.name(&layer.source),
                span: self.span(program, layer.from, to)?,
            })
        });
        let cameras = cameras.into_iter().map(|camera| {
            let starts_at_picture = camera.first.0 as i64 - program.first.0 as i64;
            Camera {
                source: camera.source.clone(),
                name: self.name(&camera.source),
                recording: self.recording(camera),
                starts_at: self.rounded_up(starts_at_picture),
                starts_at_picture,
            }
        });
        List {
            about: ABOUT,
            made_by: concat!("vswitcher ", env!("CARGO_PKG_VERSION")),
            rate: self.grid.rate(),
            program: self.recording(program),
            cameras: cameras.collect(),
            on_air: on_air.collect(),
            cg: cg.collect(),
        }
    }

    fn name(&self, source: &SourceId) -> String {
        self.names.get(source).unwrap_or(&source.0).clone()
    }

    /// What a person sees of it: another camera in the same scene is another picture.
    fn title(&self, shot: &Shot) -> String {
        let name = self.name(&shot.scene);
        match &shot.camera {
            Some(camera) if *camera != shot.scene => format!("{name} ({})", self.name(camera)),
            _ => name,
        }
    }

    fn time_code(&self, footage: &Footage) -> TimeCode {
        TimeCode::of(footage.first, &footage.start, &self.grid)
    }

    fn recording(&self, footage: &Footage) -> Recording {
        Recording {
            file: footage.file.clone(),
            start: footage
                .start
                .strftime("%Y-%m-%dT%H:%M:%S%.3f%:z")
                .to_string(),
            timecode: self.time_code(footage),
            pictures: footage.pictures,
            size: footage.size,
        }
    }

    /// The part of the slots that is in the recording.
    fn span(&self, program: &Footage, from: Slot, to: Slot) -> Option<Span> {
        let (from, to) = (from.max(program.first), to.min(program.end()));
        (from < to).then(|| {
            let [from_picture, to_picture] = [from, to].map(|slot| slot.0 - program.first.0);
            Span {
                from: self.seconds(from_picture),
                to: self.seconds(to_picture),
                from_picture,
                to_picture,
                exact: self.past.is_exact(from, to),
            }
        })
    }

    /// In whole ms, rounded down as the times in the files are: a program that looks for the first picture that is not
    /// before this time finds the right one.
    fn seconds(&self, pictures: u64) -> f64 {
        (pictures * 1000 / self.grid.rate()) as f64 / 1000.0
    }

    /// The same rounded up. It is taken off other times, and they may not be after their picture then.
    fn rounded_up(&self, pictures: i64) -> f64 {
        let down = (-pictures * 1000).div_euclid(self.grid.rate() as i64);
        -down as f64 / 1000.0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use vs_api::{Command, DeleteSceneArgs, PreviewArgs};

    use super::*;
    use crate::rehearsal::{Rehearsal, cg, cut, fade, moderatori, scene};

    /// Hears the first state and those that follow.
    fn heard(rehearsal: &mut Rehearsal, commands: Vec<(u64, Command)>) -> Cuts {
        let mut cuts = Cuts::new(rehearsal.grid);
        cuts.hear(&rehearsal.state_at(0));
        for (picture, command) in commands {
            let told = rehearsal.at(picture, command);
            told.iter().for_each(|state| cuts.hear(state));
        }
        cuts
    }

    fn json(list: &List) -> Value {
        serde_json::to_value(list).unwrap()
    }

    /// What was on air, in pictures: from, to, scene, camera, the length of the fade, and whether it is exact.
    fn on_air(list: &List) -> Vec<(u64, u64, &str, &str, f64, bool)> {
        let on_air = list.on_air.iter().map(|it| {
            let camera = it.camera.as_ref().map_or("", SourceId::as_str);
            let fade = it.fade_seconds.unwrap_or(0.0);
            assert_eq!(it.by == TransitionKind::Fade, fade > 0.0);
            let Span {
                from_picture,
                to_picture,
                exact,
                ..
            } = it.span;
            let scene = it.scene.as_str();
            (from_picture, to_picture, scene, camera, fade, exact)
        });
        on_air.collect()
    }

    fn graphics(list: &List) -> Vec<(&str, u64, u64, bool)> {
        let of = |it: &Span| (it.from_picture, it.to_picture, it.exact);
        let cg = list.cg.iter().map(|it| {
            let (from, to, exact) = of(&it.span);
            (it.source.as_str(), from, to, exact)
        });
        cg.collect()
    }

    #[test]
    fn the_list_says_what_was_seen_when_and_where_that_is_in_the_files() {
        let mut rehearsal = Rehearsal::new();
        let cuts = heard(
            &mut rehearsal,
            vec![
                (100, cut("cam3")),
                (190, cg("presenter", true)),
                (385, cg("presenter", false)),
                (472, fade("cam5", 500)),
                (700, cut("cam3")),
            ],
        );
        let program = rehearsal.file("program", 101, 599);
        let cameras = [
            rehearsal.file("cam5", 90, 1000),
            rehearsal.file("cam3", 111, 200),
        ];
        let list = json(&cuts.list(&program, &cameras));
        let expected = json!({
            "about": ABOUT,
            "madeBy": format!("vswitcher {}", env!("CARGO_PKG_VERSION")),
            "rate": 30,
            "program": {
                "file": "2026-12-27 10-00-03.mkv",
                "start": "2026-12-27T10:00:03.366+01:00",
                "timecode": "10:00:03:11",
                "pictures": 599,
            },
            "cameras": [
                {
                    "source": "cam5",
                    "name": "Cam 5",
                    "file": "2026-12-27 10-00-03 cam5.mkv",
                    "start": "2026-12-27T10:00:03.000+01:00",
                    "timecode": "10:00:03:00",
                    "pictures": 1000,
                    "startsAt": -0.366,
                    "startsAtPicture": -11,
                },
                {
                    "source": "cam3",
                    "name": "Cam 3",
                    "file": "2026-12-27 10-00-03 cam3.mkv",
                    "start": "2026-12-27T10:00:03.700+01:00",
                    "timecode": "10:00:03:21",
                    "pictures": 200,
                    "startsAt": 0.334,
                    "startsAtPicture": 10,
                },
            ],
            "onAir": [
                {
                    "from": 0.0,
                    "to": 12.366,
                    "fromPicture": 0,
                    "toPicture": 371,
                    "timecode": "10:00:03:11",
                    "scene": "cam3",
                    "name": "Cam 3",
                    "camera": "cam3",
                    "by": "cut",
                },
                {
                    "from": 12.366,
                    "to": 19.966,
                    "fromPicture": 371,
                    "toPicture": 599,
                    "timecode": "10:00:15:22",
                    "scene": "cam5",
                    "name": "Cam 5",
                    "camera": "cam5",
                    "by": "fade",
                    "fadeSeconds": 0.5,
                },
            ],
            // It fades out for 15 pictures.
            "cg": [{
                "source": "presenter",
                "name": "Presenter",
                "from": 2.966,
                "to": 9.966,
                "fromPicture": 89,
                "toPicture": 299,
            }],
        });
        assert_eq!(list, expected);
    }

    /// The names of all fields.
    fn fields(value: &Value) -> Vec<&str> {
        match value {
            Value::Object(object) => {
                let inside = object.values().flat_map(fields);
                object.keys().map(String::as_str).chain(inside).collect()
            }
            Value::Array(array) => array.iter().flat_map(fields).collect(),
            _ => vec![],
        }
    }

    #[test]
    fn whoever_has_only_the_list_can_read_it() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![(10, fade("cam5", 500)), (20, cg("presenter", true))];
        let mut cuts = heard(&mut rehearsal, commands);
        cuts.past.gaps.push((rehearsal.slot(1), rehearsal.slot(2)));
        let cameras = [rehearsal.file("cam5", 0, 100)];
        let list = json(&cuts.list(&rehearsal.file("program", 0, 100), &cameras));
        let fields = fields(&list);
        for name in ["exact", "fadeSeconds", "camera", "startsAt"] {
            assert!(fields.contains(&name), "{name} is not in {list}");
        }
        for name in fields {
            // These say it themselves.
            let is_clear = ["about", "madeBy", "start"].contains(&name);
            assert!(
                is_clear || ABOUT.contains(name),
                "nothing is said of {name}"
            );
        }
    }

    #[test]
    fn in_a_scene_the_camera_that_is_seen_counts() {
        let mut rehearsal = Rehearsal::new();
        let delete = Command::DeleteScene(DeleteSceneArgs {
            scene: "wide".into(),
        });
        let preview = PreviewArgs {
            source: "cam1".into(),
        };
        let cuts = heard(
            &mut rehearsal,
            vec![
                (30, cut("moderatori")),
                (60, moderatori("cam4")),
                (70, scene("wide", "Celok", "cam6")),
                (90, fade("wide", 100)),
                (120, cut("bible")),
                (130, moderatori("cam2")),
                (135, Command::Preview(preview)),
                (140, delete),
                (150, moderatori("cam3")),
            ],
        );
        let list = cuts.list(&rehearsal.file("program", 0, 150), []);
        let expected = [
            (0, 30, "cam1", "cam1", 0.0, true),
            (30, 60, "moderatori", "cam3", 0.0, true),
            (60, 90, "moderatori", "cam4", 0.0, true),
            (90, 120, "wide", "cam6", 0.1, true),
            (120, 150, "bible", "", 0.0, true),
        ];
        assert_eq!(on_air(&list), expected);
        // Its name is known also after it was deleted.
        let titles = list.on_air.iter().map(|it| (&*it.name, &*it.title));
        let expected = [
            ("Cam 1", "Cam 1"),
            ("Moderatori", "Moderatori (Cam 3)"),
            ("Moderatori", "Moderatori (Cam 4)"),
            ("Celok", "Celok (Cam 6)"),
            ("Bible", "Bible"),
        ];
        assert!(titles.eq(expected));
        let bible = &json(&list)["onAir"][4];
        assert_eq!(bible.get("camera"), None, "{bible}");
    }

    /// A key of the Stream Deck can send several commands at once.
    #[test]
    fn of_several_commands_in_one_picture_only_the_last_was_seen() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![
            (10, cut("cam2")),
            (10, cut("cam1")),
            (20, cut("cam3")),
            (20, fade("cam4", 1000)),
            (60, fade("moderatori", 1000)),
            (60, moderatori("cam5")),
        ];
        let cuts = heard(&mut rehearsal, commands);
        let list = cuts.list(&rehearsal.file("program", 0, 100), []);
        let expected = [
            (0, 20, "cam1", "cam1", 0.0, true),
            (20, 60, "cam4", "cam4", 1.0, true),
            (60, 100, "moderatori", "cam5", 1.0, true),
        ];
        assert_eq!(on_air(&list), expected);
    }

    #[test]
    fn a_fade_goes_on_when_another_camera_comes_into_the_scene() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![
            (10, fade("moderatori", 1000)),
            (25, moderatori("cam5")),
            (50, moderatori("cam6")),
        ];
        let cuts = heard(&mut rehearsal, commands);
        let list = cuts.list(&rehearsal.file("program", 0, 100), []);
        let on_air = on_air(&list).into_iter();
        let on_air: Vec<_> = on_air.map(|it| (it.0, it.1, it.3, it.4)).collect();
        let expected = [
            (0, 10, "cam1", 0.0),
            (10, 25, "cam3", 0.5),
            (25, 50, "cam5", 0.5),
            (50, 100, "cam6", 0.0),
        ];
        assert_eq!(on_air, expected);
    }

    #[test]
    fn a_fade_is_as_long_as_it_ran() {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = heard(
            &mut rehearsal,
            vec![
                (100, fade("cam2", 1000)),
                // This ends it.
                (110, cut("cam2")),
                (200, fade("cam3", 1000)),
                (212, cut("cam4")),
                (306, fade("cam6", 1000)),
            ],
        );
        rehearsal.until(400).iter().for_each(|it| cuts.hear(it));
        let faded = |first: u64, pictures: u64| {
            let list = cuts.list(&rehearsal.file("program", first, pictures), []);
            let fades = on_air(&list).into_iter();
            let fades = fades.map(|(from, _, scene, _, fade, _)| {
                (from, scene.to_owned(), (fade * 30.0).round() as u64)
            });
            fades.collect::<Vec<_>>()
        };
        let of = |from, scene: &str, fade| (from, scene.to_owned(), fade);
        assert_eq!(
            faded(0, 500),
            [
                of(0, "cam1", 0),
                of(100, "cam2", 10),
                of(200, "cam3", 12),
                of(212, "cam4", 0),
                of(306, "cam6", 30),
            ]
        );
        // A recording has only the part of a fade that is in it.
        assert_eq!(faded(320, 100), [of(0, "cam6", 16)]);
        assert_eq!(faded(335, 100), [of(0, "cam6", 1)]);
        assert_eq!(faded(336, 100), [of(0, "cam6", 0)]);
        assert_eq!(faded(302, 6), [of(0, "cam4", 0), of(4, "cam6", 2)]);
    }

    #[test]
    fn only_what_is_in_the_recording_is_in_its_list() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![
            (50, cg("presenter", true)),
            (100, cut("cam2")),
            (150, cg("presenter", false)),
            (200, cut("cam3")),
            (250, cg("sp-program", true)),
        ];
        let cuts = heard(&mut rehearsal, commands);
        let of = |first, pictures| {
            let list = cuts.list(&rehearsal.file("program", first, pictures), []);
            let scenes = list.on_air.iter().map(|it| it.scene.to_string());
            let graphics = graphics(&list);
            let graphics = graphics.iter().map(|it| (it.0.to_owned(), it.1, it.2));
            (scenes.collect::<Vec<_>>(), graphics.collect::<Vec<_>>())
        };
        let presenter = |from, to| ("presenter".to_owned(), from, to);
        assert_eq!(of(0, 0), (vec![], vec![]));
        assert_eq!(of(0, 50), (vec!["cam1".into()], vec![]));
        assert_eq!(of(99, 1), (vec!["cam1".into()], vec![presenter(0, 1)]));
        assert_eq!(of(100, 100), (vec!["cam2".into()], vec![presenter(0, 65)]));
        assert_eq!(of(165, 30), (vec!["cam2".into()], vec![]));
        // It is still switched on.
        let on = ("sp-program".to_owned(), 50, 100);
        assert_eq!(of(200, 100), (vec!["cam3".into()], vec![on]));
    }

    #[test]
    fn what_nobody_heard_is_not_exact() {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = heard(
            &mut rehearsal,
            vec![
                (10, cg("sp-program", true)),
                (40, cg("sp-program", false)),
                (50, cut("cam2")),
                (90, cg("presenter", true)),
            ],
        );
        // The last state before the connection was away holds from here.
        let last = rehearsal.until(110).pop().unwrap();
        cuts.hear(&last);
        let last = rehearsal.slot(105);
        assert_eq!(cuts.last.unwrap().1, last);
        // Nobody hears these.
        rehearsal.at(200, cut("cam7"));
        rehearsal.at(210, cut("cam3"));
        // The first one after that.
        rehearsal.at(300, cg("presenter", false));
        let told = rehearsal.until(320);
        assert_eq!(told.len(), 1);
        cuts.hear(&told[0]);
        for state in rehearsal.at(400, cut("cam4")) {
            cuts.hear(&state);
        }
        for state in rehearsal.at(410, cg("presenter", true)) {
            cuts.hear(&state);
        }
        let list = cuts.list(&rehearsal.file("program", 0, 500), []);
        let expected = [
            (0, 50, "cam1", "cam1", 0.0, true),
            (50, 315, "cam2", "cam2", 0.0, false),
            (315, 400, "cam3", "cam3", 0.0, false),
            (400, 500, "cam4", "cam4", 0.0, true),
        ];
        assert_eq!(on_air(&list), expected);
        let expected = [
            ("sp-program", 10, 55, true),
            ("presenter", 90, 315, false),
            ("presenter", 410, 500, true),
        ];
        assert_eq!(graphics(&list), expected);
        let json = json(&list);
        assert_eq!(json["onAir"][0].get("exact"), None);
        assert_eq!(json["onAir"][1]["exact"], false);
        assert_eq!(json["cg"][1]["exact"], false);

        // A recording that was over before, or began after it, has nothing to do with it.
        let exact = |first, pictures| {
            let list = cuts.list(&rehearsal.file("program", first, pictures), []);
            on_air(&list).iter().all(|it| it.5) && graphics(&list).iter().all(|it| it.3)
        };
        assert!(exact(0, 105) && !exact(0, 106));
        assert!(exact(316, 100) && !exact(315, 100));
    }

    #[test]
    fn nothing_is_exact_from_when_the_connection_is_away_until_it_is_clear_what_was_missed() {
        let mut rehearsal = Rehearsal::new();
        let exact = |cuts: &Cuts, rehearsal: &Rehearsal| {
            let list = cuts.list(&rehearsal.file("program", 0, 100), []);
            on_air(&list).iter().map(|it| it.5).collect::<Vec<_>>()
        };
        let mut cuts = Cuts::new(rehearsal.grid);
        cuts.lose();
        assert_eq!(cuts.past(), &Past::default(), "nothing was heard yet");
        cuts.hear(&rehearsal.state_at(0));
        let told = rehearsal.at(30, cut("cam2"));
        cuts.hear(&told[0]);
        for _ in 0..2 {
            cuts.lose();
            assert_eq!(exact(&cuts, &rehearsal), [true, false]);
        }
        let after = cuts.after_the_clock_was_set();
        assert_eq!(exact(&after, &rehearsal), [false]);
        // Nothing was missed.
        cuts.hear(&told[0]);
        assert_eq!(exact(&cuts, &rehearsal), [true, true]);
        cuts.lose();
        let next = rehearsal.at(50, cut("cam3"));
        cuts.hear(&next[0]);
        assert_eq!(exact(&cuts, &rehearsal), [true, true, true]);
        cuts.lose();
        rehearsal.at(60, cut("cam4"));
        let next = rehearsal.at(70, cut("cam5"));
        cuts.hear(&next[0]);
        assert_eq!(exact(&cuts, &rehearsal), [true, true, false, false]);
    }

    #[test]
    fn what_can_be_of_another_time_is_not_exact() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![(30, cut("cam2")), (60, cut("cam3")), (90, cut("cam4"))];
        let mut cuts = heard(&mut rehearsal, commands);
        let since = |from| cuts.heard_since(rehearsal.slot(from));
        assert_eq!(since(91), None);
        let last = rehearsal.slot(90);
        assert_eq!(since(90), Some((last, last)));
        let doubted = since(50).unwrap();
        assert_eq!(doubted, (rehearsal.slot(50), last));
        cuts.doubt(doubted);
        let list = cuts.list(&rehearsal.file("program", 0, 200), []);
        let exact = on_air(&list).into_iter().map(|it| it.5);
        assert!(exact.eq([true, false, false, false]));
        assert_eq!(
            Cuts::new(rehearsal.grid).heard_since(Slot(0)),
            None,
            "nothing"
        );
    }

    #[test]
    fn the_same_state_again_and_a_new_vswitcher_are_told_apart() {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = heard(&mut rehearsal, vec![(30, cut("cam2"))]);
        // The connection was away, and nothing happened.
        cuts.hear(&rehearsal.state_at(30));
        assert_eq!(cuts.past().gaps, []);
        // One that starts again counts from the beginning, and can come to the same number.
        let mut again = Rehearsal::new();
        let told = again.at(100, cut("cam2"));
        assert_eq!(told[0].rev, 1);
        cuts.hear(&told[0]);
        let gap = (rehearsal.slot(30), rehearsal.slot(100));
        assert_eq!(cuts.past().gaps, [gap]);
        assert_eq!(cuts.past().shots.len(), 2);
    }

    #[test]
    fn a_state_without_a_time_says_nothing() {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = Cuts::new(rehearsal.grid);
        assert!(cuts.has_heard_to(rehearsal.slot(1000)), "nobody waits");
        let old = |rehearsal: &Rehearsal| State {
            at_ms: None,
            ..rehearsal.state_at(0)
        };
        cuts.hear(&old(&rehearsal));
        assert!(!cuts.goes_back(&old(&rehearsal)));
        assert_eq!(cuts.past(), &Past::default());
        let list = cuts.list(&rehearsal.file("program", 0, 100), []);
        assert!(list.on_air.is_empty());

        for state in rehearsal.at(20, cut("cam2")) {
            cuts.hear(&state);
        }
        assert!(cuts.has_heard_to(rehearsal.slot(21)));
        assert!(!cuts.has_heard_to(rehearsal.slot(22)));
    }

    #[test]
    fn after_the_clock_was_set_back_the_same_is_on_air_from_the_start() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![
            (900, cut("cam2")),
            (950, cg("presenter", true)),
            (1000, fade("cam3", 1000)),
        ];
        let mut cuts = heard(&mut rehearsal, commands);
        let back = |to| cuts.goes_back(&rehearsal.state_at(to));
        assert_eq!([1001, 940, 939].map(back), [false, false, true]);

        let after = cuts.after_the_clock_was_set();
        let mut later = after.clone();
        let told = rehearsal.at(1010, cut("cam4"));
        let told = State {
            at_ms: rehearsal.state_at(400).at_ms,
            ..told.into_iter().next().unwrap()
        };
        assert!(!later.goes_back(&told));
        later.hear(&told);
        let list = later.list(&rehearsal.file("program", 300, 200), []);
        let expected = [
            (0, 100, "cam3", "cam3", 0.0, true),
            (100, 200, "cam4", "cam4", 0.0, true),
        ];
        assert_eq!(on_air(&list), expected);
        assert_eq!(graphics(&list), [("presenter", 0, 200, true)]);

        // A step that breaks no file changes the order of nothing.
        cuts.hear(&State {
            at_ms: rehearsal.state_at(980).at_ms,
            ..told
        });
        let list = cuts.list(&rehearsal.file("program", 990, 100), []);
        let expected = [
            (0, 10, "cam2", "cam2", 0.0, true),
            (10, 100, "cam4", "cam4", 0.0, true),
        ];
        assert_eq!(on_air(&list), expected);
    }

    #[test]
    fn what_was_before_can_be_forgotten() {
        let mut rehearsal = Rehearsal::new();
        let commands = vec![
            (10, cut("cam2")),
            (20, cg("sp-program", true)),
            (30, cg("presenter", true)),
            (60, cg("sp-program", false)),
            (100, cut("cam5")),
        ];
        let mut cuts = heard(&mut rehearsal, commands);
        let old = (rehearsal.slot(1), rehearsal.slot(2));
        cuts.past.gaps.push(old);
        let program = rehearsal.file("program", 100, 50);
        let before = cuts.list(&program, []);
        assert_eq!(on_air(&before), [(0, 50, "cam5", "cam5", 0.0, true)]);
        assert_eq!(graphics(&before), [("presenter", 0, 50, true)]);
        cuts.forget();
        let Past {
            shots,
            layers,
            gaps,
            ..
        } = cuts.past();
        assert_eq!((shots.len(), layers.len(), gaps.len()), (1, 1, 0));
        assert_eq!(cuts.list(&program, []), before);
    }

    /// As the files have it.
    fn time_of(picture: u64) -> u64 {
        picture * 1000 / 30
    }

    /// As `ffmpeg -ss` does it: the first picture that is not before the time.
    fn picture_at(seconds: f64) -> u64 {
        let ms = (seconds * 1000.0).round() as u64;
        (0..).find(|n| time_of(*n) >= ms).unwrap()
    }

    #[test]
    fn the_times_of_a_piece_find_all_its_pictures_and_no_other() {
        let cuts = Cuts::new(Rehearsal::new().grid);
        for from in 100..130_u64 {
            for to in from + 1..from + 40 {
                let [start, end] = [from, to].map(|picture| cuts.seconds(picture));
                assert_eq!(picture_at(start), from);
                // It counts the length of the piece from the first picture that it found.
                let end = end - start + time_of(from) as f64 / 1000.0;
                assert_eq!(picture_at(end), to, "from {from}");
            }
        }
    }

    #[test]
    fn a_time_less_the_start_of_a_camera_finds_the_picture_in_its_file() {
        let cuts = Cuts::new(Rehearsal::new().grid);
        for starts_at in [-91, -2, -1, 0, 1, 2, 3, 91] {
            let off = cuts.rounded_up(starts_at);
            for picture in 100..200_u64 {
                let there = picture.checked_add_signed(-starts_at).unwrap();
                let found = picture_at(cuts.seconds(picture) - off);
                assert_eq!(found, there, "{picture} from {starts_at}");
            }
        }
    }

    #[test]
    fn two_recordings_overlap_when_they_have_the_same_picture() {
        let rehearsal = Rehearsal::new();
        let program = rehearsal.file("program", 100, 50);
        let overlaps =
            [(50, 50), (50, 51), (120, 5), (149, 9), (150, 9)].map(|(first, pictures)| {
                let camera = rehearsal.file("cam2", first, pictures);
                assert_eq!(program.overlaps(&camera), camera.overlaps(&program));
                camera.overlaps(&program)
            });
        assert_eq!(overlaps, [false, true, true, true, false]);
        // One that has only its file yet has nothing to show.
        assert!(!program.overlaps(&rehearsal.file("cam2", 120, 0)));
    }
}
