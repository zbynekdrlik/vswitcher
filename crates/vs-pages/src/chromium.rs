//! Chromium, through CEF. Everything here runs on its main thread, but for the clock, the news of vswitcher
//! and the wait for the end.

mod handlers;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, ensure};
use cef::args::Args;
use cef::*;
use rig_core::slots::{Grid, Ticks};
use sd_notify::NotifyState;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use signal_hook::low_level::emulate_default_handler;
use tracing::{info, warn};
use vs_api::{SourceId, State};
use vs_client::{News, Remote};

use crate::stuck::Stuck;
use crate::trial::Trial;
use crate::{Order, Pages, Shot, Tab, Wall, server};

/// Pictures per second, as all of vswitcher.
const RATE: NonZeroU32 = NonZeroU32::new(30).unwrap();
/// Every so many slots a tab has to answer something. Chromium says it when it does not.
const ASK: u64 = 60;
/// When no picture of a page can be passed on for so long, a new start is the only thing left.
const STUCK: Duration = Duration::from_secs(3);

/// Chromium gives its pictures on NVIDIA's card only in this way (Chromium 158, driver 595, measured on
/// strih-snv on 22.12.2026).
const ON_CARD: &[&str] = &[
    "ozone-platform=x11",
    "use-angle=vulkan",
    "enable-features=VulkanFromANGLE,DefaultANGLEVulkan",
];
const ON_PROCESSOR: &[&str] = &["ozone-platform=headless", "disable-gpu"];
const ALWAYS: &[&str] = &[
    // Nobody scrolls a picture that is on air.
    "hide-scrollbars",
    // The sound of the program comes from elsewhere.
    "mute-audio",
    // Nobody can click a video to start it.
    "autoplay-policy=no-user-gesture-required",
    // It does not ask a keyring that nobody unlocks.
    "password-store=basic",
    // Its own talks with Google.
    "disable-background-networking",
    "disable-component-update",
    // Vulkan is used through ANGLE. The keys for playing and stopping belong to the desktop.
    "disable-features=Vulkan,HardwareMediaKeyHandling",
];

pub struct Setup {
    /// The address of vswitcher, a host with a port.
    pub vswitcher: String,
    /// The directory for what the pages store.
    pub store: PathBuf,
    /// The directory with the files of Chromium. Without it, it is the one of the program.
    pub files: Option<PathBuf>,
    /// Chromium draws on the processor. Otherwise it does so only after a start in which the card failed.
    pub on_processor: bool,
    pub size: vs_gpu::Size,
}

/// What the handlers of all tabs and the clock share. No lock is held while Chromium is called: it may call
/// back at once.
struct Shared {
    pages: Mutex<Pages>,
    browsers: Mutex<BTreeMap<Tab, Browser>>,
    wall: Mutex<Box<dyn Wall>>,
    stuck: Mutex<Stuck>,
    /// The state of vswitcher that was not looked at yet.
    news: Mutex<Option<Arc<State>>>,
    /// Why the program has to end.
    trouble: Mutex<Option<anyhow::Error>>,
    /// The last slot was not served yet.
    busy: AtomicBool,
    slots: AtomicU64,
    grid: Grid,
    size: vs_gpu::Size,
    /// `None` when Chromium draws on the processor.
    card: Option<Trial>,
}

/// Chromium starts this program again for its other processes. In one of them this does its work and gives how
/// it ended. It has to be called before anything else.
pub fn helper() -> Option<ExitCode> {
    // The version of the interface has to be said first.
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = Args::new();
    let mut app = handlers::Switches::new(Vec::new());
    let code = execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    (code >= 0).then(|| ExitCode::from(code as u8))
}

/// Draws the pages that vswitcher wants until something goes wrong for good. It needs the first thread of the
/// process.
pub fn run(setup: &Setup, wall: impl Wall) -> anyhow::Result<Infallible> {
    std::fs::create_dir_all(&setup.store)
        .with_context(|| format!("no place for {}", setup.store.display()))?;
    let trial = Trial::new(&setup.store);
    let card = if setup.on_processor {
        None
    } else if trial.failed_last_time() {
        warn!("the card was of no use the last time, so until the next start the processor draws");
        None
    } else {
        Some(trial)
    };
    start_chromium(setup, card.is_some())?;
    let shared = Arc::new(Shared {
        pages: Mutex::default(),
        browsers: Mutex::default(),
        wall: Mutex::new(Box::new(wall)),
        stuck: Mutex::default(),
        news: Mutex::default(),
        trouble: Mutex::default(),
        busy: AtomicBool::new(false),
        slots: AtomicU64::new(0),
        grid: Grid::new(RATE),
        size: setup.size,
        card,
    });
    let news = Arc::clone(&shared);
    // It lives as long as the process.
    let _remote = Remote::start("vswitcher-pages", setup.vswitcher.clone(), move |new| {
        // Without vswitcher the pages go on as they are.
        if let News::State(state) = new {
            *held(&news.news) = Some(state);
        }
        true
    })?;
    let clock = Arc::clone(&shared);
    thread::Builder::new()
        .name("clock".into())
        .spawn(move || clock.keep_time())?;
    let servers = Arc::clone(&shared);
    thread::Builder::new()
        .name("servers".into())
        .spawn(move || servers.try_servers())?;
    let stop = Arc::clone(&shared);
    let signals = Signals::new([SIGINT, SIGTERM])?;
    thread::Builder::new()
        .name("stop".into())
        .spawn(move || stop.wait_for_the_end(signals))?;
    let _ = sd_notify::notify(&[NotifyState::Ready]);
    run_message_loop();
    let why = held(&shared.trouble).take();
    Err(why.unwrap_or_else(|| anyhow!("Chromium has ended")))
}

fn start_chromium(setup: &Setup, on_card: bool) -> anyhow::Result<()> {
    let way = if on_card { ON_CARD } else { ON_PROCESSOR };
    let switches = way.iter().chain(ALWAYS).map(|it| (*it).into()).collect();
    let files = match &setup.files {
        Some(files) => files.clone(),
        None => {
            let own = std::env::current_exe()?;
            own.parent().context("a program without a place")?.into()
        }
    };
    let text = |path: PathBuf| {
        let path = path.to_str().context("the path is not UTF-8")?;
        anyhow::Ok(CefString::from(path))
    };
    let settings = Settings {
        windowless_rendering_enabled: 1,
        // Its own sandbox needs a program with the rights of root, and Ubuntu forbids the other way. The
        // pages are our own.
        no_sandbox: 1,
        // The end of the program is the end of the pages: `wait_for_the_end`.
        disable_signal_handlers: 1,
        log_severity: LogSeverity::ERROR,
        log_file: text(setup.store.join("chromium.log"))?,
        resources_dir_path: text(files.clone())?,
        locales_dir_path: text(files.join("locales"))?,
        root_cache_path: text(setup.store.clone())?,
        cache_path: text(setup.store.clone())?,
        ..Default::default()
    };
    let args = Args::new();
    let mut app = handlers::Switches::new(switches);
    let started = initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    ensure!(started == 1, "Chromium does not start");
    info!(
        "Chromium is here, for vswitcher {}",
        env!("CARGO_PKG_VERSION")
    );
    Ok(())
}

impl Shared {
    /// Asks Chromium's main thread for the work of each slot.
    fn keep_time(self: Arc<Self>) {
        let mut ticks = Ticks::new(self.grid);
        loop {
            ticks.wait();
            // A slot for which it has no time is left out.
            if !self.busy.swap(true, Ordering::Relaxed) {
                post_task(
                    ThreadId::UI,
                    Some(&mut handlers::Step::new(Arc::clone(&self))),
                );
            }
        }
    }

    /// Tries again and again whether the servers of the pages are there. One that takes its time holds up only
    /// the next round.
    fn try_servers(&self) {
        loop {
            thread::sleep(server::TURN);
            let shown = held(&self.pages).shown();
            thread::scope(|scope| {
                for (source, address) in &shown {
                    scope.spawn(move || {
                        let is_there = server::is_there(address);
                        held(&self.pages).tried(source, address, is_there);
                    });
                }
            });
        }
    }

    /// The program ends as if nobody listened, only without a doubt about the card.
    fn wait_for_the_end(&self, mut signals: Signals) {
        for signal in signals.forever() {
            if let Some(card) = &self.card {
                card.stopped();
            }
            let _ = emulate_default_handler(signal);
        }
    }

    fn step(self: &Arc<Self>) {
        self.busy.store(false, Ordering::Relaxed);
        let _ = sd_notify::notify(&[NotifyState::Watchdog]);
        let slot = self.slots.fetch_add(1, Ordering::Relaxed);
        for order in self.orders() {
            match order {
                Order::Open {
                    tab,
                    address,
                    zoom,
                    anew,
                } => {
                    if anew {
                        self.open_new(tab, address, zoom);
                    } else {
                        self.open(tab, &address, zoom);
                    }
                }
                Order::DrawAgain(tab) => {
                    if let Some(host) = self.host(tab) {
                        host.invalidate(PaintElementType::VIEW);
                    }
                }
            }
        }
        let browsers = held(&self.browsers).clone();
        for (tab, browser) in browsers {
            let Some(host) = browser.host() else { continue };
            if !held(&self.pages).has(tab) {
                held(&self.browsers).remove(&tab);
                host.close_browser(1);
                continue;
            }
            host.send_external_begin_frame();
            if slot.is_multiple_of(ASK) {
                // The mouse has left the page: it changes nothing, but the page has to answer.
                let outside = MouseEvent {
                    x: -1,
                    y: -1,
                    modifiers: 0,
                };
                host.send_mouse_move_event(Some(&outside), 1);
            }
        }
    }

    fn orders(&self) -> Vec<Order> {
        let news = held(&self.news).take();
        let mut pages = held(&self.pages);
        if let Some(state) = news {
            pages.follow(&state);
            held(&self.wall).keep_only(&|source| pages.is_wanted(source));
        }
        let are_too_silent = pages.are_too_silent();
        let orders = pages.step(Instant::now());
        drop(pages);
        if are_too_silent {
            self.card_failed();
            self.end(anyhow!("Chromium draws nothing any more"));
        }
        orders
    }

    /// Opens a page as it is now, and not as it was when its server was asked the last time. A header for that
    /// would do harm: with it Chromium first asks every other server from which the page takes something, and
    /// many say no.
    fn open_new(self: &Arc<Self>, tab: Tab, address: String, zoom: u32) {
        let mut then = handlers::Emptied::new(Arc::clone(self), tab, address, zoom);
        match request_context_get_global_context() {
            Some(context) => context.clear_http_cache(Some(&mut then)),
            None => self.end(anyhow!("Chromium has no place for what it loads")),
        }
    }

    fn open(self: &Arc<Self>, tab: Tab, address: &str, zoom: u32) {
        if !held(&self.pages).has(tab) {
            return;
        }
        if let Some(card) = &self.card {
            card.begin();
        }
        let window = WindowInfo {
            windowless_rendering_enabled: 1,
            shared_texture_enabled: i32::from(self.card.is_some()),
            // It draws when it is told to, so that every picture belongs to a slot.
            external_begin_frame_enabled: 1,
            ..Default::default()
        };
        let settings = BrowserSettings {
            // Only a limit, and the slots do not come exactly.
            windowless_frame_rate: 60,
            // Where the page has nothing, it is transparent.
            background_color: 0,
            ..Default::default()
        };
        let mut client = handlers::client(self, tab, zoom);
        let made = browser_host_create_browser(
            Some(&window),
            Some(&mut client),
            Some(&address.into()),
            Some(&settings),
            None,
            None,
        );
        if made != 1 {
            self.end(anyhow!("Chromium opens no tab"));
        }
    }

    fn host(&self, tab: Tab) -> Option<BrowserHost> {
        let browser = held(&self.browsers).get(&tab).cloned();
        browser?.host()
    }

    fn failed(&self, tab: Tab, why: &str) {
        held(&self.pages).failed(tab, why, Instant::now());
    }

    fn show(&self, tab: Tab, picture: &Shot) {
        let Some((source, address)) = held(&self.pages).drawn(tab, Instant::now()) else {
            return;
        };
        let (is, wanted) = (picture.size(), self.size);
        if is.width < wanted.width || is.height < wanted.height {
            return self.failed(tab, &format!("it draws only {is}"));
        }
        let grid_ns = self.grid.start_ns(self.grid.slot_at(Ticks::now()));
        let shown = held(&self.wall).show(&source, &address, picture, grid_ns);
        match shown {
            Ok(()) => {
                held(&self.stuck).works(&source);
                if let Some(card) = &self.card {
                    card.works(Instant::now());
                }
            }
            Err(why) => self.not_shown(source, why),
        }
    }

    /// The card may be too busy for one picture, and the next one is there soon.
    fn not_shown(&self, source: SourceId, why: anyhow::Error) {
        let time = held(&self.stuck).fails(&source, Instant::now());
        match time {
            None => warn!("{source}: a picture cannot be passed on: {why:#}"),
            Some(time) if time >= STUCK => {
                self.card_failed();
                self.end(why.context(format!("no picture of {source} can be passed on")));
            }
            Some(_) => {}
        }
    }

    fn card_failed(&self) {
        if let Some(card) = &self.card {
            card.fail();
        }
    }

    /// Ends the program. Whoever started it starts it again.
    fn end(&self, why: anyhow::Error) {
        warn!("it has to end: {why:#}");
        held(&self.trouble).get_or_insert(why);
        quit_message_loop();
    }
}

/// Takes a lock whose content is whole at any moment, also when somebody panicked with it.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}
