use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vs_api::{Layout, Settings, Show, ViewId};

/// What vswitcher keeps on disk between two starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub settings: Settings,
    pub views: BTreeMap<ViewId, Layout>,
    /// What each output shows. A file from before the outputs has none.
    #[serde(default)]
    pub outputs: BTreeMap<String, Show>,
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

    /// Keeps a file that is there but could not be read as `*.unread`, so the next save does not write over it.
    pub fn put_aside(path: &Path) -> Result<(), StoreError> {
        match fs::rename(path, path.with_extension("unread")) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => Err(StoreError::Io {
                path: path.into(),
                source,
            }),
            _ => Ok(()),
        }
    }

    /// Writes a new file and puts it in place of the old one, so a power cut leaves one of the two
    /// whole.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let write = || -> io::Result<()> {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let new = path.with_extension("new");
            let mut file = fs::File::create(&new)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            fs::rename(&new, path)
        };
        write().map_err(|source| StoreError::Io {
            path: path.into(),
            source,
        })
    }
}
