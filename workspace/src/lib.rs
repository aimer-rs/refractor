//! The workspace: the folder that is open, and what the editor holds of it: the tabs, the rows of the file tree, what git and the
//! language server say of it, the shells, and the session that is kept for the next time the folder is opened.
//!
//! It is the one that knows all the other crates, and none of what draws; the models of the menus and prompts that the editor asks
//! the workspace for are here, as they are what it is asked in.

pub mod actions;
pub mod cargo_output;
pub mod keyword_docs;
pub mod lsp_notice;
pub mod notifications;
pub mod recent_workspaces;
pub mod run_anything;
pub mod session;
pub mod shell_complete;
pub mod tab_menu;
pub mod terminal;
pub mod tree_menu;
pub mod tree_ops;
pub mod tree_prompt;
pub mod workspace;
pub mod workspace_watch;
