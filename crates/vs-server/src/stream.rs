//! Asks the stream computer every second whether the stream is live, and tells it to vswitcher. What comes from there
//! is not ours, so an answer has little time and little room, and it leads nowhere else.

use std::time::Duration;

use anyhow::{Context, bail};
use reqwest::Client;
use reqwest::redirect::Policy;
use serde::Deserialize;
use tokio::time::{MissedTickBehavior, interval, timeout};
use tracing::{info, warn};
use vs_api::{Command, StreamArgs, StreamSetting};
use vs_link::Link;

use crate::reply::OneLine;

const EVERY: Duration = Duration::from_secs(1);
/// The longest wait for a whole answer.
const PATIENCE: Duration = Duration::from_secs(1);
/// The longest answer that is read, in bytes. It has a few kilobytes.
const LONGEST_ANSWER: usize = 256 * 1024;
/// So many letters of a reason are enough for the log. It can have something of the answer in it.
const LONGEST_REASON: usize = 200;

/// What counts in the answer of the stream computer. The rest of it is not read.
#[derive(Deserialize)]
struct Answer {
    /// An event is on, and the people see what comes from OBS.
    event_live: bool,
    /// OBS sends its picture. It is not there when OBS does not answer.
    obs_streaming: Option<bool>,
}

impl Answer {
    /// `None` when OBS would have to say it and does not answer.
    fn is_live(&self) -> Option<bool> {
        match self.event_live {
            true => self.obs_streaming,
            false => Some(false),
        }
    }
}

/// Asks as long as the owner of vswitcher is there, while its settings have a stream. Has to be called inside of tokio.
pub fn follow_stream(link: Link) -> anyhow::Result<()> {
    // The address is of the computer that is asked, and no other one is to get the question.
    let client = Client::builder().redirect(Policy::none()).no_proxy();
    let client = client.build().context("nobody can be asked over HTTP")?;
    tokio::spawn(async move {
        tokio::select! {
            () = follow(&link, &client) => {}
            () = link.closed() => {}
        }
    });
    Ok(())
}

async fn follow(link: &Link, client: &Client) {
    let mut ticks = interval(EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // What was learned last, and where. The log has only what is new.
    let mut known = None;
    loop {
        ticks.tick().await;
        // Whoever looks at vswitcher sees that it does not answer.
        let Ok(settings) = link.settings().await else {
            continue;
        };
        let Some(StreamSetting { status, .. }) = settings.stream.flatten() else {
            known = None;
            continue;
        };
        let learned = ask(client, &status).await;
        let now = (status, learned.as_ref().ok().copied());
        if known.as_ref() != Some(&now) {
            note(&now.0, &learned);
        }
        known = Some(now.clone());
        if let (status, Some(live)) = now {
            // It is refused when the settings have changed meanwhile, and then the next one is right.
            link.command(Command::Stream(StreamArgs { status, live }))
                .await;
        }
    }
}

fn note(status: &str, learned: &anyhow::Result<bool>) {
    match learned {
        Ok(true) => info!("the stream is live, says {status}"),
        Ok(false) => info!("the stream is not live, says {status}"),
        Err(e) => {
            let why: String = format!("{e:#}").chars().take(LONGEST_REASON).collect();
            let why = OneLine(&why);
            warn!("nobody knows whether the stream is live, {status} does not say it: {why}");
        }
    }
}

async fn ask(client: &Client, status: &str) -> anyhow::Result<bool> {
    let Ok(answer) = timeout(PATIENCE, read(client, status)).await else {
        bail!("there was no whole answer in a second");
    };
    let answer: Answer = serde_json::from_slice(&answer?)?;
    answer.is_live().context("OBS there does not answer")
}

async fn read(client: &Client, status: &str) -> anyhow::Result<Vec<u8>> {
    let asked = client.get(status).send().await;
    let mut answer = asked.map_err(reqwest::Error::without_url)?;
    if !answer.status().is_success() {
        bail!("the answer is {}", answer.status());
    }
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(reqwest::Error::without_url)? {
        if body.len() + part.len() > LONGEST_ANSWER {
            bail!("the answer is too long");
        }
        body.extend_from_slice(&part);
    }
    Ok(body)
}
