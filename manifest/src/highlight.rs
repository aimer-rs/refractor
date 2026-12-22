//! Semantic color scheme overlay for `.toml` files (`Cargo.toml`, `Aimer.toml`, and Rust tooling
//! configs), mirroring `AimerRustVsCode`'s `cargo-tokens.js`: distinct colors for table headers,
//! crate names, properties, feature names, version strings, and booleans.

use std::cell::RefCell;
use std::ops::Range;

use aimer::input::input::{SpanStyle, StyledRange, TextSnapshot};
use aimer::{Color, FontWeight};

use super::scan::{Entry, EntryKind, Kind, Scan, Value};
use refractor_base::settings::ThemeMode;

/// Maximum file size scanned for semantic TOML coloring.
const MAX_BYTES: usize = 512 * 1024;

const DEP_SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// Semantic token role in a TOML file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TomlToken {
    /// Table header segment (`[package]`, `[dependencies]`, `[[bin]]`).
    Namespace,
    /// Dependency crate name (`serde` in `serde = "1"` or `[dependencies.serde]`).
    Crate,
    /// Regular key / property (`name`, `edition`, `opt-level`).
    Property,
    /// Feature name (keys under `[features]`, items in `features = [...]`).
    Feature,
    /// Version string (`version = "1.0"`, `rust-version = "1.80"`, `serde = "1.0"`).
    Version,
    /// Boolean literal (`true`, `false`).
    Keyword,
}

/// One semantic TOML token with its byte range.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TomlSpan {
    range: Range<usize>,
    token: TomlToken,
}

/// Palette for semantic TOML tokens in dark and light modes, harmonized with Refractor's
/// Rust semantic color scheme (`src/ui/semantic/scheme.rs`).
#[derive(Clone, Copy, Debug)]
struct TomlPalette {
    namespace: Color,
    crate_name: Color,
    property: Color,
    feature: Color,
    version: Color,
    keyword: Color,
}

impl TomlPalette {
    const DARK: Self = Self {
        namespace: Color::Rgb(0xFF, 0xCB, 0x6B),
        crate_name: Color::Rgb(0x82, 0xAA, 0xFF),
        property: Color::Rgb(0xE0, 0x6C, 0x75),
        feature: Color::Rgb(0x73, 0xD6, 0x87),
        version: Color::Rgb(0xD1, 0x9A, 0x66),
        keyword: Color::Rgb(0xF8, 0x5F, 0xCD),
    };

    const LIGHT: Self = Self {
        namespace: Color::Rgb(160, 100, 0),
        crate_name: Color::Rgb(36, 92, 214),
        property: Color::Rgb(214, 70, 60),
        feature: Color::Rgb(24, 140, 52),
        version: Color::Rgb(152, 104, 1),
        keyword: Color::Rgb(190, 40, 150),
    };

    fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::DARK,
            ThemeMode::Light => Self::LIGHT,
        }
    }

    fn style(self, token: TomlToken) -> SpanStyle {
        match token {
            TomlToken::Namespace => SpanStyle::new()
                .color(self.namespace)
                .font_weight(FontWeight::Bold),
            TomlToken::Crate => SpanStyle::new().color(self.crate_name),
            TomlToken::Property => SpanStyle::new().color(self.property),
            TomlToken::Feature => SpanStyle::new().color(self.feature),
            TomlToken::Version => SpanStyle::new().color(self.version),
            TomlToken::Keyword => SpanStyle::new().color(self.keyword),
        }
    }
}

/// Cached semantic TOML highlighter for one editor pane.
#[derive(Default)]
pub struct TomlHighlighter {
    cached: RefCell<Option<(TextSnapshot, Vec<TomlSpan>)>>,
}

impl TomlHighlighter {
    /// Overlays semantic TOML colors onto `base` for the visible byte `window`.
    pub fn overlay(
        &self,
        base: Vec<StyledRange>,
        text: &TextSnapshot,
        window: Range<usize>,
        mode: ThemeMode,
    ) -> Vec<StyledRange> {
        if window.is_empty() || text.is_empty() || text.len() > MAX_BYTES {
            return base;
        }
        let spans = self.spans_of(text);
        if spans.is_empty() {
            return base;
        }
        let first = spans.partition_point(|s| s.range.end <= window.start);
        let visible: Vec<(Range<usize>, TomlToken)> = spans[first..]
            .iter()
            .take_while(|s| s.range.start < window.end)
            .filter_map(|s| {
                let start = s.range.start.max(window.start);
                let end = s.range.end.min(window.end);
                (start < end).then_some((start..end, s.token))
            })
            .collect();
        if visible.is_empty() {
            return base;
        }

        let palette = TomlPalette::for_mode(mode);
        let mut out = Vec::with_capacity(base.len() + visible.len() * 2);
        for run in base {
            let mut from = run.range.start;
            let idx = visible.partition_point(|(r, _)| r.end <= run.range.start);
            for (vrange, _) in &visible[idx..] {
                if vrange.start >= run.range.end {
                    break;
                }
                if from < vrange.start {
                    out.push(StyledRange::new(from..vrange.start, run.style));
                }
                from = from.max(vrange.end);
            }
            if from < run.range.end {
                out.push(StyledRange::new(from..run.range.end, run.style));
            }
        }
        out.extend(
            visible
                .into_iter()
                .map(|(range, token)| StyledRange::new(range, palette.style(token))),
        );
        out.sort_by_key(|run| run.range.start);
        out
    }

    fn spans_of(&self, text: &TextSnapshot) -> Vec<TomlSpan> {
        if let Some((kept, spans)) = self.cached.borrow().as_ref()
            && kept.ptr_eq(text)
        {
            return spans.clone();
        }
        let whole = text.slice(0..text.len());
        let scan = Scan::of(&whole);
        let spans = classify_entries(&whole, &scan.entries);
        *self.cached.borrow_mut() = Some((text.clone(), spans.clone()));
        spans
    }
}

/// Returns the index of the crate segment if `names` is inside a dependency section
/// (`[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, `[workspace.dependencies]`,
/// `[target.<cfg>.dependencies]`, `[patch.<source>]`).
fn dependency_crate_index(names: &[&str]) -> Option<usize> {
    match names {
        [first, ..] if DEP_SECTIONS.contains(first) => Some(1),
        ["workspace", "dependencies", ..] => Some(2),
        ["target", _, third, ..] if DEP_SECTIONS.contains(third) => Some(3),
        ["patch", _, ..] => Some(2),
        _ => None,
    }
}

fn is_quoted_segment(src: &str, span: &Range<usize>) -> bool {
    span.start > 0 && matches!(src.as_bytes().get(span.start - 1), Some(b'"' | b'\''))
}

fn classify_entries(src: &str, entries: &[Entry]) -> Vec<TomlSpan> {
    let mut out = Vec::new();
    for entry in entries {
        let names: Vec<&str> = entry
            .segments
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        let crate_idx = dependency_crate_index(&names);
        let is_features_section = names.first() == Some(&"features");

        match entry.kind {
            EntryKind::Header => {
                for (idx, seg) in entry.segments.iter().enumerate() {
                    let Some(span) = seg.span.clone() else {
                        continue;
                    };
                    if is_quoted_segment(src, &span) {
                        continue;
                    }
                    let token = if crate_idx == Some(idx) {
                        TomlToken::Crate
                    } else {
                        TomlToken::Namespace
                    };
                    out.push(TomlSpan { range: span, token });
                }
            }
            EntryKind::Key => {
                for (idx, seg) in entry
                    .segments
                    .iter()
                    .enumerate()
                    .skip(entry.section_len)
                {
                    let Some(span) = seg.span.clone() else {
                        continue;
                    };
                    let token = if crate_idx == Some(idx) {
                        TomlToken::Crate
                    } else if is_features_section && idx == 1 {
                        TomlToken::Feature
                    } else {
                        TomlToken::Property
                    };
                    out.push(TomlSpan { range: span, token });
                }

                if let Some(value) = &entry.value {
                    let last_key = names.last().copied().unwrap_or("");
                    let is_dep_version_shorthand =
                        crate_idx.is_some_and(|ci| names.len() == ci + 1);
                    let is_version_key =
                        matches!(last_key, "version" | "rust-version") || is_dep_version_shorthand;
                    let is_feature_val = last_key == "features" || is_features_section;
                    emit_value_tokens(value, is_version_key, is_feature_val, &mut out);
                }
            }
        }
    }
    out.sort_by_key(|s| (s.range.start, s.range.end));
    // Remove any accidental overlapping ranges, keeping the first.
    let mut deduped: Vec<TomlSpan> = Vec::with_capacity(out.len());
    for span in out {
        if deduped
            .last()
            .is_some_and(|prev| span.range.start < prev.range.end)
        {
            continue;
        }
        deduped.push(span);
    }
    deduped
}

fn emit_value_tokens(value: &Value, is_version: bool, is_feature: bool, out: &mut Vec<TomlSpan>) {
    match &value.kind {
        Kind::String => {
            if is_version {
                out.push(TomlSpan {
                    range: value.span.clone(),
                    token: TomlToken::Version,
                });
            } else if is_feature {
                out.push(TomlSpan {
                    range: value.span.clone(),
                    token: TomlToken::Feature,
                });
            }
        }
        Kind::Boolean => {
            out.push(TomlSpan {
                range: value.span.clone(),
                token: TomlToken::Keyword,
            });
        }
        Kind::Array(items) => {
            for item in items {
                emit_value_tokens(item, is_version, is_feature, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_headers_crates_features_versions_properties_and_booleans() {
        let src = "[package]\nname = \"app\"\nversion = \"1.2.3\"\n\n[dependencies]\nserde = { version = \"1.0\", features = [\"derive\"], optional = true }\nanyhow = \"1.0\"\n\n[features]\ndefault = [\"serde\"]\n";
        let scan = Scan::of(src);
        let spans = classify_entries(src, &scan.entries);
        let token_of = |needle: &str| {
            let start = src.find(needle).expect("needle in src");
            spans
                .iter()
                .find(|s| s.range.start == start)
                .map(|s| s.token)
        };
        assert_eq!(token_of("package"), Some(TomlToken::Namespace));
        assert_eq!(token_of("name"), Some(TomlToken::Property));
        assert_eq!(token_of("\"1.2.3\""), Some(TomlToken::Version));
        assert_eq!(token_of("serde"), Some(TomlToken::Crate));
        assert_eq!(token_of("\"derive\""), Some(TomlToken::Feature));
        assert_eq!(token_of("true"), Some(TomlToken::Keyword));
        assert_eq!(token_of("anyhow"), Some(TomlToken::Crate));
        assert_eq!(token_of("default"), Some(TomlToken::Feature));
    }

    #[test]
    fn overlay_clips_to_visible_window_and_applies_palette_styles() {
        let src = "[package]\nname = \"app\"\n";
        let snap = TextSnapshot::from_text(src);
        let hl = TomlHighlighter::default();
        let out = hl.overlay(Vec::new(), &snap, 0..10, ThemeMode::Dark);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].range, 1..8);
        assert_eq!(out[0].style.color, Some(TomlPalette::DARK.namespace));
        assert_eq!(out[0].style.font_weight, Some(FontWeight::Bold));
    }
}
