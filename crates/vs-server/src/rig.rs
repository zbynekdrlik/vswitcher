//! dcontroller's contract for the services on the rig, version 2 (`docs/rig-service-contract.md` there): how
//! vswitcher is, its settings, and a switch. dcontroller's Map reads every service in this one way. Whoever wants
//! more has API v1.

pub(crate) mod config;

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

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
use url::Url;
use vs_api::*;
use vs_core::Look;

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
    /// Whether pictures come from each source, by its name. Empty while vswitcher is off, and while its engine does
    /// not answer, which is `bad`.
    sources: BTreeMap<SourceId, Signal>,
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

impl Health {
    /// Of a connection.
    fn of(problems: &[String]) -> Self {
        match problems.is_empty() {
            true => Self::Ok,
            false => Self::Warn,
        }
    }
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
    /// The other machine. Of an NDI source the name of its stream, without the machine, and of web pages the host as
    /// their address names it, with its port when that is not the usual one.
    to: String,
    kind: Kind,
    /// `up` when pictures come from there, `down` when they go there.
    direction: &'static str,
    health: Health,
    problems: Vec<String>,
    detail: String,
    /// Only here, and then `off`, when all that comes from there is switched off.
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<OnOff>,
}

/// What a connection carries.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    JpegXs,
    Ndi,
    Web,
    /// What only a newer engine knows.
    Unknown,
}

impl From<Way> for Kind {
    fn from(way: Way) -> Self {
        match way {
            Way::JpegXs => Self::JpegXs,
            Way::Ndi => Self::Ndi,
            Way::Unknown => Self::Unknown,
        }
    }
}

impl Link {
    /// From a camera, in this quality when it comes over JPEG XS.
    fn up(camera: &Reception, quality: Option<Quality>) -> Self {
        let quality = quality.map_or(String::new(), |it| in_words(it) + "; ");
        let mut detail = format!(
            "{}: {quality}snímky: prijaté {}",
            camera.address, camera.received
        );
        // What the camera did not send is no loss on the way.
        let unsent = camera.left_out.unwrap_or(0);
        for (what, count) in [
            ("poškodené", camera.damaged),
            (
                "stratené",
                camera.lost.map(|lost| lost.saturating_sub(unsent)),
            ),
            ("neposlané kamerou", camera.left_out),
            ("nezobrazené", Some(camera.dropped)),
            ("zopakované", Some(camera.repeated)),
        ] {
            detail.extend(count.map(|count| format!(", {what} {count}")));
        }
        let id = format!("camera/{}", camera.camera);
        let to = camera.camera.to_string();
        Self::coming(id, to, camera.way.into(), camera.signal, detail)
    }

    /// From an NDI source, when it is set.
    fn ndi(source: &Source) -> Option<Self> {
        let address = source.address.as_ref()?;
        let id = format!("source/{}", source.id);
        let to = stream_of(address).into();
        let link = || Self::coming(id, to, Kind::Ndi, source.signal, address.clone());
        (source.kind == SourceKind::Ndi).then(link)
    }

    /// From the servers of the pages, one for each of them.
    fn web(state: &State) -> Vec<Self> {
        let mut servers = BTreeMap::<_, Vec<_>>::new();
        for source in state.sources.iter().filter(|s| s.kind == SourceKind::Page) {
            if let Some(server) = source.address.as_deref().and_then(server_of) {
                servers.entry(server).or_default().push(source);
            }
        }
        let link = |(server, pages): (String, Vec<&Source>)| {
            let on: Vec<_> = pages
                .iter()
                .filter(|page| is_wanted(&page.id, state))
                .collect();
            // Not its path, which can have a key in it.
            let names: Vec<_> = pages.iter().map(|page| page.name.as_str()).collect();
            let ill = on.iter().filter(|page| page.signal != Signal::Ok);
            let problems: Vec<_> = ill
                .map(|page| format!("{}: {}", page.name, vs_words::signal(page.signal)))
                .collect();
            Self {
                id: format!("web/{server}"),
                to: server,
                kind: Kind::Web,
                direction: "up",
                health: Health::of(&problems),
                problems,
                detail: names.join(", "),
                state: on.is_empty().then_some(OnOff::Off),
            }
        };
        servers.into_iter().map(link).collect()
    }

    fn coming(id: String, to: String, kind: Kind, signal: Signal, detail: String) -> Self {
        let problems = match signal {
            Signal::Ok => Vec::new(),
            _ => vec![vs_words::signal(signal).into()],
        };
        Self {
            id,
            to,
            kind,
            direction: "up",
            health: Health::of(&problems),
            problems,
            detail,
            state: None,
        }
    }

    /// To the machine that takes the program.
    fn down(stream: &Stream, state: &State) -> Self {
        let unheard = (state.alerts.iter()).find(|alert| alert.code == AlertCode::ProgramUnheard);
        let problems: Vec<_> = unheard
            .map(|alert| alert.text.clone())
            .into_iter()
            .collect();
        let quality = stream.quality.map(|it| format!(": {}", in_words(it)));
        Self {
            id: "program".into(),
            to: machine_at(&stream.address).into(),
            kind: Kind::JpegXs,
            direction: "down",
            health: Health::of(&problems),
            problems,
            detail: format!("{}{}", stream.address, quality.unwrap_or_default()),
            state: None,
        }
    }
}

/// With the unit that dcontroller and vstack write.
fn in_words(quality: Quality) -> String {
    let Quality {
        bits_per_pixel,
        lowest_in_hour,
    } = quality;
    format!("kvalita {bits_per_pixel} bpp, za hodinu najmenej {lowest_in_hour}")
}

/// The name of a machine is the first part of its name in the network.
fn machine_at(address: &str) -> &str {
    let host = address.rsplit_once(':').map_or(address, |(host, _)| host);
    match host.parse::<IpAddr>() {
        Ok(_) => host,
        Err(_) => host.split('.').next().unwrap_or(host),
    }
}

/// The host that a page comes from, in small letters, with the port when it is not the usual one: a computer can have
/// several services.
fn server_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.into(),
    })
}

/// Whether a page is on in a scene, or chosen without one: for the program, the preview, a field of a view or an
/// output over NDI. What is in CG goes on and off all the time.
fn is_wanted(page: &SourceId, state: &State) -> bool {
    let mut items =
        (state.scenes.iter()).flat_map(|(id, items)| items.iter().map(move |it| (id, it)));
    let is_in = |(scene, item): (&SourceId, &SceneItem)| {
        item.source == *page && (item.on || scene.as_str() == SourceId::CG)
    };
    let over_ndi = state.ndi.values().filter(|it| it.on).map(|it| &it.show);
    let areas = state.views.values().flat_map(|view| &view.areas);
    let fields = areas.flat_map(|area| &area.fields);
    let in_views = fields.filter_map(|field| field.source.as_ref());
    let mixed = [&state.program, &state.preview];
    let mut chosen = mixed.into_iter().chain(over_ndi).chain(in_views);
    let shows = |look: Look| look.over.iter().any(|over| over.source == *page);
    items.any(is_in) || chosen.any(|id| Look::of(id, state).is_some_and(shows))
}

/// The name of a stream over NDI without its machine: `SP-program` of `RESOLUME-SNV (SP-program)`. The address can be
/// a part of the whole name.
fn stream_of(address: &str) -> &str {
    let after_machine = || address.split_once(" (").map(|(_, stream)| stream);
    match address.strip_prefix('(').or_else(after_machine) {
        Some(stream) => stream.strip_suffix(')').unwrap_or(stream),
        None => address,
    }
}

/// Whether a source is in the program, alone or over something. The tally has the cameras, also the one that just
/// leaves it.
fn is_seen(source: &SourceId, state: &State) -> bool {
    let over = Look::of_program(state).over;
    state.tally.program.contains(source) || over.iter().any(|over| over.source == *source)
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
    let (wanted, state, cameras, performance) = tokio::join!(
        wanted,
        app.link.watch(),
        app.link.cameras(),
        app.link.performance()
    );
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
    let mut sources = BTreeMap::new();
    if is_on {
        let performance = performance.unwrap_or_default();
        let computer = performance.computer;
        if computer.lacks_memory() {
            let percent = computer.memory_percent.unwrap_or_default();
            health = Health::Warn;
            problems.push(format!("Pamäť strihu je takmer plná: {percent} %"));
        }
        links.extend(cameras.unwrap_or_default().iter().map(|camera| {
            let mut told = performance.cameras.iter();
            let told = told.find(|told| told.camera == camera.camera);
            Link::up(camera, told.and_then(|told| told.quality))
        }));
        let (now, why) = match state {
            Ok(watch) => {
                let state = &watch.state;
                links.extend(state.sources.iter().filter_map(Link::ndi));
                links.extend(Link::web(state));
                let stream = performance.stream.as_ref();
                links.extend(stream.map(|stream| Link::down(stream, state)));
                let signal = |source: &Source| (source.id.clone(), source.signal);
                sources = state.sources.iter().map(signal).collect();
                judge(state)
            }
            Err(_) => (Health::Bad, vec!["Program strihu neodpovedá".into()]),
        };
        health = health.max(now);
        problems.extend(why);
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
        sources,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_camera_did_not_send_is_told_apart_from_what_was_lost() {
        let detail = |lost, left_out| {
            let camera = Reception {
                camera: "cam3".into(),
                way: Way::JpegXs,
                address: "0.0.0.0:7003".into(),
                signal: Signal::Ok,
                received: 900,
                damaged: None,
                lost,
                left_out,
                has_signal: None,
                shown: 899,
                repeated: 15,
                dropped: 1,
                surplus: Some(0),
                off_clock: 0,
                latency_ms: Some(80),
                resends: None,
            };
            let detail = Link::up(&camera, None).detail;
            let words = detail.strip_prefix("0.0.0.0:7003: snímky: prijaté 900, ");
            let words = words.and_then(|words| words.strip_suffix("nezobrazené 1, zopakované 15"));
            words.map(str::to_owned)
        };
        let is = |words: &str| Some(words.to_owned());
        let told = detail(Some(14), Some(11));
        assert_eq!(told, is("stratené 3, neposlané kamerou 11, "));
        assert_eq!(detail(Some(14), None), is("stratené 14, "));
        assert_eq!(detail(None, None), is(""), "over NDI");
    }
}
