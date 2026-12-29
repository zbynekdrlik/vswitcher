//! The icon of vswitcher in the bar of the strih: how it is, and a way to its page.

use std::ops::ControlFlow;

use anyhow::bail;
use clap::Parser;
use tracing::debug;
use tracing_subscriber::EnvFilter;
use vs_tray::{Seen, colour, picture, words};
use wstack_tray::{Ended, Line, Shown, Tray, ask, copy, open};

/// The icon of vswitcher in the bar: how it is, and a way to its page
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The host and port of vswitcher.
    #[arg(long, default_value = "127.0.0.1:8780")]
    server: String,
    /// The address of the page that is opened and copied. Without it, the one of the server.
    #[arg(long)]
    url: Option<String>,
}

/// What a line of the menu does.
#[derive(Clone, PartialEq)]
enum Do {
    Open,
    Copy,
    End,
}

/// The first line of the menu says how vswitcher is.
fn shown(seen: &Seen, line: String) -> Shown<Do> {
    let does = |text: &str, what| Line::Does(text.into(), what);
    Shown {
        picture: picture(colour(seen)),
        over: line.clone(),
        menu: vec![
            Line::Text(line),
            Line::Gap,
            does("Otvoriť vswitcher", Do::Open),
            does("Kopírovať adresu", Do::Copy),
            Line::Gap,
            does("Skryť ikonu (vswitcher beží ďalej)", Do::End),
        ],
    }
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let Args { server, url } = Args::parse();
    let url = url.unwrap_or_else(|| format!("http://{server}/"));
    let status = format!("http://{server}/api/status");
    let look = move || {
        let seen: Seen = ask(&status).inspect_err(|e| debug!("{e}")).ok();
        shown(&seen, words(&seen))
    };
    let first = shown(&None, "vswitcher".into());
    let tray = Tray::new(env!("CARGO_BIN_NAME"), first).title("vswitcher");
    let ended = tray.run(look, move |what| {
        match what {
            Do::Open => open(&url),
            Do::Copy => copy(&url),
            Do::End => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    });
    match ended? {
        Ended::ByHand | Ended::ByProgram => Ok(()),
        // systemd tries it again, so the bar has an icon also when the other one, started by hand, has ended.
        Ended::ThereIsOne => bail!("there is an icon already"),
    }
}
