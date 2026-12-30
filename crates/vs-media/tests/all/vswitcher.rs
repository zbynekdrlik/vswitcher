//! The server and the logic of vswitcher, without anything else.

use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rig_core::slots::{Grid, Ticks};
use tokio::runtime::Runtime;
use vs_api::{
    CameraRecordingArgs, Command, CountedSound, Level, Outcome, RecordingArgs, Settings, State,
};
use vs_desk::Desk;
use vs_link::{Link, Questions};
use vs_server::{About, Sound};

/// More than anything here takes on a busy computer.
pub const LIMIT: Duration = Duration::from_secs(20);

pub struct Vswitcher {
    pub address: SocketAddr,
    /// How loud the program was in the last frame.
    level: Arc<Mutex<Option<Level>>>,
    link: Link,
    runtime: Runtime,
    /// Where the server takes the sound for the pages.
    sound: Option<PathBuf>,
}

impl Vswitcher {
    pub fn start() -> Self {
        Self::start_at(([127, 0, 0, 1], 0).into(), None)
    }

    pub fn with_sound(at: PathBuf) -> Self {
        Self::start_at(([127, 0, 0, 1], 0).into(), Some(at))
    }

    /// Ends it and leaves nobody at its address.
    pub fn end(&mut self) {
        let old = std::mem::replace(&mut self.runtime, Runtime::new().unwrap());
        old.shutdown_timeout(LIMIT);
    }

    /// Ends it and starts another one at the same address, which knows nothing of what was.
    pub fn restart(&mut self) {
        // The old one has to be gone before the new one can take its address.
        self.end();
        *self = Self::start_at(self.address, self.sound.take());
    }

    fn start_at(address: SocketAddr, sound: Option<PathBuf>) -> Self {
        let runtime = Runtime::new().unwrap();
        let mut desk = Desk::open(vs_desk::strih("test", "0.0.0"), None).unwrap();
        let (link, mut requests) = Link::new();
        let level = Arc::<Mutex<_>>::default();
        let newest = Arc::clone(&level);
        runtime.spawn(async move {
            // It makes no pictures, but it says as the engine does in which one something is so.
            let grid = Grid::new(30.try_into().unwrap());
            let first = grid.slot_at(Ticks::now());
            let frame = |desk: &mut Desk| {
                let slot = grid.slot_at(Ticks::now());
                desk.set_time(grid.start_ns(slot));
                slot.0 - first.0
            };
            let mut frames = tokio::time::interval(Duration::from_millis(33));
            loop {
                tokio::select! {
                    _ = frames.tick() => {
                        let frame = frame(&mut desk);
                        desk.step(frame);
                        *newest.lock().unwrap() = desk.switcher().level().cloned();
                    }
                    request = requests.recv() => match request {
                        Some(request) => {
                            let frame = frame(&mut desk);
                            desk.serve(request, frame, |_| None);
                        }
                        None => return,
                    },
                }
            }
        });
        let about = About {
            sound: sound.clone().map(Sound::At),
            ..About::new("0.0.0", "test")
        };
        let inside = runtime.enter();
        let router = vs_server::router(about, link.clone());
        drop(inside);
        let end = Instant::now() + LIMIT;
        let listener = loop {
            match TcpListener::bind(address) {
                Ok(listener) => break listener,
                Err(why) => assert!(Instant::now() < end, "{address}: {why}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        runtime.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            address,
            level,
            link,
            runtime,
            sound,
        }
    }

    pub fn state(&self) -> State {
        self.runtime.block_on(self.link.watch()).unwrap().state
    }

    pub fn level(&self) -> Option<Level> {
        *self.level.lock().unwrap()
    }

    pub fn sound(&self) -> CountedSound {
        self.runtime.block_on(self.link.sound()).unwrap()
    }

    pub fn settings(&self) -> Settings {
        self.runtime.block_on(self.link.settings()).unwrap()
    }

    pub fn set(&self, settings: Settings) {
        let outcome = self.runtime.block_on(self.link.set_settings(settings));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }

    pub fn command(&self, command: Command) {
        let outcome = self.runtime.block_on(self.link.command(command));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }

    /// Records the program or a camera, or does not any more.
    pub fn record(&self, source: &str, active: bool) {
        self.command(match source {
            "program" => Command::Recording(RecordingArgs { active }),
            camera => Command::CameraRecording(CameraRecordingArgs {
                source: camera.into(),
                active,
            }),
        });
    }

    /// Waits until something is so in the state.
    pub fn wait<T>(&self, what: &str, is_so: impl Fn(&State) -> Option<T>) -> T {
        let end = Instant::now() + LIMIT;
        loop {
            let state = self.state();
            if let Some(found) = is_so(&state) {
                return found;
            }
            assert!(Instant::now() < end, "{what} does not come: {state:#?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for the file of the program.
    pub fn file(&self) -> String {
        self.wait("the file", |state| state.recording.file.clone())
    }

    /// Waits for the text of an alert.
    pub fn alert(&self, text: &str) {
        self.wait(text, |state| {
            state
                .alerts
                .iter()
                .any(|alert| alert.text == text)
                .then_some(())
        });
    }
}
