//! The sources: finding one, and whether it fits where it is wanted.

use std::fmt::Display;

use vs_api::{
    CAMERA_ZOOM, CameraSetting, LONGEST_NAME, Signal, SourceAddress, SourceId, SourceKind,
    SourceName, StreamSetting,
};

use super::Switcher;
use crate::recordings::PROGRAM;
use crate::{CommandError, SourceDef, address};

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub def: SourceDef,
    pub signal: Signal,
    /// How many times it was asked to be loaded again.
    pub reloads: u32,
}

impl Entry {
    /// Nothing has come from it yet.
    pub fn new(def: SourceDef) -> Self {
        Self {
            def,
            signal: Signal::Off,
            reloads: 0,
        }
    }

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
        SourceAddress {
            id,
            address,
            zoom,
            transparent,
        }: &SourceAddress,
    ) -> Result<(), CommandError> {
        let kind = self.check_over(id)?;
        if transparent.is_some() && kind != SourceKind::Ndi {
            let text = format!("'{id}' has a transparency, but is no NDI source");
            return Err(CommandError::BadValue(text));
        }
        address::check(kind, address)
            .map_err(|why| CommandError::BadValue(format!("the address of '{id}' {why}")))?;
        zoom.map_or(Ok(()), |zoom| address::check_zoom(kind, zoom))
            .map_err(|why| CommandError::BadValue(format!("'{id}' {why}")))
    }

    /// Every source can be the stream. None means that there is no stream.
    pub(super) fn check_stream(&self, stream: Option<&StreamSetting>) -> Result<(), CommandError> {
        let Some(StreamSetting { source, status }) = stream else {
            return Ok(());
        };
        self.find(source)?;
        address::check_status(status).map_err(|why| {
            CommandError::BadValue(format!("the address of the status of the stream {why}"))
        })
    }

    pub(super) fn check_camera(
        &self,
        CameraSetting { id, zoom }: &CameraSetting,
    ) -> Result<(), CommandError> {
        self.camera(id)?;
        check_enlarged(id, *zoom)
    }

    pub(super) fn check_name(
        &self,
        SourceName { id, name }: &SourceName,
    ) -> Result<(), CommandError> {
        self.find(id)?;
        check_name(id, name)
    }

    pub(super) fn rename(&mut self, SourceName { id, name }: SourceName) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.name = name;
        }
    }

    pub(super) fn enlarge(&mut self, CameraSetting { id, zoom }: CameraSetting) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == id) {
            s.def.zoom = zoom;
        }
    }

    pub(super) fn move_source(&mut self, new: SourceAddress) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.def.id == new.id) {
            s.def.address = new.address;
            s.def.zoom = new.zoom.unwrap_or(s.def.zoom);
            s.def.transparent = new.transparent.unwrap_or(s.def.transparent);
        }
    }
}

pub(super) fn check_name(id: impl Display, name: &str) -> Result<(), CommandError> {
    if name.trim().is_empty() {
        return Err(CommandError::BadValue(format!("'{id}' has no name")));
    }
    if name.chars().count() > LONGEST_NAME {
        let text = format!("the name of '{id}' is longer than {LONGEST_NAME}");
        return Err(CommandError::BadValue(text));
    }
    Ok(())
}

/// Whether a camera can be made so many percent large.
pub(super) fn check_enlarged(id: &SourceId, zoom: u32) -> Result<(), CommandError> {
    if !CAMERA_ZOOM.contains(&zoom) {
        let (least, most) = CAMERA_ZOOM.into_inner();
        let text = format!("'{id}' has a zoom that is not between {least} and {most}");
        return Err(CommandError::BadValue(text));
    }
    Ok(())
}
