//! The library through which NDI goes out. CI has neither of the two, so a stand-in for each writes down what the real
//! program gives it.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use crate::ndi::turn;
use crate::vswitcher::{LIMIT, Vswitcher};

/// Both libraries in one folder. They add to the file `sent` there, each with its name first. A file beside them
/// changes nstack: with `picture` or `sound` the first one ends the process, with `stuck` a picture does not come back,
/// with `closed` it is not opened to the end, with `later` it ends the process a second after that, and with `none` it makes no sender. With `away` nobody takes what goes
/// out.
fn libraries() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let mut code = String::from(
        r#"
        #include <pthread.h>
        #include <signal.h>
        #include <stdint.h>
        #include <stdio.h>
        #include <string.h>
        #include <unistd.h>
        #define IS(name) (OURS && access(HERE "/" name, F_OK) == 0)
        #define SAY(...) do { \
            FILE *to = fopen(HERE "/sent", "a"); \
            fprintf(to, OURS ? "nstack " : "closed "); \
            fprintf(to, __VA_ARGS__); \
            fclose(to); \
        } while (0)
        typedef struct { const char *name; } settings;
        typedef struct {
            int width, height; uint32_t fourcc; int rate_n, rate_d; float aspect; int format;
            int64_t timecode; uint8_t *data; int stride;
        } picture;
        typedef struct { int rate, channels, samples; int64_t timecode; } sound;
        void *NDIlib_send_create(settings *s) { return IS("none") ? 0 : strdup(s->name); }
        static void *end(void *nothing) {
            sleep(1);
            kill(getpid(), SIGKILL);
            return 0;
        }
        long NDIlib_find_create_v2(void *settings) {
            pthread_t thread;
            if (IS("later")) pthread_create(&thread, 0, end, 0);
            while (IS("closed")) usleep(5000);
            return 1;
        }
        int NDIlib_send_get_no_connections(void *s, uint32_t ms) { return !IS("away"); }
        void NDIlib_send_destroy(char *name) { SAY("end %s\n", name); }
        void NDIlib_send_send_video_v2(char *name, picture *p) {
            if (IS("picture")) kill(getpid(), SIGKILL);
            while (IS("stuck")) usleep(5000);
            SAY("picture %s %dx%d %d %.4s %d/%d %ld\n", name, p->width, p->height, p->stride, (char *)&p->fourcc,
                p->rate_n, p->rate_d, (long)p->timecode);
        }
        void NDIlib_send_send_audio_v3(char *name, sound *s) {
            if (IS("sound")) kill(getpid(), SIGKILL);
            SAY("sound %s %d %d %d %ld\n", name, s->rate, s->channels, s->samples, (long)s->timecode);
        }
        "#,
    );
    for name in [
        "initialize",
        "destroy",
        "send_send_video_async_v2",
        "find_destroy",
        "find_wait_for_sources",
        "find_get_current_sources",
        "recv_create_v3",
        "recv_destroy",
        "recv_capture_v3",
        "recv_free_video_v2",
        "recv_free_audio_v3",
        "recv_send_metadata",
        "recv_get_performance",
    ] {
        code += &format!("long NDIlib_{name}(void) {{ return 1; }}\n");
    }
    let source = folder.path().join("both.c");
    fs::write(&source, code).unwrap();
    for (file, ours) in [("libnstack.so", 1), ("libndi.so.6", 0)] {
        let made = Command::new("cc")
            // Once loaded it stays until the end of the process, as nstack does.
            .args(["-w", "-shared", "-fPIC", "-Wl,-z,nodelete"])
            .arg(format!("-DOURS={ours}"))
            .arg(format!("-DHERE=\"{}\"", folder.path().display()))
            .arg("-o")
            .args([&folder.path().join(file), &source])
            .status();
        assert!(made.expect("cc, which cargo needs too").success());
    }
    folder
}

/// The program with some outputs on. As on a new box, nothing is there yet where it keeps things.
struct Process {
    child: Child,
    folder: PathBuf,
    vswitcher: Vswitcher,
}

impl Process {
    /// `wanted` is the line in the settings of the box.
    fn start(folder: &Path, wanted: &str) -> Self {
        Self::start_with(folder, wanted, &["program"])
    }

    fn start_with(folder: &Path, wanted: &str, outputs: &[&str]) -> Self {
        let vswitcher = Vswitcher::start();
        for output in outputs {
            turn(&vswitcher, output, true);
        }
        let _ = fs::remove_file(folder.join("sent"));
        let child = Command::new(env!("CARGO_BIN_EXE_vswitcher-media"))
            .arg(folder.join("recordings"))
            .args(["--vswitcher", &vswitcher.address.to_string()])
            .args(["--card", "no such card"])
            .env("NSTACK_DIR", folder)
            .env("NDI_RUNTIME_DIR_V6", folder)
            .env("VSWITCHER_NDI", wanted)
            .env("VSWITCHER_MEMORY", folder.join("state/recorded.json"))
            .stdout(File::create(folder.join("log")).unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            folder: folder.to_owned(),
            vswitcher,
        }
    }

    fn log(&self) -> String {
        fs::read_to_string(self.folder.join("log")).unwrap()
    }

    /// Waits until this library got something of a kind, and gives the words after the name of the output.
    fn sends(&self, library: &str, what: &str) -> Vec<String> {
        let line = format!("{library} {what} 2ME PGM ");
        let end = Instant::now() + LIMIT;
        loop {
            let sent = fs::read_to_string(self.folder.join("sent")).unwrap_or_default();
            let whole = sent.split_inclusive('\n').filter(|it| it.ends_with('\n'));
            if let Some(words) = whole.filter_map(|it| it.strip_prefix(&line)).next() {
                return words.split_whitespace().map(str::to_owned).collect();
            }
            assert!(Instant::now() < end, "no {line}: {}", self.log());
            sleep(Duration::from_millis(10));
        }
    }

    fn stopped(mut self) -> ExitStatus {
        let id = self.child.id().to_string();
        assert!(Command::new("kill").arg(id).status().unwrap().success());
        self.ended()
    }

    fn ended(&mut self) -> ExitStatus {
        let end = Instant::now() + LIMIT;
        loop {
            if let Some(ended) = self.child.try_wait().unwrap() {
                return ended;
            }
            assert!(Instant::now() < end, "it does not end: {}", self.log());
            sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn mark(folder: &Path) -> PathBuf {
    folder.join("state/ndi-output-library")
}

fn until(what: &str, is_so: impl Fn() -> bool) {
    let end = Instant::now() + LIMIT;
    while !is_so() {
        assert!(Instant::now() < end, "{what}");
        sleep(Duration::from_millis(10));
    }
}

/// An output looks every two seconds whether the trial is over.
fn until_it_is_trusted(folder: &Path) {
    until("the mark goes", || !mark(folder).exists());
}

/// The seconds since a time as NDI counts it.
fn ago(stamp: &str) -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    (now.as_nanos() as i64 / 100 - stamp.parse::<i64>().unwrap()) as f64 / 1e7
}

fn is_now(stamp: &str) -> bool {
    (-1.0..60.0).contains(&ago(stamp))
}

#[test]
fn pictures_and_sound_go_out_through_the_library_that_was_chosen() {
    let folder = libraries();
    let there = folder.path();
    for (wanted, library, other) in [
        ("nstack", "nstack", "closed"),
        ("", "closed", "nstack"),
        ("sdk", "closed", "nstack"),
    ] {
        let process = Process::start(there, wanted);
        // Nothing comes from the engine here, so it is black.
        let picture = process.sends(library, "picture");
        assert_eq!(picture[..4], ["1920x1080", "3840", "UYVY", "30/1"]);
        assert!(is_now(&picture[4]), "{picture:?}");
        let sound = process.sends(library, "sound");
        assert_eq!(sound[..3], ["48000", "2", "1600"]);
        assert!(is_now(&sound[3]), "{sound:?}");
        assert_eq!(mark(there).exists(), library == "nstack", "it is on trial");

        assert!(process.stopped().success());
        assert!(!mark(there).exists(), "a stop is not its fault");
        let sent = fs::read_to_string(there.join("sent")).unwrap();
        assert!(sent.ends_with(&format!("{library} end 2ME PGM\n")));
        assert!(!sent.contains(other), "{wanted}");
    }
}

#[test]
fn a_library_that_ends_the_program_is_left_alone_until_the_other_was_chosen() {
    let folder = libraries();
    let there = folder.path();
    fs::write(there.join("picture"), "").unwrap();
    assert!(!Process::start(there, "nstack").ended().success());
    assert!(mark(there).exists());

    let next = Process::start(there, "nstack");
    next.sends("closed", "picture");
    let said = next.log();
    let why = "nstack cannot be used: its last start ended the program";
    assert_eq!(said.matches(why).count(), 1, "{said}");
    assert!(next.stopped().success());
    assert!(mark(there).exists(), "nobody chose anything else");

    let closed = Process::start(there, "");
    closed.sends("closed", "picture");
    assert!(!mark(there).exists());
}

/// Nobody may take what goes out for hours.
#[test]
fn a_library_that_ends_the_program_at_its_first_receiver_is_found_out_too() {
    let folder = libraries();
    let there = folder.path();
    for (output, breaks) in [("program", "sound"), ("multiview", "picture")] {
        fs::write(there.join("away"), "").unwrap();
        let mut process = Process::start_with(there, "nstack", &[output]);
        until("it comes into the network", || {
            process.log().contains("is in the network over NDI")
        });
        until_it_is_trusted(there);
        fs::write(there.join(breaks), "").unwrap();
        fs::remove_file(there.join("away")).unwrap();
        assert!(!process.ended().success());
        assert!(mark(there).exists(), "{breaks}");
        fs::remove_file(mark(there)).unwrap();
        fs::remove_file(there.join(breaks)).unwrap();
    }
}

#[test]
fn a_library_that_works_is_not_blamed_for_what_comes_later() {
    let folder = libraries();
    let there = folder.path();
    let mut process = Process::start(there, "nstack");
    let picture = process.sends("nstack", "picture");
    until_it_is_trusted(there);
    assert!(ago(&picture[4]) >= 3.0, "it was on trial for too short");
    process.child.kill().unwrap();
    process.ended();
    assert!(!mark(there).exists());
}

#[test]
fn the_closed_library_takes_the_place_of_one_that_is_of_no_use() {
    let folder = libraries();
    let there = folder.path();
    fs::write(there.join("none"), "").unwrap();
    let process = Process::start(there, "nstack");
    process.sends("closed", "picture");
    let said = process.log();
    assert!(said.contains("NDI goes out through nstack"), "{said}");
    let why = "nstack makes no output, and the closed library takes its place: Failed to create";
    assert!(said.contains(why), "{said}");
    until_it_is_trusted(there);
    assert!(process.stopped().success());

    fs::remove_file(there.join("libnstack.so")).unwrap();
    let process = Process::start(there, "nstack");
    process.sends("closed", "picture");
    let said = process.log();
    assert!(said.contains("NDI goes out through the NDI SDK"), "{said}");
    assert!(said.contains("nstack was not found"), "{said}");
    assert!(process.stopped().success());
    assert!(!mark(there).exists());
}

/// Each library gives out the ports by itself, so two of them at once would mix those up.
#[test]
fn one_output_that_fails_does_not_bring_the_other_library() {
    let folder = libraries();
    let there = folder.path();
    let process = Process::start(there, "nstack");
    process.sends("nstack", "picture");
    fs::write(there.join("none"), "").unwrap();
    turn(&process.vswitcher, "crew", true);
    let failed = "interkom does not go out over NDI: Failed to create NDI sender";
    until("it fails", || process.log().contains(failed));
    fs::remove_file(there.join("none")).unwrap();
    until("it comes", || {
        process
            .log()
            .contains("interkom is in the network over NDI")
    });
    let sent = fs::read_to_string(there.join("sent")).unwrap();
    assert!(!sent.contains("closed"), "{sent}");
}

/// It has threads of its own from the start, and nobody has to want an output.
#[test]
fn a_library_that_ends_the_program_without_any_output_is_found_out_too() {
    let folder = libraries();
    let there = folder.path();
    fs::write(there.join("later"), "").unwrap();
    let mut process = Process::start_with(there, "nstack", &[]);
    assert!(!process.ended().success());
    assert!(mark(there).exists());
}

/// The recordings go on, and nobody has to wait for the output. The next start leaves the library alone.
#[test]
fn a_library_that_does_not_come_back_stays_on_trial() {
    let folder = libraries();
    let there = folder.path();
    fs::write(there.join("stuck"), "").unwrap();
    let mut process = Process::start(there, "nstack");
    // The sound goes past it.
    process.sends("nstack", "sound");
    until("it is told", || {
        process.log().contains("2ME PGM stands still")
    });
    assert!(mark(there).exists(), "every other trial is over by then");
    assert!(process.child.try_wait().unwrap().is_none(), "it goes on");
}

/// Else a typing error in the settings of the box would put it aside.
#[test]
fn a_start_that_fails_for_another_reason_is_not_its_fault() {
    let folder = libraries();
    let there = folder.path();
    let failed = Command::new(env!("CARGO_BIN_EXE_vswitcher-media"))
        .arg(there.join("recordings"))
        .args(["--dante", "not a name", "--dante-interface", "lo"])
        .arg("--dante-state")
        .arg(there.join("dante.json"))
        .env("NSTACK_DIR", there)
        .env("VSWITCHER_NDI", "nstack")
        .env("VSWITCHER_MEMORY", there.join("state/recorded.json"))
        .output()
        .unwrap();
    let said = String::from_utf8(failed.stdout).unwrap();
    assert!(said.contains("NDI goes out through nstack"), "{said}");
    let why = String::from_utf8(failed.stderr).unwrap();
    assert_eq!(failed.status.code(), Some(1), "{why}");
    assert!(!mark(there).exists(), "{why}");
}

/// What it waits for may never come, and OBS may wait for the end.
#[test]
fn a_stop_while_the_library_is_opened_is_not_its_fault() {
    let folder = libraries();
    let there = folder.path();
    fs::write(there.join("closed"), "").unwrap();
    let process = Process::start(there, "nstack");
    until("it is opened", || mark(there).exists());
    let asked = Instant::now();
    assert!(process.stopped().success());
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert!(!mark(there).exists());
}

#[test]
fn our_own_library_needs_a_place_for_its_mark() {
    let said = |ndi: &str| {
        let mut program = Command::new(env!("CARGO_BIN_EXE_vswitcher-media"));
        let program = program.arg("rec").env_remove("VSWITCHER_MEMORY");
        let output = program.args(["--ndi", ndi]).output().unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(said("nstack").contains("--memory"));
    assert!(said("ours").contains("not sdk or nstack"));
}
