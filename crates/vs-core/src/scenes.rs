//! What a scene is made of. The same rules hold for the owner of the scenes and for whoever reads the state.

use std::collections::BTreeMap;

use vs_api::{LONGEST_NAME, SceneItem, SourceId, ViewId};

use crate::layouts;

/// The sources in each scene, from below.
pub(crate) type Scenes = BTreeMap<SourceId, Vec<SceneItem>>;

/// The scene of a source that has none of its own.
pub(crate) fn usual(id: &SourceId) -> Vec<SceneItem> {
    [id.clone(), SourceId::new(SourceId::CG)]
        .map(SceneItem::on)
        .into()
}

/// Whether it can be an id. They are a part of addresses and of names on the disk.
pub(crate) fn is_id(id: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=LONGEST_NAME).contains(&id.len()) && id.chars().all(is_plain)
}

/// Whether the pictures of vswitcher have this name, so that a source cannot.
pub(crate) fn is_taken(id: &str) -> bool {
    layouts::SPECIAL.contains(&id) || id == SourceId::STATUS || ViewId::named(id).is_some()
}
