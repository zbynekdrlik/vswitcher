use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use vs_api::Lut;

use crate::scenes::is_id;
use crate::store::{StoreError, read_json, write_json};
use crate::{LutTable, LutTables};

/// The tables of the own LUTs on the disk, each in a file of its own in a folder beside the settings. The settings are
/// written after every cut, and a table is large and stays.
pub struct LutFiles {
    folder: PathBuf,
    /// What is in the files.
    there: LutTables,
}

impl LutFiles {
    /// Of the settings that are stored at `settings`.
    pub fn beside(settings: &Path) -> Self {
        Self {
            folder: settings.with_extension("luts"),
            there: LutTables::new(),
        }
    }

    /// Reads the tables of these LUTs. The LUTs whose table cannot be read are missing in it, and why is told.
    pub fn read(&mut self, luts: &[Lut]) -> (LutTables, Vec<StoreError>) {
        let mut left_out = Vec::new();
        for lut in luts {
            match self.read_one(&lut.id) {
                Ok(table) => drop(self.there.insert(lut.id.clone(), table)),
                Err(why) => left_out.push(why),
            }
        }
        (self.there.clone(), left_out)
    }

    /// Of those that were read only these are in use. The files of the others stay, because the settings from before,
    /// which are kept, speak of them.
    pub fn leave_others(&mut self, tables: &LutTables) {
        self.there.retain(|id, _| tables.contains_key(id));
    }

    fn read_one(&self, id: &str) -> Result<LutTable, StoreError> {
        let path = self.file(id);
        let missing = |kind: ErrorKind| StoreError::Io {
            path: path.clone(),
            source: kind.into(),
        };
        // Somebody can have written another name into the settings.
        if !is_id(id) {
            return Err(missing(ErrorKind::InvalidInput));
        }
        read_json(&path)?.ok_or_else(|| missing(ErrorKind::NotFound))
    }

    /// Writes those that are not there yet, as many as it can. It has to be done before the settings that speak of them
    /// are written. When the power goes between the two, a LUT that got another file has its new colours and its old name.
    pub fn write(&mut self, tables: &LutTables) -> Result<(), StoreError> {
        let mut written = Ok(());
        for (id, table) in tables {
            if self.there.get(id) != Some(table) {
                match write_json(&self.file(id), table, || Ok(())) {
                    Ok(()) => drop(self.there.insert(id.clone(), table.clone())),
                    Err(why) => written = Err(why),
                }
            }
        }
        written
    }

    /// Whether the LUT has a file, also one with the colours from before.
    pub fn has(&self, id: &str) -> bool {
        self.there.contains_key(id)
    }

    /// Deletes those of the LUTs that are gone, once the settings do not speak of them any more. When the power goes
    /// between the two, a file stays that nobody needs.
    pub fn clean(&mut self, tables: &LutTables) -> Result<(), StoreError> {
        let is_gone = |id: &&String| !tables.contains_key(*id);
        for id in self
            .there
            .keys()
            .filter(is_gone)
            .cloned()
            .collect::<Vec<_>>()
        {
            let path = self.file(&id);
            match fs::remove_file(&path) {
                Err(source) if source.kind() != io::ErrorKind::NotFound => {
                    return Err(StoreError::Io { path, source });
                }
                _ => drop(self.there.remove(&id)),
            }
        }
        Ok(())
    }

    fn file(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }
}
