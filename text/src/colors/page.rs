//! The colors of a page: those of its `<style>`s, of its `style` attributes, and of the attributes that are a color.

use super::WrittenColor;
use super::sheet::{self, after};

/// The attributes whose whole value is a color: those of SVG, and the old ones of HTML.
const COLOR_ATTRIBUTES: [&str; 8] = ["fill", "stroke", "color", "bgcolor", "stop-color", "flood-color", "lighting-color", "text"];
/// The elements whose content is text, whatever is in it.
const RAW: [&str; 3] = ["script", "textarea", "title"];

pub(super) fn read(text: &str, found: &mut Vec<WrittenColor>) {
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(open) = text[at..].find('<').map(|open| at + open) {
        if text[open..].starts_with("<!--") {
            at = after(text, open + 4, "-->");
            continue;
        }
        let name_end = end_of(bytes, open + 1, |byte| byte.is_ascii_alphanumeric() || byte == b'-');
        let name = &text[open + 1..name_end];
        if name.is_empty() {
            at = open + 1;
            continue;
        }
        at = attributes(text, name_end, found);
        let is_style = name.eq_ignore_ascii_case("style");
        if is_style || RAW.iter().any(|raw| name.eq_ignore_ascii_case(raw)) {
            let end = closing(text, at, name);
            if is_style {
                sheet::read(&text[at..end], at, false, found);
            }
            at = end;
        }
    }
}

/// Reads the attributes of a tag from `at`, and gives the byte after the tag.
fn attributes(text: &str, mut at: usize, found: &mut Vec<WrittenColor>) -> usize {
    let bytes = text.as_bytes();
    loop {
        at = end_of(bytes, at, |byte| byte.is_ascii_whitespace() || byte == b'/');
        match bytes.get(at) {
            None => return at,
            Some(b'>') => return at + 1,
            // A tag that is being typed, and the one after it.
            Some(b'<') => return at,
            Some(_) => {}
        }
        let name_end = end_of(bytes, at + 1, |byte| !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/' | b'<'));
        // The first byte is taken whatever it is, and what follows it may be the rest of its character.
        let name = text.get(at..name_end).unwrap_or_default();
        let equals = end_of(bytes, name_end, |byte| byte.is_ascii_whitespace());
        if bytes.get(equals) != Some(&b'=') {
            at = name_end;
            continue;
        }
        let start = end_of(bytes, equals + 1, |byte| byte.is_ascii_whitespace());
        let value = match bytes.get(start) {
            Some(&quote @ (b'"' | b'\'')) => start + 1..end_of(bytes, start + 1, |byte| byte != quote),
            _ => start..end_of(bytes, start, |byte| !byte.is_ascii_whitespace() && byte != b'>'),
        };
        at = (value.end + usize::from(value.start > start)).min(bytes.len());
        let written = &text[value.clone()];
        if name.eq_ignore_ascii_case("style") {
            sheet::read(written, value.start, false, found);
        } else if COLOR_ATTRIBUTES.iter().any(|known| name.eq_ignore_ascii_case(known)) {
            let from = value.start + (written.len() - written.trim_start().len());
            sheet::push(text, 0, from..from + written.trim().len(), found);
        }
    }
}

/// Where the closing tag of the element `name` begins, from `from`, or the end of the text.
fn closing(text: &str, from: usize, name: &str) -> usize {
    let bytes = text.as_bytes();
    let mut at = from;
    while let Some(open) = text[at..].find("</").map(|open| at + open) {
        let named = bytes.get(open + 2..open + 2 + name.len());
        if named.is_some_and(|named| named.eq_ignore_ascii_case(name.as_bytes())) {
            return open;
        }
        at = open + 2;
    }
    text.len()
}

/// The first byte from `from` that is not `inside`, or the end.
fn end_of(bytes: &[u8], from: usize, inside: impl Fn(u8) -> bool) -> usize {
    let from = from.min(bytes.len());
    bytes[from..].iter().position(|&byte| !inside(byte)).map_or(bytes.len(), |at| from + at)
}
