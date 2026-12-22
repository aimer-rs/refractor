//! A place in a file that something outside the editor asks it to show: the link `refractor://open?file=/work/App.vue&line=12&column=5`,
//! which is what a tool that finds the source of what is on a page (the inspector of Vue, for one) opens to take the person to it.
//!
//! Two forms of the link are read. `refractor://open?file=PATH&line=N&column=N` names each part, and `refractor://file/PATH:N:N` ends in
//! them as the links of other editors (`vscode://file/PATH:N:N`) do. The links of those editors are read as they are, so that a tool that
//! makes one can be pointed at this app without changing what it makes: VS Code and its forks, Zed, TextMate, MacVim, Sublime Text, Emacs,
//! Xcode, Atom, and the JetBrains editors (see [`Place::SCHEMES`]). The path is absolute and percent-encoded; the line and the column count
//! from 1 and are optional.

use std::path::PathBuf;

/// What a link asks to be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    /// The line, from 1.
    pub line: usize,
    /// The column, from 1, in UTF-16 units: what the tools that make the link count in, as they are written in JavaScript.
    pub column: usize,
}

impl Place {
    /// The scheme of the links of the app.
    pub const SCHEME: &'static str = "refractor";

    pub const NO_FILE: &'static str = "the link names no file";
    pub const NOT_ABSOLUTE: &'static str = "the path of the link is not absolute";
    pub const NOT_A_NUMBER: &'static str = "the line or the column of the link is not a number";
    pub const NOT_TEXT: &'static str = "the link is not properly percent-encoded text";
    pub const UNKNOWN_ACTION: &'static str = "the link asks for something the editor does not do: it opens a file, as `refractor://open?file=/path&line=1&column=1`";

    /// The schemes of the links that are read: the app's own, and those of the editors whose links name a file, a line and a column, so
    /// that what makes a link of one of them can be pointed at this app.
    const SCHEMES: &'static [&'static str] = &[
        Self::SCHEME,
        // `scheme://file/PATH:LINE:COLUMN`
        "vscode",
        "vscode-insiders",
        "vscodium",
        "cursor",
        "windsurf",
        "zed",
        // `scheme://open?url=file://PATH&line=LINE&column=COLUMN`
        "txmt",
        "mvim",
        "subl",
        "emacs",
        "xcode",
        // `scheme://open?file=PATH&line=LINE&column=COLUMN`, one scheme for each product of JetBrains, and Atom's own shape
        "idea",
        "phpstorm",
        "webstorm",
        "pycharm",
        "goland",
        "rubymine",
        "clion",
        "rider",
        "rustrover",
        "datagrip",
        "atom",
        // `jetbrains://PRODUCT/navigate/reference?project=NAME&path=PATH:LINE:COLUMN`
        "jetbrains",
    ];

    /// Whether `url` is a link that is read: one of the app, or of an editor of [`Self::SCHEMES`], whatever it asks.
    pub fn is_link(url: &str) -> bool {
        url.split_once(':').is_some_and(|(scheme, _)| {
            Self::SCHEMES
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
        })
    }

    /// The place a link asks for. What is asked is told by the shape of the link and not by its scheme, so that one editor's shape is read
    /// under another's name: `…://file/PATH:LINE:COLUMN`, `…://open?file=PATH&line=LINE&column=COLUMN` (the file may be named `url=file://PATH`
    /// as well), Atom's `atom://core/open/file?filename=PATH`, and the navigation of JetBrains.
    ///
    /// # Errors
    ///
    /// Says why the link is not one that asks for a place, in one of the `Place` messages.
    pub fn from_url(url: &str) -> Result<Self, &'static str> {
        if !Self::is_link(url) {
            return Err(Self::UNKNOWN_ACTION);
        }
        let (_, rest) = url
            .split_once(':')
            .expect("a link has a scheme");
        let rest = rest
            .strip_prefix("//")
            .ok_or(Self::UNKNOWN_ACTION)?;
        let rest = rest
            .split_once('#')
            .map_or(rest, |(before, _)| before);
        let (target, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, path) = target.split_once('/').unwrap_or((target, ""));
        match (host, path) {
            ("file", _) => Self::from_path(path),
            ("open", _) | ("core", "open/file") | (_, "navigate/reference") => {
                Self::from_query(query)
            }
            _ => Err(Self::UNKNOWN_ACTION),
        }
    }

    /// The place of `file=`, `filename=`, `url=` or `path=` (in that order, when a link has more than one), and `line=` and `column=` (or
    /// `col=`), which win over a line and a column at the end of the path.
    fn from_query(query: &str) -> Result<Self, &'static str> {
        let (mut file, mut filename, mut url, mut path) = (None, None, None, None);
        let (mut line, mut column) = (None, None);
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            match name {
                "file" => file = Some(value),
                "filename" => filename = Some(value),
                "url" => url = Some(value),
                "path" => path = Some(value),
                "line" => line = Some(value),
                "column" | "col" => column = Some(value),
                _ => {}
            }
        }
        let named = file
            .or(filename)
            .or(url)
            .or(path)
            .unwrap_or_default();
        let (path, suffix_line, suffix_column) = Self::located(named)?;
        Ok(Self {
            path,
            line: line.map_or(Ok(suffix_line), |line| Self::number(Some(line)))?,
            column: column.map_or(Ok(suffix_column), |column| Self::number(Some(column)))?,
        })
    }

    /// `path` is what follows the `/` after `file`: the path without its first slash, and the line and the column after it.
    fn from_path(path: &str) -> Result<Self, &'static str> {
        let (path, line, column) = Self::located(&format!("/{path}"))?;
        Ok(Self { path, line, column })
    }

    /// The path in `encoded`, and the line and the column at the end of it, `:12` or `:12:5`, which are 1 when there are none. They are
    /// looked for once it is decoded: a tool that encodes the whole of what it makes encodes the colons.
    fn located(encoded: &str) -> Result<(PathBuf, usize, usize), &'static str> {
        if encoded.is_empty() || encoded == "/" {
            return Err(Self::NO_FILE);
        }
        let decoded = Self::decode(encoded).ok_or(Self::NOT_TEXT)?;
        if decoded.contains('\0') {
            return Err(Self::NOT_TEXT);
        }
        let (mut name, mut numbers) = (decoded.as_str(), Vec::new());
        // From the right, at most two: a name may hold colons and end in digits itself.
        while numbers.len() < 2
            && let Some((before, last)) = name.rsplit_once(':')
            && !last.is_empty()
            && last.bytes().all(|byte| byte.is_ascii_digit())
        {
            numbers.push(last);
            name = before;
        }
        numbers.reverse();
        let line = Self::number(numbers.first().copied())?;
        let column = Self::number(numbers.get(1).copied())?;
        // The URL of a file names it: `file:///work/a.vue`, or `file://localhost/work/a.vue`.
        let name = name
            .strip_prefix("file://")
            .map_or(name, |rest| rest.strip_prefix("localhost").unwrap_or(rest));
        if name.is_empty() || name == "/" {
            return Err(Self::NO_FILE);
        }
        let path = PathBuf::from(name);
        path.is_absolute()
            .then_some((path, line, column))
            .ok_or(Self::NOT_ABSOLUTE)
    }

    /// A line or a column: from 1, and a missing one or one of 0 is 1.
    fn number(text: Option<&str>) -> Result<usize, &'static str> {
        match text {
            None => Ok(1),
            Some(text) => text
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| text.parse::<usize>().ok())
                .flatten()
                .map(|number| number.max(1))
                .ok_or(Self::NOT_A_NUMBER),
        }
    }

    /// `text` without its percent-encoding; `None` for an escape that is not whole and for bytes that are not UTF-8. A `+` is a plus: it
    /// is a space only in a form, and what makes this link encodes a space as `%20`.
    fn decode(text: &str) -> Option<String> {
        let bytes = text.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%' {
                let pair = bytes.get(at + 1..at + 3)?;
                let digits = std::str::from_utf8(pair).ok()?;
                decoded.push(u8::from_str_radix(digits, 16).ok()?);
                at += 3;
            } else {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
        String::from_utf8(decoded).ok()
    }

    /// The byte of `line` (its text without the line break) that the column `column` (from 1, in UTF-16 units) is at: the end of the line
    /// for a column past it, and the start of a character for a column that is in the middle of one. Reads the line as far as the column.
    pub fn byte_column(line: &str, column: usize) -> usize {
        let wanted = column.saturating_sub(1);
        let mut units = 0;
        for (at, character) in line.char_indices() {
            let next = units + character.len_utf16();
            if next > wanted {
                return at;
            }
            units = next;
        }
        line.len()
    }
}

#[cfg(test)]
#[path = "tests/place.rs"]
mod tests;
