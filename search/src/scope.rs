//! Where a search looks: the whole folder, or a folder inside it that the query names with `in:`, as `in:src/body request`.
//!
//! The scope is part of what is typed and not a setting beside it, so there is one thing to keep in step: the search reads the
//! folder out of the query each time the query changes, and a folder that is chosen somewhere else (the tree, the shortcut for the
//! folder of the file that is open) is put in the query for it to be read back like any other.

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

/// Where a search looks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// The whole folder that is open.
    #[default]
    Everywhere,
    /// A folder inside it, written relative to it with `/` between its parts and no `/` at either end.
    Folder(String),
    /// A folder that is not inside it, such as `../other`: nothing is looked in, and it is not walked, so that a query cannot take
    /// a search out of the project.
    Nowhere,
}

impl Scope {
    /// The word that starts a folder in a query.
    pub const KEY: &'static str = "in:";

    /// Takes the folder out of `query`, which is the first word that starts with [`Scope::KEY`], and answers it with what is left
    /// of the query, that is to be searched for. The folder is read relative to `root`, or as a whole path that is in it; a name
    /// with spaces is put in quotes. A query without the word is answered as it is, and not copied.
    ///
    /// ```
    /// # use refractor_search::Scope;
    /// # use std::path::Path;
    /// let (scope, rest) = Scope::split("in:src/body request", Path::new("/project"));
    /// assert_eq!(scope, Scope::Folder("src/body".into()));
    /// assert_eq!(rest, "request");
    /// ```
    pub fn split<'q>(query: &'q str, root: &Path) -> (Scope, Cow<'q, str>) {
        let mut word_start = true;
        for (at, c) in query.char_indices() {
            let starts = std::mem::replace(&mut word_start, c.is_whitespace());
            if !starts
                || !query
                    .get(at..at + Self::KEY.len())
                    .is_some_and(|word| word.eq_ignore_ascii_case(Self::KEY))
            {
                continue;
            }
            let after_key = at + Self::KEY.len();
            let (value, end) = Self::value(&query[after_key..], after_key);
            let (before, after) = (query[..at].trim_end(), query[end..].trim_start());
            let rest = match (before.is_empty(), after.is_empty()) {
                (true, _) => Cow::Borrowed(after),
                (_, true) => Cow::Borrowed(before),
                _ => Cow::Owned(format!("{before} {after}")),
            };
            return (Self::of(value, root), rest);
        }
        (Scope::Everywhere, Cow::Borrowed(query))
    }

    /// What is written after the word, and where it ends in the query: up to a quote that closes the one it starts with, or up to
    /// a space. `offset` is where `text` starts in the query.
    fn value(text: &str, offset: usize) -> (&str, usize) {
        if let Some(quoted) = text.strip_prefix('"') {
            return match quoted.find('"') {
                Some(close) => (&quoted[..close], offset + 1 + close + 1),
                None => (quoted, offset + text.len()),
            };
        }
        let len = text
            .find(char::is_whitespace)
            .unwrap_or(text.len());
        (&text[..len], offset + len)
    }

    /// The scope a folder written in a query is: none for no folder yet, as when only the word is typed.
    fn of(value: &str, root: &Path) -> Scope {
        let value = value.trim();
        if value.is_empty() {
            return Scope::Everywhere;
        }
        let path = Path::new(value);
        let relative = if path.is_absolute() {
            match path.strip_prefix(root) {
                Ok(relative) => relative,
                Err(_) => return Scope::Nowhere,
            }
        } else {
            path
        };
        let mut folder = String::new();
        for part in relative.components() {
            match part {
                Component::Normal(name) => {
                    if !folder.is_empty() {
                        folder.push('/');
                    }
                    folder.push_str(&name.to_string_lossy());
                }
                Component::CurDir => {}
                Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                    return Scope::Nowhere;
                }
            }
        }
        if folder.is_empty() {
            Scope::Everywhere
        } else {
            Scope::Folder(folder)
        }
    }

    /// The query that starts a search in `directory`: the word, the folder and a space, for what is searched for to be typed
    /// after it. Empty when the directory is the project, which is what a search is anyway, or is not in it, or has a quote in
    /// its name, which cannot be written.
    pub fn query_in(root: &Path, directory: &Path) -> String {
        let Ok(relative) = directory.strip_prefix(root) else {
            return String::new();
        };
        let mut folder = String::new();
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return String::new();
            };
            if !folder.is_empty() {
                folder.push('/');
            }
            folder.push_str(&name.to_string_lossy());
        }
        if folder.is_empty() || folder.contains('"') {
            return String::new();
        }
        if folder.contains(char::is_whitespace) {
            format!("{}\"{folder}\" ", Self::KEY)
        } else {
            format!("{}{folder} ", Self::KEY)
        }
    }

    /// Whether the file at `relative` (written as the index of files writes it, with `/`) is in the folder.
    pub fn contains(&self, relative: &str) -> bool {
        match self {
            Scope::Everywhere => true,
            Scope::Folder(folder) => relative
                .strip_prefix(folder.as_str())
                .is_some_and(|below| below.starts_with('/')),
            Scope::Nowhere => false,
        }
    }

    /// The folder on the disk that is to be walked, or none when there is none to walk.
    pub fn path(&self, root: &Path) -> Option<PathBuf> {
        match self {
            Scope::Everywhere => Some(root.to_path_buf()),
            Scope::Folder(folder) => Some(root.join(folder)),
            Scope::Nowhere => None,
        }
    }

    /// The folder as the list says it, if there is one.
    pub fn label(&self) -> Option<&str> {
        match self {
            Scope::Folder(folder) => Some(folder),
            Scope::Everywhere | Scope::Nowhere => None,
        }
    }

    pub fn is_everywhere(&self) -> bool {
        *self == Scope::Everywhere
    }
}

#[cfg(test)]
#[path = "tests/scope.rs"]
mod scope_tests;
