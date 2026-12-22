//! Git Log data loading (branches, tags, commit history, ref badges, and filtering) using `git2`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use git2::{BranchType, Oid, Sort};
use grep_matcher::Matcher;
use grep_regex::RegexMatcherBuilder;

use super::operations::open_repo;

/// Default maximum commits loaded per git log query so huge repos stay instant in debug builds.
pub const DEFAULT_LOG_LIMIT: usize = 400;

/// Kind of git reference shown in the branch tree or inline commit ref badges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch { remote: String },
    Tag,
}

/// One branch or tag entry in the left sidebar tree of the Git Log panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchEntry {
    /// Display name (e.g. `"main"`, `"origin/fix/drop-body"`, `"v1.0.0"`).
    pub name: String,
    /// Full git reference name (e.g. `"refs/heads/main"`, `"refs/remotes/origin/main"`).
    pub ref_name: String,
    pub kind: RefKind,
    pub target_oid: String,
    pub is_head: bool,
    /// Commits ahead of upstream (local branches with tracking upstream).
    pub ahead: usize,
    /// Commits behind upstream (local branches with tracking upstream).
    pub behind: usize,
}

/// Inline ref badge rendered beside a commit subject in the commit log table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefBadge {
    pub label: String,
    pub kind: RefKind,
    pub is_head: bool,
}

/// One commit row loaded for the Git Log panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogCommit {
    pub id: String,
    pub short_id: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub body: String,
    pub author_name: String,
    pub author_email: String,
    pub time_seconds: i64,
    pub refs: Vec<RefBadge>,
    pub is_head: bool,
}

/// Date range preset for the `Date ▾` filter in the Git Log toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateFilter {
    #[default]
    Any,
    Last24Hours,
    Last7Days,
    Last30Days,
}

impl DateFilter {
    pub const ALL: [Self; 4] = [
        Self::Any,
        Self::Last24Hours,
        Self::Last7Days,
        Self::Last30Days,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::Last24Hours => "Last 24 hours",
            Self::Last7Days => "Last 7 days",
            Self::Last30Days => "Last 30 days",
        }
    }

    pub fn cutoff_seconds(self, now_secs: i64) -> Option<i64> {
        match self {
            Self::Any => None,
            Self::Last24Hours => Some(now_secs - 86_400),
            Self::Last7Days => Some(now_secs - 7 * 86_400),
            Self::Last30Days => Some(now_secs - 30 * 86_400),
        }
    }
}

/// Which branch scope is selected in the left tree or `Branch ▾` filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BranchFilter {
    /// All local and remote branches (full multi-branch graph).
    #[default]
    All,
    /// Only the currently checked-out `HEAD`.
    Head,
    /// A specific git reference (e.g. `"refs/heads/main"`, `"refs/remotes/origin/main"`).
    Ref { ref_name: String, label: String },
}

impl BranchFilter {
    pub fn label(&self) -> &str {
        match self {
            Self::All => "Branch",
            Self::Head => "HEAD",
            Self::Ref { label, .. } => label.as_str(),
        }
    }
}

/// Snapshot of branches, tags, and commits loaded from a repository.
#[derive(Clone, Debug, Default)]
pub struct GitLogData {
    pub head_oid: Option<String>,
    pub head_branch: Option<String>,
    pub branches: Vec<BranchEntry>,
    pub commits: Vec<LogCommit>,
    /// Distinct authors present in `commits`, sorted alphabetically (for the `User ▾` filter).
    pub authors: Vec<String>,
}

/// Loads branches, tags, and up to `limit` commits for `dir` matching `branch_filter`.
pub fn load_git_log(
    dir: &Path,
    branch_filter: &BranchFilter,
    limit: usize,
) -> Result<GitLogData, String> {
    let repo = open_repo(dir)?;

    let (head_oid, head_branch) = match repo.head() {
        Ok(head) => {
            let oid = head
                .peel_to_commit()
                .ok()
                .map(|c| c.id().to_string());
            let name = if head.is_branch() {
                head.shorthand().map(str::to_owned)
            } else {
                None
            };
            (oid, name)
        }
        Err(_) => (None, None),
    };

    let mut branches = Vec::new();
    let mut refs_by_oid: HashMap<String, Vec<RefBadge>> = HashMap::new();

    // 1. Local & remote branches
    for branch_type in [BranchType::Local, BranchType::Remote] {
        let Ok(iter) = repo.branches(Some(branch_type)) else {
            continue;
        };
        for item in iter.flatten() {
            let (branch, btype) = item;
            let Ok(Some(name)) = branch.name() else {
                continue;
            };
            // Skip symbolic remote HEAD pointers like `origin/HEAD`.
            if btype == BranchType::Remote && name.ends_with("/HEAD") {
                continue;
            }
            let reference = branch.get();
            let Some(ref_name) = reference.name() else {
                continue;
            };
            let Ok(commit) = reference.peel_to_commit() else {
                continue;
            };
            let target_oid = commit.id().to_string();
            let is_head = btype == BranchType::Local && branch.is_head();

            let (ahead, behind) = if btype == BranchType::Local {
                branch
                    .upstream()
                    .ok()
                    .and_then(|up| up.get().peel_to_commit().ok())
                    .and_then(|up_commit| {
                        repo.graph_ahead_behind(commit.id(), up_commit.id())
                            .ok()
                    })
                    .unwrap_or((0, 0))
            } else {
                (0, 0)
            };

            let kind = match btype {
                BranchType::Local => RefKind::LocalBranch,
                BranchType::Remote => {
                    let remote = name
                        .split('/')
                        .next()
                        .unwrap_or("origin")
                        .to_owned();
                    RefKind::RemoteBranch { remote }
                }
            };

            refs_by_oid
                .entry(target_oid.clone())
                .or_default()
                .push(RefBadge {
                    label: name.to_owned(),
                    kind: kind.clone(),
                    is_head,
                });

            branches.push(BranchEntry {
                name: name.to_owned(),
                ref_name: ref_name.to_owned(),
                kind,
                target_oid,
                is_head,
                ahead,
                behind,
            });
        }
    }

    // 2. Tags
    if let Ok(tag_names) = repo.tag_names(None) {
        for tag in tag_names.iter().flatten() {
            let ref_name = format!("refs/tags/{tag}");
            let Ok(reference) = repo.find_reference(&ref_name) else {
                continue;
            };
            let Ok(commit) = reference.peel_to_commit() else {
                continue;
            };
            let target_oid = commit.id().to_string();
            refs_by_oid
                .entry(target_oid.clone())
                .or_default()
                .push(RefBadge {
                    label: tag.to_owned(),
                    kind: RefKind::Tag,
                    is_head: false,
                });
            branches.push(BranchEntry {
                name: tag.to_owned(),
                ref_name,
                kind: RefKind::Tag,
                target_oid,
                is_head: false,
                ahead: 0,
                behind: 0,
            });
        }
    }

    // Sort badges on each commit: HEAD local branch first, then local branches, remotes, tags.
    for badges in refs_by_oid.values_mut() {
        badges.sort_by_key(|b| {
            let rank = if b.is_head {
                0
            } else {
                match b.kind {
                    RefKind::LocalBranch => 1,
                    RefKind::RemoteBranch { .. } => 2,
                    RefKind::Tag => 3,
                }
            };
            (rank, b.label.clone())
        });
    }

    // 3. Walk commits
    let mut revwalk = repo.revwalk().map_err(|e| e.to_string())?;
    // Use `Sort::TIME` (not `Sort::TOPOLOGICAL`) so libgit2 streams the top `limit` commits
    // lazily via its priority queue instead of walking the entire repository to the root commit.
    revwalk
        .set_sorting(Sort::TIME)
        .map_err(|e| e.to_string())?;

    match branch_filter {
        BranchFilter::All => {
            let _ = revwalk.push_head();
            for b in &branches {
                if matches!(b.kind, RefKind::Tag) {
                    continue;
                }
                if let Ok(oid) = Oid::from_str(&b.target_oid) {
                    let _ = revwalk.push(oid);
                }
            }
        }
        BranchFilter::Head => {
            let _ = revwalk.push_head();
        }
        BranchFilter::Ref { ref_name, .. } => {
            if revwalk.push_ref(ref_name).is_err() {
                let _ = revwalk.push_head();
            }
        }
    }

    let mut commits = Vec::new();
    let mut author_set = HashSet::new();

    for oid_res in revwalk.take(limit) {
        let Ok(oid) = oid_res else {
            continue;
        };
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let id = oid.to_string();
        let short_id = id.get(..8).unwrap_or(&id).to_owned();
        let parents = commit
            .parent_ids()
            .map(|p| p.to_string())
            .collect();
        let raw_msg = commit.message().unwrap_or("");
        let (subject, body) = split_commit_message(raw_msg);
        let author = commit.author();
        let author_name = author.name().unwrap_or("Unknown").to_owned();
        let author_email = author.email().unwrap_or("").to_owned();
        author_set.insert(author_name.clone());

        let is_head = head_oid.as_deref() == Some(id.as_str());
        let refs = refs_by_oid.remove(&id).unwrap_or_default();

        commits.push(LogCommit {
            id,
            short_id,
            parents,
            subject,
            body,
            author_name,
            author_email,
            time_seconds: commit.time().seconds(),
            refs,
            is_head,
        });
    }

    let mut authors: Vec<String> = author_set.into_iter().collect();
    authors.sort_by_key(|a| a.to_lowercase());

    Ok(GitLogData {
        head_oid,
        head_branch,
        branches,
        commits,
        authors,
    })
}

/// Filters `commits` by query text/hash (with optional regex and case-sensitivity), author name,
/// and date preset.
pub fn filter_commits(
    commits: &[LogCommit],
    query: &str,
    use_regex: bool,
    case_sensitive: bool,
    user: Option<&str>,
    date: DateFilter,
    now_secs: i64,
) -> Vec<LogCommit> {
    let trimmed = query.trim();
    let cutoff = date.cutoff_seconds(now_secs);

    let regex_matcher = if use_regex && !trimmed.is_empty() {
        RegexMatcherBuilder::new()
            .case_insensitive(!case_sensitive)
            .build(trimmed)
            .ok()
    } else {
        None
    };
    let needle_lower = (!use_regex && !case_sensitive).then(|| trimmed.to_lowercase());

    commits
        .iter()
        .filter(|c| {
            if let Some(u) = user
                && c.author_name != u
            {
                return false;
            }
            if let Some(min_t) = cutoff
                && c.time_seconds < min_t
            {
                return false;
            }
            if trimmed.is_empty() {
                return true;
            }
            if use_regex {
                let Some(matcher) = regex_matcher.as_ref() else {
                    return false;
                };
                matcher
                    .is_match(c.subject.as_bytes())
                    .unwrap_or(false)
                    || matcher
                        .is_match(c.id.as_bytes())
                        .unwrap_or(false)
                    || matcher
                        .is_match(c.author_name.as_bytes())
                        .unwrap_or(false)
            } else if case_sensitive {
                c.subject.contains(trimmed)
                    || c.id.starts_with(trimmed)
                    || c.short_id.contains(trimmed)
                    || c.author_name.contains(trimmed)
            } else {
                let needle = needle_lower.as_deref().unwrap_or("");
                c.subject.to_lowercase().contains(needle)
                    || c.id.to_lowercase().starts_with(needle)
                    || c.short_id.to_lowercase().contains(needle)
                    || c.author_name.to_lowercase().contains(needle)
            }
        })
        .cloned()
        .collect()
}

/// Returns current UNIX timestamp in seconds.
pub fn now_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Formats a commit's UNIX timestamp compactly for the Date column (`Today 5:17 AM` or
/// `24/11/26, 9:34 PM`).
pub fn format_commit_date(epoch_secs: i64, now_secs: i64) -> String {
    let (y, m, d, hour, min) = unix_to_ymd_hm(epoch_secs);
    let (ny, nm, nd, _, _) = unix_to_ymd_hm(now_secs);
    let (h12, ampm) = to_12h(hour);
    if y == ny && m == nm && d == nd {
        format!("Today {h12}:{min:02} {ampm}")
    } else {
        let yy = (y % 100).abs();
        format!("{d:02}/{m:02}/{yy:02}, {h12}:{min:02} {ampm}")
    }
}

fn to_12h(hour: u32) -> (u32, &'static str) {
    match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    }
}

/// Civil date/time conversion from UNIX epoch seconds (Howard Hinnant's algorithm, UTC).
fn unix_to_ymd_hm(secs: i64) -> (i64, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32, hour, min)
}

fn split_commit_message(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    match trimmed.split_once('\n') {
        Some((first, rest)) => (first.trim().to_owned(), rest.trim().to_owned()),
        None => (trimmed.to_owned(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn loads_branches_commits_and_ref_badges_from_repo() {
        let scratch = Scratch::new("git_log_load");
        let repo = git2::Repository::init(&scratch.0).expect("init");
        std::fs::write(scratch.0.join("a.rs"), "let a = 1;\n").expect("write");
        let mut idx = repo.index().expect("index");
        idx.add_path(Path::new("a.rs")).expect("add");
        let tree_id = idx.write_tree().expect("tree");
        let tree = repo.find_tree(tree_id).expect("find");
        let sig = git2::Signature::now("Alice", "alice@example.com").expect("sig");
        let oid = repo
            .commit(
                Some("HEAD"),
                &sig,
                &sig,
                "Initial commit\n\nBody line",
                &tree,
                &[],
            )
            .expect("commit");

        let data = load_git_log(&scratch.0, &BranchFilter::All, 50).expect("load log");
        assert_eq!(data.commits.len(), 1);
        assert_eq!(data.commits[0].id, oid.to_string());
        assert_eq!(data.commits[0].subject, "Initial commit");
        assert_eq!(data.commits[0].body, "Body line");
        assert!(data.commits[0].is_head);
        assert!(!data.commits[0].refs.is_empty());
        assert_eq!(data.authors, vec!["Alice"]);

        // Tag attached to a commit on a branch still shows up as a badge and in branches list.
        let commit_obj = repo.find_object(oid, None).expect("commit obj");
        repo.tag_lightweight("v0.1.0", &commit_obj, false)
            .expect("tag");
        let with_tag = load_git_log(&scratch.0, &BranchFilter::All, 50).expect("load log with tag");
        assert!(
            with_tag.commits[0]
                .refs
                .iter()
                .any(|r| r.kind == RefKind::Tag && r.label == "v0.1.0"),
            "tag badge still appears on commits reachable from branches"
        );
        assert!(
            with_tag
                .branches
                .iter()
                .any(|b| b.kind == RefKind::Tag && b.name == "v0.1.0")
        );
    }

    #[test]
    fn filter_commits_supports_text_hash_regex_case_user_and_date() {
        let commits = vec![
            LogCommit {
                id: "a44ad95a0000".into(),
                short_id: "a44ad95a".into(),
                parents: vec![],
                subject: "Added tooltips to diff view".into(),
                body: String::new(),
                author_name: "Alice".into(),
                author_email: "a@x.com".into(),
                time_seconds: 1_700_000_000,
                refs: vec![],
                is_head: true,
            },
            LogCommit {
                id: "b11cd22e0000".into(),
                short_id: "b11cd22e".into(),
                parents: vec![],
                subject: "Fix TLS handshake".into(),
                body: String::new(),
                author_name: "Bob".into(),
                author_email: "b@x.com".into(),
                time_seconds: 1_699_000_000,
                refs: vec![],
                is_head: false,
            },
        ];

        assert_eq!(
            filter_commits(
                &commits,
                "tooltips",
                false,
                false,
                None,
                DateFilter::Any,
                1_700_000_100
            )
            .len(),
            1
        );
        assert_eq!(
            filter_commits(
                &commits,
                "TLS",
                false,
                true,
                None,
                DateFilter::Any,
                1_700_000_100
            )
            .len(),
            1
        );
        assert_eq!(
            filter_commits(
                &commits,
                "tls",
                false,
                true,
                None,
                DateFilter::Any,
                1_700_000_100
            )
            .len(),
            0
        );
        assert_eq!(
            filter_commits(
                &commits,
                "^Fix\\s+TLS",
                true,
                true,
                None,
                DateFilter::Any,
                1_700_000_100
            )
            .len(),
            1
        );
        assert_eq!(
            filter_commits(
                &commits,
                "",
                false,
                false,
                Some("Bob"),
                DateFilter::Any,
                1_700_000_100
            )
            .len(),
            1
        );
        assert_eq!(
            filter_commits(
                &commits,
                "",
                false,
                false,
                None,
                DateFilter::Last24Hours,
                1_700_000_100
            )
            .len(),
            1
        );
    }

    #[test]
    fn format_commit_date_formats_today_and_past_dates() {
        let now = 1_700_050_000;
        assert!(format_commit_date(now - 60, now).starts_with("Today "));
        let old = format_commit_date(now - 5 * 86_400, now);
        assert!(old.contains('/') && old.contains(','));
    }
}
