//! How long one program picture takes, at the pace of a live show: every slot all inputs get a picture
//! and the program is a cut or a fade.
//!
//! `cargo run --release -p vs-gpu --example measure -- --plan fade`

use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use clap::{Parser, ValueEnum};
use vs_gpu::{Choice, Error, Kept, Picture, Plan, Setup, Share, Size, cpu};

#[derive(Parser)]
struct Args {
    /// A part of the card's name, or `software` for the Vulkan on the processor. Without it the best card.
    #[arg(long)]
    card: Option<String>,
    #[arg(long, value_enum, default_value = "fade")]
    plan: Kind,
    #[arg(long, default_value_t = 8)]
    inputs: usize,
    #[arg(long, default_value_t = 30.0)]
    fps: f64,
    /// How long to measure, at most 50.
    #[arg(long, default_value_t = 20)]
    seconds: u64,
    /// How long to wait for a picture, in milliseconds.
    #[arg(long, default_value_t = 100)]
    patience: u64,
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Cut,
    Fade,
}

/// The slots of a fade that starts again and again.
const FADE: u64 = 30;
const SLOTS: usize = 4;
/// Pictures of one input that wait or are shown, with a delay of three slots.
const WAITING: usize = 5;

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    ensure!(args.fps > 0.0 && args.seconds > 0, "nothing to measure");
    ensure!(args.seconds <= 50, "a run stays under a minute");
    ensure!(args.inputs >= 2, "a fade needs two inputs");
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = vs_gpu::open(&Setup {
        choice: match args.card.as_deref() {
            None => Choice::Best,
            Some("software") => Choice::Software,
            Some(name) => Choice::Named(name.into()),
        },
        size,
        pictures: args.inputs * WAITING + 2 * SLOTS,
        slots: SLOTS,
    })?;
    // Two pictures for every input, so that a mixed up slot shows.
    let cameras: Vec<Vec<u8>> = (0..2 * args.inputs)
        .map(|i| {
            (0..size.bytes())
                .map(|b| ((b * (i + 3)) >> 4) as u8)
                .collect()
        })
        .collect();
    let camera = |slot: u64, input: usize| -> Result<Picture<'_>, Error> {
        size.split(&cameras[2 * input + (slot % 2) as usize])
    };

    // The newest pictures of every input, the oldest first.
    let mut kept: Vec<VecDeque<Kept>> = vec![VecDeque::new(); args.inputs];
    let mut write = Vec::new();
    let mut render = Vec::new();
    let mut whole = Vec::new();
    let mut card: [Vec<Duration>; 3] = Default::default();
    let mut processor = Vec::new();
    let mut late = 0;
    let mut reference = vec![0; size.bytes()];
    let patience = Duration::from_millis(args.patience);
    let slots = (args.fps * args.seconds as f64) as u64;
    let start = Instant::now();
    for slot in 0..slots {
        let due = start + Duration::from_secs_f64(slot as f64 / args.fps);
        thread::sleep(due.saturating_duration_since(Instant::now()));

        for (input, kept) in kept.iter_mut().enumerate() {
            let picture = camera(slot, input)?;
            let from = Instant::now();
            kept.push_back(inputs.keep(&picture)?);
            write.push(from.elapsed());
            if kept.len() == WAITING {
                kept.pop_front();
            }
        }
        // The program is made of the newest pictures.
        let newest = |input: usize| kept[input].back().cloned().context("no picture");

        // Every fade is between the next two inputs.
        let first = (slot / FADE) as usize % args.inputs;
        let second = (first + 1) % args.inputs;
        let share = Share::of(slot % FADE, FADE - 1);
        let plan = match args.plan {
            Kind::Cut => Plan::cut(newest(first)?),
            Kind::Fade => Plan::fade(newest(first)?, newest(second)?, share),
        };
        let from = Instant::now();
        renderer.render(slot, plan.clone())?;
        render.push(from.elapsed());
        let program = match renderer.finish(slot, patience) {
            Ok(program) => program,
            Err(Error::TimedOut { .. }) => {
                late += 1;
                continue;
            }
            Err(error) => return Err(error).context(format!("slot {slot}")),
        };
        whole.push(from.elapsed());
        if let Some(times) = program.times {
            for (all, time) in card
                .iter_mut()
                .zip([times.upload, times.mix, times.download])
            {
                all.push(time);
            }
        }

        // Once a second the same on the processor, and whether both agree.
        if slot % (args.fps.ceil() as u64) == 0 {
            let mut planes = size.split_mut(&mut reference)?;
            let from = Instant::now();
            cpu::mix(&plan, &mut planes)?;
            processor.push(from.elapsed());
            if program.picture != size.split(&reference)? {
                bail!("slot {slot}: the card and the processor do not agree");
            }
        }
    }

    println!("{}, {size}, {slots} slots, {late} late", renderer.card());
    println!("{:<34}{:>9}{:>9}{:>9}", "ms", "p50", "p99", "max");
    let [upload, mix, download] = card;
    line("one picture into its place", write);
    line("handing a slot to the card", render);
    line("  upload", upload);
    line("  mix", mix);
    line("  download", download);
    line("until the program is there", whole);
    line("the same on the processor", processor);
    Ok(())
}

fn line(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let Some(last) = times.len().checked_sub(1) else {
        println!("{name:<34}{:>9}{:>9}{:>9}", "-", "-", "-");
        return;
    };
    let at = |part: f64| times[(last as f64 * part).round() as usize].as_secs_f64() * 1e3;
    println!(
        "{name:<34}{:>9.3}{:>9.3}{:>9.3}",
        at(0.5),
        at(0.99),
        at(1.0)
    );
}
