//! Which items of the standard library are unstable, from the sources of the toolchain, so that the menu does not offer what cannot
//! be used: the server offers them all, also on a toolchain that does not allow them, and a line that imports one is an error that
//! is only told when the project is checked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(test)]
#[path = "../tests/completion/unstable.rs"]
mod tests;

/// The libraries whose items are told apart, which are those that `std` is made of.
const CRATES: [&str; 3] = ["core", "alloc", "std"];

/// The unstable items of the standard library, by their path: `core::str::pattern` is one, and with it all that is in it.
#[derive(Debug, Default)]
pub struct UnstableStd {
    /// The feature that has to be enabled to use the item at a path.
    features: HashMap<String, String>,
    /// The modules that are stable, by their path: a module of `std` that has the name of one of `core` is the one that a path
    /// means, and the other's items are not what it has.
    modules: HashSet<String>,
}

impl UnstableStd {
    /// Where the sources of the libraries are, from the folder of a toolchain.
    const LIBRARY: &'static str = "lib/rustlib/src/rust/library";
    /// What each item of a file that is not to be told is in: the platform's own code is not what a program imports.
    const SKIPPED: [&'static str; 3] = ["sys", "tests", "benches"];

    /// The unstable items that the file of the module `module` (`core::str`) declares at its top level: an item that is not at the
    /// start of a line is in a type or a block, which no path goes to, and is not read.
    pub fn parse(&mut self, module: &str, source: &str) {
        if !source.contains("unstable(") && !source.contains("pub mod ") {
            return;
        }
        // The feature of the attribute that was read, for the item that comes after it; and whether its lines go on.
        let mut pending: Option<String> = None;
        // Whether the lines of an attribute go on, and whether it is the one of the whole file.
        let (mut reading, mut inner) = (false, false);
        for line in source.lines() {
            if reading {
                if let Some(feature) = feature_in(line) {
                    reading = false;
                    if inner {
                        self.features.insert(module.to_owned(), feature);
                    } else {
                        pending = Some(feature);
                    }
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("#![unstable(") {
                match feature_in(rest) {
                    Some(feature) => {
                        self.features.insert(module.to_owned(), feature);
                    }
                    None => (reading, inner) = (!rest.contains(")]"), true),
                }
            } else if let Some(rest) = line.strip_prefix("#[unstable(") {
                pending = feature_in(rest);
                (reading, inner) = (pending.is_none() && !rest.contains(")]"), false);
            } else if pending.is_some() {
                // The other attributes and the words of the item, and the lines of an attribute that goes on, come before it.
                if line.is_empty()
                    || line.starts_with(char::is_whitespace)
                    || line.starts_with(['#', '/', ')'])
                {
                    continue;
                }
                let feature = pending.take().expect("checked above");
                if let Some(name) = line
                    .strip_prefix("pub ")
                    .and_then(declared_name)
                {
                    self.features
                        .insert(format!("{module}::{name}"), feature);
                }
            } else if let Some(name) = line
                .strip_prefix("pub mod ")
                .and_then(identifier)
            {
                self.modules.insert(format!("{module}::{name}"));
            }
        }
    }

    /// Reads the sources of the libraries in `library`, the folder that has `core`, `alloc` and `std`.
    pub fn scan(library: &Path) -> Self {
        let mut index = Self::default();
        for name in CRATES {
            let root = library.join(name).join("src");
            index.scan_folder(&root, &mut vec![name.to_owned()]);
        }
        index
    }

    /// The files of the folder `dir`, which is the module `module`, and of the folders in it.
    fn scan_folder(&mut self, dir: &Path, module: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if path.is_dir() {
                if !Self::SKIPPED.contains(&name) {
                    module.push(name.to_owned());
                    self.scan_folder(&path, module);
                    module.pop();
                }
            } else if let Some(stem) = name.strip_suffix(".rs") {
                // `mod.rs` and the root of a library are the module of the folder they are in, and `main.rs` is not a module.
                let own = match stem {
                    "mod" | "lib" => module.join("::"),
                    "main" => continue,
                    stem => format!("{}::{stem}", module.join("::")),
                };
                if let Ok(source) = std::fs::read_to_string(&path) {
                    self.parse(&own, &source);
                }
            }
        }
    }

    /// The feature that has to be enabled to use the item at `path` (`std::str::pattern::Utf8Pattern`), if it, or a module it is
    /// in, is unstable. Not one of the libraries, no feature.
    pub fn feature_of(&self, path: &str) -> Option<&str> {
        let mut segments = path.split("::");
        let library = segments.next()?;
        let rest: Vec<&str> = segments.collect();
        // `std` says what `core` and `alloc` have, under the same names.
        let libraries: &[&str] = match library {
            "std" => &["std", "core", "alloc"],
            "core" => &["core"],
            "alloc" => &["alloc"],
            _ => return None,
        };
        let mut libraries = libraries.to_vec();
        let mut key = String::new();
        // The shortest first: a module that is unstable has all that is in it.
        for end in 1..=rest.len() {
            let prefix = rest[..end].join("::");
            let mut found: Option<Vec<&str>> = None;
            for library in &libraries {
                key.clear();
                key.push_str(library);
                key.push_str("::");
                key.push_str(&prefix);
                if let Some(feature) = self.features.get(&key) {
                    // An unstable module that a stable one of the same name comes before is not what the path means.
                    if found.is_none() {
                        return Some(feature);
                    }
                } else if self.modules.contains(&key) {
                    found.get_or_insert_with(Vec::new).push(library);
                }
            }
            // The path goes on in the libraries that have the module, and not in the others.
            if let Some(found) = found {
                libraries = found;
            }
        }
        None
    }

    /// The sources of the standard library in the toolchain at `sysroot`, where it has them.
    pub fn in_toolchain(sysroot: &Path) -> Option<Self> {
        let library = sysroot.join(Self::LIBRARY);
        library.is_dir().then(|| Self::scan(&library))
    }

    /// How many unstable items there are.
    pub fn len(&self) -> usize {
        self.features.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }
}

/// The `feature = "name"` that `text` says.
fn feature_in(text: &str) -> Option<String> {
    let after = text
        .split_once("feature")?
        .1
        .trim_start()
        .strip_prefix('=')?
        .trim_start()
        .strip_prefix('"')?;
    Some(after.split_once('"')?.0.to_owned())
}

/// The name that an item declares, from the line of it after `pub `: `struct Name`, `const fn name`, `use a::b as name;`. A line
/// that declares none that is told, such as a group of names in a `use`, says none.
fn declared_name(mut line: &str) -> Option<&str> {
    // What is put before the keyword that says what it is.
    loop {
        let before = line;
        for modifier in ["unsafe ", "async ", "auto ", "default "] {
            line = line.strip_prefix(modifier).unwrap_or(line);
        }
        if let Some(abi) = line.strip_prefix("extern ") {
            line = abi
                .trim_start_matches(|c: char| c == '"' || c.is_alphanumeric())
                .trim_start();
        }
        // `const` is a modifier of a function and the keyword of a constant.
        if let Some(after) = line.strip_prefix("const ")
            && (after.starts_with("fn ")
                || after.starts_with("unsafe ")
                || after.starts_with("async "))
        {
            line = after;
        }
        if line == before {
            break;
        }
    }
    let (keyword, rest) = line.split_once(' ')?;
    let rest = rest.trim_start();
    match keyword {
        "struct" | "enum" | "trait" | "fn" | "type" | "const" | "static" | "union" | "mod" => {
            identifier(rest.strip_prefix("mut ").unwrap_or(rest))
        }
        "macro" => identifier(rest),
        "use" => {
            let path = rest.split(';').next()?;
            if path.contains('{') || path.contains('*') {
                return None;
            }
            let name = path
                .rsplit_once(" as ")
                .map_or(path, |(_, alias)| alias);
            identifier(name.rsplit("::").next()?.trim())
        }
        _ => None,
    }
}

/// The name that `text` begins with.
fn identifier(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

/// The features that a file enables with `#![feature(a, b)]`, found in the lines that begin it: the comments and the other
/// attributes of the file come before its first item, and what is after that is not looked at.
pub fn enabled_features(lines: impl Iterator<Item = String>) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut open = false;
    for line in lines {
        let line = line.trim();
        let body = if open {
            line
        } else if let Some(rest) = line.strip_prefix("#![feature(") {
            rest
        } else if line.is_empty() || line.starts_with("//") || line.starts_with("#!") {
            continue;
        } else {
            break;
        };
        let (names, closed) = body
            .find(')')
            .map_or((body, false), |end| (&body[..end], true));
        found.extend(
            names
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        );
        open = !closed;
    }
    found
}

static INSTALLED: OnceLock<UnstableStd> = OnceLock::new();

/// Takes the unstable items, which are kept for good. `false` where there were some: the first that is given is the one that is kept.
pub fn install(index: UnstableStd) -> bool {
    INSTALLED.set(index).is_ok()
}

/// What is known of the unstable items, when the sources of the toolchain have been read.
pub fn installed() -> Option<&'static UnstableStd> {
    INSTALLED.get()
}

/// Reads the sources of the toolchain of the project at `root`, once and off this thread: asking where the toolchain is runs a program,
/// and the sources are a few thousand files. Until it is done nothing is hidden, and where the toolchain has no sources, never.
pub fn load_in_background(root: PathBuf) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("unstable-std".into())
            .spawn(move || {
                if let Some(index) = refractor_lsp::cfg_target::sysroot(&root)
                    .and_then(|sysroot| UnstableStd::in_toolchain(&sysroot))
                {
                    install(index);
                }
            });
        // Without the thread nothing is hidden, which is no loss that is worth a failure.
        drop(spawned);
    });
}
