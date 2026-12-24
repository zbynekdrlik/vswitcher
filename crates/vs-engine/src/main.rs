use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, anyhow};
use av_ndi::library::NdiLibrary;
use av_ndi::start_mark;
use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::{BppMode, LinkConfig, SenderOptions};
use clap::Parser;
use nix::unistd::{Gid, Group};
use sd_notify::NotifyState;
use signal_hook::low_level;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use vs_api::{Show, SourceId};
use vs_engine::{Config, Engine, Library, Origin, Sharing};
use vs_gpu::{Choice, Size};

/// vswitcher: takes the cameras, mixes them and sends the program.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The unix socket where `vswitcher-server` finds it.
    #[arg(long)]
    link: PathBuf,
    /// The name of this box.
    #[arg(long = "box")]
    box_name: String,
    /// The file for settings and layouts. Without it they are gone after a stop.
    #[arg(long)]
    store: Option<PathBuf>,
    /// What takes NDI: `sdk`, the closed library, or `nstack`, our own. When that one cannot be used, the closed one
    /// takes its place. A file beside the store says that it ended the last start, and then it is left alone
    /// until a start with `sdk`.
    #[arg(
        long,
        env = "VSWITCHER_NDI",
        default_value = "sdk",
        value_parser = library,
        requires_if("nstack", "store")
    )]
    ndi: NdiLibrary,
    /// A camera and the address where its JPEG XS comes, as `cam1=0.0.0.0:7001`, or the name of its NDI source
    /// or a part of it, as `cam1=ndi:CAM1`. Once for each.
    #[arg(long = "camera", required = true)]
    cameras: Vec<CameraAt>,
    /// A connector for a screen and what it shows at the first start, as `HDMI-1=program` or
    /// `HDMI-1=multiview`; after that it is what was chosen last. Once for each. `vswitcher-output` shows it
    /// there.
    #[arg(long = "output")]
    outputs: Vec<OutputOf>,
    /// How long a camera's picture waits for datagrams that are sent again, in ms.
    #[arg(long, default_value_t = 27, value_parser = clap::value_parser!(u32).range(..=1000))]
    hold_ms: u32,
    /// How long after the cameras captured it a slot is mixed, in ms. With seven cameras on strih-snv the
    /// last picture was decoded after 72 ms (22.12.2026).
    #[arg(long, default_value_t = 80)]
    delay_ms: u64,
    /// Where the program goes, as `host:port`.
    #[arg(long)]
    program: String,
    /// The number of the program's stream.
    #[arg(long, default_value_t = 100)]
    program_id: u8,
    /// How long the one who takes the program waits for datagrams that are sent again, in ms.
    #[arg(long, default_value_t = 800)]
    program_hold_ms: u32,
    /// How many slots the program waits before it goes there. The one who takes it delays its sound to match,
    /// and this is for one that is set for a strih with a longer way. Screens, NDI and recordings do not wait.
    #[arg(
        long,
        env = "VSWITCHER_PROGRAM_WAITS",
        default_value_t = 0,
        value_parser = slots
    )]
    program_waits: u8,
    /// The directory in which other programs on this computer find the views and the pictures to record.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
    /// A group whose users may take them too. Without it only the user of this program may.
    #[arg(long, value_parser = group)]
    share_group: Option<Gid>,
    /// Where dsync says whether the clock of this computer goes with the one that all cameras go by.
    #[arg(long, default_value = "http://127.0.0.1:8898/status")]
    clock: String,
    /// A part of the graphics card's name, or `software` for the Vulkan on the processor. Without it
    /// the best card.
    #[arg(long)]
    card: Option<String>,
    /// How long a slot waits for the card before the processor makes it, in ms.
    #[arg(long, default_value_t = 10)]
    patience_ms: u64,
}

#[derive(Clone, Debug)]
struct CameraAt {
    id: SourceId,
    from: Way,
}

#[derive(Clone, Debug)]
enum Way {
    Port(SocketAddr),
    Ndi(String),
}

impl FromStr for CameraAt {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (id, from) = text.split_once('=').ok_or("there is no `=`")?;
        let from = match from.strip_prefix("ndi:") {
            Some("") => return Err("the NDI source has no name".into()),
            Some(source) => Way::Ndi(source.into()),
            None => Way::Port(from.parse().map_err(|e| format!("{from}: {e}"))?),
        };
        Ok(Self {
            id: id.into(),
            from,
        })
    }
}

#[derive(Clone, Debug)]
struct OutputOf {
    connector: String,
    show: Show,
}

impl FromStr for OutputOf {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (connector, show) = text.split_once('=').ok_or("there is no `=`")?;
        let show = match show {
            "program" => Show::Program,
            "multiview" => Show::Multiview,
            other => return Err(format!("{other}: not program or multiview")),
        };
        Ok(Self {
            connector: connector.into(),
            show,
        })
    }
}

/// At most a second. Nothing at all is none, because a line in the settings of the box can be emptied.
fn slots(text: &str) -> Result<u8, String> {
    match text.parse() {
        _ if text.is_empty() => Ok(0),
        Ok(slots @ 0..=30) => Ok(slots),
        _ => Err("not a number from 0 to 30".into()),
    }
}

/// Nothing at all is the closed one, as with [`slots`].
fn library(text: &str) -> Result<NdiLibrary, String> {
    match text {
        "" | "sdk" => Ok(NdiLibrary::Sdk),
        "nstack" => Ok(NdiLibrary::Nstack),
        _ => Err("not sdk or nstack".into()),
    }
}

/// The number of a group by its name.
fn group(name: &str) -> Result<Gid, String> {
    match Group::from_name(name) {
        Ok(Some(group)) => Ok(group.gid),
        Ok(None) => Err("there is no such group on this computer".into()),
        Err(e) => Err(e.to_string()),
    }
}

impl Args {
    /// Opens the library of NDI.
    fn library(&self) -> Library {
        let store = self.store.clone().unwrap_or_default();
        vs_engine::library(self.ndi, store.with_file_name("ndi-library-starts"))
    }

    fn config(self, library: Library) -> Config {
        let mut setup = vs_desk::strih(&self.box_name, env!("CARGO_PKG_VERSION"));
        let outputs = self.outputs.into_iter();
        setup.outputs = outputs
            .map(|output| (output.connector, output.show))
            .collect();
        let size = Size::FULL_HD;
        let hold_ms = self.hold_ms;
        let origin = |camera: CameraAt| {
            let origin = match camera.from {
                Way::Port(listen) => Origin::JpegXs(ReceiverConfig {
                    hold_ms,
                    ..ReceiverConfig::new(listen)
                }),
                Way::Ndi(source) => Origin::Ndi(source, library),
            };
            (camera.id, origin)
        };
        Config {
            setup,
            cameras: self.cameras.into_iter().map(origin).collect(),
            size,
            card: match self.card {
                None => Choice::Best,
                Some(name) if name == "software" => Choice::Software,
                Some(name) => Choice::Named(name),
            },
            patience: Duration::from_millis(self.patience_ms),
            delay: Duration::from_millis(self.delay_ms),
            program: LinkConfig {
                target: self.program,
                camera_id: self.program_id,
                // The cores of this process.
                cores: Vec::new(),
                // As the OBS of strih-snv sends it (22.12.2026).
                opts: SenderOptions::new(BppMode::Auto { min: 4, max: 8 }, None)
                    .with_resend(self.program_hold_ms, 512)
                    .with_picture(size.width, size.height)
                    .with_send_slice_us(300)
                    .with_send_nice(-5),
                egress_mark: false,
            },
            program_waits: self.program_waits.into(),
            store: self.store,
            feeds: vs_engine::feeds(Some(self.share.clone()), library),
            sharing: Some(Sharing {
                base: self.share,
                group: self.share_group.map(Gid::as_raw),
            }),
            clock: self.clock,
            report: Duration::from_secs(10),
        }
    }
}

/// systemd ends it after five, and calls that a failure.
const ENDS_WITHIN: Duration = Duration::from_secs(4);

/// The process ends now, and with `code` also when a part of it does not. The limit is a thread, because it has to
/// outlive `main`: a library can hold up the very end too.
fn ends_in_time(code: i32) {
    thread::spawn(move || {
        thread::sleep(ENDS_WITHIN);
        warn!("a part of the engine does not end, so the process ends without it");
        // The log is written beside this.
        thread::sleep(Duration::from_millis(100));
        low_level::exit(code);
    });
}

#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    // `av_ndi` tells of each search, and a source that is off is searched for all the time.
    let usual = || EnvFilter::new("info,av_ndi=warn");
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| usual());
    // A log that nobody reads must not hold up the program: lines are lost instead.
    let (log, _writes_the_rest_at_the_end) = tracing_appender::non_blocking(std::io::stdout());
    tracing_subscriber::fmt()
        .with_writer(log)
        .log_internal_errors(false)
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    let socket = vs_link::bind(&args.link).context("the server cannot be let in")?;
    let path = args.link.clone();
    // Before the library of NDI is opened: what is on trial when somebody stops this process is not to blame.
    let mut asked = signal(SignalKind::terminate())?;
    let mut by_hand = signal(SignalKind::interrupt())?;
    let (stop, stopped) = oneshot::channel();
    let runs = Arc::new(AtomicBool::new(false));
    let started = runs.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = asked.recv() => {}
            _ = by_hand.recv() => {}
        }
        start_mark::take_back();
        if !started.load(Ordering::SeqCst) {
            // Nothing is there yet that has to end in order, and what it waits for may never come.
            low_level::exit(0);
        }
        let _ = stop.send(());
    });
    let library = args.library();
    let engine = Engine::start(args.config(library))
        .inspect_err(|_| {
            // What ends the process from here on is not the fault of a library that is on trial.
            start_mark::take_back();
            ends_in_time(1);
        })
        .context("the engine does not start")?;
    runs.store(true, Ordering::SeqCst);
    info!("the server finds it at {}", path.display());
    let _ = sd_notify::notify(&[NotifyState::Ready]);
    let ended = tokio::select! {
        // Whoever started this process starts it again.
        () = vs_link::serve(socket, engine.link.clone()) => Err(anyhow!("the thread that makes the program ended")),
        _ = stopped => Ok(()),
    };
    start_mark::take_back();
    info!("stopping");
    ends_in_time(i32::from(ended.is_err()));
    ended
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(more: &[&str]) -> Config {
        let args = args(more).unwrap();
        let library = args.library();
        args.config(library)
    }

    fn args(more: &[&str]) -> Result<Args, clap::Error> {
        let needed = [
            "vswitcher-engine",
            "--link=/nowhere/engine.sock",
            "--box=test",
            "--camera=cam1=0.0.0.0:7001",
            "--camera=cam5=127.0.0.1:7000",
            "--camera=cam6=ndi:CAM 6 (camera=1)",
            "--program=stream:7100",
        ];
        Args::try_parse_from(needed.iter().chain(more))
    }

    #[test]
    fn a_strih_needs_only_its_cameras_and_the_target() {
        let config = config(&[]);
        let cameras: Vec<_> = config.cameras.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(cameras, ["cam1", "cam5", "cam6"]);
        let Origin::JpegXs(receiver) = &config.cameras[1].1 else {
            panic!("it is no NDI");
        };
        assert_eq!(receiver.listen, "127.0.0.1:7000".parse().unwrap());
        assert_eq!(receiver.hold_ms, 27);
        let is_named = |source: &str| source == "CAM 6 (camera=1)";
        assert!(matches!(&config.cameras[2].1, Origin::Ndi(source, _) if is_named(source)));
        for wrong in ["cam1", "cam1=7001", "cam1=ndi:"] {
            assert!(CameraAt::from_str(wrong).is_err(), "{wrong}");
        }
        assert!(matches!(config.card, Choice::Best));
        assert!(config.setup.outputs.is_empty());
        assert_eq!(config.patience, Duration::from_millis(10));
        assert_eq!(config.delay, Duration::from_millis(80));
        assert_eq!(config.program_waits, 0);
        let program = config.program;
        assert_eq!(
            (program.target.as_str(), program.camera_id),
            ("stream:7100", 100)
        );
        // The program is sent as OBS sends it today.
        let options = program.opts;
        assert_eq!(options.bpp, BppMode::Auto { min: 4, max: 8 });
        // 800 ms are 24 pictures.
        assert!(options.resend_frames > 24, "{}", options.resend_frames);
        assert_eq!(options.resend_cap, 512);
        assert_eq!((options.send_nice, options.send_slice_us), (-5, 300));
    }

    #[test]
    fn an_output_has_its_connector_and_what_it_shows() {
        let config = config(&["--output=HDMI-0=multiview", "--output=HDMI-1=program"]);
        let wanted = [("HDMI-0", Show::Multiview), ("HDMI-1", Show::Program)];
        let wanted = wanted.map(|(connector, show)| (connector.to_string(), show));
        assert_eq!(config.setup.outputs, wanted.into());
        for wrong in ["HDMI-1", "HDMI-1=clock"] {
            assert!(OutputOf::from_str(wrong).is_err());
        }
    }

    #[test]
    fn the_program_can_wait_before_it_goes_out() {
        let waits = |given: &str| config(&[&format!("--program-waits={given}")]).program_waits;
        assert_eq!([waits("0"), waits("2"), waits("30")], [0, 2, 30]);
        // The line in the settings of the box was emptied.
        assert_eq!(waits(""), 0);
        for wrong in ["31", "-1", "two"] {
            let given = format!("--program-waits={wrong}");
            assert!(args(&[&given]).is_err(), "{wrong}");
        }
    }

    #[test]
    fn our_own_library_for_ndi_needs_a_place_for_its_mark() {
        let ndi = |more: &[&str]| args(more).unwrap().ndi;
        assert_eq!(ndi(&[]), NdiLibrary::Sdk);
        // The line in the settings of the box was emptied.
        assert_eq!(ndi(&["--ndi="]), NdiLibrary::Sdk);
        assert_eq!(ndi(&["--ndi=sdk"]), NdiLibrary::Sdk);
        let with = ["--ndi=nstack", "--store=/nowhere/vswitcher.json"];
        assert_eq!(ndi(&with), NdiLibrary::Nstack);
        for wrong in ["--ndi=nstack", "--ndi=ours"] {
            assert!(args(&[wrong]).is_err(), "{wrong}");
        }
    }

    /// The settings of a box stay when an older version comes back, and that one stops at an option it does not know.
    #[test]
    fn an_older_version_overlooks_what_a_box_says_about_these() {
        let command = <Args as clap::CommandFactory>::command();
        let line = |id: &str| {
            let argument = command.get_arguments().find(|it| it.get_id() == id);
            argument.unwrap().get_env().unwrap().to_owned()
        };
        assert_eq!(line("program_waits"), "VSWITCHER_PROGRAM_WAITS");
        assert_eq!(line("ndi"), "VSWITCHER_NDI");
    }

    #[test]
    fn a_group_may_take_the_pictures_too() {
        let group = |more: &[&str]| config(more).sharing.unwrap().group;
        assert_eq!(group(&[]), None);
        assert_eq!(group(&["--share-group=root"]), Some(0));
        assert!(super::group("nobody-has-this-one").is_err());
    }

    #[test]
    fn the_card_can_be_chosen() {
        let card = |name| config(&["--card", name]).card;
        assert!(matches!(card("software"), Choice::Software));
        assert!(matches!(card("RTX"), Choice::Named(name) if name == "RTX"));
    }
}
