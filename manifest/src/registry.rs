//! The crates there are to depend on, by name: those that are downloaded to this machine, and those a search of crates.io has
//! found since the app started.
//!
//! A search runs `cargo search`, which sends the part of a name that is typed to crates.io. It takes a while, so it is never
//! run on the UI thread, and what it finds is kept.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use refractor_lsp::locate;

use super::crates::{cached_crate_names, cargo_home, compare_semver, is_prerelease};

/// Searches crates.io for a name, and gives what `cargo search` wrote; None where it could not be run or asked.
pub(super) type Search = fn(&str) -> Option<String>;

/// The most crates a search is asked for, and the most that are offered.
const SEARCHED_FOR: &str = "40";
const OFFERED: usize = 60;

thread_local! {
    /// What searches have found: the newest version of each crate, and what was searched for.
    static FOUND: RefCell<(HashMap<String, String>, HashSet<String>)> = RefCell::default();
}

/// Whether `typed` is worth a search: the start of a crate name, and enough of one to tell crates apart.
pub(super) fn can_search(typed: &str) -> bool {
    (2..=64).contains(&typed.len())
        && typed.starts_with(|c: char| c.is_ascii_alphanumeric())
        && is_name(typed)
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Searches crates.io with Cargo, which has the registry settings of the user.
pub(super) fn cargo_search(query: &str) -> Option<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut command = Command::new(locate::resolve(
        "cargo",
        std::env::var_os("PATH"),
        home.as_deref(),
    ));
    command
        .args([
            "search",
            "--limit",
            SEARCHED_FOR,
            "--color",
            "never",
            "--",
            query,
        ])
        .env("CARGO_HTTP_TIMEOUT", "10")
        .env("CARGO_NET_RETRY", "0")
        .stdin(Stdio::null());
    // Not the folder of the project, whose Cargo settings can name programs that Cargo would run.
    if let Some(folder) = cargo_home() {
        command.current_dir(folder);
    }
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The crates of what `cargo search` wrote, lines such as `serde = "1.0.0"    # What it is`, as names and versions.
fn parse(output: &str) -> impl Iterator<Item = (&str, &str)> {
    output.lines().filter_map(|line| {
        let (name, rest) = line.split_once(" = \"")?;
        let (version, _) = rest.split_once('"')?;
        is_name(name).then_some((name, version))
    })
}

/// Keeps what the search for `query` wrote.
pub(super) fn remember(query: &str, output: &str) {
    FOUND.with_borrow_mut(|(versions, searched)| {
        searched.insert(query.to_ascii_lowercase());
        versions.extend(parse(output).map(|(name, version)| (name.to_owned(), version.to_owned())));
    });
}

/// Whether what a search for `query` finds is known already.
pub(super) fn was_searched(query: &str) -> bool {
    FOUND.with_borrow(|(_, searched)| searched.contains(&query.to_ascii_lowercase()))
}

/// The crates whose names have `typed` in them and that `fits` takes, with their versions: the name itself first, then those
/// that begin with it, then the others; in each, the downloaded ones first and then by name. No more than are worth
/// offering.
pub(super) fn matching(typed: &str, fits: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    FOUND.with_borrow(|(found, _)| {
        let known = cached_crate_names()
            .iter()
            .map(|(name, version)| (name.as_str(), version.as_str(), true));
        let searched = found
            .iter()
            .map(|(name, version)| (name.as_str(), version.as_str(), false));
        best(known.chain(searched), typed, fits, OFFERED)
    })
}

/// [`matching`] among `crates`, each a name, a version and whether it is downloaded. A name may be there more than once:
/// the newer version of it is the one, but a release rather than a prerelease.
fn best<'a>(
    crates: impl Iterator<Item = (&'a str, &'a str, bool)>,
    typed: &str,
    fits: impl Fn(&str) -> bool,
    most: usize,
) -> Vec<(String, String)> {
    let word = typed.as_bytes();
    let mut versions: HashMap<&str, (&str, bool)> = HashMap::new();
    for (name, version, downloaded) in crates {
        let has = word.is_empty()
            || name
                .as_bytes()
                .windows(word.len())
                .any(|part| part.eq_ignore_ascii_case(word));
        if !has || !fits(name) {
            continue;
        }
        let (kept, here) = versions
            .entry(name)
            .or_insert((version, downloaded));
        *here |= downloaded;
        let newer = match (is_prerelease(version), is_prerelease(kept)) {
            (false, true) => true,
            (true, false) => false,
            _ => compare_semver(version, kept).is_gt(),
        };
        if newer {
            *kept = version;
        }
    }
    let mut found: Vec<(u8, bool, &str, &str)> = versions
        .into_iter()
        .map(|(name, (version, downloaded))| {
            let begins = name
                .as_bytes()
                .get(..word.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(word));
            let order = match begins {
                true if name.len() == word.len() => 0,
                true => 1,
                false => 2,
            };
            (order, !downloaded, name, version)
        })
        .collect();
    found.sort_unstable();
    found
        .into_iter()
        .take(most)
        .map(|(.., name, version)| (name.to_owned(), version.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(found: &[(String, String)]) -> Vec<&str> {
        found
            .iter()
            .map(|(name, _)| name.as_str())
            .collect()
    }

    #[test]
    fn a_name_is_found_among_many_that_come_before_it() {
        let many: Vec<String> = (0..200)
            .map(|n| format!("asset-{n:03}"))
            .collect();
        let crates = || {
            many.iter()
                .map(|name| (name.as_str(), "1.0.0", true))
                .chain([
                    ("serde_json", "1.0.0", true),
                    ("erased-serde", "0.4.0", true),
                    ("serde", "1.0.0", true),
                ])
        };
        let found = best(crates(), "s", |_| true, 60);
        assert_eq!(found.len(), 60);
        assert_eq!(
            names(&found)[..2],
            ["serde", "serde_json"],
            "those that begin with it come first"
        );
        assert_eq!(
            names(&best(crates(), "Serde", |_| true, 60)),
            ["serde", "serde_json", "erased-serde"]
        );
        assert_eq!(
            names(&best(crates(), "serde", |name| name != "serde", 1)),
            ["serde_json"]
        );
        assert!(best(crates(), "é", |_| true, 60).is_empty());
        assert!(best(std::iter::empty(), "serde", |_| true, 60).is_empty());
    }

    #[test]
    fn the_newer_version_of_a_crate_is_the_one_and_a_release_rather_than_a_prerelease() {
        for (versions, want) in [
            (["1.2.0", "1.10.0"], "1.10.0"),
            (["1.10.0", "1.2.0"], "1.10.0"),
            (["0.8.0", "0.9.0-rc1"], "0.8.0"),
            (["0.9.0-rc1", "0.8.0"], "0.8.0"),
        ] {
            let found = best(
                versions
                    .iter()
                    .map(|&version| ("a", version, true)),
                "a",
                |_| true,
                9,
            );
            assert_eq!(found, [("a".to_owned(), want.to_owned())], "{versions:?}");
        }
    }

    #[test]
    fn a_crate_that_is_downloaded_comes_before_one_that_was_only_searched_for() {
        let crates = [
            ("serde-aaa", "9.0.0", false),
            ("serde_json", "1.0.0", true),
            ("serde_json", "1.0.1", false),
            ("serde", "1.0.0", false),
        ];
        let found = best(crates.into_iter(), "serde", |_| true, 9);
        assert_eq!(names(&found), ["serde", "serde_json", "serde-aaa"]);
        assert_eq!(
            found[1].1, "1.0.1",
            "downloaded, in the version the search found"
        );
        assert_eq!(
            names(&best(crates.into_iter(), "serde", |_| true, 2)),
            ["serde", "serde_json"]
        );
    }

    #[test]
    fn what_a_search_writes_is_read_and_kept() {
        let output = "serde = \"1.0.229\"    # A framework = \"x\"\r\nserde_yml = \"0.0.13\"\n... and 27299 crates more (use --limit N to see more)\nnote: to learn more, run `cargo info <name>`\n";
        assert_eq!(
            parse(output).collect::<Vec<_>>(),
            [("serde", "1.0.229"), ("serde_yml", "0.0.13")]
        );
        assert!(!was_searched("zz-not-there"));
        remember("ZZ-not-there", "zz-not-there-yet = \"0.1.0\"\n");
        assert!(was_searched("zz-not-there"));
        assert_eq!(
            names(&matching("zz-not-there", |_| true)),
            ["zz-not-there-yet"]
        );
    }

    #[test]
    fn only_the_start_of_a_name_is_searched_for() {
        for (typed, wanted) in [
            ("se", true),
            ("serde_json", true),
            ("s", false),
            ("", false),
            ("--registry", false),
            ("a b", false),
            ("\"na", false),
            ("é1", false),
        ] {
            assert_eq!(can_search(typed), wanted, "{typed:?}");
        }
        assert!(!can_search(&"a".repeat(65)));
    }
}
