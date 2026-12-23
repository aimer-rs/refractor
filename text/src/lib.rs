//! The text of an open file, and what is done to it: the rules of editing (indent, pairs, comments), the colors of syntax,
//! completion, find, the lines that differ between two texts, and how the text is kept in step with the file on disk.
//!
//! Nothing here draws; the editor's widgets read these models and are drawn again when they say so.

pub mod auto_indent;
pub mod auto_pair;
pub mod auto_save;
pub mod auto_tag;
pub mod block_comment;
pub mod colors;
pub mod completion;
pub mod diff;
pub mod document;
pub mod expansion;
pub mod file_sync;
pub mod find;
pub mod go_to_line;
pub mod indent_unit;
pub mod line_comment;
pub mod merge;
pub mod page_format;
pub mod param_hint;
pub mod sheet_format;
pub mod syntax;
