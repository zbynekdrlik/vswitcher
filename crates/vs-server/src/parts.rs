//! The other parts of vswitcher on this box, as one target of systemd. Switched off, they do not run and hold no
//! device, and it stays so after a restart of the box. The server goes on and says so.

use std::path::PathBuf;
use std::process::{Output, Stdio};

use anyhow::{Context, bail};
use tokio::process::Command;
use tokio::sync::{Mutex, MutexGuard, TryLockError};

#[derive(Debug)]
pub struct Parts {
    target: String,
    systemctl: PathBuf,
    change: Mutex<()>,
}

/// The right to switch the parts. Two changes never run at once.
pub(crate) struct Change<'a> {
    parts: &'a Parts,
    _only: MutexGuard<'a, ()>,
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
        }
    }

    pub(crate) async fn are_on(&self) -> anyhow::Result<bool> {
        let output = self.ask(&["is-active", &self.target]).await?;
        match String::from_utf8_lossy(&output.stdout).trim() {
            "active" | "activating" | "reloading" => Ok(true),
            "inactive" | "deactivating" | "failed" => Ok(false),
            _ => bail!("{}: {}", self.target, complaint(&output)),
        }
    }

    /// An error means that another change runs.
    pub(crate) fn change(&self) -> Result<Change<'_>, TryLockError> {
        Ok(Change {
            _only: self.change.try_lock()?,
            parts: self,
        })
    }

    async fn ask(&self, what: &[&str]) -> anyhow::Result<Output> {
        let mut command = Command::new(&self.systemctl);
        command.arg("--user").args(what).stdin(Stdio::null());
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

impl Change<'_> {
    /// Returns when the parts are ready, or when they have ended and hold no device any more.
    pub(crate) async fn switch(self, on: bool) -> anyhow::Result<()> {
        let target = self.parts.target.as_str();
        if on {
            self.parts.must(&["enable", "--now", target]).await?;
            return Ok(());
        }
        self.parts.must(&["disable", "--now", target]).await?;
        // The target ends before what belongs to it, and systemd waits only for what is named.
        let show = ["show", "--property=ConsistsOf", "--value", target];
        let parts = self.parts.must(&show).await?;
        let mut stop = vec!["stop", target];
        stop.extend(parts.split_whitespace());
        self.parts.must(&stop).await?;
        Ok(())
    }
}

fn complaint(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    match said.trim() {
        "" => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        said => said.to_owned(),
    }
}
