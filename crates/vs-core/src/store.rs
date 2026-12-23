use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vs_api::{CgLayer, Layout, Settings, Show, SourceId, ViewId};

/// What vswitcher keeps on disk between two starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub settings: Settings,
    pub views: BTreeMap<ViewId, Layout>,
    /// What each output shows. A file from before the outputs has none.
    #[serde(default)]
    pub outputs: BTreeMap<String, Show>,
    /// What was on air. A file from before it has none, and vswitcher starts with what the box begins with.
    #[serde(default)]
    pub chosen: Option<Chosen>,
}

/// What the operator chose last. After a restart in the middle of a service everything goes on as it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    pub program: SourceId,
    pub preview: SourceId,
    /// The layers that are on.
    pub cg: Vec<CgLayer>,
    /// The camera in Moderatori.
    pub moderatori: SourceId,
    pub grading: SourceId,
    /// The cameramen see camera 4.
    pub crew_cam4: bool,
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
            Ok(stored) => return Ok(Some(stored)),
            Err(source) => source,
        };
        let path = path.to_path_buf();
        Err(match fs::rename(&path, path.with_extension("damaged")) {
            Ok(()) => StoreError::Damaged { path, source },
            Err(source) => StoreError::Io { path, source },
        })
    }

    /// Writes a new file and puts it in place of the old one, so a power cut leaves one of the two
    /// whole.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        self.write(path, || Ok(()))
    }

    /// The same where a file is that could not be read. It is kept as `*.unread-1`, or with the next number that
    /// is free, once the new one is on the disk. Gives its name.
    pub fn save_beside(&self, path: &Path) -> Result<Option<PathBuf>, StoreError> {
        self.write(path, || keep(path))
    }

    fn write<T>(
        &self,
        path: &Path,
        before: impl FnOnce() -> io::Result<T>,
    ) -> Result<T, StoreError> {
        let write = || {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let new = path.with_extension("new");
            let mut file = fs::File::create(&new)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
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
    fs::rename(path, &free)?;
    Ok(Some(free))
}

#[cfg(test)]
mod tests {
    use super::*;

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
