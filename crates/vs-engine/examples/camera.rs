//! A camera that always shows one picture, for trying the engine without real cameras.
//!
//! `camera --picture picture.yuv --to 127.0.0.1:7001 --seconds 30`, the picture is planar 4:2:2.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use camera_box_jxs::jxs_send::{BppMode, JxsSender, LinkConfig, Offered, SenderOptions};
use camera_box_jxs::jxs_send::{RawFrame, RawLayout};
use clap::Parser;
use vs_engine::{Grid, Ticks};
use vs_gpu::Size;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    picture: PathBuf,
    #[arg(long)]
    to: String,
    #[arg(long, default_value_t = 1)]
    id: u8,
    #[arg(long, default_value_t = 5)]
    bpp: u32,
    #[arg(long, default_value_t = 30)]
    seconds: u64,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let size = Size::FULL_HD;
    let bytes = fs::read(&args.picture).context("the picture")?;
    let picture = size.split(&bytes)?;
    let link = JxsSender::start_link(LinkConfig {
        target: args.to,
        camera_id: args.id,
        cores: Vec::new(),
        opts: SenderOptions::new(BppMode::Fixed(args.bpp), None).with_resend(27, 512),
        egress_mark: false,
    })
    .map_err(|e| anyhow!(e))?;
    let grid = Grid::new(30.try_into()?);
    let mut ticks = Ticks::new(grid);
    let end = Instant::now() + Duration::from_secs(args.seconds);
    let (mut sent, mut dropped, mut missed) = (0_u64, 0, 0);
    let width = size.width as usize;
    while Instant::now() < end {
        let tick = ticks.wait();
        missed += tick.missed;
        let offered = link.offer_raw(&RawFrame {
            layout: RawLayout::I422,
            width: size.width,
            height: size.height,
            planes: [picture.y, picture.u, picture.v],
            strides: [width, width / 2, width / 2],
            timecode_100ns: grid.start_of(tick.slot) as i64,
            emit_fps: 30,
        });
        match offered {
            Offered::Taken => sent += 1,
            _ => dropped += 1,
        }
    }
    println!("{sent} pictures sent, {dropped} not taken by the encoder, {missed} slots missed");
    Ok(())
}
