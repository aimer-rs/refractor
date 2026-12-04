//! The path in the string of `include!`, `include_str!` and `include_bytes!`: whether the caret is in one, and the files
//! and folders that can be written there, which the language server does not offer.

use super::completer::Source;
use aimer::input::TextEditingController;
use aimer::input::input::TextSnapshot;
use refractor_lsp::{Answer, Edit, Item, ItemKind, ResolvedItem};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The string of an include macro that the caret is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncludeString {
    /// Whether the file is read as Rust: `include!`.
    pub code: bool,
    /// The folders of the path as they are typed, with the last `/`: empty where there are none.
    pub folders: String,
    /// The byte where the name being typed starts: after the last `/`, or after the quote.
    pub start: usize,
}

impl IncludeString {
    /// How far back from the caret the macro is looked for.
    const LOOKBACK: usize = 256;

    /// The string of an include macro that `caret` is in, if it is in one.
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
        let head = before[..quote]
            .trim_end()
            .strip_suffix(['(', '[', '{'])?
            .trim_end()
            .strip_suffix('!')?;
        let name = head
            .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
            .len();
        let code = match &head[name..] {
            "include" => true,
            "include_str" | "include_bytes" => false,
            _ => return None,
        };
        // A name that is cut by the lookback is not known, and a macro in a comment is not one.
        let commented = head[..name]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.contains("//"));
        if (name == 0 && from > 0) || commented {
            return None;
        }
        let slash = path.rfind('/').map_or(0, |at| at + 1);
        Some(Self {
            code,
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
        let folder = beside.join(&self.folders);
        let Ok(entries) = std::fs::read_dir(&folder) else {
            return Vec::new();
        };
        let hidden = typed.starts_with('.');
        // Code that includes itself never ends.
        let itself = (self.code && folder == beside).then(|| file.file_name()).flatten();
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
                Some(self.item(name, is_folder))
            })
            .collect();
        let mut up = self.item("..".to_owned(), true);
        // After everything else.
        up.sort = "9".to_owned();
        items.push(up);
        items
    }

    /// The item for the file or folder `name`. A folder is written with its `/`, and the caret left after it, from
    /// where what is in the folder is offered.
    fn item(&self, mut name: String, is_folder: bool) -> Item {
        let rust = !is_folder && self.code && name.ends_with(".rs");
        let order = match (rust, is_folder) {
            (true, _) => 0,
            (_, true) => 1,
            _ => 2,
        };
        let sort = format!("{order}{}", name.to_lowercase());
        if is_folder {
            name.push('/');
        }
        Item {
            label: name.clone(),
            kind: if is_folder { ItemKind::Folder } else { ItemKind::File },
            detail: Some(if is_folder { "folder" } else { "file" }.to_owned()),
            label_detail: None,
            sort,
            filter: name.clone(),
            edit: Edit {
                range: None,
                caret: is_folder.then_some(name.len()),
                text: name,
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

/// The files that can be included at the caret of a Rust file, and what `others` says everywhere else.
pub struct IncludeSource {
    file: PathBuf,
    controller: TextEditingController,
    others: Option<Rc<dyn Source>>,
    /// Whether the request made last was answered with files.
    here: Cell<bool>,
}

impl IncludeSource {
    pub fn new(file: PathBuf, controller: TextEditingController, others: Option<Rc<dyn Source>>) -> Rc<dyn Source> {
        Rc::new(Self { file, controller, others, here: Cell::new(false) })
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
