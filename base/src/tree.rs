//! The folder as a list of rows: what the file tree shows.
//!
//! A directory is read when it is opened, and not before, so a folder of a million files that is
//! never opened costs nothing. The rows are the entries of the open directories, one level deeper
//! under each, directories first.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

/// What is skipped: the repository's own storage and the files a file manager leaves behind.
const HIDDEN: [&str; 2] = [".git", ".DS_Store"];

/// One entry of a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

/// One row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    /// How many directories it is inside of, counting from the root's children at zero.
    pub depth: usize,
    pub is_dir: bool,
    /// Whether it is a directory that is open.
    pub expanded: bool,
}

/// The entries of `dir`: directories first, then files, each group in alphabetical order that does
/// not mind case. A name that is not valid text is shown as it best can be.
pub fn read_dir(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if HIDDEN.contains(&name.as_str()) {
                return None;
            }
            let path = entry.path();
            // What the directory entry says is not asked of the disk again. Only a link has to be followed: a link to a directory is
            // a directory, and one that points nowhere is a file.
            let is_dir = match entry.file_type() {
                Ok(kind) if kind.is_symlink() => path.is_dir(),
                Ok(kind) => kind.is_dir(),
                Err(_) => path.is_dir(),
            };
            Some(Entry { path, name, is_dir })
        })
        .collect();
    entries.sort_by_cached_key(sort_key);
    Ok(entries)
}

/// What the entries of a directory are ordered by: folders first, then the name without its case, then the name as it is, so that
/// names that differ only in case have an order that does not change. The lowercase name is made once for each entry, not once for
/// each comparison.
fn sort_key(entry: &Entry) -> (bool, String, String) {
    (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone())
}

/// The rows under `root`, with the directories in `expanded` open. A directory that cannot be read
/// is open and empty.
pub fn rows(root: &Path, expanded: &HashSet<PathBuf>) -> Vec<Row> {
    rows_without(root, expanded, |_| false)
}

/// The rows under `root` as [`rows`] makes them, without the entries `hidden` is true of. A hidden folder is not read, open or not, so
/// what is inside of it costs nothing and shows nothing.
pub fn rows_without(
    root: &Path,
    expanded: &HashSet<PathBuf>,
    hidden: impl Fn(&Path) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    push_rows(root, 0, expanded, &hidden, &mut rows);
    rows
}

fn push_rows(
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    hidden: &impl Fn(&Path) -> bool,
    rows: &mut Vec<Row>,
) {
    let Ok(entries) = read_dir(dir) else {
        return;
    };
    for entry in entries {
        if hidden(&entry.path) {
            continue;
        }
        let open = entry.is_dir && expanded.contains(&entry.path);
        rows.push(Row {
            path: entry.path.clone(),
            name: entry.name,
            depth,
            is_dir: entry.is_dir,
            expanded: open,
        });
        if open {
            push_rows(&entry.path, depth + 1, expanded, hidden, rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn names(rows: &[Row]) -> Vec<(usize, &str)> {
        rows.iter()
            .map(|row| (row.depth, row.name.as_str()))
            .collect()
    }

    #[test]
    fn a_directory_lists_its_folders_first_then_its_files_without_minding_case() {
        let scratch = Scratch::new("order");
        scratch.file("b.rs", "");
        scratch.file("A.rs", "");
        scratch.file("zeta/inner.rs", "");
        scratch.file("Alpha/inner.rs", "");
        scratch.file(".git/HEAD", "");
        scratch.file(".gitignore", "");
        scratch.file(".DS_Store", "");
        let entries = read_dir(&scratch.0).unwrap();
        let listed: Vec<&str> = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            listed,
            ["Alpha", "zeta", ".gitignore", "A.rs", "b.rs"],
            "folders, then files; .git and .DS_Store are hidden"
        );
        assert!(entries[0].is_dir && !entries[4].is_dir);
    }

    #[test]
    fn only_the_open_directories_are_read_and_their_rows_are_one_level_deeper() {
        let scratch = Scratch::new("rows");
        scratch.file("src/main.rs", "");
        scratch.file("src/deep/mod.rs", "");
        scratch.file("README.md", "");
        let mut expanded = HashSet::new();
        assert_eq!(
            names(&rows(&scratch.0, &expanded)),
            [(0, "src"), (0, "README.md")]
        );

        expanded.insert(scratch.0.join("src"));
        let open = rows(&scratch.0, &expanded);
        assert_eq!(
            names(&open),
            [(0, "src"), (1, "deep"), (1, "main.rs"), (0, "README.md")]
        );
        assert!(open[0].expanded && !open[1].expanded);

        expanded.insert(scratch.0.join("src/deep"));
        assert_eq!(
            names(&rows(&scratch.0, &expanded)),
            [
                (0, "src"),
                (1, "deep"),
                (2, "mod.rs"),
                (1, "main.rs"),
                (0, "README.md")
            ]
        );
        // Opening something that is not a directory does nothing.
        expanded.insert(scratch.0.join("README.md"));
        assert_eq!(rows(&scratch.0, &expanded).len(), 5);
    }

    #[test]
    fn a_hidden_entry_is_left_out_with_everything_inside_it_and_is_not_read() {
        let scratch = Scratch::new("hidden");
        scratch.file("src/main.rs", "");
        scratch.file("target/debug/out", "");
        scratch.file("debug.log", "");
        let mut expanded = HashSet::new();
        expanded.insert(scratch.0.join("src"));
        expanded.insert(scratch.0.join("target"));
        let hidden = |path: &Path| path.ends_with("target") || path.ends_with("debug.log");
        assert_eq!(
            names(&rows_without(&scratch.0, &expanded, hidden)),
            [(0, "src"), (1, "main.rs")],
            "an open folder that is hidden shows nothing of what is in it"
        );
        assert_eq!(
            rows_without(&scratch.0, &expanded, |_| false),
            rows(&scratch.0, &expanded),
            "hiding nothing is the tree as it is"
        );
    }

    #[test]
    fn a_missing_directory_has_no_rows_and_reading_it_is_an_error() {
        let missing = std::env::temp_dir().join("refractor-no-such-directory");
        assert!(read_dir(&missing).is_err());
        assert!(rows(&missing, &HashSet::new()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_is_a_directory_and_a_link_to_nowhere_is_a_file() {
        let scratch = Scratch::new("links");
        scratch.file("real/inner.rs", "");
        scratch.file("plain.rs", "");
        std::os::unix::fs::symlink(scratch.0.join("real"), scratch.0.join("to_dir"))
            .expect("a link");
        std::os::unix::fs::symlink(scratch.0.join("plain.rs"), scratch.0.join("to_file"))
            .expect("a link");
        std::os::unix::fs::symlink(scratch.0.join("nowhere"), scratch.0.join("broken"))
            .expect("a link");
        let entries = read_dir(&scratch.0).unwrap();
        let kinds: Vec<(&str, bool)> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.is_dir))
            .collect();
        assert_eq!(
            kinds,
            [
                ("real", true),
                ("to_dir", true),
                ("broken", false),
                ("plain.rs", false),
                ("to_file", false)
            ]
        );
    }

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            path: PathBuf::from("/p").join(name),
            name: name.to_owned(),
            is_dir,
        }
    }

    #[test]
    fn names_are_ordered_without_minding_case_and_the_same_letters_in_another_case_keep_a_fixed_order()
     {
        // Made by hand: a file system that does not mind case could not hold both `a.rs` and `A.rs`.
        let mut entries = vec![
            entry("b.rs", false),
            entry("a.rs", false),
            entry("Z.rs", false),
            entry("A.rs", false),
            entry("\u{e9}.rs", false),
            entry("_x.rs", false),
            entry("src", true),
            entry("Docs", true),
        ];
        entries.sort_by_cached_key(sort_key);
        let listed: Vec<&str> = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            listed,
            [
                "Docs",
                "src",
                "_x.rs",
                "A.rs",
                "a.rs",
                "b.rs",
                "Z.rs",
                "\u{e9}.rs"
            ],
            "folders first; then by the letters without their case; the same letters with the capital first"
        );
    }
}
