use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Command, Outcome, State};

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
}

/// What the mixer sends over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMessage {
    /// The whole state: the first message, and again whenever changes were missed.
    State {
        state: Box<State>,
    },
    Change(Change),
    Result {
        id: String,
        #[serde(flatten)]
        outcome: Outcome,
    },
    /// Every second. Nothing for three seconds means the connection is dead.
    Alive {
        rev: u64,
    },
}

/// The parts of the state that changed, each of them whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    /// The number of the state after this change, always one more than before it.
    pub rev: u64,
    /// The new values of the changed top-level fields of the state.
    pub set: Map<String, Value>,
}
