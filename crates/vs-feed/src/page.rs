use std::path::Path;

use card_share::{ShareError, ShareName};
use vs_api::ViewId;

/// The name under which `vswitcher-pages` offers the picture of a web page, for the programs that look under
/// `base`. The address is a part of it: when a page moves elsewhere, nobody can take its old picture for the
/// new one, whoever hears of the change first.
pub fn page(base: &Path, source: &str, address: &str) -> Result<ShareName, ShareError> {
    ShareName::under(
        base,
        &format!("vswitcher/page-{source}-{:016x}", hash(address)),
    )
}

/// The name under which the engine offers a view to screens and other programs, below the `base` of the shares.
pub fn view(view: ViewId) -> String {
    screen(view.as_str())
}

/// The same for the program, `program`, and for what is chosen for the output with the name of this connector.
pub fn screen(name: &str) -> String {
    format!("vswitcher/{}", name.to_lowercase())
}

/// The name under which the engine offers every picture of a source in the colours of the cameras: a source, or one
/// of the names that a field of a view can have.
pub fn take(source: &str) -> String {
    format!("vswitcher/take-{source}")
}

/// The same for a recording: the program, or a camera as it is, without what lies over it in its scene. An output over
/// NDI of the same camera shows the scene.
pub fn recorded(source: &str) -> String {
    match source {
        "program" => take(source),
        camera => format!("vswitcher/camera-{camera}"),
    }
}

/// FNV-1a with 64 bits. The one of the standard library may be another one in the next version of Rust.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_programs_find_the_pictures_by_their_names() {
        assert_eq!(take("cam2"), "vswitcher/take-cam2");
        assert_eq!(recorded("cam2"), "vswitcher/camera-cam2");
        assert_eq!(recorded("program"), take("program"));
        assert_eq!(view(ViewId::Crew), "vswitcher/crew");
        assert_eq!(screen("HDMI-1"), "vswitcher/hdmi-1");
    }

    /// The sockets of the pictures lie in the folder of the shares, and the system takes 107 bytes for the path of one.
    #[test]
    fn a_source_with_the_longest_id_can_be_offered() {
        let id = "a".repeat(vs_api::LONGEST_ID);
        let base = Path::new("/run/vstack/share");
        for name in [take(&id), recorded(&id)] {
            ShareName::under(base, &name).unwrap();
        }
        page(base, &id, "http://a/").unwrap();
    }

    #[test]
    fn a_page_from_elsewhere_has_another_name() {
        let name = |address| page(Path::new("/run/vstack/share"), "bible", address).unwrap();
        // The value of the authors of FNV for "a".
        assert_eq!(name("a").as_str(), "vswitcher/page-bible-af63dc4c8601ec8c");
        assert_eq!(name("http://a/").as_str(), name("http://a/").as_str());
        assert_ne!(name("http://a/").as_str(), name("http://a/?").as_str());
    }
}
