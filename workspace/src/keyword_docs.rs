//! What the standard library says of the keywords, taken from the sources of the toolchain, for the card that is shown when the
//! pointer rests on one.

use std::path::{Path, PathBuf};
use std::sync::Once;

use refractor_docs::keywords::{self, StdDocs};

#[cfg(test)]
#[path = "tests/keyword_docs.rs"]
mod tests;

/// Where the sources of the standard library are, from the folder of a toolchain, and where in them the docs of the keywords are: the
/// library `core` has them, and `std` had them before they were moved.
const LIBRARY: &str = "lib/rustlib/src/rust/library";
const CRATES: [&str; 2] = ["core", "std"];

/// The words of the standard library for the keywords, from the sources in the toolchain at `sysroot`. `None` where the toolchain has
/// no sources, which is where the `rust-src` component is not installed, and where the file is not one that has any such words.
pub fn std_docs_in(sysroot: &Path) -> Option<StdDocs> {
    CRATES.iter().find_map(|name| {
        let file: PathBuf = sysroot
            .join(LIBRARY)
            .join(name)
            .join("src/keyword_docs.rs");
        let docs = StdDocs::parse(&std::fs::read_to_string(file).ok()?);
        (!docs.is_empty()).then_some(docs)
    })
}

/// Reads the words of the standard library for the keywords, for the toolchain of the project at `root`, and puts them before what is
/// written in Refractor. It is done once, however often it is asked for, and not on the thread that asks: asking the toolchain where
/// it is is a program that is run, and the file is a few thousand lines.
pub fn load_in_background(root: PathBuf) {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("keyword-docs".into())
            .spawn(move || {
                if let Some(docs) = refractor_lsp::cfg_target::sysroot(&root)
                    .and_then(|sysroot| std_docs_in(&sysroot))
                {
                    keywords::install_std(docs);
                }
            });
        // Without the thread there are the words written here, which is no loss that is worth a failure.
        drop(spawned);
    });
}
