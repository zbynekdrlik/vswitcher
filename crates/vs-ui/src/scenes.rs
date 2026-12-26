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

/// Puts a source one place higher or lower. `None` when there is no such place.
pub fn moved(items: &[SceneItem], id: &SourceId, is_up: bool) -> Option<Vec<SceneItem>> {
    let from = items.iter().position(|item| item.source == *id)?;
    let to = if is_up {
        from + 1
    } else {
        from.checked_sub(1)?
    };
    let mut new = items.to_vec();
    (to < new.len()).then(|| new.swap(from, to))?;
    Some(new)
}

pub fn without(items: &[SceneItem], id: &SourceId) -> Vec<SceneItem> {
    let others = items.iter().filter(|item| item.source != *id);
    others.cloned().collect()
}

/// It lies over the others. In CG it is off until people switch it on, because CG is seen in the program at once.
pub fn with(scene: &SourceId, items: &[SceneItem], id: &SourceId) -> Vec<SceneItem> {
    let new = SceneItem {
        source: id.clone(),
        on: scene.as_str() != SourceId::CG,
    };
    [without(items, id), vec![new]].concat()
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

/// The names of the scenes in which a source is, without the one that is cut as the source itself.
pub fn used(state: &State, id: &SourceId) -> Vec<String> {
    let has = |items: &[SceneItem]| items.iter().any(|item| item.source == *id);
    let rows = list(state, &state.scenes).into_iter();
    let others = rows.filter(|row| row.id != *id && has(&state.scenes[&row.id]));
    others.map(|row| row.name).collect()
}

/// Whether a source can be deleted, as far as the page knows. vswitcher has the last word.
pub fn is_deletable(state: &State, id: &SourceId) -> bool {
    let kind = kind_of(state, id);
    let fits = matches!(kind, Some(SourceKind::Page | SourceKind::Ndi));
    fits && used(state, id).is_empty() && !is_cut(state, id)
}

/// The same of a scene. Those of the cameras, Moderatori and CG are always there.
pub fn is_scene_deletable(state: &State, id: &SourceId) -> bool {
    let fits = kind_of(state, id).is_some_and(|kind| kind != SourceKind::Camera);
    fits && id.as_str() != SourceId::MODERATORI && !is_cut(state, id)
}

fn is_cut(state: &State, id: &SourceId) -> bool {
    [&state.program, &state.preview].contains(&id) || state.transition.from.as_ref() == Some(id)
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
    match command {
        Command::Scene(it) => {
            scenes.insert(it.scene.clone(), it.items.clone());
        }
        Command::SceneItem(it) => {
            let items = scenes.get_mut(&it.scene).into_iter().flatten();
            for item in items.filter(|item| item.source == it.source) {
                item.on = it.on.resolve(item.on);
            }
        }
        _ => {}
    }
}
