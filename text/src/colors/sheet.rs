//! The colors of a stylesheet, or of the declarations of a `style` attribute.

use aimer::Color;
use aimer::picker::ColorNotation;

use super::{Form, WrittenColor};

/// How CSS writes a color.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CssForm {
    pub(super) notation: ColorNotation,
    /// Whether the letters of a hexadecimal one are capitals.
    upper: bool,
    /// Whether a hexadecimal one has a digit for each channel, where that says it.
    short: bool,
    /// Whether what is in a function is apart by spaces and not by commas.
    spaced: bool,
}

impl CssForm {
    /// The color that is `text` and nothing more, and how it is written.
    pub(super) fn parse(text: &str) -> Option<(Color, Self)> {
        let (color, notation) = ColorNotation::parse(text)?;
        let hex = text.strip_prefix('#');
        let has = |what: fn(&u8) -> bool| hex.is_some_and(|digits| digits.as_bytes().iter().any(what));
        let form = Self {
            notation,
            upper: has(u8::is_ascii_uppercase) && !has(u8::is_ascii_lowercase),
            short: hex.is_some_and(|digits| digits.len() < 6),
            spaced: text.contains('(') && !text.contains(','),
        };
        Some((color, form))
    }

    pub(super) fn write(&self, color: Color) -> String {
        let text = self.notation.format(color);
        if self.notation == ColorNotation::Hex {
            return self.write_hex(&text);
        }
        match text.split_once('(') {
            Some((name, arguments)) if self.spaced => {
                // The newer functions are named without the `a`, and have what is seen through after a slash.
                let mut arguments = arguments.trim_end_matches(')').split(", ");
                let mut text = format!("{}(", name.trim_end_matches('a'));
                for (index, channel) in arguments.by_ref().take(3).enumerate() {
                    text.push_str(if index == 0 { "" } else { " " });
                    text.push_str(channel);
                }
                if let Some(alpha) = arguments.next() {
                    text.push_str(" / ");
                    text.push_str(alpha);
                }
                text.push(')');
                text
            }
            _ => text,
        }
    }

    fn write_hex(&self, text: &str) -> String {
        let digits = text[1..].as_bytes();
        let doubled = digits.chunks_exact(2).all(|pair| pair[0] == pair[1]);
        let mut text = if self.short && doubled {
            std::iter::once('#').chain(digits.iter().step_by(2).map(|&digit| char::from(digit))).collect()
        } else {
            text.to_owned()
        };
        if self.upper {
            text.make_ascii_uppercase();
        }
        text
    }
}

/// Reads the sheet `text`, which begins at the byte `base` of the whole, into `found`. `lines` says whether `//` begins a comment.
///
/// A color is one in a value, which is what is between a `:` and the end of the statement. What turns out to be a selector, because a
/// `{` follows it, has none: the `#fed` of `a:hover #fed {` is an id.
pub(super) fn read(text: &str, base: usize, lines: bool, found: &mut Vec<WrittenColor>) {
    let bytes = text.as_bytes();
    let mut at = 0;
    // How many there were before the statement, and whether it is past its `:` and can name a color.
    let mut before = found.len();
    let (mut in_value, mut names) = (false, true);
    let mut property = 0..0;
    while at < bytes.len() {
        match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'*') => at = after(text, at + 2, "*/"),
            b'/' if lines && bytes.get(at + 1) == Some(&b'/') => at = after(text, at + 2, "\n"),
            quote @ (b'"' | b'\'') => at = after_string(bytes, at + 1, quote),
            // What is escaped is a character, of as many bytes as it has.
            b'\\' => at += 1 + text[at + 1..].chars().next().map_or(0, char::len_utf8),
            b'{' => {
                found.truncate(before);
                in_value = false;
                at += 1;
            }
            b';' | b'}' => {
                before = found.len();
                in_value = false;
                at += 1;
            }
            b':' => {
                if !in_value {
                    in_value = true;
                    names = names_a_color(&text[property.clone()]);
                }
                at += 1;
            }
            // `#{…}` of SCSS is put in the text it is in, which is then none that can be read.
            b'#' if bytes.get(at + 1) == Some(&b'{') => at = after(text, at + 2, "}"),
            b'#' => {
                let end = word_end(bytes, at + 1);
                if in_value {
                    push(text, base, at..end, found);
                }
                at = end;
            }
            // A variable, and not the name of a color.
            b'$' | b'@' => at = word_end(bytes, at + 1),
            byte if is_word(byte) => {
                let end = word_end(bytes, at);
                let word = &text[at..end];
                if !in_value {
                    property = at..end;
                }
                if bytes.get(end) != Some(&b'(') {
                    if in_value && names {
                        push(text, base, at..end, found);
                    }
                    at = end;
                } else if word.eq_ignore_ascii_case("url") {
                    let from = end + 1;
                    let quoted = matches!(bytes.get(from), Some(b'"' | b'\''));
                    at = if quoted { from } else { after(text, from, ")") };
                } else {
                    let close = text[end..].find(')').map(|close| end + close + 1);
                    let is_color = close.is_some_and(|close| in_value && push(text, base, at..close, found));
                    at = close.filter(|_| is_color).unwrap_or(end + 1);
                }
            }
            _ => at += 1,
        }
    }
}

/// Whether the words of the value of `property` can be colors: `Black` in a list of fonts is not one.
fn names_a_color(property: &str) -> bool {
    const OTHERS: [&str; 5] = ["font", "animation", "grid", "transition", "will-change"];
    !OTHERS
        .iter()
        .any(|other| property.get(..other.len()).is_some_and(|start| start.eq_ignore_ascii_case(other)))
}

/// Adds the color that is the bytes `range` of `text`, if they are one, and says whether they are.
pub(super) fn push(text: &str, base: usize, range: std::ops::Range<usize>, found: &mut Vec<WrittenColor>) -> bool {
    let Some((color, form)) = CssForm::parse(&text[range.clone()]) else {
        return false;
    };
    let range = base + range.start..base + range.end;
    found.push(WrittenColor { at: range.start, range, color, form: Form::Css(form) });
    true
}

/// The byte after the next `end` from `from`, or the end of the text.
pub(super) fn after(text: &str, from: usize, end: &str) -> usize {
    text.get(from..).and_then(|rest| rest.find(end)).map_or(text.len(), |at| from + at + end.len())
}

/// The byte after a string that ends with `quote`, or where its line ends if it does not.
fn after_string(bytes: &[u8], mut at: usize, quote: u8) -> usize {
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' => at += 2,
            b'\n' => return at,
            _ if byte == quote => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') || !byte.is_ascii()
}

fn word_end(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|&byte| !is_word(byte)).map_or(bytes.len(), |at| from + at)
}
