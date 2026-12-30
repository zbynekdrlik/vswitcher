use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Instant;

use tempfile::tempdir;

use crate::vswitcher::{LIMIT, Vswitcher};

/// The program itself, without a card that encodes: it says so and stays.
#[test]
fn the_program_says_what_it_cannot_do_and_ends_when_it_is_asked() {
    let vswitcher = Vswitcher::start();
    let folder = tempdir().unwrap();
    let program = env!("CARGO_BIN_EXE_vswitcher-media");
    let mut media = Command::new(program)
        .arg(folder.path())
        .args(["--vswitcher", &vswitcher.address.to_string()])
        .args(["--card", "no such card"])
        // As its unit does it.
        .env("VSWITCHER_MEMORY", folder.path().join("recorded.json"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Whether its memory stays in place depends on the computer.
    let mut said = BufReader::new(media.stdout.take().unwrap()).lines();
    let first = said.next().unwrap().unwrap();
    assert!(first.contains("rig_memory: the memory "), "{first}");
    thread::spawn(move || said.for_each(drop));
    let disk = vswitcher.wait("the recorder", |state| state.recorder.disk);
    assert!(disk.free_gb > 0);
    vswitcher.record("program", true);
    vswitcher.alert("Program sa nenahráva, grafická karta ho nekóduje");

    let id = media.id().to_string();
    assert!(Command::new("kill").arg(&id).status().unwrap().success());
    let end = Instant::now() + LIMIT;
    let ended = loop {
        if let Some(ended) = media.try_wait().unwrap() {
            break ended;
        }
        assert!(Instant::now() < end, "it does not end");
        thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(ended.success(), "{ended}");
    let kept = std::fs::read_to_string(folder.path().join("recorded.json")).unwrap();
    assert!(kept.contains("\"at\":"), "{kept}");
}

#[test]
fn sound_needs_a_network_and_a_file() {
    let program = env!("CARGO_BIN_EXE_vswitcher-media");
    let said = Command::new(program)
        .args(["rec", "--dante", "strih"])
        .output()
        .unwrap();
    assert!(!said.status.success());
    let said = String::from_utf8(said.stderr).unwrap();
    for needed in ["--dante-interface", "--dante-state"] {
        assert!(said.contains(needed), "{said}");
    }
}

#[test]
fn a_dante_name_that_cannot_be_is_told_as_one() {
    let folder = tempdir().unwrap();
    let said = Command::new(env!("CARGO_BIN_EXE_vswitcher-media"))
        .arg(folder.path())
        .args(["--dante", "a name with spaces", "--dante-interface", "lo"])
        .arg("--dante-state")
        .arg(folder.path().join("dante.json"))
        .env("VSWITCHER_MEMORY", folder.path().join("recorded.json"))
        .output()
        .unwrap();
    assert!(!said.status.success());
    let said = String::from_utf8(said.stderr).unwrap();
    assert!(said.contains("the Dante device"), "{said}");
}
