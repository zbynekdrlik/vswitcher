//! The other parts of vswitcher on this box, as one target of systemd. Switched off, they do not run and hold no
//! device, and it stays so after a restart of the box. The server goes on and says so.

use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::sync::Mutex as Shortly;
use std::time::Duration;

use anyhow::{Context, bail};
use tokio::process::Command;
use tokio::sync::{Mutex, MutexGuard, oneshot};
use tokio::time::timeout;

/// How long systemd may take to say how something is. Whoever asks for the status waits for it.
const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct Parts {
    target: String,
    systemctl: PathBuf,
    /// Two changes never run at once.
    change: Mutex<()>,
    /// Ends the start that runs.
    start: Shortly<Option<oneshot::Sender<()>>>,
}

/// Why the parts were not switched.
#[derive(Debug)]
pub(crate) enum NotSwitched {
    /// Another change runs, or somebody wanted the opposite before this one was done.
    Other,
    Failed(anyhow::Error),
}

impl Parts {
    /// `target` is one of the user's own, for example `vswitcher.target`.
    pub fn new(target: impl Into<String>) -> Self {
        Self::by("systemctl".into(), target)
    }

    /// Asks another program than `systemctl`.
    pub fn by(systemctl: PathBuf, target: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            systemctl,
            change: Mutex::default(),
            start: Shortly::default(),
        }
    }

    pub(crate) async fn are_on(&self) -> anyhow::Result<bool> {
        let output = timeout(PATIENCE, self.ask(&["is-active", &self.target])).await;
        let output = output.context("systemd does not answer")??;
        match String::from_utf8_lossy(&output.stdout).trim() {
            "active" | "activating" | "reloading" => Ok(true),
            "inactive" | "deactivating" | "failed" => Ok(false),
            _ => bail!("{}: {}", self.target, complaint(&output)),
        }
    }

    /// Returns when the parts are ready, or when they have ended and hold no device any more.
    pub(crate) async fn switch(&self, on: bool) -> Result<(), NotSwitched> {
        let change = self.turn(on).await.ok_or(NotSwitched::Other)?;
        if !on {
            return self.stop(change).await.map_err(NotSwitched::Failed);
        }
        let (keep, given_up) = oneshot::channel();
        *self.start.lock().unwrap_or_else(|e| e.into_inner()) = Some(keep);
        let start = ["enable", "--now", &self.target];
        let started = tokio::select! {
            // It ends only when somebody takes the other end.
            _ = given_up => Err(NotSwitched::Other),
            done = self.must(&start) => done.map(drop).map_err(NotSwitched::Failed),
        };
        self.give_up();
        started
    }

    /// The right to switch. Whoever wants them off does not wait for a start: one that hangs would hold the devices
    /// that somebody else needs.
    async fn turn(&self, on: bool) -> Option<MutexGuard<'_, ()>> {
        match self.change.try_lock() {
            Ok(change) => Some(change),
            Err(_) if !on && self.give_up() => Some(self.change.lock().await),
            Err(_) => None,
        }
    }

    /// Says whether there was a start to give up.
    fn give_up(&self) -> bool {
        let start = self.start.lock().unwrap_or_else(|e| e.into_inner()).take();
        start.is_some()
    }

    async fn stop(&self, _change: MutexGuard<'_, ()>) -> anyhow::Result<()> {
        let target = self.target.as_str();
        self.must(&["disable", "--now", target]).await?;
        // The target ends before what belongs to it, and systemd waits only for what is named.
        let show = ["show", "--property=ConsistsOf", "--value", target];
        let parts = self.must(&show).await?;
        let mut stop = vec!["stop", target];
        stop.extend(parts.split_whitespace());
        self.must(&stop).await?;
        Ok(())
    }

    async fn ask(&self, what: &[&str]) -> anyhow::Result<Output> {
        let mut command = Command::new(&self.systemctl);
        command.arg("--user").args(what).stdin(Stdio::null());
        // Nobody waits for it any more then. What systemd was asked for goes on.
        command.kill_on_drop(true);
        let output = command.output().await;
        output.with_context(|| self.systemctl.display().to_string())
    }

    /// Gives what it answered. Returns when systemd has done it.
    async fn must(&self, what: &[&str]) -> anyhow::Result<String> {
        let output = self.ask(what).await?;
        if !output.status.success() {
            bail!("{}: {}", what.join(" "), complaint(&output));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

fn complaint(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    match said.trim() {
        "" => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        said => said.to_owned(),
    }
}
