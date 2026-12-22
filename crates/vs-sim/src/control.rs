use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::put;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use vs_api::{ErrorCode, Failed, Signal, SourceId};

use crate::Simulator;
use crate::owner::Pretend;

/// The body of `PUT /sim/sources/{id}/signal`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SetSignal {
    pub signal: Signal,
}

/// Makes a source pretend: a camera that loses its picture and gets it back.
#[derive(Clone, Debug)]
pub struct Control(mpsc::Sender<Pretend>);

impl Control {
    pub async fn set_signal(&self, source: SourceId, signal: Signal) -> Result<(), Failed> {
        let gone = |_| Failed::new(ErrorCode::Unavailable, "the simulator has ended");
        let (reply, answer) = oneshot::channel();
        let pretend = Pretend {
            source,
            signal,
            reply,
        };
        self.0
            .send(pretend)
            .await
            .map_err(|_| Failed::new(ErrorCode::Unavailable, "the simulator has ended"))?;
        answer.await.map_err(gone)?
    }
}

impl From<&Simulator> for Control {
    fn from(simulator: &Simulator) -> Self {
        Self(simulator.pretend.clone())
    }
}

/// What only the simulator has, apart from the API of vswitcher.
pub fn router(control: Control) -> Router {
    Router::new()
        .route("/sim/sources/{id}/signal", put(set_signal))
        .with_state(control)
}

async fn set_signal(
    State(control): State<Control>,
    Path(source): Path<SourceId>,
    Json(body): Json<SetSignal>,
) -> Result<StatusCode, (StatusCode, Json<Failed>)> {
    match control.set_signal(source, body.signal).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(failed) => Err((StatusCode::BAD_REQUEST, Json(failed))),
    }
}
