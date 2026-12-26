//! The settings as dcontroller reads and writes them. It makes a field for each value from the schema, and a map
//! has a part for each of its names, so what is a list in API v1 is a map here.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::RangeInclusive;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::http::header::{ETAG, IF_MATCH};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::{info, warn};
use vs_api::*;

use super::{Refused, to_the_end};
use crate::App;
use crate::reply::{OneLine, Who, status};

/// It grows only when the meaning of the settings changes: dcontroller puts back only those of the same shape.
const SHAPE: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    version: u32,
    names: BTreeMap<SourceId, String>,
    addresses: BTreeMap<SourceId, Address>,
    /// What dcontroller has kept from an older vswitcher does not have it.
    #[serde(default)]
    cameras: BTreeMap<SourceId, Camera>,
    /// Nothing may lie over the camera there.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    moderatori_over: Option<SourceId>,
    fade_ms: u32,
    cg_fade_ms: u32,
    program_mbps: Option<u32>,
    camera_mbps: Option<u32>,
    record_with_program: Vec<SourceId>,
    sound_delay_ms: Option<i32>,
    ndi: BTreeMap<String, Output>,
    buttons: Vec<SourceId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Address {
    address: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    zoom: Option<u32>,
    /// Only an NDI source has it. What dcontroller has kept from an older vswitcher does not.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    transparent: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    zoom: u32,
}

/// An output over NDI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    name: String,
    show: SourceId,
    on: bool,
}

impl From<Settings> for Config {
    fn from(settings: Settings) -> Self {
        let address = |it: SourceAddress| {
            let own = Address {
                address: it.address,
                zoom: it.zoom,
                transparent: it.transparent,
            };
            (it.id, own)
        };
        let camera = |CameraSetting { id, zoom }| (id, Camera { zoom });
        let output = |it: NdiSetting| {
            let NdiSetting { id, name, show, on } = it;
            (id, Output { name, show, on })
        };
        Self {
            version: SHAPE,
            names: settings
                .names
                .into_iter()
                .map(|it| (it.id, it.name))
                .collect(),
            addresses: settings.addresses.into_iter().map(address).collect(),
            cameras: settings.cameras.into_iter().map(camera).collect(),
            moderatori_over: settings.moderatori_over,
            fade_ms: settings.fade_ms,
            cg_fade_ms: settings.cg_fade_ms,
            program_mbps: settings.program_mbps,
            camera_mbps: settings.camera_mbps,
            record_with_program: settings.record_with_program.unwrap_or_default(),
            sound_delay_ms: settings.sound_delay_ms,
            ndi: settings.ndi.into_iter().flatten().map(output).collect(),
            buttons: settings.buttons.unwrap_or_default(),
        }
    }
}

impl From<Config> for Settings {
    fn from(config: Config) -> Self {
        let name = |(id, name)| SourceName { id, name };
        let address = |(id, it): (_, Address)| SourceAddress {
            id,
            address: it.address,
            zoom: it.zoom,
            transparent: it.transparent,
        };
        let camera = |(id, Camera { zoom })| CameraSetting { id, zoom };
        let output = |(id, Output { name, show, on })| NdiSetting { id, name, show, on };
        Self {
            names: config.names.into_iter().map(name).collect(),
            addresses: config.addresses.into_iter().map(address).collect(),
            cameras: config.cameras.into_iter().map(camera).collect(),
            moderatori_over: config.moderatori_over,
            fade_ms: config.fade_ms,
            cg_fade_ms: config.cg_fade_ms,
            program_mbps: config.program_mbps,
            camera_mbps: config.camera_mbps,
            record_with_program: Some(config.record_with_program),
            sound_delay_ms: config.sound_delay_ms,
            ndi: Some(config.ndi.into_iter().map(output).collect()),
            buttons: Some(config.buttons),
        }
    }
}

impl Config {
    /// Leaves out what is about sources that are not there. dcontroller puts back what it has kept, and people may
    /// have deleted a source since. An output over NDI goes on with what it shows now. Gives the ids of the sources.
    fn leave_out_deleted(&mut self, state: &State) -> BTreeSet<SourceId> {
        let sources: BTreeSet<_> = state.sources.iter().map(|source| &source.id).collect();
        let pictures: BTreeSet<_> = vs_words::outputs(state)
            .into_iter()
            .map(|it| it.0)
            .collect();
        let mut gone = BTreeSet::new();
        let mut is_there = |id: &SourceId, is_there: bool| {
            if !is_there {
                gone.insert(id.clone());
            }
            is_there
        };
        self.names
            .retain(|id, _| is_there(id, sources.contains(id)));
        self.addresses
            .retain(|id, _| is_there(id, sources.contains(id)));
        self.cameras
            .retain(|id, _| is_there(id, sources.contains(id)));
        self.moderatori_over
            .take_if(|id| !is_there(id, sources.contains(id)));
        self.record_with_program
            .retain(|id| is_there(id, sources.contains(id)));
        self.buttons.retain(|id| is_there(id, sources.contains(id)));
        self.ndi.retain(|id, output| {
            if is_there(&output.show, pictures.contains(&output.show)) {
                return true;
            }
            let now = state.ndi.get(id);
            now.is_some_and(|now| {
                output.show = now.show.clone();
                true
            })
        });
        gone
    }
}

impl From<Failed> for Refused {
    fn from(failed: Failed) -> Self {
        Self(status(failed.error.code), failed.error.message)
    }
}

/// The settings with a tag that changes with them.
struct Tagged(String);

impl From<Settings> for Tagged {
    fn from(settings: Settings) -> Self {
        // Numbers, texts and maps of them can always be written.
        Self(serde_json::to_string(&Config::from(settings)).unwrap_or_default())
    }
}

impl Tagged {
    async fn read(app: &App) -> Result<Self, Refused> {
        Ok(app.link.settings().await?.into())
    }

    fn tag(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.0.hash(&mut hasher);
        format!("\"{:016x}\"", hasher.finish())
    }
}

impl IntoResponse for Tagged {
    fn into_response(self) -> Response {
        let headers = [
            (ETAG.as_str(), self.tag()),
            ("content-type", "application/json".into()),
        ];
        (headers, self.0).into_response()
    }
}

pub(crate) async fn read(Shared(app): Shared<App>) -> Response {
    Tagged::read(&app).await.into_response()
}

/// Writes them when they are still those that were read.
pub(crate) async fn write(
    Shared(app): Shared<App>,
    who: Who,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let work = async move {
        let written = change(&app, &headers, &body).await;
        match &written {
            Ok((before, now)) => {
                info!(client = %who, "the settings are {}, before {}", now.0, before.0);
            }
            Err(Refused(_, why)) => warn!(client = %who, "refused settings: {}", OneLine(why)),
        }
        written
    };
    to_the_end(work).await.map(|(_, now)| now).into_response()
}

async fn change(app: &App, headers: &HeaderMap, body: &Bytes) -> Result<(Tagged, Tagged), Refused> {
    // It says which field is wrong.
    let from = &mut serde_json::Deserializer::from_slice(body);
    let mut config: Config =
        serde_path_to_error::deserialize(&mut *from).map_err(Refused::wrong)?;
    from.end().map_err(Refused::wrong)?;
    if config.version != SHAPE {
        let text = format!("version {} is not {SHAPE}", config.version);
        return Err(Refused::wrong(text));
    }
    let Some(known) = headers.get(IF_MATCH) else {
        return Err(Refused::wrong("If-Match with the ETag is missing"));
    };
    let gone = config.leave_out_deleted(&app.link.watch().await?.state);
    if !gone.is_empty() {
        warn!("left out of the settings, because it is not there: {gone:?}");
    }
    let read = app.link.settings().await?;
    let before = Tagged::from(read.clone());
    let done = match known.as_bytes() == before.tag().as_bytes() {
        // Somebody can still be faster.
        true => app.link.replace_settings(read, config.into()).await,
        false => None,
    };
    match done {
        Some(Outcome::Done(_)) => Ok((before, Tagged::read(app).await?)),
        Some(Outcome::Failed(failed)) => Err(match failed.error.code {
            ErrorCode::Unavailable => failed.into(),
            _ => Refused::wrong(failed.error.message),
        }),
        None => {
            let text = "the settings have changed since they were read";
            Err(Refused(StatusCode::PRECONDITION_FAILED, text.into()))
        }
    }
}

/// What can be chosen where the schema says `x-options`.
pub(crate) async fn sources(Shared(app): Shared<App>) -> Result<Json<Value>, Refused> {
    let state = app.link.watch().await?.state;
    let all = |list: Vec<(SourceId, String)>| -> Value {
        let item = |(id, name)| json!({"id": id, "name": name});
        list.into_iter().map(item).collect()
    };
    let over = state.sources.iter();
    let over = over.filter(|s| matches!(s.kind, SourceKind::Page | SourceKind::Ndi));
    let over = over.map(|s| (s.id.clone(), s.name.clone())).collect();
    Ok(Json(json!({
        "over": all(over),
        "pictures": all(vs_words::outputs(&state)),
        "errors": [],
    })))
}

/// The JSON Schema of the settings, with the names of this vswitcher.
pub(crate) async fn schema(Shared(app): Shared<App>) -> Result<Json<Value>, Refused> {
    let settings = app.link.settings().await?;
    fn number<T: Serialize>(title: &str, unit: &str, among: RangeInclusive<T>) -> Value {
        let (min, max) = among.into_inner();
        json!({"type": "integer", "title": title, "unit": unit, "minimum": min, "maximum": max})
    }
    let text = |title: &str| json!({"type": "string", "title": title});
    let choice = |title: &str, list: &str| json!({"type": "string", "title": title, "x-options": list, "x-option-value": "id"});
    let names = settings.names.iter();
    let names: Map<_, _> = names
        .map(|it| (it.id.to_string(), text(it.id.as_str())))
        .collect();
    let name = |id: &SourceId| -> Option<&str> {
        let named = settings.names.iter().find(|it| it.id == *id);
        Some(&named?.name)
    };
    let addresses = settings.addresses.iter().map(|it| {
        let mut parts = Map::new();
        match it.zoom {
            Some(_) => {
                parts.insert("address".into(), text("Adresa stránky"));
                parts.insert("zoom".into(), number("Veľkosť", "%", PAGE_ZOOM));
            }
            None => {
                parts.insert("address".into(), text("Meno NDI zdroja"));
                let transparent = json!({"type": "boolean", "title": "Priehľadnosť"});
                parts.insert("transparent".into(), transparent);
            }
        }
        let fields = json!({"type": "object", "title": name(&it.id), "properties": parts});
        (it.id.to_string(), fields)
    });
    let addresses: Map<_, _> = addresses.collect();
    let cameras = settings.cameras.iter().map(|it| {
        let parts = json!({"zoom": number("Zväčšenie", "%", CAMERA_ZOOM)});
        let fields = json!({"type": "object", "title": name(&it.id), "properties": parts});
        (it.id.to_string(), fields)
    });
    let cameras: Map<_, _> = cameras.collect();
    Ok(Json(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "vswitcher",
        "type": "object",
        "properties": {
            "version": {"type": "integer", "const": SHAPE, "readOnly": true},
            "names": {"type": "object", "title": "Názvy zdrojov", "properties": names},
            "addresses": {"type": "object", "title": "Stránky a NDI zdroje", "properties": addresses},
            "cameras": {"type": "object", "title": "Kamery", "properties": cameras},
            "moderatoriOver": choice("Cez kameru v Moderatori", "over"),
            "fadeMs": number("Prelínačka zdrojov", "ms", 0..=MAX_FADE_MS),
            "cgFadeMs": number("Prelínačka CG", "ms", 0..=MAX_FADE_MS),
            "programMbps": number("Nahrávka programu", "Mb/s", RECORDING_MBPS),
            "cameraMbps": number("Nahrávka kamery", "Mb/s", RECORDING_MBPS),
            "soundDelayMs": number("Oneskorenie zvuku", "ms", SOUND_DELAY_MS),
            "ndi": {
                "type": "object",
                "title": "Výstupy cez NDI",
                "additionalProperties": {
                    "type": "object",
                    "title": "Výstup",
                    "properties": {
                        "name": text("Meno v sieti"),
                        "show": choice("Čo ukazuje", "pictures"),
                        "on": {"type": "boolean", "title": "Zapnutý", "default": false},
                    },
                    "required": ["name", "show", "on"],
                },
            },
            // These two are chosen on the page of vswitcher: a list has no field in dcontroller.
            "recordWithProgram": {"type": "array", "items": {"type": "string"}, "readOnly": true},
            "buttons": {"type": "array", "items": {"type": "string"}, "readOnly": true},
        },
        "required": ["version", "names", "addresses", "fadeMs", "cgFadeMs", "ndi", "recordWithProgram", "buttons"],
    })))
}
