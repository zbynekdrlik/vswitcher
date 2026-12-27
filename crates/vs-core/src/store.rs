use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use vs_api::{Layout, Lut, SceneItem, Settings, Show, SourceId, SourceKind, ViewId};

use crate::switcher::{fields, without_lost};
use crate::{LutFiles, LutTables, PutAside};

/// What vswitcher keeps on disk between two starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub settings: Settings,
    /// All sources but the cameras, in their order: one that is not here was deleted. A file from before the scenes
    /// does not say it, and so it is with the scenes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<StoredSource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenes: Option<BTreeMap<SourceId, Vec<SceneItem>>>,
    pub views: BTreeMap<ViewId, Layout>,
    /// The own LUTs. A file from before them has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub luts: Vec<Lut>,
    /// Their colours, which are in files of their own ([`crate::LutFiles`]).
    #[serde(skip)]
    pub lut_tables: Arc<LutTables>,
    /// The fields for which the grids of the views have no place now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aside: Vec<PutAside>,
    /// What each output shows. A file from before the outputs has none.
    #[serde(default)]
    pub outputs: BTreeMap<String, Show>,
    /// What was on air. A file from before it has none, and vswitcher starts with what the box begins with.
    #[serde(default)]
    pub chosen: Option<Chosen>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSource {
    pub id: SourceId,
    pub kind: SourceKind,
}

/// What the operator chose last. After a restart in the middle of a service everything goes on as it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    pub program: SourceId,
    pub preview: SourceId,
    /// The layers that are on.
    pub cg: Vec<SourceId>,
    /// The camera in Moderatori.
    pub moderatori: SourceId,
    pub grading: SourceId,
    /// The cameramen see camera 4.
    pub crew_cam4: bool,
    /// What was to be recorded. A file from before it does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded: Option<BTreeSet<SourceId>>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot read or write {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is damaged and was put aside: {source}")]
    Damaged {
        path: PathBuf,
        source: serde_json::Error,
    },
}

impl Stored {
    /// `None` when nothing has been stored yet. A damaged file is an error, and it is kept as
    /// `*.damaged`, so the next save does not write over what may still be rescued.
    pub fn load(path: &Path) -> Result<Option<Self>, StoreError> {
        read_json(path)
    }

    /// Whether the file has something that would be gone when these are written there: from a newer vswitcher, or
    /// for something that this start does not have.
    pub fn would_lose(&self, path: &Path) -> bool {
        let read = || {
            let file: Value = serde_json::from_slice(&fs::read(path)?)?;
            Ok::<_, io::Error>(!holds(&serde_json::to_value(self)?, &file))
        };
        read().unwrap_or(true)
    }

    /// The same without the LUTs that have no file. Their fields show the pictures as they are.
    pub fn with_luts_of(mut self, files: &LutFiles) -> Self {
        self.luts.retain(|lut| files.has(&lut.id));
        for layout in self.views.values_mut() {
            without_lost(&self.luts, fields(layout));
        }
        without_lost(&self.luts, self.aside.iter_mut().map(|one| &mut one.field));
        self
    }

    /// Writes a new file and puts it in place of the old one, so a power cut leaves one of the two
    /// whole.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        write_json(path, self, || Ok(()))
    }

    /// The same where a file is that could not be read. It is kept as `*.unread-1`, or with the next number that
    /// is free, once the new one is on the disk. Gives its name.
    pub fn save_beside(&self, path: &Path) -> Result<Option<PathBuf>, StoreError> {
        write_json(path, self, || keep(path))
    }
}

/// `None` when there is no such file. A damaged one is put aside as `*.damaged`.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StoreError::Io {
                path: path.into(),
                source,
            });
        }
    };
    let source = match serde_json::from_str(&text) {
        Ok(read) => return Ok(Some(read)),
        Err(source) => source,
    };
    let path = path.to_path_buf();
    Err(match fs::rename(&path, path.with_extension("damaged")) {
        Ok(()) => StoreError::Damaged { path, source },
        Err(source) => StoreError::Io { path, source },
    })
}

/// Writes a new file and puts it in place of the old one. `before` is done between the two.
pub(crate) fn write_json<T>(
    path: &Path,
    what: &impl Serialize,
    before: impl FnOnce() -> io::Result<T>,
) -> Result<T, StoreError> {
    let write = || {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("new");
        let mut file = fs::File::create(&new)?;
        file.write_all(&serde_json::to_vec_pretty(what)?)?;
        file.sync_all()?;
        let done = before()?;
        fs::rename(&new, path)?;
        Ok(done)
    };
    write().map_err(|source| StoreError::Io {
        path: path.into(),
        source,
    })
}

/// Whether everything that is in `other` is here too. The order of a list does not matter.
fn holds(here: &Value, other: &Value) -> bool {
    match (here, other) {
        (Value::Object(here), Value::Object(other)) => {
            let is_here = |(name, value): (&String, &Value)| {
                value.is_null() || here.get(name).is_some_and(|here| holds(here, value))
            };
            other.iter().all(is_here)
        }
        (Value::Array(here), Value::Array(other)) => {
            let is_here = |value| here.iter().any(|here| holds(here, value));
            other.iter().all(is_here)
        }
        _ => here == other,
    }
}

fn keep(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let mut number = 1;
    let mut free = path.with_extension("unread-1");
    while free.try_exists()? {
        number += 1;
        free = path.with_extension(format!("unread-{number}"));
    }
    // Under both names: a power cut must not leave the place empty.
    fs::hard_link(path, &free)?;
    Ok(Some(free))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_is_missing_is_found_wherever_it_is() {
        let here = json!({"a": 1, "b": [{"c": 2, "d": 3}, 4], "e": {"f": 5}});
        for other in [
            json!({}),
            json!({"a": 1, "x": null}),
            json!({"b": [4, {"d": 3}], "e": {}}),
        ] {
            assert!(holds(&here, &other), "{other}");
        }
        for other in [
            json!({"a": 2}),
            json!({"x": 1}),
            json!({"b": [{"c": 3}]}),
            json!({"b": [4, 5]}),
            json!({"e": {"f": 5, "x": 1}}),
            json!({"e": [5]}),
        ] {
            assert!(!holds(&here, &other), "{other}");
        }
    }

    /// The power can go before the new one is in its place.
    #[test]
    fn the_file_stays_in_its_place_while_it_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("vswitcher.json");
        assert_eq!(keep(&path).unwrap(), None);
        fs::write(&path, "old").unwrap();
        let kept = [keep(&path), keep(&path)].map(|kept| kept.unwrap().unwrap());
        assert_ne!(kept[0], kept[1]);
        for file in [&path, &kept[0], &kept[1]] {
            assert_eq!(fs::read_to_string(file).unwrap(), "old");
        }
    }
}
