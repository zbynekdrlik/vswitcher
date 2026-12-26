//! The program as systemd starts it. What it does on a card is tested where it comes from (`wstack-view`) and on the rig.

use std::process::Command;

#[test]
fn a_picture_that_nobody_can_offer_ends_it_with_the_reason() {
    let mut program = Command::new(env!("CARGO_BIN_EXE_vswitcher-live"));
    let done = program.args(["../multiview", "/nowhere/multiview.sock"]);
    let done = done.output().unwrap();
    assert!(!done.status.success());
    let said = String::from_utf8(done.stderr).unwrap();
    assert!(said.starts_with("Error: "), "{said}");
    assert!(said.contains("../multiview"), "{said}");
}
