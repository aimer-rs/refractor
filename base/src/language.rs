//! What a file is written in.

use std::path::Path;

/// What a file is written in, which decides how it is colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Rust,
    /// TOML, as `Cargo.toml` is written.
    Toml,
    /// Markdown, which is shown rendered wherever the caret is not.
    Markdown,
    PlainText,
}

impl Language {
    /// The marker of a line comment in Rust.
    pub const RUST_LINE_COMMENT: &'static str = "//";
    /// What begins a comment in TOML.
    pub const TOML_LINE_COMMENT: &'static str = "#";

    /// The language of a file called `path`, by its extension or well-known Rust config filename.
    pub fn of_path(path: &Path) -> Self {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == "Cargo.lock"
                || name == "rust-toolchain"
                || (name == "config"
                    && path
                        .parent()
                        .and_then(Path::file_name)
                        .and_then(|p| p.to_str())
                        == Some(".cargo"))
            {
                return Self::Toml;
            }
        }
        match path
            .extension()
            .and_then(|extension| extension.to_str())
        {
            Some(extension) if extension.eq_ignore_ascii_case("rs") => Self::Rust,
            Some(extension) if extension.eq_ignore_ascii_case("toml") => Self::Toml,
            Some(extension)
                if extension.eq_ignore_ascii_case("md")
                    || extension.eq_ignore_ascii_case("markdown") =>
            {
                Self::Markdown
            }
            _ => Self::PlainText,
        }
    }

    /// Whether the language has items to complete a word with.
    pub fn has_completions(self) -> bool {
        matches!(self, Self::Rust | Self::Toml)
    }

    /// What begins a line comment in the language, where it has a line comment that the commenting shortcut can make.
    pub fn line_comment(self) -> Option<&'static str> {
        match self {
            Self::Rust => Some(Self::RUST_LINE_COMMENT),
            Self::Toml => Some(Self::TOML_LINE_COMMENT),
            Self::Markdown | Self::PlainText => None,
        }
    }

    /// The name shown in the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Toml => "TOML",
            Self::Markdown => "Markdown",
            Self::PlainText => "Plain Text",
        }
    }
}
