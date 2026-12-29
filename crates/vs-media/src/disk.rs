//! The folder of the recordings, as far as it is ours: how the files are named after their source, and the small files
//! beside them. The files themselves are written by `recording-file` of vstack.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use recording_file::{Begun, Folder};
use vs_api::SourceId;

/// Where the files go.
pub(crate) trait Store: Send + Sync {
    /// The bytes that are left.
    fn left(&self) -> io::Result<u64>;
    /// Begins a file and tells its name: the time `start_ns`, or one a little later when that is taken, and the
    /// `ending`.
    fn begin(&self, start_ns: i64, ending: &str) -> io::Result<(Begun, String)>;
    /// Writes a small file, or another one in its place, see [`replace`].
    fn replace(&self, name: &str, text: &[u8]) -> io::Result<()>;
}

impl Store for Folder {
    fn left(&self) -> io::Result<u64> {
        Folder::left(self)
    }

    fn begin(&self, start_ns: i64, ending: &str) -> io::Result<(Begun, String)> {
        Folder::begin(self, start_ns, ending)
    }

    fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
        replace(&self.path().join(name), text)
    }
}

/// Puts a file there as a whole: a power cut leaves the old one or the new one.
pub(crate) fn replace(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, path)
}

/// How the name of a recording ends, after its time.
pub(crate) fn ending(source: &SourceId) -> String {
    match source.as_str() {
        // It has a name without a source.
        SourceId::PROGRAM => ".mkv".into(),
        camera => format!(" {}.mkv", camera.replace('/', "-")),
    }
}

/// The names of the lists beside a recording of the program: for scripts, and for a program that edits.
pub(crate) fn lists(recording: &str) -> [String; 2] {
    let name = recording.strip_suffix(".mkv").unwrap_or(recording);
    ["json", "xml"].map(|kind| format!("{name} cuts.{kind}"))
}

/// A disk that stands still for as long as a test holds its gate, and that is broken when the gate says so.
#[cfg(test)]
pub(crate) mod standing {
    use std::sync::{Arc, Mutex};

    use recording_file::Target;

    use super::*;
    use crate::held;

    pub(crate) struct Standing<T> {
        pub on: T,
        pub gate: Arc<Mutex<bool>>,
    }

    impl<T> Standing<T> {
        fn pass(&self) -> io::Result<()> {
            let is_broken = *held(&self.gate);
            match is_broken {
                true => Err(io::Error::other("the disk is broken")),
                false => Ok(()),
            }
        }
    }

    impl Target for Standing<Begun> {
        fn put(&self, bytes: &[u8], at: u64) -> io::Result<()> {
            self.pass()?;
            self.on.put(bytes, at)
        }

        fn make_sure(&self) -> io::Result<()> {
            self.pass()?;
            self.on.make_sure()
        }
    }

    impl Store for Standing<Folder> {
        fn left(&self) -> io::Result<u64> {
            self.on.left()
        }

        fn begin(&self, start_ns: i64, ending: &str) -> io::Result<(Begun, String)> {
            self.pass()?;
            let (on, name) = self.on.begin(start_ns, ending)?;
            let gate = Arc::clone(&self.gate);
            Ok((Box::new(Standing { on, gate }), name))
        }

        fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
            self.pass()?;
            self.on.replace(name, text)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn a_file_has_the_name_of_its_camera_and_the_program_has_none() {
        let ending = |source: &str| ending(&source.into());
        assert_eq!(ending("program"), ".mkv");
        assert_eq!(ending("cam2"), " cam2.mkv");
        assert_eq!(ending("a/b"), " a-b.mkv");
    }

    #[test]
    fn a_small_file_is_put_there_as_a_whole() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(dir.path());
        for text in ["what is long", "short"] {
            folder
                .replace("10-00-00 cuts.json", text.as_bytes())
                .unwrap();
            let files = fs::read_dir(dir.path()).unwrap();
            let files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
            assert_eq!(files, [dir.path().join("10-00-00 cuts.json")]);
            assert_eq!(fs::read_to_string(&files[0]).unwrap(), text);
        }
        let away = Folder::new(dir.path().join("disk"));
        let why = away.replace("10-00-00 cuts.json", b"").unwrap_err();
        assert_eq!(why.kind(), ErrorKind::NotFound, "the disk may be away");
    }
}
