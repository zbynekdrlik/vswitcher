use vs_ui::away::{lost, waiting};

#[test]
fn nobody_reads_of_a_connection_when_vswitcher_is_switched_off() {
    assert!(waiting(true).starts_with("vswitcher je vypnutý."));
    assert_eq!(waiting(false), "Pripájam sa k vswitcheru…");
    assert_eq!(lost(true), "vswitcher je vypnutý");
    assert_eq!(lost(false), "Bez spojenia s vswitcherom");
}
