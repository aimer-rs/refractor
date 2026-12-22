//! The crates of the workspace a manifest is in, as one of them is written as a dependency of another.
//!
//! They are asked for as a word is begun in a table of dependencies. A parsed manifest is kept until its file changes, so that
//! asking again is no more than looking at the files.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

/// A crate of the workspace.
pub(super) struct LocalCrate {
    pub name: String,
    pub dir: PathBuf,
}

/// What a workspace has that a manifest in it can depend on.
pub(super) struct LocalWorkspace {
    /// Its members, by name.
    pub crates: Vec<LocalCrate>,
    /// The names of `[workspace.dependencies]`, which a member takes with `workspace = true`.
    pub declared: HashSet<String>,
}

impl LocalWorkspace {
    /// The workspace of the manifest in the folder `dir`: that of the nearest manifest at or above it with a `[workspace]`.
    /// None where there is none, or where that one cannot be read.
    pub fn of(dir: &Path) -> Option<Self> {
        let (root, manifest) = dir.ancestors().find_map(|folder| {
            let manifest = read(folder)?;
            manifest
                .contains_key("workspace")
                .then(|| (folder, manifest))
        })?;
        let workspace = manifest.get("workspace")?.as_table()?;
        let listed = |key: &str| {
            workspace
                .get(key)
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
        };
        let excluded: Vec<PathBuf> = listed("exclude")
            .map(|path| normal(&root.join(path)))
            .collect();
        let mut folders = vec![normal(root)];
        for member in listed("members") {
            // A `*` in the last name stands for the folders there are.
            match member.rsplit_once('/').unwrap_or((".", member)) {
                (parent, pattern) if pattern.ends_with('*') => {
                    let start = pattern.trim_end_matches('*');
                    folders.extend(
                        std::fs::read_dir(root.join(parent))
                            .into_iter()
                            .flatten()
                            .flatten()
                            .filter(|entry| {
                                entry
                                    .file_name()
                                    .to_string_lossy()
                                    .starts_with(start)
                            })
                            .map(|entry| normal(&entry.path())),
                    );
                }
                _ => folders.push(normal(&root.join(member))),
            }
        }
        // Cargo has as members the crates that are depended on by a path too.
        folders.extend(
            workspace
                .get("dependencies")
                .and_then(toml::Value::as_table)
                .into_iter()
                .flat_map(|table| table.values())
                .filter_map(|dependency| dependency.get("path")?.as_str())
                .map(|path| normal(&root.join(path)))
                .filter(|folder| folder.starts_with(root)),
        );
        folders.retain(|folder| {
            !excluded
                .iter()
                .any(|out| folder.starts_with(out))
        });
        folders.sort();
        folders.dedup();
        let mut crates: Vec<LocalCrate> = folders
            .into_iter()
            .filter_map(|dir| {
                let name = read(&dir)?
                    .get("package")?
                    .get("name")?
                    .as_str()?
                    .to_owned();
                Some(LocalCrate { name, dir })
            })
            .collect();
        crates.sort_by(|a, b| a.name.cmp(&b.name));
        let declared = workspace
            .get("dependencies")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flat_map(|table| table.keys().cloned())
            .collect();
        Some(Self { crates, declared })
    }
}

/// When a file was written and how long it was, which tell whether what was read of it still holds.
type Stamp = (Option<SystemTime>, u64);

thread_local! {
    /// The manifests that were parsed, by their files.
    static KEPT: RefCell<HashMap<PathBuf, (Stamp, Rc<toml::Table>)>> = RefCell::default();
}

/// The manifest of the folder `dir`, if there is one that can be read.
fn read(dir: &Path) -> Option<Rc<toml::Table>> {
    let path = dir.join("Cargo.toml");
    let found = std::fs::metadata(&path).ok()?;
    let stamp = (found.modified().ok(), found.len());
    let kept = KEPT.with_borrow(|kept| {
        kept.get(&path)
            .filter(|(then, _)| *then == stamp)
            .map(|(_, manifest)| Rc::clone(manifest))
    });
    if kept.is_some() {
        return kept;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let manifest = Rc::new(parse(&text)?);
    KEPT.with_borrow_mut(|kept| kept.insert(path, (stamp, Rc::clone(&manifest))));
    Some(manifest)
}

/// What the manifest `text` says, leaving out the lines that are not TOML: a file that is being typed in is saved as it is,
/// and the rest of it still says what it said. None where there is more wrong than a few lines.
fn parse(text: &str) -> Option<toml::Table> {
    const MOST_BAD_LINES: usize = 4;
    let mut text = Cow::Borrowed(text);
    for _ in 0..=MOST_BAD_LINES {
        let error = match toml::from_str::<toml::Table>(&text) {
            Ok(table) => return Some(table),
            Err(error) => error,
        };
        let mut at = error.span()?.start.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let end = text[at..]
            .find('\n')
            .map_or(text.len(), |end| at + end);
        // Left out before, or not on a line: there is nothing more to leave out.
        if text[start..end].trim().is_empty() {
            return None;
        }
        text.to_mut().replace_range(start..end, "");
    }
    None
}

/// `path` without its `.` and `..` names, as far as its own names tell.
pub(super) fn normal(path: &Path) -> PathBuf {
    let mut done = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if done.file_name().is_some() => {
                done.pop();
            }
            part => done.push(part),
        }
    }
    done
}

/// The way from the folder `from` to the folder `to`, as a manifest writes it: with `/`, on every system.
pub(super) fn relative(from: &Path, to: &Path) -> String {
    let (from, to) = (normal(from), normal(to));
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = from
        .components()
        .skip(shared)
        .map(|_| "..".to_owned());
    let down = to
        .components()
        .skip(shared)
        .map(|part| part.as_os_str().to_string_lossy().into_owned());
    let way: Vec<String> = up.chain(down).collect();
    if way.is_empty() {
        ".".to_owned()
    } else {
        way.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    fn names(dir: &Path) -> Vec<String> {
        LocalWorkspace::of(dir)
            .map(|workspace| {
                workspace
                    .crates
                    .into_iter()
                    .map(|local| local.name)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_manifest_is_parsed_once_until_its_file_changes() {
        let scratch = Scratch::new("cargo-local-kept");
        scratch.file("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n");
        scratch.file("a/Cargo.toml", "[package]\nname = \"a\"\n");
        let member = scratch.0.join("a");
        assert_eq!(names(&scratch.0), ["a"]);
        let first = read(&member).expect("a manifest");
        assert!(Rc::ptr_eq(&first, &read(&member).expect("a manifest")));

        scratch.file("a/Cargo.toml", "[package]\nname = \"renamed\"\n");
        assert_eq!(names(&scratch.0), ["renamed"]);
        std::fs::remove_file(member.join("Cargo.toml")).expect("removed");
        assert!(names(&scratch.0).is_empty());
    }

    #[test]
    fn a_line_that_is_half_typed_does_not_hide_the_crates() {
        let root = "[workspace]\nmembers = [\"a\", \"b\"]\n\n[workspace.dependencies]\n";
        for typed in [
            "fir",
            "fir\n",
            "x = \"1.",
            "x = { path = \"a\"",
            "é =\r\n",
            "x = 1\nx = 2\nfir",
            "[workspace.dep",
        ] {
            let scratch = Scratch::new("cargo-local-typed");
            scratch.file("Cargo.toml", &format!("{root}{typed}"));
            scratch.file(
                "a/Cargo.toml",
                "[package]\nname = \"a\"\n[dependencies]\nfir",
            );
            scratch.file("b/Cargo.toml", "[package]\nname = \"b\"\n");
            assert_eq!(names(&scratch.0), ["a", "b"], "{typed:?}");
        }
        // What is nothing like a manifest is not read for ever.
        let scratch = Scratch::new("cargo-local-broken");
        scratch.file("Cargo.toml", &"= = =\n".repeat(100));
        assert!(names(&scratch.0).is_empty());
    }

    #[test]
    fn a_crate_that_the_workspace_depends_on_by_its_path_is_a_member_of_it() {
        let scratch = Scratch::new("cargo-local-by-path");
        scratch.file(
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\"]\n[workspace.dependencies]\nb = { path = \"libs/b\" }\nserde = \"1\"\ngone = { path = \"gone\" }\n",
        );
        scratch.file("a/Cargo.toml", "[package]\nname = \"a\"\n");
        scratch.file("libs/b/Cargo.toml", "[package]\nname = \"b\"\n");
        assert_eq!(names(&scratch.0), ["a", "b"]);
    }

    #[test]
    fn members_may_be_patterns_and_excluded_and_the_way_between_them_is_relative() {
        let scratch = Scratch::new("cargo-local-members");
        scratch.file(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/old\"]\n",
        );
        for name in ["new", "old"] {
            scratch.file(
                &format!("crates/{name}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\n"),
            );
        }
        assert_eq!(names(&scratch.0.join("crates/new")), ["new"]);
        assert_eq!(relative(Path::new("/w/a/b"), Path::new("/w/c")), "../../c");
        assert_eq!(relative(Path::new("/w/a"), Path::new("/w/a")), ".");
        assert_eq!(
            relative(Path::new("/w/./a/../b"), Path::new("/w/b/\u{e9}")),
            "\u{e9}"
        );
    }
}
