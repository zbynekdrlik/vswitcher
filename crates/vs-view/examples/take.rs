//! Takes a picture that vswitcher offers over the card, as another program does, and says how it comes. While it
//! runs, the numbers of vswitcher and of the card say what the picture costs.
//!
//! `cargo run --release -p vs-view --example take -- previews --seconds 60`

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::ensure;
use card_share::ShareName;
use clap::Parser;
use vs_view::{Card, Feed};

#[derive(Parser)]
struct Args {
    /// For example `previews` or `shading`.
    name: String,
    #[arg(long, default_value_t = 60)]
    seconds: u64,
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let strongest = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    };
    let adapter = pollster::block_on(instance.request_adapter(&strongest))?;
    let card = pollster::block_on(Card::open(&adapter))?;
    ensure!(card.can_share(), "no card that can share pictures");
    let name = ShareName::under(&args.share, &format!("vswitcher/{}", args.name))?;
    let (tell, news) = channel();
    let feed = Feed::start(card, name, |_| {}, move || tell.send(()).is_ok())?;

    let end = Instant::now() + Duration::from_secs(args.seconds);
    // The time of the slot of each new picture, in ms.
    let mut times = Vec::new();
    let mut size = None;
    while Instant::now() < end {
        let _ = news.recv_timeout(Duration::from_millis(100));
        let Some(shot) = feed.newest() else {
            continue;
        };
        size = Some((shot.texture.width(), shot.texture.height()));
        let at = shot.grid_ns / 1_000_000;
        if times.last() != Some(&at) {
            times.push(at);
        }
    }
    let gaps = times.windows(2).map(|pair| pair[1] - pair[0]);
    println!(
        "{} pictures of {size:?} in {} s, the longest gap {:?} ms",
        times.len(),
        args.seconds,
        gaps.max()
    );
    Ok(())
}
