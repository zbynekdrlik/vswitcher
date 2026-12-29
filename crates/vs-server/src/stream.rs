//! Asks the stream computer every second whether the stream is live, and tells it to vswitcher. What comes from there
//! is not ours, so an answer has little time and little room, and it leads nowhere else.

use std::time::Duration;

use anyhow::{Context, bail};
use reqwest::Client;
use reqwest::redirect::Policy;
use serde::Deserialize;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tracing::{info, warn};
use vs_api::{Command, StreamArgs, StreamSetting};
use vs_core::STREAM_PATIENCE;
use vs_link::{Link, Questions};
use wstack_state::OneLine;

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
    let mut said = None::<Said>;
    loop {
        ticks.tick().await;
        // Whoever looks at vswitcher sees that it does not answer.
        let Ok(settings) = link.settings().await else {
            continue;
        };
        let Some(StreamSetting { status, .. }) = settings.stream.flatten() else {
            said = None;
            continue;
        };
        let said = match &mut said {
            Some(said) if said.status == status => said,
            other => other.insert(Said::about(status.clone())),
        };
        let learned = ask(client, &status).await;
        said.note(&learned);
        if let Ok(live) = learned {
            // It is refused when the settings have changed meanwhile, and then the next one is right.
            link.command(Command::Stream(StreamArgs { status, live }))
                .await;
        }
    }
}

/// What the log has about one address: only what is new, and one late answer is nothing new.
struct Said {
    status: String,
    /// When there was a good answer, or when it was first asked.
    heard: Instant,
    /// The last line. `Some(None)` when it was that nobody knows.
    line: Option<Option<bool>>,
}

impl Said {
    fn about(status: String) -> Self {
        Self {
            status,
            heard: Instant::now(),
            line: None,
        }
    }

    /// As the state has it: nobody knows only after some time without a good answer.
    fn note(&mut self, learned: &anyhow::Result<bool>) {
        let live = learned.as_ref().ok().copied();
        if live.is_some() {
            self.heard = Instant::now();
        }
        let is_silent = self.heard.elapsed() >= Duration::from_secs(STREAM_PATIENCE);
        let is_known = live.is_some() || is_silent;
        if !is_known || self.line.replace(live) == Some(live) {
            return;
        }
        let status = &self.status;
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
