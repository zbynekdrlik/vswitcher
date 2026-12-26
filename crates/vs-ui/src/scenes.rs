//! The scenes with the sources in them, and what is sent when people change them.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use vs_api::*;
use vs_words::{kind, picture};

pub type Scenes = BTreeMap<SourceId, Vec<SceneItem>>;

/// Where a scene is seen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Program,
    Preview,
}

/// A scene in the list of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: SourceId,
    pub name: String,
    /// How many sources are in it.
    pub count: usize,
    pub place: Option<Place>,
}

/// All scenes: in the order of the sources, and CG as the last one.
pub fn list(state: &State, scenes: &Scenes) -> Vec<Row> {
    let cg = SourceId::new(SourceId::CG);
    let ids = state.sources.iter().map(|source| &source.id).chain([&cg]);
    let row = |id: &SourceId| {
        let place = match id {
            id if *id == state.program => Some(Place::Program),
            id if *id == state.preview => Some(Place::Preview),
            _ => None,
        };
        Some(Row {
            id: id.clone(),
            name: picture(state, id),
            count: scenes.get(id)?.len(),
            place,
        })
    };
    ids.filter_map(row).collect()
}

/// Which scene is open: the picked one, else the one that was, else the one in program.
pub fn open(
    rows: &[Row],
    picked: Option<&SourceId>,
    before: Option<&SourceId>,
) -> Option<SourceId> {
    let find = |id: Option<&SourceId>| rows.iter().find(|row| Some(&row.id) == id);
    let on_air = rows.iter().find(|row| row.place == Some(Place::Program));
    let row = find(picked).or_else(|| find(before)).or(on_air);
    row.or(rows.first()).map(|row| row.id.clone())
}

/// A source as its line says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: SourceId,
    pub name: String,
    pub kind: &'static str,
    pub is_on: bool,
}

/// What is in a scene, the highest first, as people see it.
pub fn items(state: &State, items: &[SceneItem]) -> Vec<Item> {
    let item = |item: &SceneItem| Item {
        id: item.source.clone(),
        name: picture(state, &item.source),
        kind: kind_of(state, &item.source).map_or("", kind),
        is_on: item.on,
    };
    items.iter().rev().map(item).collect()
}

pub fn kind_of(state: &State, id: &SourceId) -> Option<SourceKind> {
    let source = state.sources.iter().find(|source| source.id == *id);
    source.map(|source| source.kind)
}

/// The small line under the name of a source, which opens and closes its details. CG has no kind.
pub fn under_name(about: &str, is_open: bool) -> String {
    let press = if is_open { "zavrieť" } else { "upraviť" };
    if about.is_empty() {
        return press.into();
    }
    format!("{about} · {press}")
}

/// What can be added to a scene, with its name.
pub fn free(state: &State, scene: &SourceId, items: &[SceneItem]) -> Vec<(SourceId, String)> {
    let is_cg = scene.as_str() == SourceId::CG;
    let is_free = |id: &SourceId| items.iter().all(|item| item.source != *id);
    let fits = |source: &&Source| match source.kind {
        SourceKind::Page | SourceKind::Ndi => true,
        // CG lies over the cameras.
        SourceKind::Camera => !is_cg,
        SourceKind::Composition | SourceKind::Unknown => false,
    };
    let sources = state.sources.iter().filter(fits);
    let named = |source: &Source| {
        let name = format!("{} ({})", source.name, kind(source.kind));
        (source.id.clone(), name)
    };
    let cg = SourceId::new(SourceId::CG);
    let cg = (!is_cg).then(|| (cg.clone(), picture(state, &cg)));
    let mut all: Vec<_> = sources.map(named).chain(cg).collect();
    all.retain(|(id, _)| is_free(id));
    all
}

/// Whether no other page or NDI source fits over the others in a scene. Those of CG count too.
pub fn is_full(state: &State, scene: &SourceId, items: &[SceneItem]) -> bool {
    let is_layer = |id: &SourceId| {
        let kind = kind_of(state, id);
        matches!(kind, Some(SourceKind::Page | SourceKind::Ndi))
    };
    let layers = |items: &[SceneItem]| items.iter().filter(|it| is_layer(&it.source)).count();
    let has_cg = |items: &[SceneItem]| items.iter().any(|it| it.source.as_str() == SourceId::CG);
    let others = if scene.as_str() == SourceId::CG {
        let with_cg = state.scenes.values().filter(|items| has_cg(items));
        with_cg.map(|items| layers(items)).max().unwrap_or(0).max(1)
    } else if has_cg(items) {
        state.cg.len()
    } else {
        0
    };
    layers(items) + others >= MAX_LAYERS
}

/// The names of the scenes in which a source is, without the one that is cut as the source itself.
pub fn used(state: &State, id: &SourceId) -> Vec<String> {
    let has = |items: &[SceneItem]| items.iter().any(|item| item.source == *id);
    let rows = list(state, &state.scenes).into_iter();
    let others = rows.filter(|row| row.id != *id && has(&state.scenes[&row.id]));
    others.map(|row| row.name).collect()
}

/// The names of the outputs over NDI that show it.
pub fn sent(state: &State, id: &SourceId) -> Vec<String> {
    let shown = state.ndi.values().filter(|output| output.show == *id);
    shown.map(|output| output.name.clone()).collect()
}

/// What a source is and where it is used.
pub fn about(state: &State, id: &SourceId) -> String {
    let of = |place: &str, names: Vec<String>| {
        (!names.is_empty()).then(|| format!("{place}: {}", names.join(", ")))
    };
    let used = of("v scénach", used(state, id));
    let used = used.unwrap_or_else(|| match state.scenes.contains_key(id) {
        true => "len vo svojej scéne".into(),
        false => "v žiadnej scéne".into(),
    });
    let kind = kind_of(state, id).map_or("", kind);
    let parts = [
        Some(kind.into()),
        Some(used),
        of("cez NDI", sent(state, id)),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Whether a source can be deleted, as far as the page knows. vswitcher has the last word.
pub fn is_deletable(state: &State, id: &SourceId) -> bool {
    let kind = kind_of(state, id);
    let fits = matches!(kind, Some(SourceKind::Page | SourceKind::Ndi));
    fits && used(state, id).is_empty() && is_free(state, id)
}

/// Whether it can get a scene of its own, in which something else can lie over it.
pub fn is_without_scene(state: &State, id: &SourceId) -> bool {
    let kind = kind_of(state, id);
    matches!(kind, Some(SourceKind::Page | SourceKind::Ndi)) && !state.scenes.contains_key(id)
}

/// That scene. What is seen when the source is cut does not change with it.
pub fn own_scene(id: &SourceId) -> SceneArgs {
    SceneArgs {
        scene: id.clone(),
        name: None,
        items: [id.as_str(), SourceId::CG].map(SceneItem::on).into(),
        new: true,
    }
}

/// The same of a scene.
pub fn is_scene_deletable(state: &State, id: &SourceId) -> bool {
    !is_always_there(state, id) && is_free(state, id)
}

/// The scenes of the cameras, Moderatori and CG.
pub fn is_always_there(state: &State, id: &SourceId) -> bool {
    let is_added = kind_of(state, id).is_some_and(|kind| kind != SourceKind::Camera);
    !is_added || id.as_str() == SourceId::MODERATORI
}

/// Which outputs over NDI show the scene, in words. `None` when there is none.
pub fn sent_words(state: &State, id: &SourceId) -> Option<String> {
    let names = sent(state, id);
    if names.is_empty() {
        return None;
    }
    let then = match is_always_there(state, id) {
        true => "",
        false => " Dovtedy sa nedá zmazať.",
    };
    let names = names.join(", ");
    Some(format!("Ukazuje ju výstup cez NDI: {names}.{then}"))
}

/// Why nothing more can be put in the scene. Under what lies there a camera can still be, but not in CG.
pub fn full_words(id: &SourceId) -> String {
    let then = match id.as_str() {
        SourceId::CG => "",
        _ => " Pridať sa dá ešte kamera.",
    };
    format!("Cez seba leží najviac {MAX_LAYERS} stránok a NDI zdrojov aj s tými z CG.{then}")
}

/// Neither on air nor in the preview nor in an output over NDI.
fn is_free(state: &State, id: &SourceId) -> bool {
    let is_cut = [&state.program, &state.preview].contains(&id);
    !is_cut && state.transition.from.as_ref() != Some(id) && sent(state, id).is_empty()
}

/// The first of `name`, `name 2` and so on that no source has.
fn free_name(state: &State, name: &str) -> String {
    let others = (2..).map(|n: usize| format!("{name} {n}"));
    let is_free = |name: &String| state.sources.iter().all(|source| source.name != *name);
    let mut all = std::iter::once(name.to_owned()).chain(others);
    all.find(is_free).unwrap_or_default()
}

/// The first of `start-1`, `start-2` and so on that no source has.
fn free_id(state: &State, start: &str) -> SourceId {
    let is_free = |id: &SourceId| kind_of(state, id).is_none();
    let mut all = (1..).map(|n: usize| SourceId::new(format!("{start}-{n}")));
    all.find(is_free).unwrap_or_else(|| start.into())
}

pub fn new_scene(state: &State) -> SceneArgs {
    SceneArgs {
        scene: free_id(state, "scene"),
        name: Some(free_name(state, "Nová scéna")),
        items: Vec::new(),
        new: true,
    }
}

/// Another scene with the same sources.
pub fn copy(state: &State, scene: &SourceId, items: &[SceneItem]) -> SceneArgs {
    const ENDING: &str = " – kópia";
    let name: String = picture(state, scene)
        .chars()
        .take(LONGEST_NAME - ENDING.chars().count() - 4)
        .collect();
    SceneArgs {
        name: Some(free_name(state, &format!("{}{ENDING}", name.trim_end()))),
        items: items.to_vec(),
        ..new_scene(state)
    }
}

/// A source that comes from nowhere yet.
pub fn new_source(state: &State, kind: SourceKind) -> SourceArgs {
    let (start, name) = match kind {
        SourceKind::Ndi => ("ndi", "Nový NDI zdroj"),
        _ => ("page", "Nová stránka"),
    };
    SourceArgs {
        source: free_id(state, start),
        change: SourceChange {
            kind: Some(kind),
            name: Some(free_name(state, name)),
            new: true,
            ..SourceChange::default()
        },
    }
}

/// What people write of a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Address,
    Zoom,
}

/// As it is now.
pub fn text(state: &State, id: &SourceId, part: Part) -> String {
    let source = state.sources.iter().find(|source| source.id == *id);
    let of = |source: &Source| match part {
        Part::Name => Some(source.name.clone()),
        Part::Address => source.address.clone(),
        Part::Zoom => source.zoom.map(|zoom| zoom.to_string()),
    };
    source.and_then(of).unwrap_or_default()
}

/// What is sent for something that was written. An error is for the operator.
pub fn written(
    state: &State,
    id: &SourceId,
    part: Part,
    text: &str,
) -> Result<SourceArgs, &'static str> {
    const ZOOM: &str = "Veľkosť stránky je 25 až 500 %";
    const LARGE: &str = "Zväčšenie kamery je 100 až 200 %";
    const NAME: &str = "Názov má 1 až 64 znakov";
    const PAGE: &str = "Adresa stránky začína http:// alebo https://";
    let text = text.trim();
    let kind = kind_of(state, id);
    let mut change = SourceChange::default();
    match part {
        Part::Name => {
            let is_name = (1..=LONGEST_NAME).contains(&text.chars().count());
            change.name = Some(is_name.then(|| text.into()).ok_or(NAME)?);
        }
        Part::Address => {
            if kind == Some(SourceKind::Page) && !text.is_empty() && !is_of_page(text) {
                return Err(PAGE);
            }
            change.address = Some(text.into());
        }
        Part::Zoom => {
            let (among, wrong): (RangeInclusive<u32>, _) = match kind {
                Some(SourceKind::Camera) => (CAMERA_ZOOM, LARGE),
                _ => (PAGE_ZOOM, ZOOM),
            };
            let zoom = text.parse().ok().filter(|zoom| among.contains(zoom));
            change.zoom = Some(zoom.ok_or(wrong)?);
        }
    }
    Ok(SourceArgs {
        source: id.clone(),
        change,
    })
}

/// Whether a page can have this address. How the letters are written does not matter, as vswitcher has it too.
fn is_of_page(address: &str) -> bool {
    let start = address.split_once("://").map(|(start, _)| start);
    start.is_some_and(|start| {
        ["http", "https"]
            .iter()
            .any(|it| start.eq_ignore_ascii_case(it))
    })
}

/// Does to the scenes what vswitcher is asked for. The next press is made to that, because that is what the operator
/// sees.
pub fn change(scenes: &mut Scenes, command: &Command) {
    let scene = match command {
        Command::SceneItem(it) => &it.scene,
        Command::AddSceneItem(it) => &it.scene,
        Command::DeleteSceneItem(it) => &it.scene,
        _ => return,
    };
    let Some(items) = scenes.get_mut(scene) else {
        return;
    };
    match command {
        Command::SceneItem(it) => {
            for item in items.iter_mut().filter(|item| item.source == it.source) {
                item.on = it.on.map_or(item.on, |on| on.resolve(item.on));
            }
            if let Some(step) = it.step {
                move_item(items, &it.source, step);
            }
        }
        Command::AddSceneItem(it) => add_item(items, scene, &it.source, it.on),
        Command::DeleteSceneItem(it) => items.retain(|item| item.source != it.source),
        _ => {}
    }
}
