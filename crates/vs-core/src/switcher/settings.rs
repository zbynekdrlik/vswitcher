//! What stays the same between two starts.

use std::sync::Arc;

use vs_api::*;

use super::luts::{fields, without_lost};
use super::{Switcher, check_delay, check_fade, check_mbps};
use crate::cg::Layer;
use crate::layouts;
use crate::ndi::Outputs;
use crate::{Applied, Chosen, CommandError, Effect, PutAside, Stored, aside};

impl Switcher {
    /// Takes over what was stored before the last stop. What does not fit any more, for example the
    /// name of a source that is gone, is left out and returned: a vswitcher must start.
    pub fn restore(&mut self, stored: Stored) -> Vec<CommandError> {
        // All the rest speaks of them.
        let sources = stored.sources.map(|sources| self.restore_sources(sources));
        let mut left_out = sources.unwrap_or_default();
        let is_before_scenes = stored.scenes.is_none();
        let Settings {
            fade_ms,
            cg_fade_ms,
            names,
            addresses,
            cameras,
            moderatori_over,
            program_mbps,
            camera_mbps,
            record_with_program,
            sound_delay_ms,
            ndi,
            stream,
            buttons,
        } = stored.settings;
        match check_fade(fade_ms) {
            Ok(()) => self.fade_ms = fade_ms,
            Err(e) => left_out.push(e),
        }
        match check_fade(cg_fade_ms) {
            Ok(()) => self.cg_fade_ms = cg_fade_ms,
            Err(e) => left_out.push(e),
        }
        for name in names {
            match self.check_name(&name) {
                Ok(()) => self.rename(name),
                Err(e) => left_out.push(e),
            }
        }
        for address in addresses {
            match self.check_address(&address) {
                Ok(()) => self.move_source(address),
                Err(e) => left_out.push(e),
            }
        }
        for camera in cameras {
            match self.check_camera(&camera) {
                Ok(()) => self.enlarge(camera),
                Err(e) => left_out.push(e),
            }
        }
        if let Some(over) = moderatori_over {
            match self.check_over(&over) {
                Ok(_) => self.put_over_moderatori(&over),
                Err(e) => left_out.push(e),
            }
        }
        if let Some(mut scenes) = stored.scenes {
            // The others count the sources of CG.
            let cg = scenes.remove_entry(&SourceId::new(SourceId::CG));
            // The one of a page that was deleted is not to come back with the start.
            let sources = &self.sources;
            let is_of_guest = |id: &SourceId| {
                let mut all = sources.iter();
                all.any(|s| s.def.id == *id && s.def.has_address())
            };
            self.scenes
                .retain(|id, _| scenes.contains_key(id) || !is_of_guest(id));
            for source in &self.sources {
                let id = &source.def.id;
                let is_added = source.def.kind == SourceKind::Composition
                    && id.as_str() != SourceId::MODERATORI;
                if is_added && !scenes.contains_key(id) {
                    let text = format!("nothing says what is in the scene '{id}'");
                    left_out.push(CommandError::BadValue(text));
                }
            }
            for (scene, items) in cg.into_iter().chain(scenes) {
                let is_known = || self.find(&scene).map(drop);
                let known = (scene.as_str() != SourceId::CG).then(is_known);
                let known = known.unwrap_or(Ok(()));
                match known.and_then(|()| self.check_items(&scene, &items)) {
                    Ok(()) => self.put_items(scene, items),
                    Err(e) => left_out.push(e),
                }
            }
        }
        for (mbps, own) in [
            (program_mbps, &mut self.program_mbps),
            (camera_mbps, &mut self.camera_mbps),
        ] {
            let Some(mbps) = mbps else { continue };
            match check_mbps(mbps) {
                Ok(()) => *own = mbps,
                Err(e) => left_out.push(e),
            }
        }
        if let Some(mut cameras) = record_with_program {
            cameras.retain(|id| {
                let camera = self.camera(id).map(drop);
                camera.map_err(|e| left_out.push(e)).is_ok()
            });
            match self.check_recorded(&cameras) {
                Ok(()) => self.record_with_program = cameras,
                Err(e) => left_out.push(e),
            }
        }
        if let Some(ms) = sound_delay_ms {
            match check_delay(ms) {
                Ok(()) => self.sound_delay_ms = ms,
                Err(e) => left_out.push(e),
            }
        }
        if let Some(ndi) = ndi {
            match self.check_ndi(&ndi) {
                Ok(()) => self.ndi.set(ndi),
                Err(e) => left_out.push(e),
            }
        }
        if let Some(stream) = stream {
            match self.check_stream(stream.as_ref()) {
                Ok(()) => self.stream.set(stream),
                Err(e) => left_out.push(e),
            }
        }
        if let Some(mut buttons) = buttons {
            // The others keep their order.
            buttons.retain(|id| {
                let found = self.find(id).map(drop);
                found.map_err(|e| left_out.push(e)).is_ok()
            });
            match self.check_buttons(&buttons) {
                Ok(()) => self.buttons = buttons,
                Err(e) => left_out.push(e),
            }
        }
        for lut in stored.luts {
            let lost = || format!("the LUT '{}' has lost its colours", lut.id);
            let table = stored.lut_tables.get(&lut.id).cloned();
            let table = table.ok_or_else(|| CommandError::BadValue(lost()));
            if let Err(e) = table.and_then(|table| self.put_lut(lut, table)) {
                left_out.push(e);
            }
        }
        for (view, mut layout) in stored.views {
            if without_lost(&self.luts, fields(&mut layout)) {
                let text = format!("'{}' has a LUT that is not there", view.as_str());
                left_out.push(CommandError::BadValue(text));
            }
            match self.check_view(view, &layout) {
                Ok(()) => drop(self.views.insert(view, layout)),
                Err(e) => left_out.push(e),
            }
        }
        // Nobody sees these, so nobody has to be told that one of them does not fit any more.
        let fits = |one: &PutAside| {
            let layout = self.views.get(&one.view);
            let area = layout.and_then(|layout| layout.areas.get(one.area));
            let is_known = |id: &SourceId| self.find(id).is_ok();
            area.is_some_and(|area| one.fits(area))
                && layouts::check_field(&one.field, &self.luts, is_known).is_ok()
        };
        let mut aside = stored.aside;
        without_lost(&self.luts, aside.iter_mut().map(|one| &mut one.field));
        aside.retain(fits);
        self.aside = aside;
        for (name, show) in stored.outputs {
            // Nobody misses an output that this start does not have.
            if let Some(shown) = self.outputs.get_mut(&name)
                && show != Show::Unknown
            {
                *shown = show;
            }
        }
        if let Some(chosen) = stored.chosen {
            left_out.extend(self.choose(chosen, is_before_scenes));
        }
        if left_out.is_empty() {
            self.commit();
        } else {
            self.settings_lost();
        }
        left_out
    }

    /// Everything is there at once, without a fade. Gives what does not fit. The camera in Moderatori is in its scene,
    /// but not in a file from before the scenes, and not when it was switched off.
    fn choose(&mut self, chosen: Chosen, is_before_scenes: bool) -> Vec<CommandError> {
        let (program, preview) = (self.find(&chosen.program), self.find(&chosen.preview));
        let camera = match is_before_scenes {
            true => self.camera(&chosen.moderatori).map(drop),
            false => Ok(()),
        };
        let checks = [
            program.map(drop),
            preview.map(drop),
            camera,
            self.check_grading(&chosen.grading),
        ];
        let [program, preview, camera, grading] = checks.each_ref().map(Result::is_ok);
        for (is_right, own, wanted) in [
            (program, &mut self.program, chosen.program),
            (preview, &mut self.preview, chosen.preview),
            (grading, &mut self.grading, chosen.grading),
        ] {
            if is_right {
                *own = wanted;
            }
        }
        if camera && is_before_scenes {
            self.put_in_moderatori(&chosen.moderatori);
        } else if self.camera(&chosen.moderatori).is_ok() {
            self.moderatori = chosen.moderatori;
            let scene = SourceId::new(SourceId::MODERATORI);
            let items = self.scenes.get(&scene).cloned().unwrap_or_default();
            // One that is on there counts more.
            self.put_items(scene, items);
        }
        for (id, layer) in &mut self.cg {
            *layer = Layer::still(chosen.cg.contains(id));
        }
        self.crew.cam4 = chosen.crew_cam4;
        self.recordings.restore(chosen.recorded);
        checks.into_iter().filter_map(Result::err).collect()
    }

    /// The program is the one where a fade that runs is going.
    pub(super) fn chosen(&self) -> Chosen {
        let on = self.cg.iter().filter(|(_, layer)| layer.is_on());
        Chosen {
            program: self.program.clone(),
            preview: self.preview.clone(),
            cg: on.map(|(id, _)| id.clone()).collect(),
            moderatori: self.moderatori.clone(),
            grading: self.grading.clone(),
            crew_cam4: self.crew.cam4,
            recorded: self.recordings.stored(),
        }
    }

    /// Tells the operator that a part of the stored settings could not be used.
    pub fn settings_lost(&mut self) {
        self.settings_incomplete = true;
        self.commit();
    }

    pub fn stored(&self) -> Stored {
        Stored {
            settings: self.settings(),
            sources: Some(self.stored_sources()),
            scenes: Some(self.all_scenes()),
            views: self.views.clone(),
            luts: self.luts.clone(),
            lut_tables: Arc::clone(&self.lut_tables),
            aside: self.aside.clone(),
            outputs: self.outputs.clone(),
            chosen: Some(self.chosen()),
        }
    }

    pub fn settings(&self) -> Settings {
        Settings {
            fade_ms: self.fade_ms,
            cg_fade_ms: self.cg_fade_ms,
            names: self
                .sources
                .iter()
                .map(|s| SourceName {
                    id: s.def.id.clone(),
                    name: s.def.name.clone(),
                })
                .collect(),
            addresses: self
                .sources
                .iter()
                .filter(|s| s.def.has_address())
                .map(|s| SourceAddress {
                    id: s.def.id.clone(),
                    address: s.def.address.clone(),
                    zoom: s.def.is_page().then_some(s.def.zoom),
                    transparent: s.def.is_ndi().then_some(s.def.transparent),
                })
                .collect(),
            cameras: (self.sources.iter())
                .filter(|s| s.def.is_camera())
                .map(|s| CameraSetting {
                    id: s.def.id.clone(),
                    zoom: s.def.zoom,
                })
                .collect(),
            moderatori_over: self.moderatori_over(),
            program_mbps: Some(self.program_mbps),
            camera_mbps: Some(self.camera_mbps),
            record_with_program: Some(self.record_with_program.clone()),
            sound_delay_ms: Some(self.sound_delay_ms),
            ndi: Some(self.ndi.settings()),
            stream: Some(self.stream.setting().cloned()),
            buttons: Some(self.buttons.clone()),
        }
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<Applied, CommandError> {
        let effects = vec![self.change_settings(settings)?];
        Ok(self.applied(None, effects))
    }

    pub(super) fn change_settings(&mut self, settings: Settings) -> Result<Effect, CommandError> {
        check_fade(settings.fade_ms)?;
        check_fade(settings.cg_fade_ms)?;
        for name in &settings.names {
            self.check_name(name)?;
        }
        for address in &settings.addresses {
            self.check_address(address)?;
        }
        for camera in &settings.cameras {
            self.check_camera(camera)?;
        }
        if let Some(over) = &settings.moderatori_over {
            self.check_over(over)?;
        }
        [settings.program_mbps, settings.camera_mbps]
            .into_iter()
            .flatten()
            .try_for_each(check_mbps)?;
        if let Some(cameras) = &settings.record_with_program {
            self.check_recorded(cameras)?;
        }
        settings.sound_delay_ms.map_or(Ok(()), check_delay)?;
        if let Some(ndi) = &settings.ndi {
            self.check_ndi(ndi)?;
        }
        if let Some(stream) = &settings.stream {
            self.check_stream(stream.as_ref())?;
        }
        if let Some(buttons) = &settings.buttons {
            self.check_buttons(buttons)?;
        }
        self.fade_ms = settings.fade_ms;
        self.cg_fade_ms = settings.cg_fade_ms;
        for name in settings.names {
            self.rename(name);
        }
        for address in settings.addresses {
            self.move_source(address);
        }
        for camera in settings.cameras {
            self.enlarge(camera);
        }
        if let Some(over) = settings.moderatori_over {
            self.put_over_moderatori(&over);
        }
        self.program_mbps = settings.program_mbps.unwrap_or(self.program_mbps);
        self.camera_mbps = settings.camera_mbps.unwrap_or(self.camera_mbps);
        if let Some(cameras) = settings.record_with_program {
            self.record_with_program = cameras;
        }
        self.sound_delay_ms = settings.sound_delay_ms.unwrap_or(self.sound_delay_ms);
        if let Some(ndi) = settings.ndi {
            self.ndi.set(ndi);
        }
        if let Some(stream) = settings.stream {
            self.stream.set(stream);
        }
        if let Some(buttons) = settings.buttons {
            self.buttons = buttons;
        }
        Ok(self.repaired())
    }

    /// People have set something, and the file will have it as it is now. What could not be used of it is over.
    pub(super) fn repaired(&mut self) -> Effect {
        self.settings_incomplete = false;
        Effect::Store
    }

    /// A whole new layout. What the smaller grids of the one before it had put aside belongs to nothing any more.
    pub fn set_view(&mut self, view: ViewId, layout: Layout) -> Result<Applied, CommandError> {
        self.check_view(view, &layout)?;
        self.aside.retain(|one| one.view != view);
        let effects = vec![self.change_view(view, layout)?];
        Ok(self.applied(None, effects))
    }

    /// The same layout with something else in it.
    fn change_view(&mut self, view: ViewId, layout: Layout) -> Result<Effect, CommandError> {
        self.check_view(view, &layout)?;
        self.views.insert(view, layout);
        Ok(self.repaired())
    }

    pub(super) fn set_field(&mut self, a: FieldArgs) -> Result<Effect, CommandError> {
        let mut layout = self.view(a.view)?;
        layouts::field(&mut layout, a.area, a.field)?.source = a.source;
        self.change_view(a.view, layout)
    }

    pub(super) fn divide(&mut self, a: DivideArgs) -> Result<Effect, CommandError> {
        let mut layout = self.view(a.view)?;
        let area = layout.areas.get_mut(a.area);
        let area = area.ok_or(CommandError::NotFound("area in this view"))?;
        layouts::check_split(a.area, a.cols, a.rows)?;
        let place = (a.view, a.area);
        let mut aside = self.aside.clone();
        aside::divide(&mut aside, place, area, (a.cols, a.rows));
        let effect = self.change_view(a.view, layout)?;
        self.aside = aside;
        Ok(effect)
    }

    fn view(&self, view: ViewId) -> Result<Layout, CommandError> {
        let layout = self.views.get(&view).cloned();
        layout.ok_or(CommandError::NotFound("layout"))
    }

    pub(super) fn check_ndi(&self, all: &[NdiSetting]) -> Result<(), CommandError> {
        Outputs::check(all, |id| self.find(id).is_ok())
    }

    fn check_buttons(&self, buttons: &[SourceId]) -> Result<(), CommandError> {
        for id in buttons {
            self.find(id)?;
        }
        once(buttons, "has two buttons")
    }

    fn check_recorded(&self, cameras: &[SourceId]) -> Result<(), CommandError> {
        for id in cameras {
            self.camera(id)?;
        }
        once(cameras, "is recorded twice with the program")
    }

    pub(super) fn check_layout(&self, layout: &Layout) -> Result<(), CommandError> {
        Ok(layouts::check(layout, &self.luts, |id| {
            self.find(id).is_ok()
        })?)
    }

    fn check_view(&self, view: ViewId, layout: &Layout) -> Result<(), CommandError> {
        if !self.views.contains_key(&view) {
            return Err(CommandError::NotFound("layout"));
        }
        self.check_layout(layout)
    }
}

/// Whether each of them is there once.
fn once(ids: &[SourceId], wrong: &str) -> Result<(), CommandError> {
    let twice = ids
        .iter()
        .enumerate()
        .find(|(n, id)| ids[..*n].contains(id));
    match twice {
        Some((_, id)) => Err(CommandError::BadValue(format!("'{id}' {wrong}"))),
        None => Ok(()),
    }
}
