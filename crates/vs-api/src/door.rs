use std::marker::PhantomData;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wstack_state::{Api, Code, Never, Word};

use crate::{Command, ErrorCode, Level, State, Warning};

pub use wstack_state::Change;

/// vswitcher's types for the door that it shares with other applications (`wstack-state`). `Ask` is what the server
/// asks the owner of the state for beside that (`vs-link`), and a client needs none of it.
pub struct Vswitcher<Ask = Never>(PhantomData<Ask>);

impl<Ask: Word> Api for Vswitcher<Ask> {
    const NAME: &'static str = "vswitcher";
    type State = State;
    type Command = Command;
    type Warning = Warning;
    type Code = ErrorCode;
    type Told = Told;
    type Ask = Ask;
}

/// The answer to a command.
pub type Outcome = wstack_state::Outcome<ErrorCode, Warning>;
/// vswitcher has done it. A fade has started; its end comes as a change of state.
pub type Done = wstack_state::Done<Warning>;
pub type Failed = wstack_state::Failed<ErrorCode>;
/// What a client sends over the WebSocket, beside what it tells ([`Told`]).
pub type ClientMessage = wstack_state::ClientMessage<Command>;
/// What vswitcher sends over the WebSocket.
pub type ServerMessage = wstack_state::ServerMessage<State, ErrorCode, Warning>;
/// The state of vswitcher as a client knows it from the messages.
pub type Follower = wstack_state::Follower<Vswitcher>;
/// What a message means for the client.
pub type Heard = wstack_state::Heard<State, ErrorCode, Warning>;

/// What a client tells over the WebSocket without an answer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Told {
    /// How loud the program is. Only the part of vswitcher that takes its sound sends this, many times a second.
    /// There is no answer, and only the newest one counts.
    Level(Level),
}

impl wstack_state::State for State {
    fn rev(&self) -> u64 {
        self.rev
    }
}

impl Code for ErrorCode {
    const BAD_REQUEST: Self = Self::BadRequest;
    const NOT_SUPPORTED: Self = Self::NotSupported;
    const UNAVAILABLE: Self = Self::Unavailable;

    fn status(self) -> u16 {
        match self {
            Self::BadRequest | Self::WrongKind => 400,
            Self::ForeignPage => 403,
            Self::UnknownSource | Self::NotFound => 404,
            Self::TransitionActive | Self::InUse | Self::Exists | Self::Full => 409,
            Self::Unknown => 500,
            Self::NotSupported => 501,
            Self::Unavailable => 503,
        }
    }
}
