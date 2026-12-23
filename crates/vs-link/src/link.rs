use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::timeout;
use vs_api::*;

use crate::socket;

/// The longest wait for the owner of the switcher. It answers within a frame when it is well.
const PATIENCE: Duration = Duration::from_secs(2);

/// The longest wait for the disk. One that is busy with recordings can need seconds.
const DISK: Duration = Duration::from_secs(10);

/// What the server asks the owner of the switcher for.
#[derive(Debug)]
pub enum Request {
    Command {
        command: Command,
        reply: oneshot::Sender<Reply>,
    },
    SetView {
        view: ViewId,
        layout: Layout,
        reply: oneshot::Sender<Reply>,
    },
    Settings {
        reply: oneshot::Sender<Settings>,
    },
    Cameras {
        reply: oneshot::Sender<Vec<Reception>>,
    },
    Watch {
        reply: oneshot::Sender<Watch>,
    },
}

impl Request {
    /// Whether the one who asked has gone or has been told that vswitcher does not answer. Such a
    /// request must not be done: the operator has pressed the button again meanwhile.
    pub fn is_abandoned(&self) -> bool {
        match self {
            Self::Command { reply, .. } | Self::SetView { reply, .. } => reply.is_closed(),
            Self::Settings { reply } => reply.is_closed(),
            Self::Cameras { reply } => reply.is_closed(),
            Self::Watch { reply } => reply.is_closed(),
        }
    }
}

/// What the owner says to a change, at once.
#[derive(Debug)]
pub struct Reply {
    /// Whether it was done. Then the state has it already.
    pub outcome: Outcome,
    /// Where it is told what came of storing it, when it is stored. A slow disk can say it much later.
    pub stored: Option<oneshot::Receiver<Outcome>>,
}

impl From<Outcome> for Reply {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            stored: None,
        }
    }
}

impl Reply {
    /// The last word: that it is on the disk too, when it is stored.
    pub async fn last(self) -> Outcome {
        let Some(stored) = self.stored else {
            return self.outcome;
        };
        match timeout(DISK, stored).await {
            Ok(Ok(outcome)) => outcome,
            _ => Outcome::Failed(Failed::new(
                ErrorCode::NotStored,
                "it holds now, but the disk does not answer",
            )),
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
        self.begin(command).await.last().await
    }

    /// Does not wait for the disk.
    pub async fn begin(&self, command: Command) -> Reply {
        self.change(|reply| Request::Command { command, reply })
            .await
    }

    pub async fn set_settings(&self, settings: Settings) -> Outcome {
        self.command(Command::Settings(Box::new(settings))).await
    }

    pub async fn set_view(&self, view: ViewId, layout: Layout) -> Reply {
        self.change(|reply| Request::SetView {
            view,
            layout,
            reply,
        })
        .await
    }

    pub async fn settings(&self) -> Result<Settings, Failed> {
        self.ask(|reply| Request::Settings { reply }).await
    }

    pub async fn cameras(&self) -> Result<Vec<Reception>, Failed> {
        self.ask(|reply| Request::Cameras { reply }).await
    }

    pub async fn watch(&self) -> Result<Watch, Failed> {
        self.ask(|reply| Request::Watch { reply }).await
    }

    async fn change(&self, request: impl FnOnce(oneshot::Sender<Reply>) -> Request) -> Reply {
        let asked = self.ask(request).await;
        asked.unwrap_or_else(|failed| Outcome::Failed(failed).into())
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
