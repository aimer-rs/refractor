//! The key a side panel keeps its scroll offset under. The framework keeps an offset by its key for the whole window,
//! so a key that is the same in every workspace would scroll the panel of one as far as the panel of another.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use aimer::Key;

/// The key of the scrolled list `panel` of the folder `root`. It is made on each build, so it does not allocate.
pub(super) fn folder_key(panel: &'static str, root: &Path) -> Key {
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    Key::from((panel, hasher.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_folder_and_each_panel_keep_an_offset_of_their_own() {
        let (a, b) = (Path::new("/work/a"), Path::new("/work/b"));
        assert_eq!(folder_key("tree", a), folder_key("tree", a));
        assert_ne!(folder_key("tree", a), folder_key("tree", b));
        assert_ne!(folder_key("tree", a), folder_key("changes", a));
    }
}
