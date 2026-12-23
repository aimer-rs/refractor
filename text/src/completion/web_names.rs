//! The names of classes and ids that a page and its stylesheets have in common: what a page uses, what a sheet has rules for, and
//! which sheets a page links.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use arborium::tree_sitter::{Node, Parser, Tree};
use refractor_base::language::Language;

use crate::syntax::raw_language;

/// Classes and ids, without the `.` and the `#`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebNames {
    pub classes: BTreeSet<String>,
    pub ids: BTreeSet<String>,
}

impl WebNames {
    fn extend(&mut self, other: &Self) {
        self.classes.extend(other.classes.iter().cloned());
        self.ids.extend(other.ids.iter().cloned());
    }
}

/// What a page or a stylesheet says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebFile {
    /// The names it has rules for: all that a sheet has, or those in the `<style>`s of a page.
    pub defined: WebNames,
    /// The names that the elements of a page have.
    pub used: WebNames,
    /// The addresses of the sheets that a page links, as they are written.
    pub sheets: Vec<String>,
}

impl WebFile {
    /// Reads the stylesheet `text`.
    pub fn of_sheet(text: &str) -> Self {
        let mut file = Self::default();
        if let Some(tree) = parsed(Language::Css, text) {
            each_node(&tree, |node| {
                // The name of a pseudo-class is a `class_name` too, and is in another selector.
                let within = node.parent().map(|parent| parent.kind());
                let names = match (node.kind(), within) {
                    ("class_name", Some("class_selector")) => &mut file.defined.classes,
                    ("id_name", Some("id_selector")) => &mut file.defined.ids,
                    _ => return,
                };
                names.insert(unescaped(&text[node.byte_range()]));
            });
        }
        file
    }

    /// Reads the page `text`.
    pub fn of_page(text: &str) -> Self {
        let mut file = Self::default();
        let Some(tree) = parsed(Language::Html, text) else {
            return file;
        };
        each_node(&tree, |node| match node.kind() {
            "attribute" => {
                let Some((name, value)) = attribute(node, text) else {
                    return;
                };
                if name.eq_ignore_ascii_case("class") {
                    let names = value.split_ascii_whitespace().map(str::to_owned);
                    file.used.classes.extend(names);
                } else if name.eq_ignore_ascii_case("id") && !value.trim().is_empty() {
                    file.used.ids.insert(value.trim().to_owned());
                }
            }
            "start_tag" | "self_closing_tag" => file.sheets.extend(linked_sheet(node, text)),
            "raw_text" if node.parent().is_some_and(|parent| parent.kind() == "style_element") => {
                file.defined
                    .extend(&Self::of_sheet(&text[node.byte_range()]).defined);
            }
            _ => {}
        });
        file
    }
}

/// Where the texts of the scripts of the page `text` are, in order.
pub(crate) fn script_texts(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    if let Some(tree) = parsed(Language::Html, text) {
        each_node(&tree, |node| {
            let in_script = |node: Node| node.parent().is_some_and(|parent| parent.kind() == "script_element");
            if node.kind() == "raw_text" && in_script(node) {
                found.push(node.byte_range());
            }
        });
    }
    found
}

fn parsed(language: Language, text: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&raw_language(language)?).ok()?;
    parser.parse(text, None)
}

/// Calls `see` with each node of `tree`, without a call in a call for a tree that is deep.
fn each_node(tree: &Tree, mut see: impl FnMut(Node)) {
    let mut cursor = tree.walk();
    loop {
        see(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// The name and the value of the attribute `node`, if it has a value.
fn attribute<'a>(node: Node, text: &'a str) -> Option<(&'a str, &'a str)> {
    let name = node
        .named_child(0)
        .filter(|name| name.kind() == "attribute_name")?;
    let mut value = node.named_child(1)?;
    if value.kind() == "quoted_attribute_value" {
        value = value.named_child(0)?;
    }
    Some((&text[name.byte_range()], &text[value.byte_range()]))
}

/// The address of the sheet that the tag `node` links, if it is a `<link rel="stylesheet">`.
fn linked_sheet(node: Node, text: &str) -> Option<String> {
    let tag = node.named_child(0)?;
    if !text[tag.byte_range()].eq_ignore_ascii_case("link") {
        return None;
    }
    let mut cursor = node.walk();
    let attributes: Vec<(&str, &str)> = node
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "attribute")
        .filter_map(|child| attribute(child, text))
        .collect();
    let value = |wanted: &str| {
        attributes
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| *value)
    };
    value("rel")?
        .split_ascii_whitespace()
        .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
        .then(|| value("href").map(|href| href.trim().to_owned()))?
}

/// A name of a sheet as a page writes it: `md\:flex` is `md:flex`.
fn unescaped(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

/// A name of a page as a sheet writes it. `None` for one that begins with a digit, which is written as a number.
pub(super) fn escaped(name: &str) -> Option<String> {
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if !(c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()) {
            out.push('\\');
        }
        out.push(c);
    }
    Some(out)
}

/// The file that `address`, written in the page `page` of the site at `root`, is of. `None` for one that is not a file of the site.
fn resolved(address: &str, page: &Path, root: &Path) -> Option<PathBuf> {
    let address = address.split(['?', '#']).next()?;
    let has_scheme = address
        .split('/')
        .next()
        .is_some_and(|first| first.contains(':'));
    if address.is_empty() || address.starts_with("//") || has_scheme {
        return None;
    }
    let path = match address.strip_prefix('/') {
        Some(from_root) => root.join(from_root),
        None => page.parent()?.join(address),
    };
    Some(plain(&path))
}

/// `path` without its `.` and `..`.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Lists the pages of the site.
pub type Pages = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// What the files of a site say, kept for as long as they are not changed. It reads the disk, and is for a thread that nothing
/// waits on.
pub struct WebIndex {
    root: PathBuf,
    list_pages: Pages,
    files: HashMap<PathBuf, (SystemTime, u64, Arc<WebFile>)>,
    /// The pages, and when they were listed.
    pages: Option<(Instant, Vec<PathBuf>)>,
}

impl WebIndex {
    /// The largest file that is read: a larger one is generated.
    const MAX_BYTES: u64 = 2 * 1024 * 1024;
    /// For how long the list of the pages is taken to be right: listing them goes through the whole folder.
    const LIST_AGAIN_AFTER: Duration = Duration::from_secs(10);

    pub fn new(root: PathBuf, list_pages: Pages) -> Self {
        Self {
            root,
            list_pages,
            files: HashMap::new(),
            pages: None,
        }
    }

    /// The names that `page`, whose text is `text`, can use: those that its own styles and the sheets it links have rules for.
    pub fn defined_for(&mut self, page: &Path, text: &str) -> WebNames {
        let read = WebFile::of_page(text);
        let mut names = read.defined;
        for sheet in &read.sheets {
            if let Some(file) = resolved(sheet, page, &self.root)
                .and_then(|path| self.read(&path, WebFile::of_sheet))
            {
                names.extend(&file.defined);
            }
        }
        names
    }

    /// The names that the pages that link `sheet` use.
    pub fn used_with(&mut self, sheet: &Path) -> WebNames {
        let sheet = plain(sheet);
        let fresh = self
            .pages
            .take()
            .filter(|(listed, _)| listed.elapsed() < Self::LIST_AGAIN_AFTER);
        let (listed, pages) = fresh.unwrap_or_else(|| (Instant::now(), (self.list_pages)()));
        let mut names = WebNames::default();
        for page in &pages {
            let Some(file) = self.read(page, WebFile::of_page) else {
                continue;
            };
            let links = file
                .sheets
                .iter()
                .any(|address| resolved(address, page, &self.root).as_deref() == Some(&sheet));
            if links {
                names.extend(&file.used);
            }
        }
        self.pages = Some((listed, pages));
        names
    }

    /// What the file `path` says, read again only if it was changed.
    fn read(&mut self, path: &Path, read: fn(&str) -> WebFile) -> Option<Arc<WebFile>> {
        let about = std::fs::metadata(path).ok()?;
        let (changed, len) = (about.modified().ok()?, about.len());
        if !about.is_file() || len > Self::MAX_BYTES {
            return None;
        }
        if let Some((known, known_len, file)) = self.files.get(path)
            && (*known, *known_len) == (changed, len)
        {
            return Some(Arc::clone(file));
        }
        let file = Arc::new(read(&std::fs::read_to_string(path).ok()?));
        self.files
            .insert(path.to_path_buf(), (changed, len, Arc::clone(&file)));
        Some(file)
    }
}

#[cfg(test)]
#[path = "../tests/completion/web_names.rs"]
mod tests;
