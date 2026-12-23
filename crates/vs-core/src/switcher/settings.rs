//! What stays the same between two starts.

use vs_api::{Layout, Settings, Show, SourceAddress, SourceName, ViewId};

use super::{Switcher, check_fade};
use crate::layouts::{self, LayoutError};
use crate::{Applied, CommandError, Effect, Stored};

impl Switcher {
    /// Takes over what was stored before the last stop. What does not fit any more, for example the
    /// name of a source that is gone, is left out and returned: a vswitcher must start.
    pub fn restore(&mut self, stored: Stored) -> Vec<CommandError> {
        let mut left_out = Vec::new();
        let Settings {
            fade_ms,
            cg_fade_ms,
            names,
            addresses,
            moderatori_over,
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
        if let Some(over) = moderatori_over {
            match self.check_over(&over) {
                Ok(_) => self.moderatori.over = Some(over),
                Err(e) => left_out.push(e),
            }
        }
        for (view, layout) in stored.views {
            match self.check_view(view, &layout) {
                Ok(()) => drop(self.views.insert(view, layout)),
                Err(e) => left_out.push(e),
            }
        }
        for (name, show) in stored.outputs {
            // Nobody misses an output that this start does not have.
            if let Some(shown) = self.outputs.get_mut(&name)
                && show != Show::Unknown
            {
                *shown = show;
            }
        }
        if left_out.is_empty() {
            self.commit();
        } else {
            self.settings_lost();
        }
        left_out
    }

    /// Tells the operator that a part of the stored settings could not be used.
    pub fn settings_lost(&mut self) {
        self.settings_incomplete = true;
        self.commit();
    }

    pub fn stored(&self) -> Stored {
        Stored {
            settings: self.settings(),
            views: self.views.clone(),
            outputs: self.outputs.clone(),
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
                })
                .collect(),
            moderatori_over: self.moderatori.over.clone(),
        }
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<Applied, CommandError> {
        check_fade(settings.fade_ms)?;
        check_fade(settings.cg_fade_ms)?;
        for name in &settings.names {
            self.check_name(name)?;
        }
        for address in &settings.addresses {
            self.check_address(address)?;
        }
        if let Some(over) = &settings.moderatori_over {
            self.check_over(over)?;
        }
        self.fade_ms = settings.fade_ms;
        self.cg_fade_ms = settings.cg_fade_ms;
        for name in settings.names {
            self.rename(name);
        }
        for address in settings.addresses {
            self.move_source(address);
        }
        if settings.moderatori_over.is_some() {
            self.moderatori.over = settings.moderatori_over;
        }
        self.settings_incomplete = false;
        Ok(self.applied(None, vec![Effect::Store]))
    }

    pub fn set_view(&mut self, view: ViewId, layout: Layout) -> Result<Applied, CommandError> {
        self.check_view(view, &layout)?;
        self.views.insert(view, layout);
        self.settings_incomplete = false;
        Ok(self.applied(None, vec![Effect::Store]))
    }

    pub(super) fn check_layout(&self, layout: &Layout) -> Result<(), CommandError> {
        layouts::check(layout, |id| self.find(id).is_ok()).map_err(|e| match e {
            LayoutError::Wrong(text) => CommandError::BadValue(text),
            LayoutError::UnknownSource(id) => CommandError::UnknownSource(id),
        })
    }

    fn check_view(&self, view: ViewId, layout: &Layout) -> Result<(), CommandError> {
        if !self.views.contains_key(&view) {
            return Err(CommandError::NotFound("layout"));
        }
        self.check_layout(layout)
    }
}
