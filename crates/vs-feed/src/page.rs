use std::path::Path;

use card_share::{ShareError, ShareName};

/// The name under which `vswitcher-pages` offers the picture of a web page, for the programs that look under
/// `base`. The address is a part of it: when a page moves elsewhere, nobody can take its old picture for the
/// new one, whoever hears of the change first.
pub fn page(base: &Path, source: &str, address: &str) -> Result<ShareName, ShareError> {
    ShareName::under(
        base,
        &format!("vswitcher/page-{source}-{:016x}", hash(address)),
    )
}

/// The name under which the engine offers every picture of a source to the recorder, below the `base` of the
/// shares: `program`, or a camera without anything over it.
pub fn take(source: &str) -> String {
    format!("vswitcher/record-{source}")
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
    fn the_recorder_finds_the_pictures_by_their_source() {
        assert_eq!(take("cam2"), "vswitcher/record-cam2");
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
