//! The colors of Rust code: the constructors of Aimer's `Color` that are given numbers, and its constants.

use aimer::Color;
use aimer::picker::{ColorNotation, hsl_of};

use super::{Form, WrittenColor};

/// How Rust writes a color: a function of `Color`, or a constant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RustForm {
    maker: Maker,
    /// Whether the numbers are hexadecimal, and in which case.
    digits: Digits,
    /// Whether the number of a `Hex` has the two digits that it does not read before the color.
    padded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Maker {
    Rgb,
    Rgba,
    Hex,
    HexA,
    Hsl,
    Hsla,
    Gray8,
    Grayscale,
    Constant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Digits {
    Decimal,
    Lower,
    Upper,
}

impl Digits {
    /// How the numbers of `text` are written. One with no letters is taken to have capitals.
    fn of(text: &str) -> Self {
        let Some(first) = text.find("0x") else {
            return Self::Decimal;
        };
        let written = text[first..].bytes().filter(|byte| matches!(byte, b'a'..=b'f' | b'A'..=b'F'));
        if written.clone().next().is_some_and(|byte| byte.is_ascii_lowercase()) { Self::Lower } else { Self::Upper }
    }

    fn write(self, value: u32, width: usize) -> String {
        match self {
            Self::Decimal => value.to_string(),
            Self::Lower => format!("0x{value:0width$x}"),
            Self::Upper => format!("0x{value:0width$X}"),
        }
    }
}

const CONSTANTS: [(&str, Color); 13] = [
    ("RED", Color::RED),
    ("GREEN", Color::GREEN),
    ("BLUE", Color::BLUE),
    ("WHITE", Color::WHITE),
    ("BLACK", Color::BLACK),
    ("YELLOW", Color::YELLOW),
    ("CYAN", Color::CYAN),
    ("MAGENTA", Color::MAGENTA),
    ("GRAY", Color::GRAY),
    ("ORANGE", Color::ORANGE),
    ("PURPLE", Color::PURPLE),
    ("BROWN", Color::BROWN),
    ("Transparent", Color::Transparent),
];

impl RustForm {
    /// The color that `name` makes of `arguments`, which are none for a constant.
    fn parse(name: &str, arguments: Option<&str>) -> Option<(Color, Self)> {
        let Some(arguments) = arguments else {
            let (_, color) = CONSTANTS.iter().find(|(constant, _)| *constant == name)?;
            return Some((*color, Self { maker: Maker::Constant, digits: Digits::Decimal, padded: false }));
        };
        let given = arguments.trim_end();
        let given: Vec<&str> = given.strip_suffix(',').unwrap_or(given).split(',').map(str::trim).collect();
        let byte = |index: usize| u8::try_from(whole(given[index])?).ok();
        let share = |index: usize| fraction(given[index]).filter(|share| (0.0..=1.0).contains(share));
        let (maker, color) = match (name, given.len()) {
            ("Rgb", 3) => (Maker::Rgb, Color::Rgb(byte(0)?, byte(1)?, byte(2)?)),
            ("Rgba", 4) => (Maker::Rgba, Color::Rgba(byte(0)?, byte(1)?, byte(2)?, byte(3)?)),
            ("Hex", 1) => (Maker::Hex, Color::Hex(whole(given[0])?)),
            ("HexA", 1) => (Maker::HexA, Color::HexA(whole(given[0])?)),
            ("Hsl", 3) => (Maker::Hsl, Color::Hsl(fraction(given[0])?, share(1)?, share(2)?)),
            ("Hsla", 4) => (Maker::Hsla, Color::Hsla(fraction(given[0])?, share(1)?, share(2)?, share(3)?)),
            ("Gray8", 1) => (Maker::Gray8, Color::Gray8(byte(0)?)),
            ("Grayscale", 2) => (Maker::Grayscale, Color::Grayscale(byte(0)?, byte(1)?)),
            _ => return None,
        };
        let padded = maker == Maker::Hex && given[0].bytes().filter(|byte| *byte != b'_').count() == "0xFFFFFFFF".len();
        Some((color, Self { maker, digits: Digits::of(arguments), padded }))
    }

    pub(super) fn notation(&self) -> ColorNotation {
        match self.maker {
            Maker::Hex | Maker::HexA => ColorNotation::Hex,
            Maker::Hsl | Maker::Hsla => ColorNotation::Hsl,
            Maker::Rgb | Maker::Rgba | Maker::Gray8 | Maker::Grayscale | Maker::Constant => ColorNotation::Rgb,
        }
    }

    pub(super) fn write(&self, color: Color) -> String {
        let (red, green, blue, alpha) = color.to_rgba();
        let opaque = alpha == u8::MAX;
        let gray = red == green && green == blue;
        let byte = |value: u8| self.digits.write(u32::from(value), 2);
        // A number that is a whole color is hexadecimal whatever it was.
        let hex = if self.digits == Digits::Decimal { Digits::Upper } else { self.digits };
        let rgb = color.as_u32() & 0x00FF_FFFF;
        match self.maker {
            Maker::Hex if opaque && self.padded => format!("Hex({})", hex.write(color.as_u32(), 8)),
            Maker::Hex if opaque => format!("Hex({})", hex.write(rgb, 6)),
            Maker::Hex | Maker::HexA => format!("HexA({})", hex.write((rgb << 8) | u32::from(alpha), 8)),
            Maker::Hsl if opaque => format!("Hsl({})", hsl_text(color)),
            Maker::Hsl | Maker::Hsla => {
                let share = f32::from(alpha) / 255.0;
                let share = shortest(2..=3, share, |share| (share * 255.0).round() as u8 == alpha);
                format!("Hsla({}, {share})", hsl_text(color))
            }
            Maker::Gray8 if opaque && gray => format!("Gray8({})", byte(red)),
            Maker::Gray8 | Maker::Grayscale if gray => format!("Grayscale({}, {})", byte(red), byte(alpha)),
            Maker::Rgb | Maker::Gray8 | Maker::Grayscale | Maker::Constant if opaque => {
                format!("Rgb({}, {}, {})", byte(red), byte(green), byte(blue))
            }
            _ => format!("Rgba({}, {}, {}, {})", byte(red), byte(green), byte(blue), byte(alpha)),
        }
    }
}

/// The hue, the saturation and the lightness of `color`, in as few decimals as make the same color.
fn hsl_text(color: Color) -> String {
    let (hue, saturation, lightness) = hsl_of(color);
    let written = |decimals: usize| {
        let [hue, saturation, lightness] = [(hue, decimals.saturating_sub(2)), (saturation, decimals), (lightness, decimals)]
            .map(|(value, decimals)| float(value, decimals));
        (Color::Hsl(hue.parse().ok()?, saturation.parse().ok()?, lightness.parse().ok()?) == color.with_opacity(u8::MAX))
            .then(|| format!("{hue}, {saturation}, {lightness}"))
    };
    (2..=5).find_map(written).unwrap_or_else(|| format!("{hue:?}, {saturation:?}, {lightness:?}"))
}

fn shortest(decimals: std::ops::RangeInclusive<usize>, value: f32, says: impl Fn(f32) -> bool) -> String {
    decimals
        .map(|decimals| float(value, decimals))
        .find(|text| text.parse().is_ok_and(&says))
        .unwrap_or_else(|| format!("{value:?}"))
}

/// `value` in at most so many decimals, and at least the one that makes it a float.
fn float(value: f32, decimals: usize) -> String {
    let text = format!("{value:.*}", decimals.max(1));
    let short = text.trim_end_matches('0');
    if short.ends_with('.') { format!("{short}0") } else { short.to_owned() }
}

/// A whole number as Rust writes it.
fn whole(text: &str) -> Option<u32> {
    let text = ["_u8", "_u32", "u8", "u32"].iter().find_map(|kind| text.strip_suffix(kind)).unwrap_or(text);
    let (digits, radix) = match text.get(..2) {
        Some("0x") => (&text[2..], 16),
        Some("0b") => (&text[2..], 2),
        Some("0o") => (&text[2..], 8),
        _ => (text, 10),
    };
    if !digits.starts_with(|first: char| first.is_digit(radix)) {
        return None;
    }
    u32::from_str_radix(&digits.replace('_', ""), radix).ok()
}

/// A float as Rust writes it, which has a point or says that it is one.
fn fraction(text: &str) -> Option<f32> {
    let digits = text.strip_suffix("f32").map(|digits| digits.trim_end_matches('_'));
    if digits.is_none() && !text.contains('.') {
        return None;
    }
    let digits = digits.unwrap_or(text);
    let written = digits.starts_with(|first: char| first.is_ascii_digit()) && digits.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'_'));
    written.then(|| digits.replace('_', "").parse().ok()).flatten()
}

/// Whether a path that begins with `root` leads to what may be Aimer's: its own crates, or a module of the project that says it again.
fn may_be_ours(root: &str) -> bool {
    root.starts_with("aimer") || matches!(root, "crate" | "self" | "super")
}

/// Reads the code `text` into `found`. The `Color` of another crate, which a `use` brings into the file, makes it a file of none.
pub(super) fn read(text: &str, found: &mut Vec<WrittenColor>) {
    let bytes = text.as_bytes();
    let mut at = 0;
    // Where the path that is being read begins: the first name of it.
    let mut path: Option<std::ops::Range<usize>> = None;
    while at < bytes.len() {
        let byte = bytes[at];
        if is_name(byte) && !byte.is_ascii_digit() {
            let end = name_end(bytes, at);
            let word = &text[at..end];
            // `r"…"`, `br#"…"#` and the like.
            if matches!(word, "r" | "br" | "cr" | "b" | "c") && matches!(bytes.get(end), Some(b'"' | b'#')) {
                at = if word.ends_with('r') { after_raw(text, end) } else { after_quoted(bytes, end + 1) };
                path = None;
                continue;
            }
            if word == "use" {
                let stop = text[end..].find(';').map_or(text.len(), |stop| end + stop);
                if brings_another(&text[end..stop]) {
                    found.clear();
                    return;
                }
                at = stop;
                path = None;
                continue;
            }
            let root = path.clone().unwrap_or(at..end);
            let next = skip_blanks(bytes, end);
            if !text[next..].starts_with("::") {
                path = None;
                at = end;
                continue;
            }
            let after = skip_blanks(bytes, next + 2);
            if word == "Color" && (root.start == at || may_be_ours(&text[root.clone()])) {
                at = push(text, root.start, after, found);
                path = None;
            } else {
                path = Some(root);
                at = after;
            }
            continue;
        }
        path = None;
        at = match byte {
            b'/' if bytes.get(at + 1) == Some(&b'/') => super::sheet::after(text, at + 2, "\n"),
            b'/' if bytes.get(at + 1) == Some(&b'*') => after_comment(bytes, at + 2),
            b'"' => after_quoted(bytes, at + 1),
            b'\'' => after_apostrophe(text, at + 1),
            // A number, whose suffix is not a name.
            _ if byte.is_ascii_digit() => name_end(bytes, at),
            _ => at + 1,
        };
    }
}

/// Adds the color whose function or constant is named at `name`, if it is one, and gives where to read on.
fn push(text: &str, start: usize, name: usize, found: &mut Vec<WrittenColor>) -> usize {
    let bytes = text.as_bytes();
    let end = name_end(bytes, name);
    let open = skip_blanks(bytes, end);
    let called = bytes.get(open) == Some(&b'(');
    let close = called.then(|| text[open..].find(')').map(|close| open + close)).flatten();
    if called && close.is_none() {
        return end;
    }
    let arguments = close.map(|close| &text[open + 1..close]);
    let stop = close.map_or(end, |close| close + 1);
    match RustForm::parse(&text[name..end], arguments) {
        Some((color, form)) => {
            found.push(WrittenColor { at: start, range: name..stop, color, form: Form::Rust(form) });
            stop
        }
        // What is in the parentheses may have a color of its own.
        None => end,
    }
}

/// Whether what a `use` says brings a `Color` into the file that is not Aimer's.
fn brings_another(path: &str) -> bool {
    let path = path.trim_start().trim_start_matches("::");
    let root = &path[..name_end(path.as_bytes(), 0)];
    !may_be_ours(root)
        && path
            .split(|letter: char| !(letter.is_alphanumeric() || letter == '_'))
            .any(|word| word == "Color")
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

fn name_end(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|&byte| !is_name(byte)).map_or(bytes.len(), |at| from + at)
}

fn skip_blanks(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|byte| !byte.is_ascii_whitespace()).map_or(bytes.len(), |at| from + at)
}

/// The byte after a comment, which may have others in it.
fn after_comment(bytes: &[u8], mut at: usize) -> usize {
    let mut depth = 1;
    while depth > 0 && at < bytes.len() {
        match (bytes[at], bytes.get(at + 1)) {
            (b'/', Some(b'*')) => (depth, at) = (depth + 1, at + 2),
            (b'*', Some(b'/')) => (depth, at) = (depth - 1, at + 2),
            _ => at += 1,
        }
    }
    at
}

fn after_quoted(bytes: &[u8], mut at: usize) -> usize {
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' => at += 2,
            b'"' => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

/// The byte after a raw string whose first `#` or quote is at `from`. A raw name, `r#type`, is not one.
fn after_raw(text: &str, from: usize) -> usize {
    let hashes = text[from..].bytes().take_while(|&byte| byte == b'#').count();
    if text.as_bytes().get(from + hashes) != Some(&b'"') {
        return from + hashes.max(1);
    }
    super::sheet::after(text, from + hashes + 1, &format!("\"{}", "#".repeat(hashes)))
}

/// The byte after what an apostrophe begins: a character, or a lifetime, which is only the apostrophe.
fn after_apostrophe(text: &str, from: usize) -> usize {
    let mut letters = text[from..].chars();
    match letters.next() {
        Some('\\') => super::sheet::after(text, (from + 2).min(text.len()), "'"),
        Some(letter) if letters.next() == Some('\'') => from + letter.len_utf8() + 1,
        _ => from,
    }
}
