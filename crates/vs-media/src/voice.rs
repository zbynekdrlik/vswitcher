//! The sound of the program to hear: the server of vswitcher takes it at a socket and gives it to the pages.

use std::fs::remove_file;
use std::io::{ErrorKind, Read, Result, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use dlink::tape::Tape;
use tracing::{info, warn};

const EVERY: Duration = Duration::from_millis(10);
/// Whoever takes nothing for so long is let go.
const WITHIN: Duration = Duration::from_secs(1);

/// Gives whoever connects to `socket` what comes on the `tape` from then on, until the program ends: left and right in
/// turn, 48,000 a second, each as an `f32` with its lowest byte first. While no sound comes there is nothing.
pub fn give(socket: &Path, tape: Arc<Tape>) -> Result<()> {
    // The one of the program before.
    match remove_file(socket) {
        Err(why) if why.kind() != ErrorKind::NotFound => return Err(why),
        _ => {}
    }
    let listener = UnixListener::bind(socket)?;
    let accept = move || {
        loop {
            let begun = listener.accept().and_then(|(listener, _)| {
                let tape = Arc::clone(&tape);
                (thread::Builder::new().name("voice".into())).spawn(move || {
                    let ended = tell(listener, &tape);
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
fn tell(mut listener: UnixStream, tape: &Tape) -> Result<()> {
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
        let bytes = frames.as_flattened().iter().flat_map(|x| x.to_le_bytes());
        listener.write_all(&bytes.collect::<Vec<_>>())?;
    }
}
