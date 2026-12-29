//! Which library NDI goes out through, and that no stop of ours is put down to it. How it is tried is tested in
//! `ndi-output` of vstack. CI has neither of the two, so a stand-in for each writes down what the real program gives it.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use crate::ndi::turn;
use crate::vswitcher::{LIMIT, Vswitcher};

/// Both libraries in one folder. They add to the file `sent` there, each with its name first. With a file `closed`
/// beside them nstack is not opened to the end.
fn libraries() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let mut code = String::from(
        r#"
        #include <stdint.h>
        #include <stdio.h>
        #include <string.h>
        #include <unistd.h>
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
        void *NDIlib_send_create(settings *s) { return strdup(s->name); }
        long NDIlib_find_create_v2(void *settings) {
            while (OURS && access(HERE "/closed", F_OK) == 0) usleep(5000);
            return 1;
        }
        int NDIlib_send_get_no_connections(void *s, uint32_t ms) { return 1; }
        void NDIlib_send_destroy(char *name) { SAY("end %s\n", name); }
        void NDIlib_send_send_video_v2(char *name, picture *p) {
            SAY("picture %s %dx%d %d %.4s %d/%d %ld\n", name, p->width, p->height, p->stride, (char *)&p->fourcc,
                p->rate_n, p->rate_d, (long)p->timecode);
        }
        void NDIlib_send_send_audio_v3(char *name, sound *s) {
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

/// The program with one output on. As on a new box, nothing is there yet where it keeps things.
struct Process {
    child: Child,
    folder: PathBuf,
    _vswitcher: Vswitcher,
}

impl Process {
    /// `wanted` is the line in the settings of the box.
    fn start(folder: &Path, wanted: &str) -> Self {
        let vswitcher = Vswitcher::start();
        turn(&vswitcher, "program", true);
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
            _vswitcher: vswitcher,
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

fn is_now(stamp: &str) -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let ago = now.as_nanos() as i64 / 100 - stamp.parse::<i64>().unwrap();
    (-10_000_000..600_000_000).contains(&ago)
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
