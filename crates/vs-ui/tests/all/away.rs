use serde_json::json;
use vs_ui::away::{Server, lost, waiting};

#[test]
fn the_server_says_whether_vswitcher_is_switched_off() {
    let server = |state: &str| -> Server {
        let status = json!({
            "app": "vswitcher", "version": "0.12.2", "box": "strih-snv", "state": state, "health": "ok", "problems": []
        });
        serde_json::from_value(status).unwrap()
    };
    assert!(server("off").is_off());
    assert!(!server("on").is_off());
    assert_eq!(server("off").version, "0.12.2");
    assert_eq!(server("off").box_name, "strih-snv");
}

#[test]
fn the_version_is_known_whatever_else_a_newer_server_says() {
    for status in [
        json!({"version": "9.0.0"}),
        json!({"version": "9.0.0", "state": "resting"}),
    ] {
        let server: Server = serde_json::from_value(status).unwrap();
        assert_eq!(server.version, "9.0.0");
        assert!(!server.is_off());
    }
}

#[test]
fn nobody_reads_of_a_connection_when_vswitcher_is_switched_off() {
    assert!(waiting(true).starts_with("vswitcher je vypnutý."));
    assert_eq!(waiting(false), "Pripájam sa k vswitcheru…");
    assert_eq!(lost(true), "vswitcher je vypnutý");
    assert_eq!(lost(false), "Bez spojenia s vswitcherom");
}
