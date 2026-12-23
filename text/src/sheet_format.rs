//! What the formatter of a stylesheet leaves undone: the gaps between the rules, which it keeps as large as they are.

/// The rules of the gaps.
pub struct SheetFormat;

impl SheetFormat {
    /// `sheet` with one blank line where there were several, except in a comment or a string. `None` where there is nothing to do.
    pub fn tidied(sheet: &str) -> Option<String> {
        let mut out = String::with_capacity(sheet.len());
        let mut inside = Inside::Code;
        let mut after_blank = false;
        for line in sheet.split_inclusive('\n') {
            let blank = inside == Inside::Code && line.trim().is_empty();
            if !(blank && after_blank) {
                out.push_str(line);
            }
            after_blank = blank;
            inside = inside.after(line);
        }
        (out.len() != sheet.len()).then_some(out)
    }
}

/// What the start of a line is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Code,
    Comment,
    /// A string that goes on from the line before, and the quote that ends it.
    Text(u8),
}

impl Inside {
    /// What the line after `line` begins in, where `line` begins in `self`. A `//` is not looked for: what is after it can only make
    /// a gap be left as it is.
    fn after(mut self, line: &str) -> Self {
        let line = line.trim_end_matches(['\n', '\r']).as_bytes();
        let mut at = 0;
        while at < line.len() {
            let next = line.get(at + 1);
            at += 1;
            match self {
                Self::Code => match line[at - 1] {
                    b'/' if next == Some(&b'*') => {
                        self = Self::Comment;
                        at += 1;
                    }
                    quote @ (b'"' | b'\'') => self = Self::Text(quote),
                    b'\\' => at += 1,
                    _ => {}
                },
                Self::Comment if line[at - 1] == b'*' && next == Some(&b'/') => {
                    self = Self::Code;
                    at += 1;
                }
                Self::Comment => {}
                Self::Text(_) if line[at - 1] == b'\\' => {
                    if next.is_none() {
                        return self;
                    }
                    at += 1;
                }
                Self::Text(quote) if line[at - 1] == quote => self = Self::Code,
                Self::Text(_) => {}
            }
        }
        // A string ends with its line, unless the line break is escaped.
        match self {
            Self::Text(_) => Self::Code,
            inside => inside,
        }
    }
}

#[cfg(test)]
#[path = "tests/sheet_format.rs"]
mod tests;
