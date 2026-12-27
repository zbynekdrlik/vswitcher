use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::timeout;
use vs_api::*;
use vs_core::LutTable;

use crate::socket;

/// The longest wait for the owner of the switcher. It answers within a frame when it is well, and dcontroller
/// and the icon wait only 2 s for the server that says it does not.
const PATIENCE: Duration = Duration::from_secs(1);

/// What the server asks the owner of the switcher for.
#[derive(Debug)]
pub enum Request {
    Command {
        command: Command,
        reply: oneshot::Sender<Outcome>,
    },
    SetView {
        view: ViewId,
        layout: Layout,
        reply: oneshot::Sender<Outcome>,
    },
    /// Adds an own LUT or changes it. `table` was made of its file before, so that nobody who makes pictures has to
    /// read it.
    SetLut {
        lut: Lut,
        table: LutTable,
        /// Only when there is none with this id yet.
        new: bool,
        reply: oneshot::Sender<Outcome>,
    },
    Settings {
        reply: oneshot::Sender<Settings>,
    },
    /// All of the commands, or none, while everything is as it was read. It is answered with `None` when it is not.
    Replace {
        read: Box<Kept>,
        commands: Vec<Command>,
        reply: oneshot::Sender<Option<Outcome>>,
    },
    Cameras {
        reply: oneshot::Sender<Vec<Reception>>,
    },
    /// Whether vswitcher keeps up.
    Performance {
        reply: oneshot::Sender<Performance>,
    },
    /// The sound of the program and what came of it.
    Sound {
        reply: oneshot::Sender<CountedSound>,
    },
    Watch {
        reply: oneshot::Sender<Watch>,
    },
    /// How loud the program is. It is answered so that the next one comes only when this one was taken.
    Level {
        level: Level,
        reply: oneshot::Sender<Outcome>,
    },
}

/// What another service keeps of vswitcher and can put back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub settings: Settings,
    /// What is in every scene, as the state has it.
    pub scenes: BTreeMap<SourceId, Vec<SceneItem>>,
}

impl Request {
    /// Whether the one who asked has gone or has been told that vswitcher does not answer. Such a
    /// request must not be done: the operator has pressed the button again meanwhile.
    pub fn is_abandoned(&self) -> bool {
        match self {
            Self::Command { reply, .. }
            | Self::SetView { reply, .. }
            | Self::SetLut { reply, .. } => reply.is_closed(),
            Self::Settings { reply } => reply.is_closed(),
            Self::Replace { reply, .. } => reply.is_closed(),
            Self::Cameras { reply } => reply.is_closed(),
            Self::Performance { reply } => reply.is_closed(),
            Self::Sound { reply } => reply.is_closed(),
            Self::Watch { reply } => reply.is_closed(),
            Self::Level { reply, .. } => reply.is_closed(),
        }
    }
}

/// The state and every change after it. The owner makes both in one step, so nothing is missing
/// between them.
#[derive(Debug)]
pub struct Watch {
    pub state: State,
    pub changes: broadcast::Receiver<Change>,
}

/// The server's end of the way to the owner of vswitcher.
#[derive(Clone, Debug)]
pub struct Link {
    requests: mpsc::Sender<Request>,
}

impl Link {
    /// The link and the end where the owner takes the requests.
    pub fn new() -> (Self, mpsc::Receiver<Request>) {
        let (requests, taken) = mpsc::channel(64);
        (Self { requests }, taken)
    }

    /// The link to an owner in another process, which listens at `path`. It need not be there yet, and it can go
    /// and come again: whoever asks meanwhile hears that vswitcher does not answer.
    pub fn to(path: PathBuf) -> Self {
        let (link, requests) = Self::new();
        tokio::spawn(socket::carry(path, requests));
        link
    }

    /// Waits until the owner is gone. Nothing works any more then.
    pub async fn closed(&self) {
        self.requests.closed().await;
    }

    pub async fn command(&self, command: Command) -> Outcome {
        self.change(|reply| Request::Command { command, reply })
            .await
    }

    pub async fn set_settings(&self, settings: Settings) -> Outcome {
        self.command(Command::Settings(Box::new(settings))).await
    }

    pub async fn set_view(&self, view: ViewId, layout: Layout) -> Outcome {
        self.change(|reply| Request::SetView {
            view,
            layout,
            reply,
        })
        .await
    }

    pub async fn set_lut(&self, lut: Lut, table: LutTable, new: bool) -> Outcome {
        self.change(|reply| Request::SetLut {
            lut,
            table,
            new,
            reply,
        })
        .await
    }

    pub async fn settings(&self) -> Result<Settings, Failed> {
        self.ask(|reply| Request::Settings { reply }).await
    }

    /// Does all of the commands in one step, or none. `None` when somebody has changed what was read meanwhile.
    pub async fn replace(&self, read: Kept, commands: Vec<Command>) -> Option<Outcome> {
        let read = Box::new(read);
        let asked = self.ask(|reply| Request::Replace {
            read,
            commands,
            reply,
        });
        asked
            .await
            .unwrap_or_else(|failed| Some(Outcome::Failed(failed)))
    }

    pub async fn cameras(&self) -> Result<Vec<Reception>, Failed> {
        self.ask(|reply| Request::Cameras { reply }).await
    }

    pub async fn performance(&self) -> Result<Performance, Failed> {
        self.ask(|reply| Request::Performance { reply }).await
    }

    pub async fn sound(&self) -> Result<CountedSound, Failed> {
        self.ask(|reply| Request::Sound { reply }).await
    }

    pub async fn watch(&self) -> Result<Watch, Failed> {
        self.ask(|reply| Request::Watch { reply }).await
    }

    /// Says how loud the program is, and waits until it was taken.
    pub async fn level(&self, level: Level) -> Outcome {
        self.change(|reply| Request::Level { level, reply }).await
    }

    async fn change(&self, request: impl FnOnce(oneshot::Sender<Outcome>) -> Request) -> Outcome {
        self.ask(request).await.unwrap_or_else(Outcome::Failed)
    }

    async fn ask<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<T>) -> Request,
    ) -> Result<T, Failed> {
        let (reply, answer) = oneshot::channel();
        let asked = async {
            self.requests.send(request(reply)).await.ok()?;
            answer.await.ok()
        };
        match timeout(PATIENCE, asked).await {
            Ok(Some(answer)) => Ok(answer),
            _ => Err(Failed::new(
                ErrorCode::Unavailable,
                "vswitcher does not answer",
            )),
        }
    }
}
