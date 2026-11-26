//! RustRover-style semantic intelligence for `Cargo.toml`:
//! - Real dependency diagnostics (unknown features, duplicate features, missing `path` crates)
//! - Dependency hover cards (description, resolved/latest version, features, docs/repo links)
//! - Context-aware completions (crate names, real crate versions, real crate features)
//! - Inline resolved/latest version inlay hints

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

use super::check::{Hover, Problem, Severity};
use super::complete::{Candidate, Completion, Place};
use super::crates::{
    cached_crate_names, compare_semver, format_crate_hover, load_lock_versions, resolve_crate,
};
use super::scan::{Entry, EntryKind, Kind, Value};

const DEPENDENCY_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// One parsed dependency declaration extracted from `Scan::entries`.
#[derive(Clone, Debug)]
struct DepDecl<'a> {
    /// Key name in the manifest (may be renamed via `package = "..."`).
    dep_key: &'a str,
    /// Actual crate name (`package` override if set, otherwise `dep_key`).
    crate_name: &'a str,
    /// Byte span of the dependency key segment.
    key_span: Range<usize>,
    /// Declared version string (if any) and its span.
    version: Option<(&'a str, Range<usize>)>,
    /// Declared `path = "..."` string (if any) and its span.
    path: Option<(&'a str, Range<usize>)>,
    /// Declared `features = [...]` items `(feature_name, inner_span)`.
    features: Vec<(&'a str, Range<usize>)>,
    /// Byte offset at the end of the dependency declaration (anchor for version inlay hints).
    inlay_at: usize,
    /// Whether `workspace = true` is set.
    workspace: bool,
}

fn dependency_table_index(names: &[&str]) -> Option<usize> {
    match names {
        [first, ..] if DEPENDENCY_TABLES.contains(first) => Some(0),
        ["workspace", "dependencies", ..] => Some(1),
        ["target", _, third, ..] if DEPENDENCY_TABLES.contains(third) => Some(2),
        _ => None,
    }
}

fn entry_names(entry: &Entry) -> Vec<&str> {
    entry.segments.iter().map(|s| s.name.as_str()).collect()
}

fn string_inner(value: &Value) -> Option<(&str, Range<usize>)> {
    if !matches!(value.kind, Kind::String) {
        return None;
    }
    let start = value.span.start + 1;
    let end = value.span.end.checked_sub(1)?;
    (start <= end).then_some((value.text.as_str(), start..end))
}

/// Extracts all dependency declarations from `entries`, grouping inline fields and `[dependencies.foo]` tables.
fn collect_dependencies<'a>(entries: &'a [Entry]) -> Vec<DepDecl<'a>> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, DepDecl<'a>> = HashMap::new();

    for entry in entries {
        let names = entry_names(entry);
        let Some(table_idx) = dependency_table_index(&names) else {
            continue;
        };
        let Some(dep_seg) = entry.segments.get(table_idx + 1) else {
            continue;
        };
        let dep_key = dep_seg.name.as_str();
        let group_key = format!("{}::{}", names[..=table_idx].join("."), dep_key);
        let key_span = dep_seg.span.clone().unwrap_or(0..0);

        let decl = map.entry(group_key.clone()).or_insert_with(|| {
            order.push(group_key);
            DepDecl {
                dep_key,
                crate_name: dep_key,
                key_span: key_span.clone(),
                version: None,
                path: None,
                features: Vec::new(),
                inlay_at: key_span.end,
                workspace: false,
            }
        });

        let rest = &names[table_idx + 2..];
        match (rest, &entry.value) {
            ([], Some(val)) if matches!(val.kind, Kind::String) => {
                if let Some((ver, span)) = string_inner(val) {
                    decl.version = Some((ver, span));
                }
                decl.inlay_at = val.span.end;
            }
            ([], Some(val)) => {
                decl.inlay_at = decl.inlay_at.max(val.span.end);
            }
            (["version"], Some(val)) => {
                if let Some((ver, span)) = string_inner(val) {
                    decl.version = Some((ver, span));
                }
                decl.inlay_at = decl.inlay_at.max(val.span.end);
            }
            (["package"], Some(val)) => {
                if let Some((pkg, _)) = string_inner(val) {
                    decl.crate_name = pkg;
                }
            }
            (["path"], Some(val)) => {
                if let Some((p, span)) = string_inner(val) {
                    decl.path = Some((p, span));
                }
                decl.inlay_at = decl.inlay_at.max(val.span.end);
            }
            (["workspace"], Some(val)) if matches!(val.kind, Kind::Boolean) && val.text == "true" => {
                decl.workspace = true;
                decl.inlay_at = decl.inlay_at.max(val.span.end);
            }
            (["features"], Some(val)) => {
                if let Kind::Array(items) = &val.kind {
                    for item in items {
                        if let Some((feat, span)) = string_inner(item) {
                            decl.features.push((feat, span));
                        }
                    }
                }
                decl.inlay_at = decl.inlay_at.max(val.span.end);
            }
            _ => {}
        }
    }

    order
        .into_iter()
        .filter_map(|key| map.remove(&key))
        .collect()
}

/// Runs semantic Cargo dependency diagnostics (unknown features, duplicate features, missing path).
pub fn check_dependencies(entries: &[Entry], manifest_dir: Option<&Path>) -> Vec<Problem> {
    let deps = collect_dependencies(entries);
    let mut problems = Vec::new();

    for dep in deps {
        // 1. Check local `path = "..."` exists and contains a `Cargo.toml`.
        if let (Some((rel, span)), Some(dir)) = (&dep.path, manifest_dir) {
            let target = dir.join(rel);
            if !target.exists() {
                problems.push(Problem {
                    span: span.clone(),
                    severity: Severity::Error,
                    message: format!("path dependency `{rel}` does not exist"),
                });
            } else if target.is_dir() && !target.join("Cargo.toml").is_file() {
                problems.push(Problem {
                    span: span.clone(),
                    severity: Severity::Error,
                    message: format!("no `Cargo.toml` found in `{rel}`"),
                });
            }
        }

        // 2. Check duplicate features.
        let mut seen_feats: HashSet<&str> = HashSet::new();
        for &(feat, ref span) in &dep.features {
            if !seen_feats.insert(feat) {
                problems.push(Problem {
                    span: span.clone(),
                    severity: Severity::Warning,
                    message: format!("duplicate feature `{feat}`"),
                });
            }
        }

        // 3. Validate each requested feature against the real crate's features.
        if !dep.features.is_empty()
            && let Some(info) = resolve_crate(
                dep.crate_name,
                dep.path.as_ref().map(|(p, _)| *p),
                manifest_dir,
            )
            && !info.features.is_empty()
        {
            for &(feat, ref span) in &dep.features {
                if !info.features.iter().any(|known| known == feat) {
                    problems.push(Problem {
                        span: span.clone(),
                        severity: Severity::Error,
                        message: format!(
                            "unknown feature `{feat}` for crate `{}`",
                            info.name
                        ),
                    });
                }
            }
        }
    }

    problems
}

/// Returns a rich dependency hover card if byte `at` lies on a dependency name, version, or feature.
pub fn hover_dependency(
    entries: &[Entry],
    at: usize,
    manifest_dir: Option<&Path>,
) -> Option<Hover> {
    let deps = collect_dependencies(entries);
    for dep in deps {
        let on_key = dep.key_span.start <= at && at < dep.key_span.end;
        let on_version = dep
            .version
            .as_ref()
            .is_some_and(|(_, span)| span.start <= at && at < span.end);
        let on_feature = dep
            .features
            .iter()
            .find(|(_, span)| span.start <= at && at < span.end);

        if !(on_key || on_version || on_feature.is_some()) {
            continue;
        }
        let info = resolve_crate(
            dep.crate_name,
            dep.path.as_ref().map(|(p, _)| *p),
            manifest_dir,
        )?;
        let span = if let Some((_, fspan)) = on_feature {
            fspan.clone()
        } else if on_version {
            dep.version.as_ref().map(|(_, s)| s.clone()).unwrap_or(dep.key_span.clone())
        } else {
            dep.key_span.clone()
        };
        return Some(Hover {
            span,
            markdown: format_crate_hover(&info),
        });
    }
    None
}

/// Returns `(byte_offset, label)` version inlay hints for dependencies in `Cargo.toml`.
pub fn dependency_inlays(entries: &[Entry], manifest_dir: Option<&Path>) -> Vec<(usize, String)> {
    let Some(dir) = manifest_dir else {
        return Vec::new();
    };
    let lock = load_lock_versions(dir);
    let deps = collect_dependencies(entries);
    let mut hints = Vec::new();

    for dep in deps {
        if dep.path.is_some() {
            continue;
        }
        let resolved = lock.get(dep.crate_name).and_then(|v| v.first());
        let declared_exact = dep.version.as_ref().map(|(v, _)| v.trim_start_matches(['^', '~', '=']));
        let Some(res) = resolved else {
            continue;
        };

        // Show resolved version when `workspace = true` or when declared spec is shorthand (e.g. "1" vs "1.0.229").
        let mut label = if dep.workspace || declared_exact.is_some_and(|d| d != res) {
            res.clone()
        } else {
            String::new()
        };

        // Check if a newer stable version is known locally in the Cargo sparse index.
        if let Some(info) = resolve_crate(dep.crate_name, None, Some(dir))
            && let Some(latest) = info.latest_version
            && compare_semver(&latest, res) == Ordering::Greater
        {
            if label.is_empty() {
                label = format!("→ {latest}");
            } else {
                label.push_str(&format!(" → {latest}"));
            }
        }

        if !label.is_empty() {
            hints.push((dep.inlay_at, label));
        }
    }

    hints
}

/// Provides real RustRover-style completions inside Cargo dependency sections:
/// - Crate names from `$CARGO_HOME/registry/src` cache
/// - Real versions for a crate
/// - Real features for a crate inside `features = [...]`
pub fn complete_dependency(
    text: &str,
    entries: &[Entry],
    caret: usize,
    manifest_dir: Option<&Path>,
) -> Option<Completion> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line_start..caret];
    let trimmed = before.trim_start();
    if trimmed.starts_with('#') || trimmed.starts_with('[') {
        return None;
    }

    // Find the active TOML table header above `caret`.
    let active_header: Vec<&str> = entries
        .iter()
        .filter(|e| matches!(e.kind, EntryKind::Header) && e.span.start <= line_start)
        .last()
        .map(entry_names)
        .unwrap_or_default();

    let table_idx = dependency_table_index(&active_header)?;
    let header_dep = active_header.get(table_idx + 1).copied();

    // Case 1: Inside `features = [ ... "|` (either inline table or `[dependencies.foo]` table).
    if let Some((crate_name, dep_path, start, already)) =
        feature_completion_context(before, line_start, header_dep, entries)
    {
        let info = resolve_crate(&crate_name, dep_path.as_deref(), manifest_dir)?;
        let items: Vec<Candidate> = info
            .features
            .into_iter()
            .filter(|f| !already.contains(f))
            .map(|feat| Candidate {
                label: feat.clone(),
                insert: feat,
                detail: format!("feature of {}", info.name),
                doc: None,
            })
            .collect();
        return (!items.is_empty()).then_some(Completion {
            place: Place::Value,
            start,
            items,
        });
    }

    // Case 2: Inside a version string `serde = "|` or `serde = { version = "|` or `[dependencies.serde]\nversion = "|`.
    if let Some((crate_name, start)) = version_completion_context(before, line_start, header_dep) {
        let info = resolve_crate(&crate_name, None, manifest_dir)?;
        let latest = info.latest_version.clone();
        let items: Vec<Candidate> = info
            .versions
            .into_iter()
            .take(25)
            .map(|ver| {
                let detail = if latest.as_deref() == Some(ver.as_str()) {
                    "latest".to_owned()
                } else {
                    "version".to_owned()
                };
                Candidate {
                    label: ver.clone(),
                    insert: ver,
                    detail,
                    doc: None,
                }
            })
            .collect();
        return (!items.is_empty()).then_some(Completion {
            place: Place::Value,
            start,
            items,
        });
    }

    // Case 3: Typing a crate name at the start of a line inside `[dependencies]` (no `=` yet, no header dep).
    if header_dep.is_none() && !trimmed.contains('=') && !trimmed.contains('{') {
        let word_start = caret - trimmed.len();
        let cached = cached_crate_names();
        if cached.is_empty() {
            return None;
        }
        let existing: HashSet<&str> = collect_dependencies(entries)
            .into_iter()
            .map(|d| d.dep_key)
            .collect();
        let items: Vec<Candidate> = cached
            .iter()
            .filter(|(name, _)| !existing.contains(name.as_str()))
            .filter(|(name, _)| trimmed.is_empty() || name.contains(trimmed))
            .take(40)
            .map(|(name, ver)| Candidate {
                label: name.clone(),
                insert: format!("{name} = \"{ver}\""),
                detail: ver.clone(),
                doc: None,
            })
            .collect();
        return (!items.is_empty()).then_some(Completion {
            place: Place::Key,
            start: word_start,
            items,
        });
    }

    None
}

/// Detects when the caret is inside a `features = ["...` string, returning
/// `(crate_name, optional_dep_path, word_start_byte, already_listed_features)`.
fn feature_completion_context(
    before: &str,
    line_start: usize,
    header_dep: Option<&str>,
    entries: &[Entry],
) -> Option<(String, Option<String>, usize, HashSet<String>)> {
    let feat_kw = before.rfind("features")?;
    let after_kw = &before[feat_kw + "features".len()..];
    let bracket = after_kw.find('[')?;
    let inside_arr = &after_kw[bracket + 1..];
    if inside_arr.contains(']') {
        return None;
    }
    // Must be inside an open double quote for the feature string.
    let quote_count = inside_arr.bytes().filter(|&b| b == b'"').count();
    if quote_count % 2 == 0 {
        return None;
    }
    let last_quote = inside_arr.rfind('"')?;
    let start = line_start + feat_kw + "features".len() + bracket + 1 + last_quote + 1;

    // Collect features already listed before the active quote.
    let mut already = HashSet::new();
    let mut parts = inside_arr[..last_quote].split('"');
    let _ = parts.next();
    while let Some(feat) = parts.next() {
        if !feat.is_empty() {
            already.insert(feat.to_owned());
        }
        let _ = parts.next();
    }

    let dep_key = header_dep
        .map(str::to_owned)
        .or_else(|| leading_dep_key(before).map(str::to_owned))?;
    let (crate_name, dep_path) = resolve_dep_override(&dep_key, before, entries);
    Some((crate_name, dep_path, start, already))
}

/// Detects when the caret is inside a dependency's version string (`foo = "|` or `version = "|`).
fn version_completion_context(
    before: &str,
    line_start: usize,
    header_dep: Option<&str>,
) -> Option<(String, usize)> {
    // Check `version = "` inside an inline table or `[dependencies.foo]`.
    if let Some(ver_kw) = before.rfind("version") {
        let after = &before[ver_kw + "version".len()..];
        let trimmed = after.trim_start();
        if let Some(after_eq) = trimmed.strip_prefix('=') {
            let after_eq_trim = after_eq.trim_start();
            if let Some(inside) = after_eq_trim.strip_prefix('"')
                && !inside.contains('"')
            {
                let dep_key = header_dep
                    .map(str::to_owned)
                    .or_else(|| leading_dep_key(before).map(str::to_owned))?;
                let start = line_start + before.len() - inside.len();
                return Some((dep_key, start));
            }
        }
    }

    // Direct string dependency: `serde = "|`
    if header_dep.is_none()
        && let Some((lhs, rhs)) = before.split_once('=')
    {
        let dep_key = lhs.trim().trim_matches('"');
        if !dep_key.is_empty() && !dep_key.contains(char::is_whitespace) {
            let rhs_trim = rhs.trim_start();
            if let Some(inside) = rhs_trim.strip_prefix('"')
                && !inside.contains('"')
            {
                let start = line_start + before.len() - inside.len();
                return Some((dep_key.to_owned(), start));
            }
        }
    }
    None
}

fn leading_dep_key(before: &str) -> Option<&str> {
    let trimmed = before.trim_start();
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim().trim_matches('"');
    (!key.is_empty() && !key.contains(char::is_whitespace)).then_some(key)
}

fn resolve_dep_override(
    dep_key: &str,
    before: &str,
    entries: &[Entry],
) -> (String, Option<String>) {
    // First look in already-scanned entries for `package` and `path` overrides.
    for dep in collect_dependencies(entries) {
        if dep.dep_key == dep_key {
            return (
                dep.crate_name.to_owned(),
                dep.path.map(|(p, _)| p.to_owned()),
            );
        }
    }
    // Fallback: extract `path = "..."` from the current half-typed line if present.
    let path = before.find("path").and_then(|idx| {
        let after = before[idx + 4..].trim_start().strip_prefix('=')?.trim_start();
        let after_q = after.strip_prefix('"')?;
        let end = after_q.find('"')?;
        Some(after_q[..end].to_owned())
    });
    (dep_key.to_owned(), path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tree::Scratch;
    use crate::services::cargo::scan::Scan;

    #[test]
    fn checks_unknown_and_duplicate_features_and_missing_path_dependencies() {
        let scratch = Scratch::new("cargo-intel-check");
        scratch.file(
            "local_crate/Cargo.toml",
            "[package]\nname = \"local_crate\"\nversion = \"0.1.0\"\n[features]\nfoo = []\nbar = []\n",
        );

        let text = r#"[dependencies]
local_crate = { path = "local_crate", features = ["foo", "foo", "bogus"] }
missing = { path = "does_not_exist" }
"#;
        let scan = Scan::of(text);
        let problems = check_dependencies(&scan.entries, Some(&scratch.0));

        assert!(
            problems
                .iter()
                .any(|p| p.severity == Severity::Warning && p.message.contains("duplicate feature `foo`")),
            "expected duplicate feature warning, got {problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.severity == Severity::Error && p.message.contains("unknown feature `bogus`")),
            "expected unknown feature error, got {problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.severity == Severity::Error && p.message.contains("does_not_exist")),
            "expected missing path error, got {problems:?}"
        );
    }

    #[test]
    fn hovers_and_completes_features_for_local_path_dependency() {
        let scratch = Scratch::new("cargo-intel-complete");
        scratch.file(
            "mylib/Cargo.toml",
            "[package]\nname = \"mylib\"\nversion = \"0.3.0\"\ndescription = \"My local library\"\n[features]\nalpha = []\nbeta = []\n",
        );

        let text = "[dependencies]\nmylib = { path = \"mylib\", features = [\"alpha\", \"b\"] }\n";
        let scan = Scan::of(text);

        // Hover on `mylib` key shows crate description and features.
        let key_at = text.find("mylib").unwrap() + 1;
        let card = hover_dependency(&scan.entries, key_at, Some(&scratch.0))
            .expect("hover card for local dep");
        assert!(card.markdown.contains("**mylib** `0.3.0`"));
        assert!(card.markdown.contains("My local library"));
        assert!(card.markdown.contains("`alpha`"));
        assert!(card.markdown.contains("`beta`"));

        // Feature completion inside `features = ["alpha", "b|"]` offers `beta` and skips `alpha`.
        let caret = text.find("\"b\"").unwrap() + 2;
        let comp = complete_dependency(text, &scan.entries, caret, Some(&scratch.0))
            .expect("feature completion");
        assert_eq!(comp.place, Place::Value);
        assert!(comp.items.iter().any(|c| c.label == "beta"));
        assert!(!comp.items.iter().any(|c| c.label == "alpha"));
    }

    #[test]
    fn emits_resolved_version_inlay_hints_from_cargo_lock() {
        let scratch = Scratch::new("cargo-intel-inlays");
        scratch.file(
            "Cargo.lock",
            "[[package]]\nname = \"my_dep\"\nversion = \"1.4.2\"\n",
        );
        let text = "[dependencies]\nmy_dep = \"1\"\n";
        let scan = Scan::of(text);
        let hints = dependency_inlays(&scan.entries, Some(&scratch.0));
        assert_eq!(hints.len(), 1);
        assert!(hints[0].1.contains("1.4.2"));
    }
}
