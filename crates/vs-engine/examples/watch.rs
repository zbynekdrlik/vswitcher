//! Takes the program as the stream box does, and says how old it is and what is missing.
//!
//! `cargo run --release -p vs-engine --example watch -- --listen 0.0.0.0:7100 --seconds 30`

use std::collections::VecDeque;
use std::fs;
use std::io::{BufWriter, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use clap::Parser;
use rig_core::slots::{Grid, Ticks};
use vs_engine::Times;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    listen: SocketAddr,
    #[arg(long, default_value_t = 30)]
    seconds: u64,
    /// Writes the last pictures here, as planar 4:2:2.
    #[arg(long)]
    save: Option<PathBuf>,
    /// So many of them.
    #[arg(long, default_value_t = 1)]
    pictures: usize,
    /// Writes here the stamp of each picture and its brightness in 160x90 points, so that the same picture can be
    /// found in two streams.
    #[arg(long)]
    points: Option<PathBuf>,
}

/// So many columns and rows of points.
const POINTS: (usize, usize) = (160, 90);

/// The mean brightness of each part of a picture.
fn points(y: &[u8], width: usize, height: usize) -> Vec<u8> {
    let (columns, rows) = (width / POINTS.0, height / POINTS.1);
    let part = |n: usize| {
        let (left, top) = (n % POINTS.0 * columns, n / POINTS.0 * rows);
        let lines = (top..top + rows).map(|row| &y[row * width + left..][..columns]);
        let sum: u32 = lines.flatten().map(|value| u32::from(*value)).sum();
        (sum / (columns * rows) as u32) as u8
    };
    (0..POINTS.0 * POINTS.1).map(part).collect()
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let grid = Grid::new(30.try_into()?);
    let mut receiver = JxsReceiver::bind(ReceiverConfig::new(args.listen))?;
    let end = Instant::now() + Duration::from_secs(args.seconds);
    let (mut pictures, mut missing) = (0_u64, 0);
    let mut ages = Times::default();
    let mut last = None;
    let mut kept = VecDeque::new();
    let create = |path: &PathBuf| fs::File::create(path).map(BufWriter::new);
    let mut points_to = args.points.as_ref().map(create).transpose()?;
    while Instant::now() < end {
        let Some(frame) = receiver.poll(Duration::from_millis(100))? else {
            continue;
        };
        let age = Ticks::now().saturating_sub(frame.timecode_100ns);
        ages.push(Duration::from_nanos(age * 100));
        let slot = grid.slot_of_stamp(frame.timecode_100ns);
        if let Some(last) = last.replace(slot) {
            missing += slot.0.saturating_sub(last.0 + 1);
        }
        pictures += 1;
        if let Some(to) = &mut points_to {
            let (width, height) = (
                frame.planes.width() as usize,
                frame.planes.height() as usize,
            );
            to.write_all(&frame.timecode_100ns.to_le_bytes())?;
            to.write_all(&points(frame.planes.y(), width, height))?;
        }
        if args.save.is_some() {
            if kept.len() == args.pictures {
                kept.pop_front();
            }
            kept.push_back([frame.planes.y(), frame.planes.u(), frame.planes.v()].concat());
        }
    }
    println!("{pictures} pictures, {missing} slots missing, decoded {ages} ms after their slot");
    if let Some(path) = args.save {
        let bytes = kept.make_contiguous().concat();
        fs::write(&path, bytes).with_context(|| path.display().to_string())?;
    }
    Ok(())
}
