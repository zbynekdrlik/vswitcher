//! The way of the multiview from the engine to the window over a real card. Every test needs one and fails
//! without it. `CLAUDE.md` says how to run them.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use vs_api::{Area, Field, Layout, Performance, Second, Signal, SourceId, State, ViewId};
use vs_core::Switcher;
use vs_engine::{Came, Gallery, Mixing, Moment, Sharing, Shown};
use vs_gpu::{
    Choice, Colours, Kept, Offer, Offering, Overlay, Plan, Scene, Setup, ShareName, Size,
    ViewsSetup,
};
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
            layers: 0,
            slots: 1,
        };
        let mixing = Mixing::start(setup, LONG, LONG).unwrap();
        assert!(mixing.has_card(), "these tests need a card");
        let gallery = Gallery::start(mixing.shelf(), LONG, Some(Sharing::under(share))).unwrap();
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
            performance: Arc::new(performance(self.frame)),
            lut_tables: Arc::default(),
            level: None,
            program: Plan::cut(self.grey(235)),
            black: self.grey(16),
            shown: Shown {
                cameras: vec![Came {
                    source: "cam1".into(),
                    picture: Some(camera),
                    signal: Signal::Ok,
                }],
                ..Shown::default()
            },
            has_card: true,
        });
    }
}

/// It is another one ten times a second or so.
fn performance(frame: u64) -> Performance {
    let second = Second {
        longest_ms: (frame / 5 % 40) as f64,
        missed: 0,
    };
    Performance {
        slot_ms: 33.3,
        seconds: vec![second; 60],
        ..Performance::default()
    }
}

/// A strih whose multiview has the program and camera 1 side by side, and how vswitcher keeps up under them.
fn with_status() -> Arc<State> {
    let mut state = State::clone(&state(1280, 720));
    for view in state.views.values_mut() {
        view.areas[0].height = 600;
        view.areas.push(Area {
            y: 600,
            height: 120,
            fields: [SourceId::STATUS; 2].map(Field::of).into(),
            ..view.areas[0].clone()
        });
    }
    Arc::new(state)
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
    for view in state.views.values_mut() {
        view.clone_from(&layout);
    }
    Arc::new(state)
}

struct Window {
    card: Card,
    feed: Feed,
    news: Receiver<()>,
}

impl Window {
    fn open(share: &Path) -> Self {
        Self::of(share, "vswitcher/multiview")
    }

    fn of(share: &Path, name: &str) -> Self {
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
        let name = ShareName::under(share, name).unwrap();
        let (tell, news) = channel();
        let feed = Feed::start(card.clone(), name, |_| {}, move || tell.send(()).is_ok()).unwrap();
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

#[test]
fn the_window_shows_what_the_engine_drew() {
    // No side is a multiple of anything a card likes.
    is_the_same(&state(326, 182));
}

#[test]
fn the_operator_sees_in_the_window_whether_vswitcher_keeps_up() {
    is_the_same(&with_status());
}

/// The same views go to the processor and to the window, and every pixel is compared.
fn is_the_same(state: &Arc<State>) {
    let layout = &state.views[&ViewId::Multiview];
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let mut taker = engine.gallery.wall().take(ViewId::Multiview);
    let window = Window::open(share.path());
    let mut seen = Vec::new();
    let mut last = 0;
    let end = Instant::now() + LONG;
    let mut same = 0;
    while same < 10 {
        assert!(Instant::now() < end, "only {same} pictures");
        engine.show(state);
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
            let size = (shot.texture.width(), shot.texture.height());
            assert_eq!(size, (layout.width, layout.height));
            assert!(
                window.pixels(&shot) == drawing.pixels,
                "picture {last} is not the one that was drawn"
            );
            same += 1;
        }
    }
}

#[test]
fn a_picture_is_there_when_its_wait_is_over() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let card = Window::open(share.path()).card;
    let name = ShareName::under(share.path(), "vswitcher/multiview").unwrap();
    let (waits, waiting) = channel();
    let (go, over) = channel::<()>();
    let (tell, news) = channel();
    let wait = move |slot| {
        let _ = waits.send(slot);
        let _ = over.recv();
    };
    let feed = Feed::start(card, name, wait, move || tell.send(()).is_ok()).unwrap();
    let state = state(326, 182);
    let end = Instant::now() + LONG;
    let mut last = None;
    for _ in 0..5 {
        let slot = loop {
            assert!(Instant::now() < end, "there is no picture");
            engine.show(&state);
            if let Ok(slot) = waiting.recv_timeout(SLOT) {
                break slot;
            }
        };
        assert_eq!(feed.newest().map(|shot| shot.grid_ns), last);
        assert!(news.try_recv().is_err(), "it was told too early");
        go.send(()).unwrap();
        news.recv_timeout(LONG).unwrap();
        last = Some(slot);
        assert_eq!(feed.newest().map(|shot| shot.grid_ns), last);
    }
}

#[test]
fn every_view_has_its_name() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let mut views = State::clone(&state(200, 60));
    // Each of them has its own width.
    for (view, layout) in &mut views.views {
        layout.width = 200 + *view as u32;
    }
    let views = Arc::new(views);
    for (name, view) in [
        ("vswitcher/multiview", ViewId::Multiview),
        ("vswitcher/crew", ViewId::Crew),
        ("vswitcher/shading", ViewId::Shading),
    ] {
        let window = Window::of(share.path(), name);
        let shot = window.next(&mut engine, &views);
        assert_eq!(shot.texture.width(), 200 + view as u32, "{name}");
    }
    // Seven cameras, four beside each other. The one that this engine has is in the first field, without its name.
    let window = Window::of(share.path(), "vswitcher/previews");
    // One of 200 levels of this camera is black.
    let shots = (0..3).map(|_| window.next(&mut engine, &views));
    let pixels = shots.map(|shot| {
        let size = (shot.texture.width(), shot.texture.height());
        assert_eq!(size, (3840, 1080));
        window.pixels(&shot)
    });
    let pixels = pixels.filter(|pixels| pixels[0] > 0).last();
    let pixels = pixels.expect("the camera is not shown");
    let level = |x: usize, y: usize| pixels[(y * 3840 + x) * 4];
    let first = [(0, 0), (480, 270), (480, 535), (959, 539)].map(|(x, y)| level(x, y));
    assert_eq!(first, [first[0]; 4]);
    assert_eq!([level(960, 0), level(0, 540), level(3839, 1079)], [0; 3]);
}

/// An offer of another size would be written past its end.
#[test]
fn an_offer_fits_its_view_or_nothing_is_drawn() {
    let share = TempDir::new().unwrap();
    let setup = Setup {
        choice: Choice::Best,
        size: PICTURE,
        pictures: 1,
        layers: 0,
        slots: 1,
    };
    let (inputs, _renderer) = vs_gpu::open(&setup).unwrap();
    let (others, _other) = vs_gpu::open(&setup).unwrap();
    let small = Size {
        width: 32,
        height: 18,
    };
    let mut views = inputs
        .views(&ViewsSetup {
            views: vec![PICTURE, PICTURE],
            pictures: 1,
            slots: 1,
            scales: vec![],
            luts: 0,
        })
        .unwrap();
    let nothing = vec![0; PICTURE.width as usize * PICTURE.height as usize * 4];
    let black = Scene {
        fields: Vec::new(),
        over: Arc::new(Overlay::new(PICTURE, nothing).unwrap()),
        patches: Vec::new(),
        is_read: false,
    };
    let scenes = [Some(black), None];
    let name = |name: &str| ShareName::under(share.path(), name).unwrap();
    let mut draw = |slot, view, offer: &mut Offer| {
        let grid_ns = 0;
        let offers = vec![Offering {
            view,
            offer,
            grid_ns,
        }];
        let drawn = views.draw(slot, &scenes, offers);
        views.finish(slot, LONG).is_ok() && drawn.is_ok()
    };
    let mut right = inputs
        .offer(&name("right"), PICTURE, Colours::Screen, None)
        .unwrap();
    assert!(draw(1, 0, &mut right));
    assert!(!draw(2, 1, &mut right), "this view is not drawn");
    assert!(!draw(3, 2, &mut right), "there is no such view");
    let mut wrong = inputs
        .offer(&name("small"), small, Colours::Screen, None)
        .unwrap();
    assert!(!draw(4, 0, &mut wrong), "another size");
    let mut foreign = others
        .offer(&name("foreign"), PICTURE, Colours::Screen, None)
        .unwrap();
    assert!(!draw(5, 0, &mut foreign), "another opening of the card");
    assert!(draw(6, 0, &mut right));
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
        // Nobody waits seconds for a new layout.
        let end = Instant::now() + Duration::from_secs(3);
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

/// The engine keeps the last picture that it drew for somebody.
#[test]
fn a_new_window_does_not_show_what_was_before_it() {
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(share.path());
    let state = state(200, 60);
    let first = Window::open(share.path());
    first.next(&mut engine, &state);
    first.until_nothing();
    let second = Window::open(share.path());
    assert!(second.news.recv_timeout(Duration::from_secs(1)).is_err());
    assert!(second.feed.newest().is_none());
    second.next(&mut engine, &state);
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
