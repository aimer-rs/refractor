//! What every other Refractor crate may use, and what uses none of them: the settings, the folder as rows of a tree, what a file
//! is written in, and how the model of a popup tells what draws it that it changed.

pub mod cli_install;
pub mod image_file;
pub mod language;
pub mod place;
pub mod redraw;
#[cfg(any(test, feature = "test-util"))]
pub mod scratch;
pub mod settings;
pub mod tree;
