//! A page that stays open for weeks is older than the server after an update.

/// Whether the page loads itself again. `tried` is the version for which it has done so already: a page that
/// some cache keeps would load itself for ever.
pub fn is_old(own: &str, server: &str, tried: Option<&str>) -> bool {
    own != server && tried != Some(server)
}
