use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use tokio::sync::oneshot;
use tracing::error;
use vs_api::{Done, ErrorCode, Failed, Outcome};
use vs_core::Stored;

/// Stores settings one after another on a thread of its own: a slow disk must not hold a cut.
pub(crate) struct Saves(Sender<Save>);

/// Settings on their way to the disk, and who waits until they are there.
struct Save {
    stored: Stored,
    done: Done,
    reply: oneshot::Sender<Outcome>,
}

impl Saves {
    pub(crate) fn start(path: PathBuf) -> std::io::Result<Self> {
        let (saves, jobs) = channel();
        thread::Builder::new()
            .name("settings".into())
            .spawn(move || run(&path, &jobs))?;
        Ok(Self(saves))
    }

    /// Gives where it says that they are there.
    pub(crate) fn save(&self, stored: Stored, done: Done) -> oneshot::Receiver<Outcome> {
        let (reply, answer) = oneshot::channel();
        // The thread ends only with this value. If it panicked, the reply is dropped with the job, and
        // the one who waits hears that there is no answer.
        let _ = self.0.send(Save {
            stored,
            done,
            reply,
        });
        answer
    }
}

fn run(path: &Path, jobs: &Receiver<Save>) {
    while let Ok(Save {
        stored,
        done,
        reply,
    }) = jobs.recv()
    {
        let outcome = match stored.save(path) {
            Ok(()) => Outcome::Done(done),
            Err(e) => {
                error!("settings are not stored: {e}");
                Outcome::Failed(Failed::new(ErrorCode::NotStored, e.to_string()))
            }
        };
        // Nobody may wait any more; the settings are stored all the same.
        let _ = reply.send(outcome);
    }
}
