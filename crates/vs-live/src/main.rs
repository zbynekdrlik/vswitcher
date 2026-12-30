//! The pictures of vswitcher for the pages in browsers, live: taken from the graphics card, encoded there and given to
//! the server, which sends them on. It is a program of its own, because the driver of the card can end it.

mod cameras;

use std::io::IsTerminal;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::thread;

use anyhow::{Context, anyhow};
use clap::Parser;
use tracing::info;
use tracing_subscriber::EnvFilter;
use vs_client::{News, Remote};
use wstack_view::card::card_share::ShareName;
use wstack_view::card::{Source, run};

use cameras::Cameras;

/// Gives a picture of vswitcher and each camera to its server, for the pages in browsers. The card has work with them
/// only while somebody looks.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The picture as the engine offers it, for example `vswitcher/multiview`.
    picture: String,
    /// Where the server takes it, its `--multiview`. The same in fewer bits is beside it, and so is each camera.
    socket: PathBuf,
    /// Where programs offer their pictures on the card.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
    /// The address of vswitcher, a host with a port. It says which cameras there are.
    #[arg(long, default_value = "127.0.0.1:8780")]
    vswitcher: String,
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    let (tell, ended) = channel();
    let share = ShareName::under(&args.share, &args.picture)?;
    give(Source::new(share, &args.socket), &tell)?;

    let cameras = Mutex::new(Cameras::default());
    let news = move |news| {
        let News::State(state) = news else {
            return true;
        };
        let mut cameras = cameras.lock().unwrap_or_else(PoisonError::into_inner);
        for camera in cameras.newcomers(&state) {
            let name = vs_feed::recorded(camera.as_str());
            let socket = vs_link::camera_socket(&args.socket, &camera);
            let begun = ShareName::under(&args.share, &name)
                .map_err(anyhow::Error::from)
                .and_then(|share| give(Source::new(share, socket), &tell));
            if let Err(why) = begun {
                // `main` waits for it.
                let _ = tell.send(why);
            }
        }
        true
    };
    let _remote = Remote::start("vswitcher-live", args.vswitcher, news)?;
    Err(ended.recv().context("nobody gives a picture")?)
}

/// Gives a picture on a thread of its own, for good. When that ends, `tell` gets the reason: then the card is not usable
/// any more within this program.
fn give(source: Source, tell: &Sender<anyhow::Error>) -> anyhow::Result<()> {
    let tell = tell.clone();
    let name = source.share.as_str().to_owned();
    info!(
        "{name} is for the pages now, at {}",
        source.socket.display()
    );
    thread::Builder::new()
        .name("picture".into())
        .spawn(move || {
            let why = match catch_unwind(AssertUnwindSafe(|| run(&source))) {
                Ok(Err(why)) => why.into(),
                Err(_) => anyhow!("the thread of {name} broke"),
            };
            let _ = tell.send(why);
        })?;
    Ok(())
}
