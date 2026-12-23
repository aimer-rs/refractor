//! What the Git Log panel shows of a repository (branches, tags, commits, ref badges) and how commits are filtered. The
//! history itself is read by [`super::log_walk`].

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use git2::{BranchType, Repository};
use grep_matcher::Matcher;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};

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

/// The branches and tags of a repository, and what is checked out.
#[derive(Clone, Debug, Default)]
pub struct LogRefs {
    pub head_oid: Option<String>,
    pub head_branch: Option<String>,
    pub branches: Vec<BranchEntry>,
    /// The badges of each commit a branch or a tag points to, by commit id.
    pub(crate) badges: HashMap<String, Vec<RefBadge>>,
}

/// Reads the branches, the tags and the badges of `repo`.
pub(crate) fn load_refs(repo: &Repository) -> LogRefs {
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

    LogRefs {
        head_oid,
        head_branch,
        branches,
        badges: refs_by_oid,
    }
}

/// What the toolbar of the Git Log panel narrows the history to. The default lets every commit through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    /// Looked for in the subject, the author and the commit id.
    pub query: String,
    pub use_regex: bool,
    pub case_sensitive: bool,
    /// The one author whose commits are shown.
    pub user: Option<String>,
    pub date: DateFilter,
}

impl LogFilter {
    /// Whether every commit is let through.
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty() && self.user.is_none() && self.date == DateFilter::Any
    }
}

/// The parts of a commit a filter looks at, borrowed so that a commit that is not shown is never copied.
#[derive(Clone, Copy)]
pub(crate) struct CommitText<'a> {
    pub id: &'a str,
    pub subject: &'a str,
    pub author: &'a str,
    pub time_seconds: i64,
}

/// How the query of a [`LogFilter`] is looked for, prepared once for a whole search.
enum Needle {
    Any,
    Regex(RegexMatcher),
    /// A regular expression that does not compile, which nothing matches.
    Invalid,
    Exact(String),
    /// In lower case.
    AnyCase(String),
}

/// A [`LogFilter`] made ready to be asked of many commits.
pub(crate) struct CommitMatcher {
    needle: Needle,
    user: Option<String>,
    cutoff: Option<i64>,
}

impl CommitMatcher {
    /// `now_secs` is what the date presets count back from.
    pub fn new(filter: &LogFilter, now_secs: i64) -> Self {
        let query = filter.query.trim();
        let needle = if query.is_empty() {
            Needle::Any
        } else if filter.use_regex {
            RegexMatcherBuilder::new()
                .case_insensitive(!filter.case_sensitive)
                .build(query)
                .map_or(Needle::Invalid, Needle::Regex)
        } else if filter.case_sensitive {
            Needle::Exact(query.to_owned())
        } else {
            Needle::AnyCase(query.to_lowercase())
        };
        Self {
            needle,
            user: filter.user.clone(),
            cutoff: filter.date.cutoff_seconds(now_secs),
        }
    }

    /// Whether a commit of `time_seconds` is older than the date preset allows.
    pub fn is_too_old(&self, time_seconds: i64) -> bool {
        self.cutoff.is_some_and(|cutoff| time_seconds < cutoff)
    }

    pub fn matches(&self, commit: CommitText) -> bool {
        if self.is_too_old(commit.time_seconds)
            || self.user.as_deref().is_some_and(|user| user != commit.author)
        {
            return false;
        }
        // The short id is the start of the id.
        let short_id = commit.id.get(..SHORT_ID_LEN).unwrap_or(commit.id);
        match &self.needle {
            Needle::Any => true,
            Needle::Invalid => false,
            Needle::Regex(regex) => [commit.subject, commit.id, commit.author]
                .iter()
                .any(|text| regex.is_match(text.as_bytes()).unwrap_or(false)),
            Needle::Exact(needle) => {
                commit.subject.contains(needle)
                    || commit.id.starts_with(needle)
                    || short_id.contains(needle)
                    || commit.author.contains(needle)
            }
            // An id is in lower case already.
            Needle::AnyCase(needle) => {
                commit.id.starts_with(needle)
                    || short_id.contains(needle)
                    || commit.subject.to_lowercase().contains(needle)
                    || commit.author.to_lowercase().contains(needle)
            }
        }
    }
}

/// How many characters of a commit id its short form has.
pub(crate) const SHORT_ID_LEN: usize = 8;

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

/// The subject and the body of a commit message.
pub(crate) fn split_commit_message(raw: &str) -> (&str, &str) {
    let trimmed = raw.trim();
    match trimmed.split_once('\n') {
        Some((first, rest)) => (first.trim(), rest.trim()),
        None => (trimmed, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log_walk::tests::read_all;
    use refractor_base::scratch::Scratch;
    use std::path::Path;

    /// The commits a filter of these parts lets through.
    fn filter_commits(
        commits: &[LogCommit],
        query: &str,
        use_regex: bool,
        case_sensitive: bool,
        user: Option<&str>,
        date: DateFilter,
        now_secs: i64,
    ) -> Vec<LogCommit> {
        let filter = LogFilter {
            query: query.to_owned(),
            use_regex,
            case_sensitive,
            user: user.map(str::to_owned),
            date,
        };
        let matcher = CommitMatcher::new(&filter, now_secs);
        commits
            .iter()
            .filter(|commit| {
                matcher.matches(CommitText {
                    id: &commit.id,
                    subject: &commit.subject,
                    author: &commit.author_name,
                    time_seconds: commit.time_seconds,
                })
            })
            .cloned()
            .collect()
    }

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

        let data = read_all(&scratch.0, BranchFilter::All);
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
        let with_tag = read_all(&scratch.0, BranchFilter::All);
        assert!(
            with_tag.commits[0]
                .refs
                .iter()
                .any(|r| r.kind == RefKind::Tag && r.label == "v0.1.0"),
            "tag badge still appears on commits reachable from branches"
        );
        assert!(
            with_tag
                .refs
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
