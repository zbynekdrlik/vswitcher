//! The sound of the program to hear: the server of vswitcher takes it at a socket and gives it to the pages.

use std::fs::remove_file;
use std::io::{ErrorKind, Read, Result, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use dlink::tape::Tape;
use tracing::{info, warn};

const EVERY: Duration = Duration::from_millis(10);
/// Whoever takes nothing for so long is let go.
const WITHIN: Duration = Duration::from_secs(1);

/// Gives it to whoever connects, until the program ends.
#[derive(Default)]
pub struct Voice {
    comes: Arc<AtomicBool>,
}

impl Voice {
    /// At this socket is what comes on the `tape` from then on: left and right in turn, 48,000 a second, each as an
    /// `f32` with its lowest byte first. There is nothing until [`Voice::sounds`] says that sound comes.
    pub fn at(socket: &Path, tape: Arc<Tape>) -> Result<Self> {
        let voice = Self::default();
        give(socket, tape, Arc::clone(&voice.comes))?;
        Ok(voice)
    }

    /// Whether sound comes. Without one the tape goes on in silence, and the pages are to be told why.
    pub fn sounds(&self, comes: bool) {
        self.comes.store(comes, Ordering::Relaxed);
    }
}

fn give(socket: &Path, tape: Arc<Tape>, comes: Arc<AtomicBool>) -> Result<()> {
    // The one of the program before.
    match remove_file(socket) {
        Err(why) if why.kind() != ErrorKind::NotFound => return Err(why),
        _ => {}
    }
    let listener = UnixListener::bind(socket)?;
    let accept = move || {
        loop {
            let begun = listener.accept().and_then(|(listener, _)| {
                let (tape, comes) = (Arc::clone(&tape), Arc::clone(&comes));
                (thread::Builder::new().name("voice".into())).spawn(move || {
                    let ended = tell(listener, &tape, &comes);
                    info!("the sound for the pages ends: {ended:?}");
                })
            });
            match begun {
                Ok(_) => info!("the sound is for the pages too"),
                Err(why) => {
                    warn!("no sound for the pages: {why}");
                    thread::sleep(WITHIN);
                }
            }
        }
    };
    thread::Builder::new().name("voices".into()).spawn(accept)?;
    Ok(())
}

/// Until the other side is gone or takes nothing.
fn tell(mut listener: UnixStream, tape: &Tape, comes: &AtomicBool) -> Result<()> {
    listener.set_read_timeout(Some(EVERY))?;
    listener.set_write_timeout(Some(WITHIN))?;
    // From now on.
    let (_, mut at) = tape.since(0);
    loop {
        // It says nothing, but this ends when it is gone, also while no sound comes.
        match listener.read(&mut [0]) {
            Ok(0) => return Ok(()),
            Err(why) if !matches!(why.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                return Err(why);
            }
            _ => {}
        }
        let (frames, next) = tape.since(at);
        at = next;
        if !comes.load(Ordering::Relaxed) {
            continue;
        }
        let bytes = frames.as_flattened().iter().flat_map(|x| x.to_le_bytes());
        listener.write_all(&bytes.collect::<Vec<_>>())?;
    }
}
