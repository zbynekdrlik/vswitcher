use url::Url;
use vs_api::{PAGE_ZOOM, SourceKind};

const MAX_LENGTH: usize = 1024;

/// Whether a source of this kind can be drawn so large. The answer says what is wrong with it.
pub(crate) fn check_zoom(kind: SourceKind, zoom: u32) -> Result<(), &'static str> {
    if kind != SourceKind::Page {
        return Err("has a zoom, but is no page");
    }
    if !PAGE_ZOOM.contains(&zoom) {
        return Err("has a zoom that is not between 25 and 500");
    }
    Ok(())
}

/// Whether a source of this kind can come from this address. The answer says what is wrong with it.
pub(crate) fn check(kind: SourceKind, address: &str) -> Result<(), &'static str> {
    if address.len() > MAX_LENGTH {
        return Err("is too long");
    }
    if address.chars().any(char::is_control) || address.trim() != address {
        return Err("has a space or a control character where none can be");
    }
    if address.is_empty() || kind != SourceKind::Page {
        return Ok(());
    }
    let url = Url::parse(address).map_err(|_| "is not a web address")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("is not a web address");
    }
    // The state with the addresses is read by everybody in the network.
    if !url.username().is_empty() || url.password().is_some() {
        return Err("has a password in it, and everybody can read it here");
    }
    Ok(())
}

/// Whether vswitcher can ask this address for the status of the stream. It asks without encryption, so there would
/// never be an answer from `https://`.
pub(crate) fn check_status(address: &str) -> Result<(), &'static str> {
    if address.is_empty() {
        return Err("is empty");
    }
    check(SourceKind::Page, address)?;
    let is_plain = Url::parse(address).is_ok_and(|url| url.scheme() == "http");
    is_plain.then_some(()).ok_or("does not begin with http://")
}
