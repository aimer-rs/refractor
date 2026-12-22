//! The path in a string that names a file, in `include!`, `include_str!`, `include_bytes!` and `#[path]`: whether the
//! caret is in one, and the files and folders that can be written there, which the language server does not offer.

use super::completer::Source;
use super::package::Package;
use aimer::input::TextEditingController;
use aimer::input::input::TextSnapshot;
use refractor_lsp::{Answer, Edit, Item, ItemKind, ResolvedItem};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What is done with the file that a path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// Compiled where it is written: `include!`.
    Code,
    /// Kept as it is: `include_str!` and `include_bytes!`.
    Data,
    /// Compiled as a module: `#[path]`.
    Module,
}

/// The folder a path is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathFrom {
    /// The folder of the file it is written in.
    File,
    /// `concat!(env!("CARGO_MANIFEST_DIR"), ..)`: the folder of the package.
    Package,
    /// `concat!(env!("OUT_DIR"), ..)`: where the build script of the package writes.
    OutDir,
}

/// The string that names a file, which the caret is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncludeString {
    pub reads: Reads,
    pub from: PathFrom,
    /// The folders of the path as they are typed, with the last `/`: empty where there are none.
    pub folders: String,
    /// The byte where the name being typed starts: after the last `/`, or after the quote.
    pub start: usize,
}

impl IncludeString {
    /// How far back from the caret the macro is looked for.
    const LOOKBACK: usize = 256;

    /// The string naming a file that `caret` is in, if it is in one: of an include macro, of one that is joined to a
    /// folder of the package, or of a `#[path]` attribute. Strings may be raw.
    ///
    /// It looks no further back than [`Self::LOOKBACK`] bytes, so it costs the same on a file of any size.
    pub fn at(text: &TextSnapshot, caret: usize) -> Option<Self> {
        let caret = caret.min(text.len());
        let mut from = caret.saturating_sub(Self::LOOKBACK);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        let before = text.slice(from..caret);
        let quote = before.rfind('"')?;
        let path = &before[quote + 1..];
        // A string that goes over lines or has escapes is not a path that is written here.
        if path.contains(['\n', '\\']) {
            return None;
        }
        let head = without_raw(&before[..quote]).trim_end();
        let (reads, path_from, begins) = match attribute(head) {
            Some(begins) => (Reads::Module, PathFrom::File, begins),
            None => include_macro(head)?,
        };
        // A name that is cut by the lookback is not known, and what is in a comment is not code.
        let commented = head[..begins]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.contains("//"));
        if (begins == 0 && from > 0) || commented {
            return None;
        }
        let slash = path.rfind('/').map_or(0, |at| at + 1);
        Some(Self {
            reads,
            from: path_from,
            folders: path[..slash].to_owned(),
            start: from + quote + 1 + slash,
        })
    }

    /// The files and folders that can be written for the name `typed`, in a string of `file`. Those whose name begins
    /// with a dot are among them once a dot is typed. None where the folder cannot be read.
    fn files(&self, file: &Path, typed: &str) -> Vec<Item> {
        let Some(beside) = file.parent() else {
            return Vec::new();
        };
        let root = match self.from {
            PathFrom::File => Some(beside.to_path_buf()),
            PathFrom::Package => Package::of(file).map(|package| package.folder),
            PathFrom::OutDir => Package::of(file).and_then(|package| {
                let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
                package.out_dir(target.as_deref())
            }),
        };
        let Some(root) = root else {
            return Vec::new();
        };
        // What `concat!` joins to a folder has to begin with `/`, which is written with the first name.
        let joined = self.from != PathFrom::File;
        if joined && !self.folders.is_empty() && !self.folders.starts_with('/') {
            return Vec::new();
        }
        let slash = if joined && self.folders.is_empty() {
            "/"
        } else {
            ""
        };
        let folder = root.join(if joined {
            self.folders.trim_start_matches('/')
        } else {
            &self.folders
        });
        let Ok(entries) = std::fs::read_dir(&folder) else {
            return Vec::new();
        };
        let hidden = typed.starts_with('.');
        // Code that includes itself never ends.
        let itself = (self.reads != Reads::Data && folder == beside)
            .then(|| file.file_name())
            .flatten();
        let mut items: Vec<Item> = entries
            .take(Self::MOST_ENTRIES)
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                if Some(name.as_os_str()) == itself {
                    return None;
                }
                let name = name.into_string().ok()?;
                // What would have to be escaped is not offered.
                if name.contains(['"', '\\']) || (name.starts_with('.') && !hidden) {
                    return None;
                }
                let kind = entry.file_type().ok()?;
                let is_folder = kind.is_dir() || (kind.is_symlink() && entry.path().is_dir());
                // A module is Rust, or in a folder.
                if self.reads == Reads::Module && !is_folder && !name.ends_with(".rs") {
                    return None;
                }
                Some(self.item(name, is_folder, slash))
            })
            .collect();
        // There is nothing of the build script's above what it writes to.
        if self.from != PathFrom::OutDir {
            let mut up = self.item("..".to_owned(), true, slash);
            // After everything else.
            up.sort = "9".to_owned();
            items.push(up);
        }
        items
    }

    /// The item for the file or folder `name`, written after `slash`. A folder is written with its `/`, and the caret
    /// left after it, from where what is in the folder is offered.
    fn item(&self, mut name: String, is_folder: bool, slash: &str) -> Item {
        let rust = !is_folder && self.reads != Reads::Data && name.ends_with(".rs");
        let order = match (rust, is_folder) {
            (true, _) => 0,
            (_, true) => 1,
            _ => 2,
        };
        let sort = format!("{order}{}", name.to_lowercase());
        if is_folder {
            name.push('/');
        }
        let text = format!("{slash}{name}");
        Item {
            label: name.clone(),
            kind: if is_folder {
                ItemKind::Folder
            } else {
                ItemKind::File
            },
            detail: Some(if is_folder { "folder" } else { "file" }.to_owned()),
            label_detail: None,
            sort,
            filter: name,
            edit: Edit {
                range: None,
                caret: is_folder.then_some(text.len()),
                text,
                extra: Vec::new(),
            },
            resolve: None,
            documentation: None,
            doc_resolve: None,
            deprecated: false,
        }
    }

    /// The most entries of a folder that are read, so that a very large one does not hold up typing.
    const MOST_ENTRIES: usize = 2_000;
}

/// `head` without the `r` and `#`s that begin a raw string, if it ends with them.
fn without_raw(head: &str) -> &str {
    match head.trim_end_matches('#').strip_suffix('r') {
        Some(rest) if !rest.ends_with(is_name) => rest,
        _ => head,
    }
}

/// Whether `c` can be in a name.
fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name of the macro whose opening bracket `head` ends with, and where the name starts.
fn opened(head: &str) -> Option<(&str, usize)> {
    let head = head
        .trim_end()
        .strip_suffix(['(', '[', '{'])?
        .trim_end()
        .strip_suffix('!')?;
    let at = head.trim_end_matches(is_name).len();
    Some((&head[at..], at))
}

/// Where the `#[path = ` or `#[cfg_attr(.., path = ` attribute that `head` ends with begins.
fn attribute(head: &str) -> Option<usize> {
    let head = head
        .strip_suffix('=')?
        .trim_end()
        .strip_suffix("path")?;
    if head.ends_with(is_name) {
        return None;
    }
    let head = head.trim_end();
    if let Some(open) = head.strip_suffix('[') {
        return open.trim_end().strip_suffix('#').map(str::len);
    }
    // One of the attributes that a condition gives.
    let open = head.rfind("#[")?;
    let inside = &head[open..];
    (head.ends_with(',') && inside.starts_with("#[cfg_attr(") && !inside.contains(']'))
        .then_some(open)
}

/// What the include macro does whose path comes after `head`, what the path is from, and where the macro begins.
fn include_macro(head: &str) -> Option<(Reads, PathFrom, usize)> {
    let (mut path_from, mut head) = (PathFrom::File, head);
    // `concat!(env!("OUT_DIR"), ` is before a path that is joined to a folder.
    if let Some(first) = head.strip_suffix(',') {
        let quoted = first
            .trim_end()
            .strip_suffix(')')?
            .trim_end()
            .strip_suffix('"')?;
        let (env, variable) = quoted.rsplit_once('"')?;
        path_from = match variable {
            "OUT_DIR" => PathFrom::OutDir,
            "CARGO_MANIFEST_DIR" => PathFrom::Package,
            _ => return None,
        };
        let ("env", at) = opened(env)? else {
            return None;
        };
        let ("concat", at) = opened(&env[..at])? else {
            return None;
        };
        head = &head[..at];
    }
    let (name, at) = opened(head)?;
    let reads = match name {
        "include" => Reads::Code,
        "include_str" | "include_bytes" => Reads::Data,
        _ => return None,
    };
    Some((reads, path_from, at))
}

/// The files that can be included at the caret of a Rust file, and what `others` says everywhere else.
pub struct IncludeSource {
    file: PathBuf,
    controller: TextEditingController,
    others: Option<Rc<dyn Source>>,
    /// Whether the request made last was answered with files.
    here: Cell<bool>,
}

impl IncludeSource {
    pub fn new(
        file: PathBuf,
        controller: TextEditingController,
        others: Option<Rc<dyn Source>>,
    ) -> Rc<dyn Source> {
        Rc::new(Self {
            file,
            controller,
            others,
            here: Cell::new(false),
        })
    }
}

impl Source for IncludeSource {
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        let snapshot = self.controller.snapshot();
        let caret = self.controller.value().selection().focus();
        let found = IncludeString::at(&snapshot, caret);
        self.here.set(found.is_some());
        let Some(include) = found else {
            match &self.others {
                Some(others) => others.request(done),
                None => done(None),
            }
            return;
        };
        let typed = snapshot.slice(include.start..caret.max(include.start));
        done(Some(Answer {
            items: include.files(&self.file, &typed),
            // Asked again once something is typed: a dot is what the hidden files are offered for.
            incomplete: typed.is_empty(),
        }));
    }

    fn later(&self, more: Box<dyn FnOnce()>) {
        if !self.here.get()
            && let Some(others) = &self.others
        {
            others.later(more);
        }
    }

    fn resolve(&self, item: &Item, done: Box<dyn FnOnce(Option<ResolvedItem>)>) {
        match &self.others {
            Some(others) => others.resolve(item, done),
            None => done(None),
        }
    }
}

#[cfg(test)]
#[path = "../tests/completion/include.rs"]
mod tests;
