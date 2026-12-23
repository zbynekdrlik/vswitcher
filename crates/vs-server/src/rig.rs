//! dcontroller's contract for the services on the rig, version 2 (`docs/rig-service-contract.md` there): how
//! vswitcher is, its settings, and a switch. dcontroller's Map reads every service in this one way. Whoever wants
//! more has API v1.

pub(crate) mod config;

use std::fmt;

use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{info, warn};
use vs_api::*;

use crate::parts::NotSwitched;
use crate::reply::Who;
use crate::{App, Machine};

/// What runs here and how it is.
#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct Status {
    app: &'static str,
    version: String,
    /// Another one with every start of the server.
    run_id: String,
    health: Health,
    /// Sentences for people, in Slovak.
    problems: Vec<String>,
    /// The version of the contract.
    contract: u32,
    /// Not here when the box does not say which one it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    machine: Option<Machine>,
    state: OnOff,
    /// Whether `PUT /api/state` can turn it off and on.
    switchable: bool,
    links: Vec<Link>,
    /// The same as `app`, and the one below is the name of the machine: they were here before the contract.
    name: &'static str,
    #[serde(rename = "box")]
    box_name: String,
    #[serde(rename = "uptimeS")]
    uptime_s: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Health {
    Ok,
    Warn,
    Bad,
}

/// Whether vswitcher does its work. The server answers in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum OnOff {
    On,
    Off,
}

/// A connection to another machine of the rig.
#[derive(Debug, Serialize, JsonSchema)]
struct Link {
    id: String,
    /// The other machine.
    to: String,
    kind: Way,
    /// `up` when pictures come from there.
    direction: &'static str,
    health: Health,
    problems: Vec<String>,
    detail: String,
}

impl Link {
    fn of(camera: &Reception) -> Self {
        let mut detail = format!("{}: snímky: prijaté {}", camera.address, camera.received);
        for (what, count) in [
            ("poškodené", camera.damaged),
            ("stratené", camera.lost),
            ("nezobrazené", Some(camera.dropped)),
            ("zopakované", Some(camera.repeated)),
        ] {
            detail.extend(count.map(|count| format!(", {what} {count}")));
        }
        let is_well = camera.signal == Signal::Ok;
        Self {
            id: format!("camera/{}", camera.camera),
            to: camera.camera.to_string(),
            kind: camera.way,
            direction: "up",
            health: if is_well { Health::Ok } else { Health::Warn },
            problems: match is_well {
                true => Vec::new(),
                false => vec![vs_words::signal(camera.signal).into()],
            },
            detail,
        }
    }
}

/// Whether a source is in the program, alone or over something.
fn is_seen(source: &SourceId, state: &State) -> bool {
    let is_moderatori = state.program.as_str() == "moderatori";
    let is_on = |layer| state.cg.get(&layer).is_some_and(|cg| cg.state.is_on());
    let is_over = match source.as_str() {
        // CG is not shown over Moderatori, which has a layer of its own.
        "presenter" => !is_moderatori && is_on(CgLayer::Presenter),
        "sp-program" => !is_moderatori && is_on(CgLayer::SpProgram),
        _ => false,
    };
    let is_own = is_moderatori && state.moderatori.over.as_ref() == Some(source);
    *source == state.program || state.tally.program.contains(source) || is_over || is_own
}

/// How vswitcher is, and why. That a source has no picture is told here only when it is seen: between the services
/// the cameras are off, and so are the computers with the pages and Resolume. A camera has it at its link anyway,
/// and the operator sees all of them on the page of vswitcher.
fn judge(state: &State) -> (Health, Vec<String>) {
    let is_quiet = |alert: &&Alert| {
        let is_signal = matches!(alert.code, AlertCode::SourceLost | AlertCode::SourceLate);
        let source = alert.source.as_ref();
        is_signal && source.is_some_and(|source| !is_seen(source, state))
    };
    let told: Vec<_> = state.alerts.iter().filter(|a| !is_quiet(a)).collect();
    let health = told.iter().map(|alert| match alert.code {
        // It cannot be made good afterwards.
        AlertCode::NotRecording => Health::Bad,
        _ => Health::Warn,
    });
    let texts = told.iter().map(|alert| alert.text.clone()).collect();
    (health.max().unwrap_or(Health::Ok), texts)
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/state", put(switch))
        .route("/api/config", get(config::read).put(config::write))
        .route("/api/schema", get(config::schema))
        .route("/api/sources", get(config::sources))
}

pub(crate) async fn status(Shared(app): Shared<App>) -> Json<Status> {
    Json(look(&app).await)
}

async fn look(app: &App) -> Status {
    let mut problems = Vec::new();
    let mut health = Health::Ok;
    let wanted = async {
        match &app.about.parts {
            Some(parts) => parts.are_on().await,
            None => Ok(true),
        }
    };
    let (wanted, state, cameras) = tokio::join!(wanted, app.link.watch(), app.link.cameras());
    // One that answers holds the devices, whoever started it.
    let is_on = state.is_ok() || !matches!(wanted, Ok(false));
    match wanted {
        Ok(false) if is_on => {
            health = Health::Warn;
            problems.push("Program strihu beží, hoci vswitcher je vypnutý".into());
        }
        Ok(_) => {}
        Err(e) => {
            health = Health::Warn;
            problems.push(format!("Nevedno, či vswitcher beží: {e:#}"));
        }
    }
    let mut links = Vec::new();
    if is_on {
        let (now, why) = match state {
            Ok(watch) => judge(&watch.state),
            Err(_) => (Health::Bad, vec!["Program strihu neodpovedá".into()]),
        };
        health = health.max(now);
        problems.extend(why);
        links.extend(cameras.unwrap_or_default().iter().map(Link::of));
    }
    let machine = app.about.machine.machine().ok();
    if machine.is_none() {
        health = health.max(Health::Warn);
        problems.push("Počítač nehovorí, ktorý to je (/etc/mediabox/machine.json)".into());
    }
    Status {
        app: "vswitcher",
        version: app.about.version.clone(),
        run_id: app.run_id.clone(),
        health,
        problems,
        contract: 2,
        name: "vswitcher",
        box_name: machine.as_ref().map(|m| m.name.clone()).unwrap_or_default(),
        machine,
        state: if is_on { OnOff::On } else { OnOff::Off },
        switchable: app.about.parts.is_some(),
        links,
        uptime_s: app.started.elapsed().as_secs(),
    }
}

/// Why something was not done, as the contract wants it.
#[derive(Debug)]
pub(crate) struct Refused(StatusCode, String);

impl Refused {
    fn wrong(why: impl fmt::Display) -> Self {
        Self(StatusCode::BAD_REQUEST, why.to_string())
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    state: OnOff,
}

/// Turns vswitcher on or off and answers how it is afterwards.
pub(crate) async fn switch(
    Shared(app): Shared<App>,
    who: Who,
    body: Bytes,
) -> Result<(StatusCode, Json<Status>), Refused> {
    let Wanted { state } = serde_json::from_slice(&body).map_err(Refused::wrong)?;
    to_the_end(async move { turn(&app, &who, state).await }).await
}

/// Goes on also when the client leaves before that.
async fn to_the_end<T: Send + 'static>(
    work: impl Future<Output = Result<T, Refused>> + Send + 'static,
) -> Result<T, Refused> {
    let broken = |e| Err(Refused(StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")));
    tokio::spawn(work).await.unwrap_or_else(broken)
}

async fn turn(app: &App, who: &Who, state: OnOff) -> Result<(StatusCode, Json<Status>), Refused> {
    let Some(parts) = &app.about.parts else {
        return Err(Refused::wrong("this vswitcher cannot be switched off"));
    };
    info!(client = %who, "vswitcher is to be turned {state:?}");
    if let Err(e) = parts.switch(state == OnOff::On).await {
        let (code, why) = match e {
            NotSwitched::Other => (StatusCode::CONFLICT, "another change runs".into()),
            NotSwitched::Failed(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        };
        warn!(client = %who, "it was not turned {state:?}: {why}");
        return Err(Refused(code, why));
    }
    let status = look(app).await;
    info!(client = %who, "vswitcher is {:?} now, {:?}", status.state, status.health);
    Ok((StatusCode::ACCEPTED, Json(status)))
}
