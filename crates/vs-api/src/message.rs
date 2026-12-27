use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Command, ErrorInfo, Level, Outcome, State};

/// What a client sends over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClientMessage {
    /// Says who the client is, for the log.
    Hello { client: String },
    /// Asks for the whole state again.
    State,
    /// Asks for something; the answer is a `result` with the same `id`.
    Command {
        id: String,
        #[serde(flatten)]
        command: Command,
    },
    /// How loud the program is. Only the part of vswitcher that takes its sound sends this, many times a second.
    /// There is no answer, and only the newest one counts.
    Level(Level),
}

/// What vswitcher sends over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMessage {
    /// The whole state: the first message, and again whenever changes were missed.
    State {
        state: Box<State>,
    },
    Change(Change),
    /// The answer to a command. The change it made has been sent before it.
    Result {
        id: String,
        #[serde(flatten)]
        outcome: Outcome,
    },
    /// A message that could not be read and had no `id` to answer to.
    Error {
        error: ErrorInfo,
    },
    /// Every second. Nothing for three seconds means the connection is dead.
    Alive {
        rev: u64,
    },
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// The parts of the state that changed, each of them whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// The number of the state after this change, always one more than before it.
    pub rev: u64,
    /// The time of the picture of the program from which on it holds, see [`State::at_ms`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// The new values of the changed top-level fields of the state.
    pub set: Map<String, Value>,
}
