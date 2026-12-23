//! The pages of HTML of the open folder, for what a stylesheet that they link can be told of them.

use std::path::PathBuf;
use std::sync::Arc;

use ignore::WalkBuilder;
use refractor_base::language::Language;
use refractor_text::completion::Pages;

/// The most files of the folder that are looked at, so that a folder as big as a disk does not keep the menu waiting.
const MAX_FILES: usize = 50_000;
/// The most pages that are listed.
const MAX_PAGES: usize = 1_000;

/// Lists the pages of `root`, without what the ignore files leave out.
pub(super) fn lister(root: PathBuf) -> Pages {
    Arc::new(move || {
        WalkBuilder::new(&root)
            .require_git(false)
            .build()
            .take(MAX_FILES)
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
            .map(|entry| entry.into_path())
            .filter(|path| Language::of_path(path) == Language::Html)
            .take(MAX_PAGES)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn the_pages_are_found_in_the_folders_and_those_that_are_ignored_are_not() {
        let site = Scratch::new("web-pages");
        let root = site.0.clone();
        for folder in ["docs", "dist"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["a.html", "docs/b.htm", "dist/c.html", "d.css"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "dist\n").unwrap();
        let mut found = lister(root.clone())();
        found.sort();
        assert_eq!(found, [root.join("a.html"), root.join("docs/b.htm")]);
    }
}
