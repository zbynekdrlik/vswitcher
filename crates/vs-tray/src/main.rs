//! The icon of vswitcher in the bar of the strih: how it is, and a way to its page.

use anyhow::bail;
use clap::Parser;
use tracing::debug;
use tracing_subscriber::EnvFilter;
use vs_tray::{Seen, colour, picture, words};
use wstack_tray::{Ended, Shown, Tray, ask, copy, open};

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

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let Args { server, url } = Args::parse();
    let url = url.unwrap_or_else(|| format!("http://{server}/"));
    let status = format!("http://{server}/api/status");
    let look = move || {
        let seen: Seen = ask(&status).inspect_err(|e| debug!("{e}")).ok();
        Shown {
            picture: picture(colour(&seen)),
            line: words(&seen),
        }
    };
    let first = Shown {
        picture: picture(colour(&None)),
        line: "vswitcher".into(),
    };
    let address = url.clone();
    let tray = Tray::new(env!("CARGO_BIN_NAME"), first)
        .title("vswitcher")
        .line("Otvoriť vswitcher", move || open(&url))
        .line("Kopírovať adresu", move || copy(&address))
        .gap()
        .end("Skryť ikonu (vswitcher beží ďalej)");
    match tray.run(look)? {
        Ended::ByHand => Ok(()),
        // systemd tries it again, so the bar has an icon also when the other one, started by hand, has ended.
        Ended::ThereIsOne => bail!("there is an icon already"),
    }
}
