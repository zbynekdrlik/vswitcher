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
use vs_link::{Kept, Questions};
use wstack_state::{Code, OneLine, Who};

use super::{Refused, to_the_end};
use crate::App;

/// It grows only when the meaning of the settings changes: dcontroller puts back only those of the same shape.
const SHAPE: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    version: u32,
    names: BTreeMap<SourceId, String>,
    addresses: BTreeMap<SourceId, Address>,
    /// Which of them are pages, and which come over NDI. Only from a copy that says it a source is made again. An older
    /// one does not, and dcontroller fills in those that are there now.
    #[serde(default)]
    pages: BTreeSet<SourceId>,
    #[serde(default)]
    ndi_sources: BTreeSet<SourceId>,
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
    /// The source with the picture of the stream, or nothing. What dcontroller has kept from an older vswitcher does
    /// not have it, and then it stays.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    stream: Option<BTreeMap<SourceId, Stream>>,
    buttons: Vec<SourceId>,
    /// What is in each scene, from below. What dcontroller has kept from an older vswitcher does not have it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    scenes: Option<BTreeMap<SourceId, Vec<Item>>>,
}

/// A source in a scene. What the operator chooses with a button is no setting, and nobody is to change it with one: so
/// the scene `cg` does not say what is on, and in `moderatori` the camera is called `moderatori`, whichever it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    source: SourceId,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    on: Option<bool>,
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

/// Who says whether the stream is live.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stream {
    status: String,
}

impl From<Kept> for Config {
    fn from(Kept { settings, scenes }: Kept) -> Self {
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
        let stream = |StreamSetting { source, status }| (source, Stream { status });
        let cameras: BTreeSet<_> = settings.cameras.iter().map(|it| it.id.clone()).collect();
        let scene = |(scene, items): (SourceId, Vec<SceneItem>)| {
            let is_cg = scene.as_str() == SourceId::CG;
            let chosen = (scene.as_str() == SourceId::MODERATORI)
                .then(|| chosen_camera(&items, |id| cameras.contains(id)));
            let chosen = chosen.flatten();
            let item = |(at, SceneItem { source, on })| match chosen == Some(at) {
                true => Item {
                    source: scene.clone(),
                    on: None,
                },
                false => Item {
                    source,
                    on: (!is_cg).then_some(on),
                },
            };
            let items = items.into_iter().enumerate().map(item).collect();
            (scene, items)
        };
        let guests = |is_it: fn(&SourceAddress) -> bool| {
            let guests = settings.addresses.iter().filter(|it| is_it(it));
            guests.map(|it| it.id.clone()).collect()
        };
        Self {
            version: SHAPE,
            pages: guests(|it| it.zoom.is_some()),
            ndi_sources: guests(|it| it.transparent.is_some()),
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
            stream: Some(settings.stream.flatten().into_iter().map(stream).collect()),
            buttons: settings.buttons.unwrap_or_default(),
            scenes: Some(scenes.into_iter().map(scene).collect()),
        }
    }
}

/// The place of the camera that the button changes: the highest one.
fn chosen_camera(items: &[SceneItem], is_camera: impl Fn(&SourceId) -> bool) -> Option<usize> {
    items.iter().rposition(|item| is_camera(&item.source))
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
        let stream = |(source, Stream { status })| StreamSetting { source, status };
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
            stream: config.stream.map(|it| it.into_iter().next().map(stream)),
            buttons: Some(config.buttons),
        }
    }
}

impl Config {
    /// The commands that make the sources which are in it and are not there, and their ids. They were deleted since, or
    /// this is another disk. A camera cannot be made.
    fn missing(&self, state: &State) -> (Vec<Command>, BTreeSet<SourceId>) {
        let is_missing = |id: &SourceId| {
            id.as_str() != SourceId::CG && state.sources.iter().all(|source| source.id != *id)
        };
        let name = |id: &SourceId| {
            let known = self.names.get(id).cloned();
            Some(known.unwrap_or_else(|| id.to_string()))
        };
        let guest = |(id, kind): (&SourceId, SourceKind)| {
            Command::Source(SourceArgs {
                source: id.clone(),
                change: SourceChange {
                    kind: Some(kind),
                    name: name(id),
                    ..SourceChange::default()
                },
            })
        };
        // What is in it comes when all of them are there.
        let composition = |id: &SourceId| {
            Command::Scene(SceneArgs {
                scene: id.clone(),
                name: name(id),
                items: Vec::new(),
                new: false,
            })
        };
        let pages = self.pages.iter().map(|id| (id, SourceKind::Page));
        let ndi = self.ndi_sources.iter().map(|id| (id, SourceKind::Ndi));
        let guests = pages.chain(ndi).filter(|(id, _)| is_missing(id));
        let compositions = self.scenes.iter().flat_map(BTreeMap::keys);
        let compositions = compositions.filter(|id| is_missing(id) && !self.has_picture(id));
        let ids = guests.clone().map(|it| it.0).chain(compositions.clone());
        let ids = ids.cloned().collect();
        let commands = guests.map(guest).chain(compositions.map(composition));
        (commands.collect(), ids)
    }

    /// The commands that put into the scenes what is in it, where that is something else than now. A scene that it does
    /// not have stays.
    fn put_into_scenes(&self, state: &State) -> Vec<Command> {
        let cg = SourceId::new(SourceId::CG);
        let is_cg_on = |id: &SourceId| {
            let items = state.scenes.get(&cg);
            items.is_some_and(|items| items.iter().any(|it| it.on && it.source == *id))
        };
        let moderatori = SourceId::new(SourceId::MODERATORI);
        let is_camera = |id: &SourceId| kind(state, id) == Some(SourceKind::Camera);
        let there = state.scenes.get(&moderatori);
        let camera = there.and_then(|items| Some(&items[chosen_camera(items, is_camera)?]));
        let camera = camera.cloned();
        let camera = camera.unwrap_or_else(|| SceneItem::on(state.moderatori.camera.clone()));
        let of = |scene: &SourceId, items: &[Item]| -> Vec<SceneItem> {
            let has_chosen =
                *scene == moderatori && items.iter().any(|item| item.source == moderatori);
            let item = |it: &Item| match has_chosen && it.source == moderatori {
                true => camera.clone(),
                false => SceneItem {
                    source: it.source.clone(),
                    on: match *scene == cg {
                        true => is_cg_on(&it.source),
                        false => it.on.unwrap_or(true),
                    },
                },
            };
            // It is there once, also when another one was in its place then.
            let is_twice = |it: &&Item| has_chosen && it.source == camera.source;
            items.iter().filter(|it| !is_twice(it)).map(item).collect()
        };
        let wanted = self.scenes.iter().flatten();
        let wanted = wanted.map(|(scene, items)| (scene.clone(), of(scene, items)));
        let other = |(scene, items): &(SourceId, _)| state.scenes.get(scene) != Some(items);
        let (new_cg, wanted): (Vec<_>, Vec<_>) =
            wanted.filter(other).partition(|(scene, _)| *scene == cg);
        let put = |(scene, items)| {
            Command::Scene(SceneArgs {
                scene,
                name: None,
                items,
                new: false,
            })
        };
        // Only so many can lie over each other. With what is in the scenes now there may be no room for the new CG.
        let empty = wanted.iter().filter(|_| !new_cg.is_empty());
        let empty = empty.map(|(scene, _)| (scene.clone(), Vec::new()));
        let empty: Vec<_> = empty.collect();
        let all = empty.into_iter().chain(new_cg).chain(wanted);
        all.map(put).collect()
    }

    /// Leaves out what is about sources that are not there and are not made either, or are of another kind now.
    /// dcontroller puts back what it has kept, and people may have deleted a source since. An output over NDI goes on
    /// with what it shows now. Gives the ids of the sources.
    fn leave_out_deleted(
        &mut self,
        state: &State,
        made: &BTreeSet<SourceId>,
        has_scenes_of_now: bool,
    ) -> BTreeSet<SourceId> {
        let others = self.of_another_kind(state);
        let others_in_scenes = match has_scenes_of_now {
            true => BTreeSet::new(),
            false => others.clone(),
        };
        let sources = |without: &BTreeSet<SourceId>| -> BTreeSet<SourceId> {
            let ids = state.sources.iter().map(|source| &source.id);
            let ids = ids.filter(|id| !without.contains(id));
            ids.chain(made).cloned().collect()
        };
        let (in_scenes, sources) = (sources(&others_in_scenes), sources(&others));
        let pictures: BTreeSet<_> = vs_words::outputs(state)
            .into_iter()
            .map(|it| it.0)
            .filter(|id| !others.contains(id))
            .chain(made.iter().cloned())
            .collect();
        let cg = SourceId::new(SourceId::CG);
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
        // What is set now stays, too, when the source that was the stream then is gone.
        self.stream.take_if(|stream| {
            let is_gone = |id| !is_there(id, sources.contains(id));
            stream.keys().any(is_gone)
        });
        self.buttons.retain(|id| is_there(id, sources.contains(id)));
        if let Some(scenes) = &mut self.scenes {
            scenes.retain(|id, _| is_there(id, *id == cg || in_scenes.contains(id)));
            for items in scenes.values_mut() {
                items.retain(|it| {
                    is_there(
                        &it.source,
                        it.source == cg || in_scenes.contains(&it.source),
                    )
                });
            }
        }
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

impl Config {
    /// Whether it has a source with this id that is no scene of its own.
    fn has_picture(&self, id: &SourceId) -> bool {
        self.pages.contains(id)
            || self.ndi_sources.contains(id)
            || self.addresses.contains_key(id)
            || self.cameras.contains_key(id)
    }

    /// The sources that are something else now than in it.
    fn of_another_kind(&self, state: &State) -> BTreeSet<SourceId> {
        use SourceKind::{Camera, Composition, Ndi, Page};
        let pages = self.pages.iter().map(|id| (id, &[Page][..]));
        let ndi = self.ndi_sources.iter().map(|id| (id, &[Ndi][..]));
        let cameras = self.cameras.keys().map(|id| (id, &[Camera][..]));
        // Only a page has a size.
        let addresses = self.addresses.iter().map(|(id, it)| {
            let was: &[_] = match (it.zoom, it.transparent) {
                (Some(_), _) => &[Page],
                (None, Some(_)) => &[Ndi],
                (None, None) => &[Page, Ndi],
            };
            (id, was)
        });
        let scenes = self.scenes.iter().flat_map(BTreeMap::keys);
        let scenes = scenes.filter(|id| !self.has_picture(id));
        // Every camera has a scene, and whoever writes the settings may leave the cameras out.
        let was: &[_] = match self.cameras.is_empty() {
            true => &[Composition, Camera],
            false => &[Composition],
        };
        let scenes = scenes.map(|id| (id, was));
        let all = pages
            .chain(ndi)
            .chain(cameras)
            .chain(addresses)
            .chain(scenes);
        let others = all.filter(|(id, was)| {
            let now = kind(state, id);
            now.is_some_and(|now| !was.contains(&now))
        });
        others.map(|(id, _)| id.clone()).collect()
    }
}

fn kind(state: &State, id: &SourceId) -> Option<SourceKind> {
    let source = state.sources.iter().find(|source| source.id == *id);
    source.map(|source| source.kind)
}

impl From<Failed> for Refused {
    fn from(failed: Failed) -> Self {
        let status = StatusCode::from_u16(failed.error.code.status());
        Self(
            status.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            failed.error.message,
        )
    }
}

/// The settings with a tag that changes with them.
struct Tagged(String);

impl From<Kept> for Tagged {
    fn from(kept: Kept) -> Self {
        // Numbers, texts and maps of them can always be written.
        Self(serde_json::to_string(&Config::from(kept)).unwrap_or_default())
    }
}

/// The settings and the state. Somebody may change something between the two: then they are not taken for what is there
/// when they are to be written.
async fn now(app: &App) -> Result<(Kept, State), Refused> {
    let state = app.link().watch().await?.state;
    let kept = Kept {
        settings: app.link().settings().await?,
        scenes: state.scenes.clone(),
    };
    Ok((kept, state))
}

impl Tagged {
    async fn read(app: &App) -> Result<Self, Refused> {
        Ok(now(app).await?.0.into())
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
    if config.stream.iter().any(|stream| stream.len() > 1) {
        return Err(Refused::wrong("stream: only one source can be the stream"));
    }
    let Some(known) = headers.get(IF_MATCH) else {
        return Err(Refused::wrong("If-Match with the ETag is missing"));
    };
    let (read, state) = now(app).await?;
    let (mut commands, made) = config.missing(&state);
    let has_scenes_of_now = config.scenes == Config::from(read.clone()).scenes;
    let gone = config.leave_out_deleted(&state, &made, has_scenes_of_now);
    if !gone.is_empty() {
        warn!("left out of the settings, because it is not there: {gone:?}");
    }
    if !made.is_empty() {
        info!("made again, because the settings have it: {made:?}");
    }
    commands.extend(config.put_into_scenes(&state));
    // It is in the scene Moderatori too, and only one of the two can have been changed.
    config
        .moderatori_over
        .take_if(|over| Some(&*over) == read.settings.moderatori_over.as_ref());
    commands.push(Command::Settings(Box::new(config.into())));
    let before = Tagged::from(read.clone());
    let done = match known.as_bytes() == before.tag().as_bytes() {
        // Somebody can still be faster.
        true => app.link().replace(read, commands).await,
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
    let state = app.link().watch().await?.state;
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
    let settings = app.link().settings().await?;
    fn number<T: Serialize>(title: &str, unit: &str, among: RangeInclusive<T>) -> Value {
        let (min, max) = among.into_inner();
        json!({"type": "integer", "title": title, "unit": unit, "minimum": min, "maximum": max})
    }
    let text = |title: &str| json!({"type": "string", "title": title});
    // What a list has is changed on the page of vswitcher. dcontroller only puts it back as it was.
    let ids = |title: &str| json!({"type": "array", "title": title, "items": {"type": "string"}});
    let choice = |title: &str, list: &str| json!({"type": "string", "title": title, "x-options": list, "x-option-value": "id"});
    let names = settings.names.iter();
    let names: Map<_, _> = names
        .map(|it| (it.id.to_string(), text(it.id.as_str())))
        .collect();
    let name = |id: &SourceId| -> Option<&str> {
        let named = settings.names.iter().find(|it| it.id == *id);
        Some(&named?.name)
    };
    let (zoom, transparent) = (
        number("Veľkosť", "%", PAGE_ZOOM),
        json!({"type": "boolean", "title": "Priehľadnosť"}),
    );
    let addresses = settings.addresses.iter().map(|it| {
        // What a source of the other kind has is in a copy when it was one then. Without `additionalProperties`
        // dcontroller puts back nothing of that copy.
        let (parts, other) = match it.zoom {
            Some(_) => (
                json!({"address": text("Adresa stránky"), "zoom": zoom}),
                &transparent,
            ),
            None => (
                json!({"address": text("Meno NDI zdroja"), "transparent": transparent}),
                &zoom,
            ),
        };
        let fields = json!({
            "type": "object",
            "title": name(&it.id),
            "properties": parts,
            "additionalProperties": other,
        });
        (it.id.to_string(), fields)
    });
    let addresses: Map<_, _> = addresses.collect();
    let parts = json!({"zoom": number("Zväčšenie", "%", CAMERA_ZOOM)});
    let camera = json!({"type": "object", "title": "Kamera", "properties": parts});
    let cameras = settings.cameras.iter().map(|it| {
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
            // What dcontroller has kept can have a source that is not there now. Without `additionalProperties` it
            // takes that for the settings of another vswitcher and puts back nothing.
            "names": {
                "type": "object",
                "title": "Názvy zdrojov",
                "properties": names,
                "additionalProperties": text("Názov"),
            },
            "addresses": {
                "type": "object",
                "title": "Stránky a NDI zdroje",
                "properties": addresses,
                "additionalProperties": {
                    "type": "object",
                    "title": "Zdroj",
                    "properties": {"address": text("Adresa"), "zoom": zoom, "transparent": transparent},
                },
            },
            "cameras": {
                "type": "object",
                "title": "Kamery",
                "properties": cameras,
                "additionalProperties": camera,
            },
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
            "stream": {
                "type": "object",
                "title": "Stream",
                "maxProperties": 1,
                "additionalProperties": {
                    "type": "object",
                    "title": "Zdroj streamu",
                    "properties": {"status": text("Adresa, ktorá povie, či sme live")},
                    "required": ["status"],
                },
            },
            "pages": ids("Ktoré z nich sú stránky"),
            "ndiSources": ids("Ktoré z nich idú cez NDI"),
            "recordWithProgram": ids("Kamery nahrávané s programom"),
            "buttons": ids("Tlačidlá na ovládaní"),
            "scenes": {
                "type": "object",
                "title": "Scény",
                "additionalProperties": {
                    "type": "array",
                    "title": "Scéna",
                    "items": {
                        "type": "object",
                        "properties": {"source": text("Zdroj"), "on": {"type": "boolean", "title": "Zapnutý"}},
                    },
                },
            },
        },
        "required": ["version", "names", "addresses", "fadeMs", "cgFadeMs", "ndi", "recordWithProgram", "buttons"],
    })))
}
