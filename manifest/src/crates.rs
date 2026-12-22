//! Real Cargo crate metadata resolution for `Cargo.toml` intelligence (RustRover-style):
//! resolves crate versions, features, descriptions, and links from local `path` dependencies,
//! `Cargo.lock`, and `$CARGO_HOME/registry` (sparse index + unpacked sources) without requiring
//! an external TOML LSP server or blocking network requests.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde_json::Value as Json;

/// Resolved metadata for a Cargo dependency crate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateInfo {
    pub name: String,
    /// Exact version resolved in the workspace's `Cargo.lock`, if present.
    pub resolved_version: Option<String>,
    /// Latest non-yanked, non-prerelease (or newest available) version known locally.
    pub latest_version: Option<String>,
    /// Known non-yanked versions sorted newest first.
    pub versions: Vec<String>,
    /// Sorted list of real feature names declared by this crate.
    pub features: Vec<String>,
    pub description: Option<String>,
    pub documentation: Option<String>,
    pub repository: Option<String>,
}

/// Returns `$CARGO_HOME` or `$HOME/.cargo` when available.
pub fn cargo_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CARGO_HOME") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".cargo"))
        .filter(|p| p.is_dir())
}

/// Computes the crates.io sparse-index relative path for `crate_name` (lowercased):
/// - 1 char:  `1/a`
/// - 2 chars: `2/ab`
/// - 3 chars: `3/a/abc`
/// - 4+ chars: `ab/cd/abcdef`
pub fn sparse_index_rel_path(crate_name: &str) -> Option<PathBuf> {
    let lower = crate_name.to_ascii_lowercase();
    if lower.is_empty()
        || !lower
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let path = match lower.len() {
        1 => PathBuf::from("1").join(&lower),
        2 => PathBuf::from("2").join(&lower),
        3 => PathBuf::from("3")
            .join(&lower[..1])
            .join(&lower),
        _ => PathBuf::from(&lower[..2])
            .join(&lower[2..4])
            .join(&lower),
    };
    Some(path)
}

fn parse_semver(s: &str) -> (u64, u64, u64, Option<&str>) {
    let s = s.split('+').next().unwrap_or(s);
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    let mut nums = core
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0));
    let major = nums.next().unwrap_or(0);
    let minor = nums.next().unwrap_or(0);
    let patch = nums.next().unwrap_or(0);
    (major, minor, patch, pre)
}

/// Compares two SemVer version strings (`major.minor.patch[-pre]`), ordering stable releases
/// above prereleases of the same core version.
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let (ma, mia, pa, prea) = parse_semver(a);
    let (mb, mib, pb, preb) = parse_semver(b);
    ma.cmp(&mb)
        .then_with(|| mia.cmp(&mib))
        .then_with(|| pa.cmp(&pb))
        .then_with(|| match (prea, preb) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(pa), Some(pb)) => pa.cmp(pb),
        })
}

/// Whether `version` is a prerelease (contains `-` before any `+`).
pub fn is_prerelease(version: &str) -> bool {
    version
        .split('+')
        .next()
        .unwrap_or(version)
        .contains('-')
}

/// Parses crates.io sparse-index JSON lines for a crate, returning `(versions_newest_first, features)`
/// where `features` come from `preferred_version` (if matched) or the latest non-yanked version.
pub fn parse_sparse_index_lines(
    text: &str,
    preferred_version: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Json>(trimmed) else {
            continue;
        };
        if obj
            .get("yanked")
            .and_then(Json::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let Some(vers) = obj.get("vers").and_then(Json::as_str) else {
            continue;
        };
        let mut feats = HashSet::new();
        for key in ["features", "features2"] {
            if let Some(map) = obj.get(key).and_then(Json::as_object) {
                for feat in map.keys() {
                    feats.insert(feat.clone());
                }
            }
        }
        // Optional dependencies also act as implicit Cargo features unless hidden with `dep:`.
        if let Some(deps) = obj.get("deps").and_then(Json::as_array) {
            for dep in deps {
                if dep
                    .get("optional")
                    .and_then(Json::as_bool)
                    .unwrap_or(false)
                {
                    if let Some(name) = dep
                        .get("package")
                        .and_then(Json::as_str)
                        .or_else(|| dep.get("name").and_then(Json::as_str))
                    {
                        feats.insert(name.to_owned());
                    }
                }
            }
        }
        let mut feats: Vec<String> = feats.into_iter().collect();
        feats.sort_unstable();
        entries.push((vers.to_owned(), feats));
    }
    entries.sort_by(|a, b| compare_semver(&b.0, &a.0));

    let chosen_features = preferred_version
        .and_then(|pref| entries.iter().find(|(v, _)| v == pref))
        .or_else(|| entries.iter().find(|(v, _)| !is_prerelease(v)))
        .or_else(|| entries.first())
        .map(|(_, f)| f.clone())
        .unwrap_or_default();

    let versions = entries.into_iter().map(|(v, _)| v).collect();
    (versions, chosen_features)
}

/// Parses a `Cargo.lock` file into a map of `crate_name -> resolved versions`.
pub fn parse_cargo_lock(text: &str) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(doc) = toml::from_str::<toml::Value>(text) else {
        return map;
    };
    let Some(packages) = doc
        .get("package")
        .and_then(toml::Value::as_array)
    else {
        return map;
    };
    for pkg in packages {
        let Some(name) = pkg.get("name").and_then(toml::Value::as_str) else {
            continue;
        };
        let Some(version) = pkg.get("version").and_then(toml::Value::as_str) else {
            continue;
        };
        map.entry(name.to_owned())
            .or_default()
            .push(version.to_owned());
    }
    for versions in map.values_mut() {
        versions.sort_by(|a, b| compare_semver(b, a));
        versions.dedup();
    }
    map
}

/// Parses a crate's own `Cargo.toml` to extract package metadata and declared `[features]`
/// (including optional dependencies that define implicit features).
pub fn parse_crate_manifest(text: &str) -> CrateInfo {
    let Ok(doc) = toml::from_str::<toml::Value>(text) else {
        return CrateInfo::default();
    };
    let pkg = doc.get("package");
    let name = pkg
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let version = pkg
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    let description = pkg
        .and_then(|p| p.get("description"))
        .and_then(toml::Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let documentation = pkg
        .and_then(|p| p.get("documentation"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    let repository = pkg
        .and_then(|p| p.get("repository"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);

    let mut feat_set = HashSet::new();
    if let Some(features) = doc
        .get("features")
        .and_then(toml::Value::as_table)
    {
        for key in features.keys() {
            feat_set.insert(key.clone());
        }
    }
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(deps) = doc
            .get(table_name)
            .and_then(toml::Value::as_table)
        {
            for (dep_name, val) in deps {
                let optional = val
                    .get("optional")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false);
                if optional {
                    feat_set.insert(dep_name.clone());
                }
            }
        }
    }
    let mut features: Vec<String> = feat_set.into_iter().collect();
    features.sort_unstable();

    let versions = version.clone().into_iter().collect();
    CrateInfo {
        name,
        resolved_version: version.clone(),
        latest_version: version,
        versions,
        features,
        description,
        documentation,
        repository,
    }
}

struct CachedLock {
    modified: Option<SystemTime>,
    len: u64,
    versions: Arc<HashMap<String, Vec<String>>>,
}

static LOCK_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedLock>>> = OnceLock::new();
static REGISTRY_CRATE_CACHE: OnceLock<Mutex<HashMap<(String, Option<String>), Option<CrateInfo>>>> =
    OnceLock::new();

fn load_lock_versions_arc(manifest_dir: &Path) -> Arc<HashMap<String, Vec<String>>> {
    for ancestor in manifest_dir.ancestors() {
        let lock = ancestor.join("Cargo.lock");
        let Ok(meta) = std::fs::metadata(&lock) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().ok();
        let len = meta.len();
        let cache = LOCK_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock()
            && let Some(entry) = guard.get(&lock)
            && entry.modified == modified
            && entry.len == len
        {
            return Arc::clone(&entry.versions);
        }
        if let Ok(text) = std::fs::read_to_string(&lock) {
            let parsed = Arc::new(parse_cargo_lock(&text));
            if let Ok(mut guard) = cache.lock() {
                guard.insert(
                    lock,
                    CachedLock {
                        modified,
                        len,
                        versions: Arc::clone(&parsed),
                    },
                );
            }
            return parsed;
        }
    }
    Arc::new(HashMap::new())
}

/// Walks up from `manifest_dir` to find and parse the nearest `Cargo.lock` (cached by file mtime & size).
pub fn load_lock_versions(manifest_dir: &Path) -> HashMap<String, Vec<String>> {
    (*load_lock_versions_arc(manifest_dir)).clone()
}

/// Resolves full metadata for `crate_name` given an optional local `dep_path` (from `path = "..."`)
/// and `manifest_dir`. Checks local `path`, `Cargo.lock`, `$CARGO_HOME/registry/src`, and
/// `$CARGO_HOME/registry/index` sparse cache.
pub fn resolve_crate(
    crate_name: &str,
    dep_path: Option<&str>,
    manifest_dir: Option<&Path>,
) -> Option<CrateInfo> {
    // 1. Local `path = "..."` dependency takes highest precedence.
    if let (Some(rel), Some(dir)) = (dep_path, manifest_dir) {
        let target = dir.join(rel).join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&target) {
            let mut info = parse_crate_manifest(&text);
            if info.name.is_empty() {
                info.name = crate_name.to_owned();
            }
            return Some(info);
        }
    }

    let resolved_version = manifest_dir
        .map(load_lock_versions_arc)
        .and_then(|lock| {
            lock.get(crate_name)
                .and_then(|v| v.first())
                .cloned()
        });

    let cache_key = (crate_name.to_owned(), resolved_version.clone());
    let cache = REGISTRY_CRATE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key)
    {
        return cached.clone();
    }

    let resolved = resolve_registry_crate(crate_name, resolved_version);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key, resolved.clone());
    }
    resolved
}

fn resolve_registry_crate(crate_name: &str, resolved_version: Option<String>) -> Option<CrateInfo> {
    let mut info = CrateInfo {
        name: crate_name.to_owned(),
        resolved_version: resolved_version.clone(),
        ..CrateInfo::default()
    };

    let Some(home) = cargo_home() else {
        return resolved_version.is_some().then_some(info);
    };

    // 2. Read sparse index cache for full version list and features.
    if let Some(rel) = sparse_index_rel_path(crate_name)
        && let Ok(index_root) = std::fs::read_dir(home.join("registry").join("index"))
    {
        for entry in index_root.flatten() {
            let candidate = entry.path().join(".cache").join(&rel);
            let direct = entry.path().join(&rel);
            let text = std::fs::read_to_string(&direct)
                .ok()
                .or_else(|| {
                    // Sparse cache files have a small binary header followed by null-separated
                    // version + JSON line pairs; extract lines starting with `{`.
                    let bytes = std::fs::read(&candidate).ok()?;
                    Some(extract_json_lines_from_sparse_cache(&bytes))
                });
            if let Some(text) = text {
                let (versions, features) =
                    parse_sparse_index_lines(&text, resolved_version.as_deref());
                if !versions.is_empty() {
                    info.latest_version = versions
                        .iter()
                        .find(|v| !is_prerelease(v))
                        .or_else(|| versions.first())
                        .cloned();
                    info.versions = versions;
                }
                if !features.is_empty() {
                    info.features = features;
                }
                if !info.versions.is_empty() {
                    break;
                }
            }
        }
    }

    // 3. Read unpacked source `Cargo.toml` in `$CARGO_HOME/registry/src` for description, links,
    //    and authoritative `[features]`.
    if let Ok(src_root) = std::fs::read_dir(home.join("registry").join("src")) {
        let preferred_dir = resolved_version
            .as_deref()
            .or(info.latest_version.as_deref())
            .map(|v| format!("{crate_name}-{v}"));
        let prefix = format!("{crate_name}-");
        let mut best: Option<(String, PathBuf)> = None;

        for registry_dir in src_root.flatten() {
            let dir_path = registry_dir.path();
            if let Some(pref) = &preferred_dir {
                let exact = dir_path.join(pref).join("Cargo.toml");
                if exact.is_file() {
                    best = Some((pref.clone(), exact));
                    break;
                }
            }
            let Ok(crates) = std::fs::read_dir(&dir_path) else {
                continue;
            };
            for crate_dir in crates.flatten() {
                let Some(fname) = crate_dir
                    .file_name()
                    .to_str()
                    .map(str::to_owned)
                else {
                    continue;
                };
                if let Some(ver) = fname.strip_prefix(&prefix) {
                    let manifest = crate_dir.path().join("Cargo.toml");
                    if manifest.is_file() {
                        let better = best.as_ref().is_none_or(|(prev_ver, _)| {
                            compare_semver(ver, prev_ver) == Ordering::Greater
                        });
                        if better {
                            best = Some((ver.to_owned(), manifest));
                        }
                    }
                }
            }
        }

        if let Some((ver, manifest_path)) = best
            && let Ok(text) = std::fs::read_to_string(&manifest_path)
        {
            let parsed = parse_crate_manifest(&text);
            if !parsed.features.is_empty() {
                info.features = parsed.features;
            }
            info.description = parsed.description;
            info.documentation = parsed.documentation;
            info.repository = parsed.repository;
            if info.latest_version.is_none() {
                info.latest_version = parsed.latest_version.or(Some(ver));
            }
            if info.versions.is_empty()
                && let Some(v) = &info.latest_version
            {
                info.versions.push(v.clone());
            }
        }
    }

    let has_any = info.resolved_version.is_some()
        || info.latest_version.is_some()
        || !info.features.is_empty()
        || info.description.is_some();
    has_any.then_some(info)
}

/// Extracts JSON objects from Cargo's binary sparse-index `.cache` file format (null-delimited
/// `<version>\0<json>\0` records after a short version header).
pub fn extract_json_lines_from_sparse_cache(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.split(|&b| b == 0) {
        if chunk.first() == Some(&b'{')
            && chunk.last() == Some(&b'}')
            && let Ok(s) = std::str::from_utf8(chunk)
        {
            out.push_str(s);
            out.push('\n');
        }
    }
    out
}

/// Lists cached crate names and their newest unpacked version from `$CARGO_HOME/registry/src`,
/// memoized once per process so crate-name completions in `[dependencies]` are instantaneous.
pub fn cached_crate_names() -> &'static [(String, String)] {
    static CACHE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let Some(home) = cargo_home() else {
            return Vec::new();
        };
        let Ok(src_root) = std::fs::read_dir(home.join("registry").join("src")) else {
            return Vec::new();
        };
        let mut by_name: HashMap<String, String> = HashMap::new();
        for registry_dir in src_root.flatten() {
            let Ok(entries) = std::fs::read_dir(registry_dir.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let Some(fname) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if let Some((name, ver)) = split_crate_dir_name(&fname) {
                    let replace = by_name
                        .get(name)
                        .is_none_or(|prev| compare_semver(ver, prev) == Ordering::Greater);
                    if replace {
                        by_name.insert(name.to_owned(), ver.to_owned());
                    }
                }
            }
        }
        let mut list: Vec<(String, String)> = by_name.into_iter().collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        list
    })
}

/// Splits an unpacked crate directory name like `"serde_json-1.0.149"` into `("serde_json", "1.0.149")`.
pub fn split_crate_dir_name(dir_name: &str) -> Option<(&str, &str)> {
    for (idx, _) in dir_name.match_indices('-') {
        let rest = &dir_name[idx + 1..];
        if rest
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
            && rest.contains('.')
        {
            let name = &dir_name[..idx];
            if !name.is_empty() {
                return Some((name, rest));
            }
        }
    }
    None
}

/// Locates the entry source file (`[lib].path`, `src/lib.rs`, `src/main.rs`, or `Cargo.toml`)
/// of `crate_name` for go-to-definition from `[dependencies]`.
pub fn resolve_crate_lib(
    crate_name: &str,
    dep_path: Option<&str>,
    manifest_dir: &Path,
) -> Option<PathBuf> {
    // 1. Local `path = "..."` dependency.
    if let Some(rel) = dep_path {
        let dir = manifest_dir.join(rel);
        if dir.is_dir() {
            return crate_entry_file(&dir);
        }
    }

    // 2. Unpacked registry source in `$CARGO_HOME/registry/src` (matching `Cargo.lock` version first).
    let home = cargo_home()?;
    let lock = load_lock_versions(manifest_dir);
    let resolved_version = lock
        .get(crate_name)
        .and_then(|v| v.first())
        .cloned();
    let src_root = std::fs::read_dir(home.join("registry").join("src")).ok()?;
    let preferred_dir = resolved_version
        .as_deref()
        .map(|v| format!("{crate_name}-{v}"));
    let prefix = format!("{crate_name}-");
    let mut best: Option<(String, PathBuf)> = None;

    for registry_dir in src_root.flatten() {
        let dir_path = registry_dir.path();
        if let Some(pref) = &preferred_dir {
            let exact = dir_path.join(pref);
            if exact.is_dir() {
                return crate_entry_file(&exact);
            }
        }
        let Ok(crates) = std::fs::read_dir(&dir_path) else {
            continue;
        };
        for crate_dir in crates.flatten() {
            let Some(fname) = crate_dir
                .file_name()
                .to_str()
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(ver) = fname.strip_prefix(&prefix)
                && crate_dir.path().is_dir()
            {
                let better = best
                    .as_ref()
                    .is_none_or(|(prev_ver, _)| compare_semver(ver, prev_ver) == Ordering::Greater);
                if better {
                    best = Some((ver.to_owned(), crate_dir.path()));
                }
            }
        }
    }

    best.and_then(|(_, dir)| crate_entry_file(&dir))
}

/// Resolves the library root file inside `crate_dir`: explicit `[lib] path` in `Cargo.toml`,
/// then `src/lib.rs`, then `src/main.rs`, then `Cargo.toml`.
pub fn crate_entry_file(crate_dir: &Path) -> Option<PathBuf> {
    let manifest_path = crate_dir.join("Cargo.toml");
    if let Ok(text) = std::fs::read_to_string(&manifest_path)
        && let Ok(doc) = toml::from_str::<toml::Value>(&text)
        && let Some(lib_path) = doc
            .get("lib")
            .and_then(|lib| lib.get("path"))
            .and_then(toml::Value::as_str)
    {
        let custom = crate_dir.join(lib_path);
        if custom.is_file() {
            return Some(custom);
        }
    }
    for rel in ["src/lib.rs", "src/main.rs", "Cargo.toml"] {
        let candidate = crate_dir.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Formats a RustRover-style Markdown hover card for a Cargo dependency crate.
pub fn format_crate_hover(info: &CrateInfo) -> String {
    let mut md = format!("**{}**", info.name);
    match (&info.resolved_version, &info.latest_version) {
        (Some(res), Some(lat)) if res != lat => {
            md.push_str(&format!(" `{res}` · latest `{lat}`"));
        }
        (Some(res), _) => {
            md.push_str(&format!(" `{res}`"));
        }
        (None, Some(lat)) => {
            md.push_str(&format!(" `{lat}`"));
        }
        (None, None) => {}
    }
    if let Some(desc) = &info.description {
        md.push_str("\n\n");
        md.push_str(desc);
    }
    if !info.features.is_empty() {
        md.push_str("\n\n**Features:** ");
        let shown: Vec<String> = info
            .features
            .iter()
            .take(12)
            .map(|f| format!("`{f}`"))
            .collect();
        md.push_str(&shown.join(", "));
        if info.features.len() > 12 {
            md.push_str(&format!(" (+{} more)", info.features.len() - 12));
        }
    }
    let mut links = Vec::new();
    let docs_url = info
        .documentation
        .clone()
        .unwrap_or_else(|| format!("https://docs.rs/{}", info.name));
    links.push(format!("[docs.rs]({docs_url})"));
    if let Some(repo) = &info.repository {
        links.push(format!("[repository]({repo})"));
    }
    md.push_str("\n\n");
    md.push_str(&links.join(" · "));
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_crates_io_sparse_index_paths() {
        assert_eq!(sparse_index_rel_path("a"), Some(PathBuf::from("1/a")));
        assert_eq!(sparse_index_rel_path("cc"), Some(PathBuf::from("2/cc")));
        assert_eq!(sparse_index_rel_path("syn"), Some(PathBuf::from("3/s/syn")));
        assert_eq!(
            sparse_index_rel_path("Serde_Json"),
            Some(PathBuf::from("se/rd/serde_json"))
        );
        assert_eq!(sparse_index_rel_path(""), None);
    }

    #[test]
    fn compares_semver_numerically_and_ranks_stable_above_prerelease() {
        assert_eq!(compare_semver("1.0.229", "1.0.99"), Ordering::Greater);
        assert_eq!(compare_semver("1.0.0", "1.0.0-alpha.1"), Ordering::Greater);
        assert_eq!(compare_semver("0.9.0", "1.0.0"), Ordering::Less);
    }

    #[test]
    fn parses_sparse_index_versions_and_features_excluding_yanked() {
        let lines = r#"
{"name":"serde","vers":"1.0.200","deps":[],"features":{"default":["std"],"derive":["serde_derive"],"std":[]},"yanked":false}
{"name":"serde","vers":"1.0.229","deps":[{"name":"serde_derive","optional":true}],"features":{"default":["std"],"rc":[],"std":[]},"yanked":false}
{"name":"serde","vers":"1.0.230","deps":[],"features":{"broken":[]},"yanked":true}
"#;
        let (versions, features) = parse_sparse_index_lines(lines, None);
        assert_eq!(versions, vec!["1.0.229", "1.0.200"]);
        assert!(features.contains(&"default".to_owned()));
        assert!(features.contains(&"rc".to_owned()));
        assert!(features.contains(&"serde_derive".to_owned()));
        assert!(!features.contains(&"broken".to_owned()));
    }

    #[test]
    fn parses_cargo_lock_and_crate_manifest_and_dir_names() {
        let lock = r#"
[[package]]
name = "serde"
version = "1.0.229"

[[package]]
name = "toml"
version = "1.2.0"
"#;
        let map = parse_cargo_lock(lock);
        assert_eq!(map.get("serde"), Some(&vec!["1.0.229".to_owned()]));

        let manifest = r#"
[package]
name = "demo"
version = "0.2.0"
description = "Demo crate"

[features]
default = ["std"]
std = []
extra = []

[dependencies]
serde = { version = "1", optional = true }
"#;
        let info = parse_crate_manifest(manifest);
        assert_eq!(info.name, "demo");
        assert_eq!(info.resolved_version.as_deref(), Some("0.2.0"));
        assert_eq!(info.description.as_deref(), Some("Demo crate"));
        assert_eq!(info.features, vec!["default", "extra", "serde", "std"]);

        assert_eq!(
            split_crate_dir_name("serde_json-1.0.149"),
            Some(("serde_json", "1.0.149"))
        );
        assert_eq!(
            split_crate_dir_name("my-cool-crate-0.1.0-alpha.2"),
            Some(("my-cool-crate", "0.1.0-alpha.2"))
        );
    }

    #[test]
    fn extracts_json_from_binary_sparse_cache_blob() {
        let blob =
            b"\x03\x001.0.0\0{\"vers\":\"1.0.0\",\"yanked\":false,\"features\":{\"std\":[]}}\0";
        let extracted = extract_json_lines_from_sparse_cache(blob);
        let (versions, features) = parse_sparse_index_lines(&extracted, None);
        assert_eq!(versions, vec!["1.0.0"]);
        assert_eq!(features, vec!["std"]);
    }
}
