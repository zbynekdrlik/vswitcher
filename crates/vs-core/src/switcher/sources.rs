//! The sources: finding one, and whether it fits where it is wanted.

use vs_api::{Signal, SourceAddress, SourceId, SourceKind, SourceName};

use super::Switcher;
use crate::recordings::PROGRAM;
use crate::{CommandError, SourceDef, address};

const MAX_NAME: usize = 64;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub def: SourceDef,
    pub signal: Signal,
    /// How many times it was asked to be loaded again.
    pub reloads: u32,
}

impl Entry {
    /// What is not used has no signal, whatever came before.
    pub fn signal(&self) -> Signal {
        match self.def.has_address() && self.def.address.is_empty() {
            true => Signal::Off,
            false => self.signal,
        }
    }
}

impl Switcher {
    pub(super) fn find(&self, id: &SourceId) -> Result<&Entry, CommandError> {
        self.sources
            .iter()
            .find(|s| s.def.id == *id)
            .ok_or_else(|| CommandError::UnknownSource(id.clone()))
    }

    pub(super) fn entry(&mut self, id: &SourceId) -> Result<&mut Entry, CommandError> {
        self.sources
            .iter_mut()
            .find(|s| s.def.id == *id)
            .ok_or_else(|| CommandError::UnknownSource(id.clone()))
    }

    pub(super) fn camera(&self, id: &SourceId) -> Result<&Entry, CommandError> {
        let entry = self.find(id)?;
        if entry.def.kind != SourceKind::Camera {
            return Err(CommandError::WrongKind {
                source_id: id.clone(),
                wanted: "a camera",
            });
        }
        Ok(entry)
    }

    pub(super) fn check_grading(&self, id: &SourceId) -> Result<(), CommandError> {
        if id.as_str() == PROGRAM {
            return Ok(());
        }
        self.camera(id).map(|_| ())
    }

    /// Only what has an address can lie over a camera. Gives its kind.
    pub(super) fn check_over(&self, id: &SourceId) -> Result<SourceKind, CommandError> {
        let entry = self.find(id)?;
        if !entry.def.has_address() {
            return Err(CommandError::WrongKind {
                source_id: id.clone(),
                wanted: "a page or an NDI source",
            });
        }
        Ok(entry.def.kind)
    }

    pub(super) fn check_address(
        &self,
        SourceAddress { id, address, zoom }: &SourceAddress,
    ) -> Result<(), CommandError> {
        let kind = self.check_over(id)?;
        address::check(kind, address)
            .map_err(|why| CommandError::BadValue(format!("the address of '{id}' {why}")))?;
        zoom.map_or(Ok(()), |zoom| address::check_zoom(kind, zoom))
            .map_err(|why| CommandError::BadValue(format!("'{id}' {why}")))
    }

    pub(super) fn check_name(
        &self,
        SourceName { id, name }: &SourceName,
    ) -> Result<(), CommandError> {
        self.find(id)?;
        if name.trim().is_empty() {
            return Err(CommandError::BadValue(format!("'{id}' has no name")));
        }
        if name.chars().count() > MAX_NAME {
            let text = format!("the name of '{id}' is longer than {MAX_NAME}");
            return Err(CommandError::BadValue(text));
        }
        Ok(())
    }

    pub(super) fn rename(&mut self, SourceName { id, name }: SourceName) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.name = name;
        }
    }

    pub(super) fn move_source(&mut self, SourceAddress { id, address, zoom }: SourceAddress) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.address = address;
            s.def.zoom = zoom.unwrap_or(s.def.zoom);
        }
    }
}
