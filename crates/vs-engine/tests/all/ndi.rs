//! The library that takes NDI. CI has neither of the two, so a stand-in with their functions gives one source.

use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tokio::runtime::Runtime;
use vs_api::{Reception, Signal, Way};
use vs_link::{Link, Questions};

use crate::common::*;
use crate::process::{LONG, Process};

/// As the one who made it tells it (`av-ndi`).
const MARK: &str = "ndi-library-starts";

/// Both libraries in one folder, with the source `TEST (camera)`. The file `crash` beside them ends the process at
/// the first receiver of nstack, `hang` holds each of its searches, and `closed` holds it while it is opened. One
/// that hangs ends the process also when it is taken apart around the thread that is in it. With `useless` the closed one finds nothing.
fn libraries() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let mut code = String::from(
        r#"
        #include <signal.h>
        #include <stdint.h>
        #include <string.h>
        #include <time.h>
        #include <unistd.h>
        #define THERE(name) (access(HERE "/" name, F_OK) == 0)
        #define IS(name) (OURS && THERE(name))
        typedef struct { const char *name, *url; } source;
        typedef struct {
            int width, height; uint32_t fourcc; int rate_n, rate_d; float aspect; int format;
            int64_t timecode; uint8_t *data; int stride; const char *metadata; int64_t time;
        } picture;
        static source SOURCE = { "TEST (camera)", 0 };
        static uint8_t DATA[1920 * 1080 * 2];
        __attribute__((destructor)) static void end(void) {
            if (IS("hang")) kill(getpid(), SIGKILL);
        }
        void *NDIlib_find_create_v2(void *settings) {
            while (IS("closed")) usleep(5000);
            return !OURS && THERE("useless") ? 0 : DATA;
        }
        int NDIlib_find_wait_for_sources(void *f, uint32_t ms) {
            do usleep(5000); while (IS("hang"));
            return 1;
        }
        const source *NDIlib_find_get_current_sources(void *f, uint32_t *n) {
            *n = 1;
            return &SOURCE;
        }
        void *NDIlib_recv_create_v3(void *settings) {
            if (IS("crash")) kill(getpid(), SIGKILL);
            return DATA;
        }
        int NDIlib_recv_capture_v3(void *r, picture *p, void *a, void *m, uint32_t ms) {
            struct timespec now;
            usleep(33333);
            clock_gettime(CLOCK_REALTIME, &now);
            memset(p, 0, sizeof *p);
            p->width = 1920; p->height = 1080; p->stride = 1920 * 2; p->data = DATA;
            memcpy(&p->fourcc, "UYVY", 4);
            p->rate_n = 30; p->rate_d = 1; p->format = 1;
            p->timecode = now.tv_sec * 10000000LL + now.tv_nsec / 100;
            return 1;
        }
        "#,
    );
    for name in [
        "initialize",
        "destroy",
        "send_create",
        "send_destroy",
        "send_send_video_v2",
        "send_send_video_async_v2",
        "send_send_audio_v3",
        "send_get_no_connections",
        "find_destroy",
        "recv_destroy",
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

/// Where its settings go. As on a new box, nothing is there yet.
fn state(folder: &Path) -> PathBuf {
    folder.join("state")
}

/// An engine that finds them there. `wanted` is the line in the settings of the box.
fn start(folder: &Path, camera: &str, wanted: &str) -> Process {
    start_with(folder, camera, wanted, &[])
}

fn start_with(folder: &Path, camera: &str, wanted: &str, more: &[&str]) -> Process {
    Process::begin(camera, "127.0.0.1:9", |command| {
        command
            .env("NSTACK_DIR", folder)
            .env("NDI_RUNTIME_DIR_V6", folder)
            .env("VSWITCHER_NDI", wanted)
            .arg("--store")
            .arg(state(folder).join("vswitcher.json"))
            .args(more);
    })
}

/// Waits for the pictures of the only camera, which comes over NDI. How fast they are is not asked: this is no
/// release build.
fn sees_the_camera(process: &Process) {
    Runtime::new().unwrap().block_on(async {
        let link = Link::to(process.socket());
        let start = Instant::now();
        loop {
            let cameras = link.cameras().await.unwrap();
            let there = |cam: &Reception| {
                cam.way == Way::Ndi && matches!(cam.signal, Signal::Ok | Signal::Late)
            };
            if let Some(cam) = cameras.first().filter(|cam| there(cam)) {
                assert!(cam.received > 0, "{cam:?}");
                // NDI says nothing of what was lost, and it may send less than one for each slot.
                let lost = (cam.damaged, cam.lost, cam.left_out, &cam.resends);
                assert_eq!(lost, (None, None, None, &None));
                break;
            }
            assert!(start.elapsed() < LONG, "{cameras:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
}

#[test]
fn a_library_that_ends_the_engine_is_left_alone_until_the_other_was_chosen() {
    let folder = libraries();
    let there = folder.path();
    let camera = "cam1=ndi:TEST";
    let mark = state(there).join(MARK);

    let mut ours = start(there, camera, "nstack");
    let said = ours.said_until_ready();
    assert!(said.contains("NDI comes through nstack"), "{said}");
    // Whether it stays in place depends on the computer.
    assert!(said.contains("rig_memory: the memory "), "{said}");
    sees_the_camera(&ours);
    assert!(ours.stopped().success());
    assert!(!mark.exists(), "a stop is not its fault");

    fs::write(there.join("crash"), "").unwrap();
    assert!(!start(there, camera, "nstack").ended().success());
    assert!(mark.exists());

    let mut other = start(there, camera, "nstack");
    let said = other.said_until_ready();
    assert!(said.contains("NDI comes through the NDI SDK"), "{said}");
    assert!(said.contains("its last start ended the program"), "{said}");
    sees_the_camera(&other);
    assert!(other.stopped().success());
    assert!(mark.exists(), "nobody chose anything else");

    let mut closed = start(there, camera, "");
    closed.said_until_ready();
    assert!(!mark.exists());
    sees_the_camera(&closed);
}

#[test]
fn a_stop_while_the_library_is_on_trial_is_not_its_fault() {
    let folder = libraries();
    fs::write(folder.path().join("hang"), "").unwrap();
    let camera = format!("cam1={}", free_port());
    let mut process = start(folder.path(), &camera, "nstack");
    process.said_until_ready();
    let mark = state(folder.path()).join(MARK);
    until(|| mark.exists());
    assert!(process.stopped().success());
    assert!(!mark.exists());
}

/// Nothing runs yet that has to end in order, and OBS may wait for the end.
#[test]
fn a_stop_while_the_library_is_opened_is_not_its_fault() {
    let folder = libraries();
    fs::write(folder.path().join("closed"), "").unwrap();
    let camera = format!("cam1={}", free_port());
    let process = start(folder.path(), &camera, "nstack");
    let mark = state(folder.path()).join(MARK);
    until(|| mark.exists());
    assert!(process.stopped().success());
    assert!(!mark.exists());
}

/// The threads of its cameras never end then.
#[test]
fn a_library_that_hangs_does_not_hold_up_the_stop() {
    let folder = libraries();
    fs::write(folder.path().join("hang"), "").unwrap();
    let mut process = start(folder.path(), "cam1=ndi:TEST", "nstack");
    process.said_until_ready();
    assert!(process.stopped().success());
}

/// Each search goes on for a second, whatever happens meanwhile.
#[test]
fn sources_that_are_off_are_all_awaited_at_once() {
    let folder = libraries();
    let others: Vec<_> = (2..=6).map(|n| format!("cam{n}=ndi:NOBODY {n}")).collect();
    let more: Vec<_> = (others.iter())
        .flat_map(|camera| ["--camera", camera])
        .collect();
    let mut process = start_with(folder.path(), "cam1=ndi:NOBODY 1", "sdk", &more);
    process.said_until_ready();
    let asked = Instant::now();
    assert!(process.stopped().success());
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(3), "{took:?}");
}

/// systemd starts it again only when it is gone.
#[test]
fn a_library_that_hangs_does_not_hold_up_the_end_of_a_failed_start() {
    let folder = libraries();
    fs::write(folder.path().join("hang"), "").unwrap();
    let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
    let in_use = format!("cam2={}", taken.local_addr().unwrap());
    // Once before any camera has begun, and once after it.
    for second in ["cam1=ndi:TEST", &in_use] {
        let more = ["--camera", second];
        let process = start_with(folder.path(), "cam1=ndi:TEST", "nstack", &more);
        assert_eq!(process.ended().code(), Some(1), "{second}");
    }
}

/// Whoever starts it in a terminal ends it so.
#[test]
fn an_interrupt_is_a_stop_too() {
    let folder = libraries();
    fs::write(folder.path().join("hang"), "").unwrap();
    let camera = format!("cam1={}", free_port());
    let process = start(folder.path(), &camera, "nstack");
    let mark = state(folder.path()).join(MARK);
    until(|| mark.exists());
    process.signal("INT");
    assert!(process.ended().success());
    assert!(!mark.exists());
}

/// The first may have failed only because the box had just started.
#[test]
fn a_library_that_could_not_be_opened_is_tried_again_when_the_other_is_of_no_use() {
    let folder = libraries();
    let there = folder.path();
    let (ours, later) = (there.join("libnstack.so"), there.join("later"));
    fs::rename(&ours, &later).unwrap();
    fs::write(there.join("useless"), "").unwrap();
    let mut process = start(there, "cam1=ndi:TEST", "nstack");
    process.said_until_ready();
    fs::rename(&later, &ours).unwrap();
    sees_the_camera(&process);
    assert!(process.stopped().success());
}

fn until(so: impl Fn() -> bool) {
    let start = Instant::now();
    while !so() {
        assert!(start.elapsed() < Duration::from_secs(8), "it is not so");
        std::thread::sleep(Duration::from_millis(5));
    }
}
