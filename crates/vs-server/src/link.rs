use std::time::Duration;

use jiff::ZonedDateTime;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::timeout;
use vs_api::{Change, Command, ErrorCode, Failed, Layout, Outcome, Settings, State, ViewId};

/// The longest wait for the owner of the switcher. It answers within a frame when it is well.
const PATIENCE: Duration = Duration::from_secs(2);

/// What the server asks the owner of the switcher for.
#[derive(Debug)]
pub enum Request {
    Command {
        command: Command,
        /// When it came. The local time needs files from the disk, and the owner must not wait for those.
        clock: ZonedDateTime,
        reply: oneshot::Sender<Outcome>,
    },
    SetSettings {
        settings: Settings,
        reply: oneshot::Sender<Outcome>,
    },
    SetView {
        view: ViewId,
        layout: Layout,
        reply: oneshot::Sender<Outcome>,
    },
    Settings {
        reply: oneshot::Sender<Settings>,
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
            Self::Command { reply, .. }
            | Self::SetSettings { reply, .. }
            | Self::SetView { reply, .. } => reply.is_closed(),
            Self::Settings { reply } => reply.is_closed(),
            Self::Watch { reply } => reply.is_closed(),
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

/// The server's end of the channel to the owner of the switcher.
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

    /// Waits until the owner is gone. Nothing works any more then.
    pub async fn closed(&self) {
        self.requests.closed().await;
    }

    pub async fn command(&self, command: Command) -> Outcome {
        let clock = ZonedDateTime::now();
        self.change(|reply| Request::Command {
            command,
            clock,
            reply,
        })
        .await
    }

    pub async fn set_settings(&self, settings: Settings) -> Outcome {
        self.change(|reply| Request::SetSettings { settings, reply })
            .await
    }

    pub async fn set_view(&self, view: ViewId, layout: Layout) -> Outcome {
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

    pub async fn watch(&self) -> Result<Watch, Failed> {
        self.ask(|reply| Request::Watch { reply }).await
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
