//! The way of the multiview from the engine to the window over a real card. Every test needs one and fails
//! without it. `CLAUDE.md` says how to run them.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use vs_api::{Area, Field, Layout, Signal, State, ViewId};
use vs_core::Switcher;
use vs_engine::{Gallery, Mixing, Moment, Shown};
use vs_gpu::{Choice, Kept, Plan, Setup, ShareName, Size};
use vs_view::{Card, Feed, Shot};

const PICTURE: Size = Size {
    width: 64,
    height: 36,
};
const LONG: Duration = Duration::from_secs(20);
/// A picture of the program.
const SLOT: Duration = Duration::from_millis(20);

struct Engine {
    mixing: Mixing,
    gallery: Gallery,
    frame: u64,
}

impl Engine {
    fn start(share: &Path) -> Self {
        let setup = Setup {
            choice: Choice::Best,
            size: PICTURE,
            pictures: 24,
            slots: 1,
        };
        let mixing = Mixing::start(setup, LONG, LONG).unwrap();
        assert!(mixing.has_card(), "these tests need a card");
        let gallery = Gallery::start(mixing.shelf(), LONG, Some(share.into())).unwrap();
        Self {
            mixing,
            gallery,
            frame: 0,
        }
    }

    fn grey(&self, level: u8) -> Kept {
        let mut bytes = vec![128; PICTURE.bytes()];
        bytes[..PICTURE.bytes() / 2].fill(level);
        let picture = PICTURE.split(&bytes).unwrap();
        self.mixing.shelf().keep(&picture).unwrap()
    }

    /// The next slot, with a picture that is different every time. Its time is its number.
    fn show(&mut self, state: &Arc<State>) {
        self.frame += 1;
        let camera = self.grey(16 + (self.frame % 200) as u8);
        self.gallery.show(Moment {
            frame: self.frame,
            grid_ns: self.frame as i64,
            state: Arc::clone(state),
            program: Plan::cut(self.grey(235)),
            shown: vec![Shown {
                camera: "cam1".into(),
                picture: Some(camera),
                signal: Signal::Ok,
            }],
            has_card: true,
        });
    }
}

/// A strih whose multiview has the program and camera 1 side by side.
fn state(width: u32, height: u32) -> Arc<State> {
    let mut state = Switcher::new(vs_desk::strih("test", "0.0.0"))
        .unwrap()
        .state();
    let row = Area {
        x: 0,
        y: 0,
        width,
        height,
        cols: 2,
        rows: 1,
        fields: ["program", "cam1"].map(Field::of).into(),
    };
    let layout = Layout {
        width,
        height,
        areas: vec![row],
    };
    state.views.insert(ViewId::Multiview, layout);
    Arc::new(state)
}

struct Window {
    card: Card,
    feed: Feed,
    news: Receiver<()>,
}

impl Window {
    fn open(share: &Path) -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let strongest = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&strongest)).unwrap();
        let card = pollster::block_on(Card::open(&adapter)).unwrap();
        assert!(card.can_share(), "these tests need a card");
        let name = ShareName::under(share, "vswitcher/multiview").unwrap();
        let (tell, news) = channel();
        let feed = Feed::start(card.clone(), name, move || tell.send(()).is_ok()).unwrap();
        Self { card, feed, news }
    }

    /// The picture after some news, while the engine goes on.
    fn next(&self, engine: &mut Engine, state: &Arc<State>) -> Arc<Shot> {
        let end = Instant::now() + LONG;
        while self.news.try_recv().is_ok() {}
        loop {
            assert!(Instant::now() < end, "there is no picture");
            engine.show(state);
            if self.news.recv_timeout(SLOT).is_ok()
                && let Some(shot) = self.feed.newest()
            {
                return shot;
            }
        }
    }

    /// Waits until nothing is shown.
    fn until_nothing(&self) {
        let end = Instant::now() + LONG;
        while self.feed.newest().is_some() {
            assert!(Instant::now() < end, "the old picture stays");
            let _ = self.news.recv_timeout(SLOT);
        }
    }

    fn pixels(&self, shot: &Shot) -> Vec<u8> {
        let Card { device, queue, .. } = &self.card;
        let (width, height) = (shot.texture.width(), shot.texture.height());
        let line = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(line * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut work = device.create_command_encoder(&Default::default());
        let to = wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(line),
                rows_per_image: None,
            },
        };
        work.copy_texture_to_buffer(shot.texture.as_image_copy(), to, shot.texture.size());
        queue.submit([work.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.get_mapped_range(..).unwrap();
        let lines = bytes.chunks(line as usize);
        lines
            .flat_map(|l| &l[..(width * 4) as usize])
            .copied()
            .collect()
    }
}

/// The same views go to the processor and to the window, and every pixel is compared.
#[test]
fn the_window_shows_what_the_engine_drew() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let mut taker = engine.gallery.wall().take(ViewId::Multiview);
    let window = Window::open(share.path());
    // No side is a multiple of anything a card likes.
    let state = state(326, 182);
    let mut seen = Vec::new();
    let mut last = 0;
    let end = Instant::now() + LONG;
    let mut same = 0;
    while same < 10 {
        assert!(Instant::now() < end, "only {same} pictures");
        engine.show(&state);
        let drawing = taker.next(LONG).expect("the engine draws nothing");
        seen.push((drawing.frame as i64, drawing));
        let _ = window.news.recv_timeout(SLOT);
        let Some(shot) = window.feed.newest() else {
            continue;
        };
        assert!(shot.grid_ns >= last, "back in time");
        if shot.grid_ns > last {
            last = shot.grid_ns;
            let (_, drawing) = seen.iter().find(|(at, _)| *at == last).unwrap();
            assert_eq!((shot.texture.width(), shot.texture.height()), (326, 182));
            assert!(
                window.pixels(&shot) == drawing.pixels,
                "picture {last} is not the one that was drawn"
            );
            same += 1;
        }
    }
}

#[test]
fn it_is_drawn_only_for_a_window() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let state = state(200, 60);
    let window = Window::open(share.path());
    window.next(&mut engine, &state);
    drop(window);
    // The engine learns that the window is gone, and then keeps no picture for it.
    let end = Instant::now() + LONG;
    loop {
        engine.show(&state);
        sleep(SLOT);
        let all: Option<Vec<_>> = (0..24).map(|_| free(&engine)).collect();
        if all.is_some() {
            break;
        }
        assert!(Instant::now() < end, "it is still drawn");
    }
}

fn free(engine: &Engine) -> Option<Kept> {
    let bytes = vec![0; PICTURE.bytes()];
    let picture = PICTURE.split(&bytes).unwrap();
    engine.mixing.shelf().keep(&picture).ok()
}

#[test]
fn the_window_finds_an_engine_that_starts_again() {
    let share = TempDir::new().unwrap();
    let window = Window::open(share.path());
    assert!(window.feed.newest().is_none());
    let state = state(200, 60);
    for _ in 0..3 {
        let mut engine = Engine::start(share.path());
        let shot = window.next(&mut engine, &state);
        assert_eq!(shot.texture.width(), 200);
        drop(engine);
        window.until_nothing();
    }
}

#[test]
fn another_layout_is_another_picture() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let window = Window::open(share.path());
    for (width, height) in [(200, 60), (300, 100), (200, 60)] {
        let state = state(width, height);
        let end = Instant::now() + LONG;
        loop {
            let shot = window.next(&mut engine, &state);
            if (shot.texture.width(), shot.texture.height()) == (width, height) {
                break;
            }
            assert!(Instant::now() < end, "the old layout stays");
        }
    }
}

/// Whoever looks at a picture that stands still would believe that it is live.
#[test]
fn a_picture_that_stands_still_is_not_shown() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let window = Window::open(share.path());
    let state = state(200, 60);
    window.next(&mut engine, &state);
    window.until_nothing();
    window.next(&mut engine, &state);
}

#[test]
fn a_second_engine_waits_for_the_name() {
    let share = TempDir::new().unwrap();
    let state = state(200, 60);
    let mut first = Engine::start(share.path());
    let window = Window::open(share.path());
    window.next(&mut first, &state);
    let mut second = Engine::start(share.path());
    second.show(&state);
    window.next(&mut first, &state);
    drop(first);
    window.until_nothing();
    window.next(&mut second, &state);
}
