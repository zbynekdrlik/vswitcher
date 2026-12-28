//! A source of NDI, for a camera and for what lies over the cameras, and the library that takes it.

use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use av_ndi::library::NdiLibrary;
use av_ndi::library_choice::{CRASHES_WITHIN, NdiLibraryChoice, Receiver};
use av_ndi::ndi::{Held, HeldVideo, NdiFinder, RecvBandwidth, RecvColor, RecvOptions};
use av_ndi::start_mark::End;
use tracing::{info, warn};
use vs_gpu::Size;

/// Without a picture for this long the source is looked for again: it can come back under another name.
const NO_USE: Duration = Duration::from_secs(5);

/// What takes NDI in this process: the closed library, or nstack, our own. The closed one takes its place when
/// it cannot be used.
pub type Library = &'static NdiLibraryChoice;

/// Call it once, and before there is a program: nstack is opened here, and one that hangs ends the process after
/// ten seconds. One that ended a process leaves the file `mark`, and the next one goes on without it. A start
/// with the closed library removes that file.
///
/// It is one for all sources. A source that is off is searched for a second at a time, and a library has passed
/// its first search only after three: with a choice for each source the mark would stand as long as one of them is
/// off, and a power failure would put nstack aside.
pub fn library(wanted: NdiLibrary, mark: PathBuf) -> Library {
    if let Some(folder) = mark.parent() {
        // On a new box nothing was stored yet. Without a mark nstack is refused, and the log says why.
        let _ = fs::create_dir_all(folder);
    }
    // No receiver of this process is all there is, and that is what the monitor of a camera says too.
    let library: Library = Box::leak(Box::new(NdiLibraryChoice::new(End::Monitor, wanted, mark)));
    if wanted == NdiLibrary::Sdk {
        library.want(wanted);
        return library;
    }
    let used = library.for_search(|it| NdiFinder::with_library(it).map(drop));
    info!("NDI comes through {}", used.name());
    if used == wanted {
        let search = move || {
            let seconds = CRASHES_WITHIN.as_secs() as u32 + 1;
            // It ends without a source, as it should.
            let _ = library.connect(seconds, "none", options(used), || true, |_, _| None);
        };
        if let Err(e) = thread::Builder::new().name("ndi".into()).spawn(search) {
            warn!("the first search of {} is not made: {e}", used.name());
        }
    }
    library
}

fn options(library: NdiLibrary) -> RecvOptions {
    RecvOptions {
        bandwidth: RecvBandwidth::Highest,
        library,
        ..RecvOptions::default()
    }
}

/// After an error it is of no use any more.
pub(crate) struct Source {
    receiver: Receiver<'static>,
    /// When the last picture came.
    useful: Instant,
}

impl Source {
    /// `name` is the name of the source or a part of it, and `whose` is who takes it, for the log. One second is
    /// the shortest search.
    pub fn find(
        library: Library,
        whose: &str,
        name: &str,
        color: RecvColor,
    ) -> anyhow::Result<Self> {
        // One that hangs while it is opened here would end the program. In the search it holds up only this source.
        let used = library.for_search(|_| anyhow::Ok(()));
        let options = RecvOptions {
            color,
            ..options(used)
        };
        let receiver = library.connect(
            1,
            name,
            options,
            || true,
            |sources, _| {
                let mut names = sources.iter().map(|source| &source.name);
                names.find(|full| full.contains(name)).cloned()
            },
        )?;
        info!("{whose}: NDI from {}", receiver.ndi.source_name());
        Ok(Self {
            receiver,
            useful: Instant::now(),
        })
    }

    /// Waits for the next picture.
    pub fn next(&mut self, within: Duration) -> anyhow::Result<Option<HeldVideo>> {
        let within = u32::try_from(within.as_millis())?;
        let came = self.receiver.ndi.capture_held_video(within)?;
        self.goes_on(came.is_some(), came.is_some())?;
        Ok(came)
    }

    /// The same, and the sound that comes with the pictures.
    pub fn next_with_sound(&mut self, within: Duration) -> anyhow::Result<Option<Held>> {
        let within = u32::try_from(within.as_millis())?;
        let came = self.receiver.ndi.capture_held(within)?;
        self.goes_on(came.is_some(), matches!(came, Some(Held::Video(_))))?;
        Ok(came)
    }

    /// Something came, or a picture. Sound alone is of no use.
    fn goes_on(&mut self, something: bool, picture: bool) -> anyhow::Result<()> {
        self.receiver.goes_on(something);
        if picture {
            self.useful = Instant::now();
        } else if self.useful.elapsed() >= NO_USE {
            bail!("no more pictures");
        }
        Ok(())
    }
}

/// When it was captured, in 100 ns since the Unix epoch.
pub(crate) fn stamp(video: &HeldVideo) -> anyhow::Result<u64> {
    u64::try_from(video.timecode_100ns()).context("a picture from before 1970")
}

pub(crate) fn size(video: &HeldVideo) -> Size {
    Size {
        width: video.width(),
        height: video.height(),
    }
}
