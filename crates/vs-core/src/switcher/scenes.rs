//! What is in the scenes, and the sources that people add and delete.

use vs_api::*;

use super::Switcher;
use super::sources::{Entry, check_enlarged, check_name};
use crate::Effect;
use crate::cg::Layer;
use crate::scenes::{is_id, is_taken};
use crate::store::StoredSource;
use crate::{CommandError, SourceDef, address};

impl Switcher {
    pub(super) fn set_scene(&mut self, wanted: SceneArgs) -> Result<(), CommandError> {
        let SceneArgs {
            scene,
            name,
            items,
            new,
        } = wanted;
        if new && self.items(&scene).is_ok() {
            return Err(CommandError::Exists(scene.0));
        }
        let is_new = scene.as_str() != SourceId::CG && self.find(&scene).is_err();
        if is_new {
            self.check_new(&scene)?;
            let added = |s: &&Entry| s.def.kind == SourceKind::Composition;
            if self.sources.iter().filter(added).count() >= MAX_SCENES {
                let text = format!("there are already {MAX_SCENES} scenes");
                return Err(CommandError::Full(text));
            }
        } else if scene.as_str() == SourceId::CG && name.is_some() {
            return Err(CommandError::BadValue("CG has no other name".into()));
        }
        match &name {
            Some(name) => check_name(&scene, name)?,
            None if is_new => return Err(nameless(&scene)),
            None => {}
        }
        self.check_items(&scene, &items)?;
        if is_new {
            let def = SourceDef::new(scene.as_str(), "", SourceKind::Composition);
            self.sources.push(Entry::new(def));
        }
        if let Some(name) = name {
            self.rename(SourceName {
                id: scene.clone(),
                name,
            });
        }
        self.put_items(scene, items);
        Ok(())
    }

    /// A change of one source in a scene. One that leaves the scenes as they were does not end the alert about the
    /// settings, and neither does one that only switches CG: nobody has read it by then.
    pub(super) fn change_items(
        &mut self,
        change: impl FnOnce(&mut Self) -> Result<(), CommandError>,
    ) -> Result<Effect, CommandError> {
        let own = |own: &Self| {
            let cg = own.cg.iter().map(|(id, _)| id.clone());
            (own.scenes.clone(), cg.collect::<Vec<_>>())
        };
        let before = own(self);
        change(self)?;
        if own(self) == before {
            Ok(Effect::Store)
        } else {
            Ok(self.repaired())
        }
    }

    pub(super) fn switch_item(&mut self, wanted: SceneItemArgs) -> Result<(), CommandError> {
        let mut items = self.items(&wanted.scene)?;
        let item = items.iter_mut().find(|item| item.source == wanted.source);
        let item = item.ok_or(CommandError::NotFound("source in this scene"))?;
        item.on = wanted.on.map_or(item.on, |on| on.resolve(item.on));
        if let Some(step) = wanted.step {
            move_item(&mut items, &wanted.source, step);
        }
        self.put_items(wanted.scene, items);
        Ok(())
    }

    pub(super) fn add_item(&mut self, wanted: AddSceneItemArgs) -> Result<(), CommandError> {
        let AddSceneItemArgs { scene, source, on } = wanted;
        let mut items = self.items(&scene)?;
        add_item(&mut items, &scene, &source, on);
        self.check_items(&scene, &items)?;
        self.put_items(scene, items);
        Ok(())
    }

    pub(super) fn delete_item(&mut self, wanted: DeleteSceneItemArgs) -> Result<(), CommandError> {
        let mut items = self.items(&wanted.scene)?;
        let before = items.len();
        items.retain(|item| item.source != wanted.source);
        if items.len() == before {
            return Err(CommandError::NotFound("source in this scene"));
        }
        self.put_items(wanted.scene, items);
        Ok(())
    }

    pub(super) fn delete_scene(&mut self, scene: &SourceId) -> Result<(), CommandError> {
        let always = [SourceId::CG, SourceId::MODERATORI];
        let is_there = self.scenes.contains_key(scene) || scene.as_str() == SourceId::CG;
        if !is_there {
            return Err(CommandError::NotFound("scene"));
        }
        if always.contains(&scene.as_str()) || self.camera(scene).is_ok() {
            let text = format!("the scene '{scene}' is always there; it can be empty");
            return Err(CommandError::BadValue(text));
        }
        self.check_off_air(scene)?;
        if self.find(scene)?.def.kind == SourceKind::Composition {
            self.check_not_sent(scene)?;
            self.forget(scene);
        } else {
            self.scenes.remove(scene);
        }
        Ok(())
    }

    /// Changes a source, or adds one.
    pub(super) fn set_source(&mut self, wanted: SourceArgs) -> Result<(), CommandError> {
        let SourceArgs { source: id, change } = wanted;
        let old = self.find(&id).ok().map(|entry| entry.def.clone());
        if change.new && old.is_some() {
            return Err(CommandError::Exists(id.0));
        }
        let mut def = match old {
            Some(def) if change.kind.is_some_and(|kind| kind != def.kind) => {
                let text = format!("'{id}' cannot become a source of another kind");
                return Err(CommandError::BadValue(text));
            }
            Some(def) => def,
            None => {
                self.check_new(&id)?;
                let kind = change.kind;
                let kind = kind.filter(|kind| matches!(kind, SourceKind::Page | SourceKind::Ndi));
                let kind = kind.ok_or_else(|| {
                    let text = format!("'{id}' is new, so it has to be a page or an NDI source");
                    CommandError::BadValue(text)
                })?;
                self.check_room()?;
                SourceDef::new(id.as_str(), "", kind)
            }
        };
        if let Some(name) = change.name {
            check_name(&id, &name)?;
            def.name = name;
        }
        if def.name.is_empty() {
            return Err(nameless(&id));
        }
        let wrong = |why: &str| CommandError::BadValue(format!("'{id}' {why}"));
        if let Some(address) = change.address {
            if !def.has_address() {
                return Err(wrong("comes from no address"));
            }
            address::check(def.kind, &address)
                .map_err(|why| wrong(&format!("has an address that {why}")))?;
            def.address = address;
        }
        if let Some(zoom) = change.zoom {
            match def.is_camera() {
                true => check_enlarged(&id, zoom)?,
                false => address::check_zoom(def.kind, zoom).map_err(wrong)?,
            }
            def.zoom = zoom;
        }
        if let Some(transparent) = change.transparent {
            if !def.is_ndi() {
                return Err(wrong("has a transparency, but is no NDI source"));
            }
            def.transparent = transparent;
        }
        match self.entry(&id) {
            Ok(entry) => entry.def = def,
            Err(_) => self.sources.push(Entry::new(def)),
        }
        Ok(())
    }

    pub(super) fn delete_source(&mut self, id: &SourceId) -> Result<(), CommandError> {
        if !self.find(id)?.def.has_address() {
            return Err(CommandError::WrongKind {
                source_id: id.clone(),
                wanted: "a page or an NDI source",
            });
        }
        self.check_off_air(id)?;
        let has = |items: &[SceneItem]| items.iter().any(|item| item.source == *id);
        let mut others = self.scenes.iter().filter(|(scene, _)| *scene != id);
        let scene = others.find(|(_, items)| has(items)).map(|(scene, _)| scene);
        let cg = self.cg.iter().any(|(source, _)| source == id);
        let cg = cg.then(|| SourceId::new(SourceId::CG));
        if let Some(scene) = cg.as_ref().or(scene) {
            return Err(CommandError::InUse(
                id.clone(),
                format!("in the scene '{scene}'"),
            ));
        }
        self.check_not_sent(id)?;
        self.forget(id);
        Ok(())
    }

    /// Puts another source where the highest one of its kind is in Moderatori, switched on. Without one, a camera
    /// goes under everything and the others over it.
    pub(super) fn put_in_moderatori(&mut self, id: &SourceId) {
        let scene = SourceId::new(SourceId::MODERATORI);
        let mut items = self.scenes.get(&scene).cloned().unwrap_or_default();
        let is_camera = self.camera(id).is_ok();
        let highest = items
            .iter()
            .rposition(|item| self.is_layer(&item.source) != is_camera && !is_cg(item));
        let new = SceneItem::on(id.clone());
        match highest {
            Some(at) => {
                items[at] = new;
                let mut n = 0;
                items.retain(|item| {
                    n += 1;
                    n == at + 1 || item.source != *id
                });
            }
            None if is_camera => items.insert(0, new),
            None => items.push(new),
        }
        self.put_items(scene, items);
    }

    /// The same for what lies over the camera. Settings that are sent back as they were read change nothing, also
    /// when it is switched off.
    pub(super) fn put_over_moderatori(&mut self, id: &SourceId) {
        if self.moderatori_over().as_ref() != Some(id) {
            self.put_in_moderatori(id);
        }
    }

    /// The highest page or NDI source in Moderatori, also when it is switched off.
    pub(super) fn moderatori_over(&self) -> Option<SourceId> {
        let items = self.scenes.get(&SourceId::new(SourceId::MODERATORI))?;
        let over = items.iter().rev().map(|item| &item.source);
        over.into_iter().find(|id| self.is_layer(id)).cloned()
    }

    /// What is in the scene of a source. An error when there is no such scene.
    pub(super) fn items(&self, scene: &SourceId) -> Result<Vec<SceneItem>, CommandError> {
        if scene.as_str() == SourceId::CG {
            return Ok(self.cg_items());
        }
        let items = self.scenes.get(scene).cloned();
        items.ok_or(CommandError::NotFound("scene"))
    }

    pub(super) fn cg_items(&self) -> Vec<SceneItem> {
        let item = |(source, layer): &(SourceId, Layer)| SceneItem {
            source: source.clone(),
            on: layer.is_on(),
        };
        self.cg.iter().map(item).collect()
    }

    /// Takes over what was checked.
    pub(super) fn put_items(&mut self, scene: SourceId, items: Vec<SceneItem>) {
        if scene.as_str() != SourceId::CG {
            if scene.as_str() == SourceId::MODERATORI {
                let camera = |item: &&SceneItem| item.on && self.camera(&item.source).is_ok();
                let camera = items.iter().rev().find(camera);
                self.moderatori = camera.map_or(self.moderatori.clone(), |it| it.source.clone());
            }
            self.scenes.insert(scene, items);
            return;
        }
        let (ms, frames) = (self.cg_fade_ms, self.frames(self.cg_fade_ms));
        let layer = |SceneItem { source, on }| {
            let old = self.cg.iter().find(|(id, _)| *id == source);
            let mut layer = old.map_or(Layer::still(false), |(_, layer)| *layer);
            if layer.is_on() != on {
                layer.switch(on, self.frame, frames, ms);
            }
            (source, layer)
        };
        self.cg = items.into_iter().map(layer).collect();
    }

    pub(super) fn check_items(
        &self,
        scene: &SourceId,
        items: &[SceneItem],
    ) -> Result<(), CommandError> {
        let is_cg_itself = scene.as_str() == SourceId::CG;
        for (n, item) in items.iter().enumerate() {
            let id = &item.source;
            if items[..n].iter().any(|other| other.source == *id) {
                let text = format!("'{id}' is twice in the scene '{scene}'");
                return Err(CommandError::BadValue(text));
            }
            if is_cg(item) && !is_cg_itself {
                continue;
            }
            let kind = self.find(id)?.def.kind;
            let (fits, wanted) = match is_cg_itself {
                true => (self.is_layer(id), "a page or an NDI source"),
                false => (
                    kind != SourceKind::Composition,
                    "a source with a picture of its own",
                ),
            };
            if !fits {
                return Err(CommandError::WrongKind {
                    source_id: id.clone(),
                    wanted,
                });
            }
        }
        // A source without a scene has CG over it too.
        let layers =
            |items: &[SceneItem]| items.iter().filter(|it| self.is_layer(&it.source)).count();
        let most = if is_cg_itself {
            let with_cg = self.scenes.values().filter(|items| items.iter().any(is_cg));
            let under = with_cg.map(|items| layers(items)).max().unwrap_or(0).max(1);
            under + items.len()
        } else {
            let cg = if items.iter().any(is_cg) {
                self.cg.len()
            } else {
                0
            };
            layers(items) + cg
        };
        if most > MAX_LAYERS {
            let text =
                format!("more than {MAX_LAYERS} pages and NDI sources would lie over each other");
            return Err(CommandError::Full(text));
        }
        Ok(())
    }

    /// The sources that are not given by the start of the box.
    pub(super) fn stored_sources(&self) -> Vec<StoredSource> {
        let others = self.sources.iter().filter(|s| !s.def.is_camera());
        let others = others.map(|s| StoredSource {
            id: s.def.id.clone(),
            kind: s.def.kind,
        });
        others.collect()
    }

    /// Makes the sources those that were stored. Gives what does not fit.
    pub(super) fn restore_sources(&mut self, stored: Vec<StoredSource>) -> Vec<CommandError> {
        let mut left_out = Vec::new();
        let is_stored = |id: &SourceId| stored.iter().any(|it| it.id == *id);
        let deleted = self.sources.iter().map(|s| &s.def);
        let deleted = deleted.filter(|def| def.has_address() && !is_stored(&def.id));
        for id in deleted.map(|def| def.id.clone()).collect::<Vec<_>>() {
            self.scenes
                .values_mut()
                .for_each(|items| items.retain(|it| it.source != id));
            self.cg.retain(|(source, _)| *source != id);
            self.forget(&id);
        }
        for (at, StoredSource { id, kind }) in stored.into_iter().enumerate() {
            if let Err(why) = self.restore_source(at, &id, kind) {
                left_out.push(why);
            }
        }
        left_out
    }

    fn restore_source(
        &mut self,
        at: usize,
        id: &SourceId,
        kind: SourceKind,
    ) -> Result<(), CommandError> {
        let old = self.sources.iter().position(|s| s.def.id == *id);
        let entry = match old {
            Some(old) if self.sources[old].def.kind == kind => self.sources.remove(old),
            Some(_) => {
                let text = format!("'{id}' cannot become a source of another kind");
                return Err(CommandError::BadValue(text));
            }
            None => {
                self.check_new(id)?;
                match kind {
                    SourceKind::Page | SourceKind::Ndi => self.check_room()?,
                    SourceKind::Composition => {}
                    SourceKind::Camera | SourceKind::Unknown => {
                        return Err(CommandError::UnknownSource(id.clone()));
                    }
                }
                // Its name comes with the settings.
                Entry::new(SourceDef::new(id.as_str(), id.as_str(), kind))
            }
        };
        let cameras = self.sources.iter().filter(|s| s.def.is_camera()).count();
        let at = (cameras + at).min(self.sources.len());
        self.sources.insert(at, entry);
        if kind == SourceKind::Composition {
            // Until what is in it comes. Without that it can still be changed and deleted.
            self.scenes.entry(id.clone()).or_default();
        }
        Ok(())
    }

    /// It is nowhere any more. A field that showed it is empty.
    fn forget(&mut self, id: &SourceId) {
        self.sources.retain(|s| s.def.id != *id);
        self.scenes.remove(id);
        self.buttons.retain(|button| button != id);
        self.stream.forget(id);
        self.aside
            .retain(|one| one.field.source.as_ref() != Some(id));
        let areas = self.views.values_mut().flat_map(|view| &mut view.areas);
        for field in areas.flat_map(|area| &mut area.fields) {
            field.source.take_if(|source| source == id);
        }
    }

    fn is_layer(&self, id: &SourceId) -> bool {
        self.find(id).is_ok_and(|entry| entry.def.has_address())
    }

    fn check_new(&self, id: &SourceId) -> Result<(), CommandError> {
        let is_long = id.as_str().len() > LONGEST_ID;
        if is_long || !is_id(id.as_str()) || is_taken(id.as_str()) {
            let text = format!("'{id}' is no id for a source or a scene");
            return Err(CommandError::BadValue(text));
        }
        Ok(())
    }

    fn check_room(&self) -> Result<(), CommandError> {
        let guests = self.sources.iter().filter(|s| s.def.has_address());
        if guests.count() >= MAX_GUESTS {
            let text = format!("there are already {MAX_GUESTS} pages and NDI sources");
            return Err(CommandError::Full(text));
        }
        Ok(())
    }

    fn check_off_air(&self, id: &SourceId) -> Result<(), CommandError> {
        let from = self.fade.as_ref().map(|fade| &fade.from);
        if [&self.program, &self.preview].contains(&id) || from == Some(id) {
            return Err(CommandError::InUse(
                id.clone(),
                "in program or in preview".into(),
            ));
        }
        Ok(())
    }

    fn check_not_sent(&self, id: &SourceId) -> Result<(), CommandError> {
        let outputs = self.ndi.settings();
        match outputs.iter().find(|output| output.show == *id) {
            Some(output) => Err(CommandError::InUse(
                id.clone(),
                format!("sent over NDI as '{}'", output.name),
            )),
            None => Ok(()),
        }
    }
}

fn is_cg(item: &SceneItem) -> bool {
    item.source.as_str() == SourceId::CG
}

fn nameless(id: &SourceId) -> CommandError {
    CommandError::BadValue(format!("'{id}' is new and has no name"))
}
