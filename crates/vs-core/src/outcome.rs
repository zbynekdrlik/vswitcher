use jiff::ZonedDateTime;
use vs_api::{Change, Done, ErrorCode, Failed, SourceId};

use crate::Look;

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
