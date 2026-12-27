//! What the operator does over the multiview, made into commands. The window on the strih and the page in a browser
//! ask the same [`Hand`], so a click on a field means the same in both. The keys and the bar are the window's.
//!
//! It has no clock of its own: a browser has no [`std::time::Instant`]. Every time is how long it is since some moment,
//! always the same one.

use std::time::Duration;

use vs_api::{
    CgArgs, Command, Layout, ModeratoriArgs, PreviewArgs, ProgramArgs, Source, SourceId,
    SourceKind, State, Switch, TakeArgs, TransitionKind,
};
use vs_look::{is_layer, spots};

/// The longest time between the two presses of a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(300);

/// What a button of the control bar does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Turns a source of CG on or off.
    Cg(SourceId),
    Take(TransitionKind),
    /// The next camera that is clicked goes to Moderatori. Once more, and it does not.
    ChooseModeratori,
}

/// A key that means something here.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    last: Option<(usize, SourceId, Duration)>,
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
        since: Duration,
        now: Duration,
    ) -> Option<Command> {
        let known = picked(source, state)?;
        let source = &known.id;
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
            let apart = now.checked_sub(at);
            is_same && apart.is_some_and(|apart| apart <= DOUBLE_CLICK)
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

/// The source that a click on a field with this in it means. `None` when there is nothing to choose.
pub fn picked<'a>(shown: &SourceId, state: &'a State) -> Option<&'a Source> {
    // Grading is no source, but the one that shading looks at is.
    let id = match shown.as_str() {
        "grading" => &state.grading.source,
        _ => shown,
    };
    let source = state.sources.iter().find(|source| source.id == *id)?;
    (!is_layer(id, state)).then_some(source)
}

/// The number of the field at a place in the view, and what it shows. The place is in pixels of the view.
pub fn field_at(layout: &Layout, x: f64, y: f64) -> Option<(usize, SourceId)> {
    let is_in = |at: f64, start: u32, length: u32| {
        (f64::from(start)..f64::from(start + length)).contains(&at)
    };
    let mut all = spots(layout).into_iter().enumerate();
    let (number, spot) = all.find(|(_, s)| is_in(x, s.x, s.width) && is_in(y, s.y, s.height))?;
    Some((number, spot.source?))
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
