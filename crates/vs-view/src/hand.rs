use std::time::{Duration, Instant};

use vs_api::{
    CgArgs, CgLayer, Command, ModeratoriArgs, PreviewArgs, ProgramArgs, SourceId, SourceKind,
    State, Switch, TakeArgs, TransitionKind,
};

/// The longest time between the two presses of a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(300);

/// What a button of the control bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Turns a layer of CG on or off.
    Cg(CgLayer),
    Take(TransitionKind),
    /// The next camera that is clicked goes to Moderatori. Once more, and it does not.
    ChooseModeratori,
}

/// A key that means something here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Puts a camera, counted from 1, in preview, or straight to program.
    Camera {
        number: usize,
        program: bool,
    },
    Action(Action),
    /// No camera for Moderatori after all.
    Cancel,
}

/// What the operator does with the mouse and the keyboard, made into commands.
#[derive(Debug, Default)]
pub struct Hand {
    /// The field that was clicked last, what it showed, and when at the earliest.
    last: Option<(usize, SourceId, Instant)>,
    is_choosing: bool,
}

impl Hand {
    /// Whether the next camera is for Moderatori.
    pub fn is_choosing(&self) -> bool {
        self.is_choosing
    }

    /// A press on a field of the multiview, given by its number and what it shows. It happened between
    /// `since` and `now`: a window that is busy learns of it later.
    pub fn field(
        &mut self,
        field: usize,
        source: &SourceId,
        state: &State,
        since: Instant,
        now: Instant,
    ) -> Option<Command> {
        // Grading is no source, but the one that shading looks at is.
        let source = match source.as_str() {
            "grading" => &state.grading.source,
            _ => source,
        };
        let known = state.sources.iter().find(|s| s.id == *source)?;
        if self.is_choosing {
            if known.kind != SourceKind::Camera {
                return None;
            }
            return Some(self.choose(source));
        }
        // Two clicks that waited together may have been far apart. They must not cut, and neither must one on a
        // field that shows something else by now.
        let is_second = self.last.take().is_some_and(|(before, shown, at)| {
            let is_same = before == field && shown == *source;
            is_same && now.saturating_duration_since(at) <= DOUBLE_CLICK
        });
        if is_second {
            return Some(to_program(source));
        }
        self.last = Some((field, source.clone(), since));
        Some(to_preview(source))
    }

    pub fn action(&mut self, action: Action, state: &State) -> Option<Command> {
        // Whatever is pressed between two clicks, they are not a double click.
        self.last = None;
        match action {
            Action::Cg(layer) => {
                let now = state.cg.get(&layer)?.state;
                Some(Command::Cg(CgArgs {
                    layer,
                    on: Switch::Set(!now.is_on()),
                    fade_ms: None,
                }))
            }
            Action::Take(kind) => Some(Command::Take(TakeArgs {
                kind,
                duration_ms: None,
            })),
            Action::ChooseModeratori => {
                self.is_choosing = !self.is_choosing;
                None
            }
        }
    }

    pub fn key(&mut self, key: Key, state: &State) -> Option<Command> {
        match key {
            Key::Camera { number, program } => {
                self.last = None;
                let mut cameras = state
                    .sources
                    .iter()
                    .filter(|s| s.kind == SourceKind::Camera);
                let source = &cameras.nth(number.checked_sub(1)?)?.id;
                Some(if self.is_choosing {
                    self.choose(source)
                } else if program {
                    to_program(source)
                } else {
                    to_preview(source)
                })
            }
            Key::Action(action) => self.action(action, state),
            Key::Cancel => {
                self.is_choosing = false;
                None
            }
        }
    }

    /// The camera that was awaited.
    fn choose(&mut self, camera: &SourceId) -> Command {
        self.is_choosing = false;
        Command::Moderatori(ModeratoriArgs {
            camera: camera.clone(),
        })
    }
}

fn to_preview(source: &SourceId) -> Command {
    Command::Preview(PreviewArgs {
        source: source.clone(),
    })
}

fn to_program(source: &SourceId) -> Command {
    Command::Program(ProgramArgs {
        source: source.clone(),
        kind: TransitionKind::Cut,
        duration_ms: None,
    })
}
