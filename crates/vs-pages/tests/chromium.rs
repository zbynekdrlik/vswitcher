//! The real Chromium, drawing on the processor, with a pretended vswitcher and pages that misbehave. It is one
//! program with one Chromium: that takes the first thread and starts only once in a process.
//!
//! `cargo test -p vs-pages --features chromium --test chromium`

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde_json::json;
use vs_api::SourceId;
use vs_gpu::Size;
use vs_grid::{Grid, Ticks};
use vs_pages::chromium::{self, Setup};
use vs_pages::{Shot, Wall};
use vs_sim::Strih;

const LONG: Duration = Duration::from_secs(60);
const SIZE: Size = Size {
    width: 640,
    height: 360,
};
const CLEAR: Pixel = [0; 4];
const WHITE: Pixel = [255; 4];
/// As Chromium gives them: blue, green, red, and how much it covers.
const RED: Pixel = [0, 0, 255, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [255, 0, 0, 255];

type Pixel = [u8; 4];

/// Keeps what every page shows.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<HashMap<SourceId, Page>>>);

#[derive(Clone, Default)]
struct Page {
    address: String,
    size: Option<Size>,
    bgra: Vec<u8>,
    refused_until: Option<Instant>,
    grid_ns: i64,
    drawn: u32,
    /// The longest time without a picture.
    gap: Duration,
    last: Option<Instant>,
    /// The colours seen in the middle, without repetitions.
    seen: Vec<Pixel>,
}

impl Page {
    fn at(&self, x: u32, y: u32) -> Pixel {
        let width = self.size.unwrap().width;
        let start = ((y * width + x) * 4) as usize;
        self.bgra[start..][..4].try_into().unwrap()
    }

    fn middle(&self) -> Pixel {
        self.at(SIZE.width / 2, SIZE.height / 2)
    }
}

impl Wall for Kept {
    fn show(
        &mut self,
        source: &SourceId,
        address: &str,
        picture: &Shot,
        grid_ns: i64,
    ) -> anyhow::Result<()> {
        let Shot::Memory { size, bgra } = picture else {
            anyhow::bail!("it comes from a card");
        };
        let mut pages = self.0.lock().unwrap();
        let page = pages.entry(source.clone()).or_default();
        if page
            .refused_until
            .is_some_and(|until| Instant::now() < until)
        {
            anyhow::bail!("not now");
        }
        page.address = address.into();
        page.size = Some(*size);
        page.bgra.clear();
        page.bgra.extend_from_slice(bgra);
        page.grid_ns = grid_ns;
        page.drawn += 1;
        if let Some(last) = page.last.replace(Instant::now()) {
            page.gap = page.gap.max(last.elapsed());
        }
        let middle = page.middle();
        if page.seen.last() != Some(&middle) {
            page.seen.push(middle);
        }
        Ok(())
    }

    fn keep_only(&mut self, is_wanted: &dyn Fn(&SourceId) -> bool) {
        self.0.lock().unwrap().retain(|id, _| is_wanted(id));
    }
}

impl Kept {
    fn get(&self, id: &str) -> Page {
        let pages = self.0.lock().unwrap();
        pages.get(&id.into()).cloned().unwrap_or_default()
    }

    /// Forgets what was measured until now.
    fn start_again(&self, id: &str) {
        let mut pages = self.0.lock().unwrap();
        let page = pages.entry(id.into()).or_default();
        (page.gap, page.drawn) = (Duration::ZERO, 0);
        page.seen.clear();
    }
}

fn wait(what: &str, mut is: impl FnMut() -> bool) -> Duration {
    let start = Instant::now();
    while !is() {
        assert!(start.elapsed() < LONG, "waited in vain: {what}");
        sleep(Duration::from_millis(5));
    }
    start.elapsed()
}

/// A web server that counts how many times each page was asked for.
#[derive(Clone, Default)]
struct Web(Arc<Mutex<HashMap<String, Arc<AtomicU32>>>>);

impl Web {
    fn asked(&self, page: &str) -> Arc<AtomicU32> {
        let mut pages = self.0.lock().unwrap();
        Arc::clone(pages.entry(page.into()).or_default())
    }

    /// Answers on this address until the end of the process.
    fn serve(&self, address: &str) -> String {
        self.serve_while(address, std::future::pending())
    }

    /// Answers on this address until something happens. Then all its connections end.
    fn serve_while(&self, address: &str, end: impl Future<Output = ()> + Send + 'static) -> String {
        let listener = std::net::TcpListener::bind(address).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new()
            .route("/{page}", get(answer))
            .with_state(self.clone());
        thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                tokio::select! {
                    served = async { axum::serve(listener, router).await } => served.unwrap(),
                    () = end => {}
                }
            });
        });
        format!("http://{address}")
    }
}

async fn answer(State(web): State<Web>, Path(page): Path<String>) -> Response {
    // Long unchanged, so a browser thinks that it need not ask again so soon.
    let old = [(header::LAST_MODIFIED, "Mon, 01 Jan 2024 00:00:00 GMT")];
    let time = web.asked(&page).fetch_add(1, Ordering::Relaxed);
    let colour = |colour: &str| format!("<body style='margin:0;background:{colour}'>");
    let script = |text: &str| format!("{}<script>{text}</script>", colour("red"));
    let html = match (page.as_str(), time) {
        ("old", _) => {
            return (old, Html("<body><script src='/old-script'></script>")).into_response();
        }
        ("old-script", _) => {
            let colour = if time == 0 { "red" } else { "blue" };
            let script = format!("document.body.style.background = '{colour}'");
            let kind = [(header::CONTENT_TYPE, "text/javascript")];
            return (old, kind, script).into_response();
        }
        ("half", _) => colour("rgba(255, 0, 0, 0.5)"),
        ("forgets", 0) => colour("red"),
        ("forgets", _) => colour("blue"),
        ("moving", _) => script(
            "let n = 0; (function draw() { \
             document.body.style.background = `rgb(0, ${n++ % 256}, 0)`; \
             requestAnimationFrame(draw) })()",
        ),
        ("box", _) => {
            "<body style='margin:0'><div style='width:100px;height:50px;background:blue'>".into()
        }
        // What it shows is on another server, which lets everybody read it but answers no questions about that.
        ("elsewhere", _) => script(
            "fetch(location.search.slice(1) + '/open').then(it => it.text()).then(colour => { \
             document.body.style.background = colour })",
        ),
        ("open", _) => {
            let open = [(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")];
            return (open, "blue").into_response();
        }
        // Later it only leads to another page, and that one takes its time.
        ("leads", 0) => colour("lime"),
        ("leads", _) => script("setTimeout(() => location.replace('/slow'), 100)"),
        ("slow", _) => {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            colour("blue")
        }
        // Red before it is loaded again, and then its content comes a moment after the page.
        ("again", 0) => colour("red"),
        ("again", _) => "<body><script>setTimeout(() => { \
             document.body.style.background = 'blue' }, 300)</script>"
            .into(),
        ("broken", 0..2) => {
            let page = Html(colour("white"));
            // It may be stored for longer than the server is broken.
            let stored = [(header::CACHE_CONTROL, "max-age=600")];
            return (StatusCode::BAD_GATEWAY, stored, page).into_response();
        }
        ("sturdy", 1..) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        ("broken", _) => colour("lime"),
        ("late" | "sturdy", _) => colour("blue"),
        ("hangs", 0) => script("setTimeout(() => { while (true) {} }, 1000)"),
        ("hangs", _) => colour("blue"),
        ("talks", _) => script(
            "alert('hello'); confirm('really?'); open('/box'); \
             document.body.style.background = 'blue'",
        ),
        ("long", _) => format!("{}<div style='height: 5000px'>", colour("blue")),
        ("endless", _) => format!("{}<img src='/never'>", colour("blue")),
        ("never", _) => std::future::pending().await,
        ("keeps", _) => script(
            "document.body.style.background = localStorage.known ? 'blue' : 'lime'; \
             localStorage.known = 1",
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Html(html).into_response()
}

/// The processes that draw pages: the children of the zygote for them. Some computers show the arguments of
/// the zygote for its children too, so what they say of themselves is no help.
fn renderers() -> Vec<u32> {
    let own = std::process::id();
    let processes = std::fs::read_dir("/proc").unwrap().flatten();
    let numbers = processes.filter_map(|it| it.file_name().to_str()?.parse::<u32>().ok());
    let all: HashMap<u32, (u32, String)> = numbers
        .filter_map(|id| {
            let read = |file| std::fs::read_to_string(format!("/proc/{id}/{file}")).ok();
            let (line, status) = (read("cmdline")?, read("status")?);
            let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
            let line = if status.contains("State:\tZ") {
                "".into()
            } else {
                line
            };
            Some((id, (parent.trim().parse().ok()?, line)))
        })
        .collect();
    let is_ours = |mut id: u32| {
        while let Some(&(parent, _)) = all.get(&id) {
            if parent == own {
                return true;
            }
            id = parent;
        }
        false
    };
    let is_for_pages = |id: &u32| {
        let line = all.get(id).map_or("", |(_, line)| line);
        line.contains("--type=zygote") && !line.contains("--no-zygote-sandbox")
    };
    let drawing = all
        .iter()
        .filter(|(_, (parent, line))| !line.is_empty() && is_for_pages(parent));
    drawing
        .map(|(&id, _)| id)
        .filter(|&id| is_ours(id))
        .collect()
}

/// Whether the first thread of a process has work just now.
fn is_running(id: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{id}/stat")).unwrap_or_default();
    // After the name, which can be anything, comes the state.
    (stat.rsplit_once(')')).is_some_and(|(_, rest)| rest.starts_with(" R"))
}

fn pages_do_what_vswitcher_wants(strih: &Strih, wall: &Kept) {
    let web = Web::default();
    let at = web.serve("127.0.0.1:0");
    let set = |source: &str, page: &str| strih.set_address(source, &format!("{at}/{page}"), None);
    let reload = |source: &str| {
        let command = json!({"name": "reload", "args": {"source": source}});
        strih.command(serde_json::from_value(command).unwrap());
    };
    let shows = |source: &str, colour: Pixel| {
        let time = wait(&format!("{colour:?} from {source}"), || {
            let page = wall.get(source);
            page.size.is_some() && page.middle() == colour
        });
        println!("{source} shows {colour:?} after {time:?}");
    };

    println!("Transparency, and a page that does not change is still there.");
    set("bible", "half");
    shows("bible", [0, 0, 128, 128]);
    assert_eq!(wall.get("bible").size, Some(SIZE));
    assert_eq!(wall.get("bible").address, format!("{at}/half"));
    wall.start_again("bible");
    sleep(Duration::from_secs(3));
    let still = wall.get("bible");
    assert!((10..=20).contains(&still.drawn), "{} times", still.drawn);
    assert!(still.gap < Duration::from_millis(500), "{:?}", still.gap);

    println!("A page that moves gives a picture for almost every slot.");
    set("ableset", "moving");
    wait("a moving page", || wall.get("ableset").drawn > 30);
    wall.start_again("ableset");
    sleep(Duration::from_secs(3));
    let moving = wall.get("ableset");
    println!("{} pictures in 3 s, {:?}", moving.drawn, moving.gap);
    assert!((60..=92).contains(&moving.drawn), "{}", moving.drawn);
    let grid = Grid::new(30.try_into().unwrap());
    let slot = grid.slot_at(moving.grid_ns as u64 / 100 + 1);
    assert_eq!(grid.start_ns(slot), moving.grid_ns);
    assert!(grid.slot_at(Ticks::now()).0 - slot.0 < 15);

    println!("A page drawn larger.");
    strih.set_address("ableset", &format!("{at}/box"), Some(360));
    wait("a large box", || {
        let page = wall.get("ableset");
        page.size.is_some_and(|size| size.width > SIZE.width)
            && [page.at(0, 0), page.at(359, 179)] == [BLUE; 2]
            && [page.at(361, 100), page.at(100, 181)] == [CLEAR; 2]
    });

    println!("A page that is longer than the picture has no scroll bar.");
    strih.set_address("camera-info", &format!("{at}/long"), None);
    shows("camera-info", BLUE);
    assert_eq!(wall.get("camera-info").at(SIZE.width - 5, 100), BLUE);

    println!("Loaded again without a gap, and without the time in which it has nothing.");
    set("presenter", "again");
    shows("presenter", RED);
    wall.start_again("presenter");
    reload("presenter");
    shows("presenter", BLUE);
    let again = wall.get("presenter");
    assert_eq!(again.seen, [RED, BLUE]);
    assert!(again.gap < Duration::from_millis(700), "{:?}", again.gap);
    assert_eq!(web.asked("again").load(Ordering::Relaxed), 2);

    println!(
        "Loaded again means asked again, also when the page and its script look long unchanged."
    );
    set("bible", "old");
    shows("bible", RED);
    reload("bible");
    shows("bible", BLUE);
    for page in ["old", "old-script"] {
        assert_eq!(web.asked(page).load(Ordering::Relaxed), 2, "{page}");
    }

    println!("What a page takes from another server.");
    let other = web.serve("127.0.0.1:0");
    set("bible", "half");
    shows("bible", [0, 0, 128, 128]);
    set("bible", &format!("elsewhere?{other}"));
    shows("bible", BLUE);

    println!("A page that only leads to another one is not shown before that one.");
    set("bible", "leads");
    shows("bible", GREEN);
    wall.start_again("bible");
    reload("bible");
    shows("bible", BLUE);
    assert_eq!(wall.get("bible").seen, [GREEN, BLUE]);

    println!("The error page of a server and the one of Chromium are never shown.");
    set("camera-info", "broken");
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let later = closed.local_addr().unwrap().to_string();
    drop(closed);
    strih.set_address("moderatori-page", &format!("http://{later}/late"), None);
    shows("camera-info", GREEN);
    assert!(!wall.get("camera-info").seen.contains(&WHITE));
    assert_eq!(web.asked("broken").load(Ordering::Relaxed), 3);
    assert_eq!(wall.get("moderatori-page").drawn, 0);
    web.serve(&later);
    shows("moderatori-page", BLUE);
    assert!(!wall.get("moderatori-page").seen.contains(&WHITE));

    println!("A page whose server was away is loaded again, and the others are not.");
    set("bible", "half");
    shows("bible", [0, 0, 128, 128]);
    let others = web.asked("half").load(Ordering::Relaxed);
    let (leave, left) = tokio::sync::oneshot::channel::<()>();
    let away = web.serve_while("127.0.0.1:0", async { drop(left.await) });
    strih.set_address("presenter", &format!("{away}/forgets"), None);
    shows("presenter", RED);
    wall.start_again("presenter");
    drop(leave);
    // It is tried every 5 s, and only the second time counts.
    sleep(Duration::from_secs(12));
    assert_eq!(wall.get("presenter").seen, [RED], "it stays meanwhile");
    web.serve(away.strip_prefix("http://").unwrap());
    shows("presenter", BLUE);
    assert_eq!(wall.get("presenter").seen, [RED, BLUE]);
    assert_eq!(web.asked("half").load(Ordering::Relaxed), others);

    println!("A page that cannot be loaded again stays.");
    set("moderatori-page", "sturdy");
    let asked = web.asked("sturdy");
    wait("the sturdy page", || asked.load(Ordering::Relaxed) == 1);
    sleep(Duration::from_secs(2));
    wall.start_again("moderatori-page");
    reload("moderatori-page");
    wait("a second attempt", || asked.load(Ordering::Relaxed) == 3);
    let sturdy = wall.get("moderatori-page");
    assert_eq!(sturdy.seen, [BLUE]);
    assert!(sturdy.gap < Duration::from_millis(500), "{:?}", sturdy.gap);

    println!("Pictures that cannot be passed on for a while.");
    let refused = Duration::from_secs(1);
    let mut pages = wall.0.lock().unwrap();
    let page = pages.get_mut(&"moderatori-page".into()).unwrap();
    page.refused_until = Some(Instant::now() + refused);
    drop(pages);
    wall.start_again("moderatori-page");
    let back = wait("the next one", || wall.get("moderatori-page").drawn > 0);
    assert!(back > refused / 2, "{back:?}");

    println!("Windows that wait for an answer, and pages that never end.");
    set("bible", "half");
    shows("bible", [0, 0, 128, 128]);
    set("bible", "talks");
    shows("bible", BLUE);
    set("bible", "half");
    shows("bible", [0, 0, 128, 128]);
    set("bible", "endless");
    shows("bible", BLUE);

    println!("What a page stores is there when it is loaded again.");
    set("presenter", "keeps");
    shows("presenter", GREEN);
    reload("presenter");
    shows("presenter", BLUE);

    println!("Pages whose processes are killed come back.");
    wall.start_again("bible");
    wall.start_again("camera-info");
    // The server refuses the fifth one, so that one is asked for again and again anyway.
    let shown = ["endless", "broken", "box", "keeps"].map(|page| web.asked(page));
    let asked = || shown.each_ref().map(|page| page.load(Ordering::Relaxed));
    let before = asked();
    for id in renderers() {
        let mut kill = std::process::Command::new("kill");
        let killed = kill.args(["-9", &id.to_string()]).status().unwrap();
        assert!(killed.success());
    }
    sleep(Duration::from_millis(200));
    for source in ["bible", "camera-info", "ableset", "presenter"] {
        wall.start_again(source);
        wait(source, || wall.get(source).drawn > 3);
    }
    wait("each page to be asked for again", || {
        asked()
            .iter()
            .zip(before)
            .all(|(now, before)| *now > before)
    });

    println!("A page that hangs is loaded again, and its process does not stay.");
    set("ableset", "hangs");
    shows("ableset", RED);
    sleep(Duration::from_secs(2));
    let mut hanging = renderers();
    // It runs all the time, and the others only now and then.
    wait("one that hangs", || {
        hanging.retain(|&id| is_running(id));
        assert!(!hanging.is_empty(), "none of them hangs");
        hanging.len() == 1
    });
    shows("ableset", BLUE);
    wait("the end of the one that hangs", || {
        !renderers().contains(&hanging[0])
    });

    for source in ["ableset", "camera-info", "presenter", "moderatori-page"] {
        strih.set_address(source, "", None);
    }
    wait("only the Bible", || wall.get("presenter").drawn == 0);
    shows("bible", BLUE);
}

fn main() -> ExitCode {
    if let Some(code) = chromium::helper() {
        return code;
    }
    tracing_subscriber::fmt().with_ansi(false).init();
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    std::fs::create_dir(&store).unwrap();
    // The last start had nothing from the card, so this one draws on the processor.
    std::fs::write(store.join("card-in-doubt"), "").unwrap();
    // What Chromium counted in an earlier start: 4 MB each time, and it leaves them there for ever.
    let counted = store.join("BrowserMetrics");
    std::fs::create_dir(&counted).unwrap();
    let left_over = counted.join("BrowserMetrics-6B2BEEAA-371952.pma");
    std::fs::write(&left_over, "").unwrap();
    let strih = Strih::start("127.0.0.1:0");
    // They are where the program is, and the tests are somewhere deeper.
    let own = std::env::current_exe().unwrap();
    let files = (own.ancestors()).find(|place| place.join("icudtl.dat").exists());
    let setup = Setup {
        vswitcher: strih.address.clone(),
        store,
        files: Some(files.expect("the files of Chromium").into()),
        on_processor: false,
        size: SIZE,
    };
    let wall = Kept::default();
    let kept = wall.clone();
    thread::spawn(move || {
        let test = || {
            pages_do_what_vswitcher_wants(&strih, &kept);
            assert!(!left_over.exists(), "every start takes more of the disk");
        };
        let test = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test));
        drop(dir);
        println!(
            "{}",
            if test.is_ok() {
                "All of it works."
            } else {
                "It failed."
            }
        );
        std::process::exit(i32::from(test.is_err()));
    });
    let Err(why) = chromium::run(&setup, wall);
    println!("{why:#}");
    std::process::exit(1)
}
