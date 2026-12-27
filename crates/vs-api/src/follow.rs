use std::sync::Arc;

use crate::{Change, ErrorInfo, Outcome, ServerMessage, State};

/// The state of vswitcher as a client knows it from the messages. It has no connection of its own, so our
/// programs and the page in a browser follow vswitcher in the same way.
#[derive(Clone, Debug, Default)]
pub struct Follower {
    state: Option<Arc<State>>,
}

/// What a message means for the client.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    State(Arc<State>),
    /// Something was missed. The client asks for the whole state ([`crate::ClientMessage::State`]).
    Gap,
    /// The answer to the command with this `id`.
    Answer {
        id: String,
        outcome: Outcome,
    },
    /// vswitcher could not read what the client sent.
    Error(ErrorInfo),
    /// There is nothing new.
    Nothing,
}

impl Follower {
    /// Reads a message. An error says that it is not from this API.
    pub fn hear(&mut self, message: &str) -> serde_json::Result<Heard> {
        let new = match serde_json::from_str(message)? {
            ServerMessage::State { state } => *state,
            ServerMessage::Change(change) => {
                match self.state.as_ref().filter(|s| s.rev + 1 == change.rev) {
                    Some(before) => before.with(change)?,
                    None => return Ok(Heard::Gap),
                }
            }
            ServerMessage::Result { id, outcome } => return Ok(Heard::Answer { id, outcome }),
            ServerMessage::Error { error } => return Ok(Heard::Error(error)),
            ServerMessage::Alive { .. } | ServerMessage::Unknown => return Ok(Heard::Nothing),
        };
        let new = Arc::new(new);
        self.state = Some(Arc::clone(&new));
        Ok(Heard::State(new))
    }
}

impl State {
    /// The state after a change.
    fn with(&self, change: Change) -> serde_json::Result<Self> {
        let mut state = serde_json::to_value(self)?;
        for (field, value) in change.set {
            state[field] = value;
        }
        state["rev"] = change.rev.into();
        state["atMs"] = change.at_ms.into();
        serde_json::from_value(state)
    }
}
