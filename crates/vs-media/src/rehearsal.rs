//! Pretended recordings for the tests of the lists: the real logic of vswitcher, moved from picture to picture, and the
//! files that would be recorded meanwhile.

use jiff::ZonedDateTime;
use rig_core::slots::{Grid, Slot};
use vs_api::{
    CgArgs, Command, ModeratoriArgs, ProgramArgs, SceneArgs, SceneItem, State, Switch,
    TransitionKind,
};
use vs_core::Switcher;

use crate::cuts::Footage;

/// All pictures are counted from here.
const START: &str = "2026-12-27T10:00:00+01:00[Europe/Bratislava]";

pub(crate) struct Rehearsal {
    pub grid: Grid,
    pub switcher: Switcher,
    picture: u64,
}

impl Rehearsal {
    /// Camera 1 is in program.
    pub fn new() -> Self {
        Self {
            grid: Grid::new(30.try_into().unwrap()),
            switcher: Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap(),
            picture: 0,
        }
    }

    pub fn slot(&self, picture: u64) -> Slot {
        let start: ZonedDateTime = START.parse().unwrap();
        Slot(start.timestamp().as_second() as u64 * self.grid.rate() + picture)
    }

    /// The state as it is told in this picture.
    pub fn state_at(&self, picture: u64) -> State {
        let at_ms = self.grid.start_ns(self.slot(picture)) / 1_000_000;
        State {
            at_ms: Some(at_ms as u64),
            ..self.switcher.state()
        }
    }

    /// Goes on to the picture and does the command there. Gives every state that is told on the way.
    pub fn at(&mut self, picture: u64, command: Command) -> Vec<State> {
        let mut told = self.until(picture);
        let applied = self.switcher.apply(command, picture).unwrap();
        told.extend(applied.change.map(|_| self.state_at(picture)));
        told
    }

    pub fn until(&mut self, picture: u64) -> Vec<State> {
        let mut told = Vec::new();
        for now in self.picture..=picture {
            let change = self.switcher.step(now);
            told.extend(change.map(|_| self.state_at(now)));
        }
        self.picture = picture;
        told
    }

    /// A file whose first picture is this one. Its name says when that is.
    pub fn file(&self, source: &str, first: u64, pictures: u64) -> Footage {
        let first = self.slot(first);
        let start: ZonedDateTime = START.parse().unwrap();
        let at = jiff::Timestamp::from_nanosecond(self.grid.start_ns(first).into()).unwrap();
        let start = at.to_zoned_datetime(start.time_zone().clone());
        let name = start.strftime("%Y-%m-%d %H-%M-%S");
        Footage {
            source: source.into(),
            file: match source {
                "program" => format!("{name}.mkv"),
                camera => format!("{name} {camera}.mkv"),
            },
            first,
            start,
            size: (1920, 1080),
            pictures,
        }
    }
}

pub(crate) fn cut(source: &str) -> Command {
    Command::Program(ProgramArgs {
        source: source.into(),
        kind: TransitionKind::Cut,
        duration_ms: None,
    })
}

pub(crate) fn fade(source: &str, ms: u32) -> Command {
    Command::Program(ProgramArgs {
        source: source.into(),
        kind: TransitionKind::Fade,
        duration_ms: Some(ms),
    })
}

pub(crate) fn cg(layer: &str, on: bool) -> Command {
    Command::Cg(CgArgs {
        layer: layer.into(),
        on: Switch::Set(on),
        fade_ms: None,
    })
}

pub(crate) fn moderatori(camera: &str) -> Command {
    let camera = camera.into();
    Command::Moderatori(ModeratoriArgs { camera })
}

/// A new scene with this camera in it.
pub(crate) fn scene(id: &str, name: &str, camera: &str) -> Command {
    Command::Scene(SceneArgs {
        scene: id.into(),
        name: Some(name.into()),
        items: vec![SceneItem::on(camera), SceneItem::on("cg")],
        new: true,
    })
}
