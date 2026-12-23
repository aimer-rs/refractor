//! Reading the history of a repository a page at a time, on a thread of its own, for the Git Log panel.
//!
//! The thread keeps its place in the history between pages, so the next page costs that page and not everything before it.
//! It also filters, so a search is over the whole history and not over what happens to be loaded, and the panel's thread
//! only ever sees the rows it is to show.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use git2::{Commit, Oid, Repository, Revwalk, Sort};

use super::log::{
    BranchFilter, CommitMatcher, CommitText, LogCommit, LogFilter, LogRefs, RefKind, SHORT_ID_LEN,
    load_refs, split_commit_message,
};
use super::log_graph::{GraphLayout, GraphRow};
use super::operations::open_repo;

/// One commit that is shown, with its part of the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRow {
    pub commit: LogCommit,
    pub graph: GraphRow,
}

/// What a [`LogPage`] says about the rows after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEnd {
    /// The thread is still looking: another page follows by itself.
    Searching,
    /// As many rows as were asked for: [`LogWalk::more`] asks for the next ones.
    Paused,
    /// There are no more commits.
    Finished,
}

/// Some rows of the history, which go after those of the pages before it.
#[derive(Clone, Debug)]
pub struct LogPage {
    /// Whether these are the first rows of a search, which replace what was shown.
    pub is_first: bool,
    pub rows: Vec<LogRow>,
    /// How many commits this search has looked at so far.
    pub scanned: usize,
    /// Every author met so far, in alphabetical order, when there is a new one.
    pub authors: Option<Vec<String>>,
    pub end: PageEnd,
}

/// What a [`LogWalk`] has to tell.
#[derive(Clone, Debug)]
pub enum LogEvent {
    /// The branches and tags, once, before any page.
    Refs(LogRefs),
    Page(LogPage),
    /// The history cannot be read, or not further than the pages so far.
    Failed(String),
}

struct Search {
    id: u64,
    filter: LogFilter,
    now_secs: i64,
    first_page: usize,
}

enum Command {
    Search(Search),
    More,
}

enum Message {
    Refs(LogRefs),
    Page { search: u64, page: LogPage },
    Failed(String),
}

/// The history of one branch filter of a repository, read by a thread that ends when this is dropped.
pub struct LogWalk {
    commands: Sender<Command>,
    messages: Receiver<Message>,
    /// The search whose pages are wanted: those of an earlier one may still be on their way.
    search: Cell<u64>,
    waiting: Cell<bool>,
}

impl LogWalk {
    /// How many rows are read at a time.
    pub const PAGE: usize = 400;
    /// How many commits are looked at between two looks at the clock and at what the panel asks.
    const CHECK_EVERY: usize = 64;
    /// How long a search that finds little goes on before it shows what it has.
    const REPORT_EVERY: Duration = Duration::from_millis(100);
    /// How many commits in a row have to be too old before the rest are taken to be. More than one, because a commit made
    /// on a machine whose clock was wrong is older than its parents.
    const OLD_IN_A_ROW: usize = 256;

    /// Starts reading the repository that holds `dir`. Nothing is shown of it before a [`LogWalk::search`].
    pub fn open(dir: PathBuf, branch_filter: BranchFilter) -> Self {
        let (commands, asked) = channel();
        let (messages, received) = channel();
        std::thread::spawn(move || {
            let result = open_repo(&dir).and_then(|repo| {
                Reader::new(&repo, branch_filter, &asked, &messages).run()
            });
            if let Err(error) = result {
                // The panel may be gone, and then nobody is there to be told.
                let _ = messages.send(Message::Failed(error));
            }
        });
        Self {
            commands,
            messages: received,
            search: Cell::new(0),
            waiting: Cell::new(false),
        }
    }

    /// Shows the commits `filter` lets through, from the newest, in place of the search before it.
    ///
    /// The first page comes at once with what there is, unless `first_page` is more than 0: then it is held back until it has
    /// that many rows, so that reading a history again does not shorten the list the user is in the middle of.
    pub fn search(&self, filter: LogFilter, now_secs: i64, first_page: usize) {
        let id = self.search.get() + 1;
        self.search.set(id);
        self.ask(Command::Search(Search {
            id,
            filter,
            now_secs,
            first_page,
        }));
    }

    /// Asks for the next page of a search that is [`PageEnd::Paused`].
    pub fn more(&self) {
        self.ask(Command::More);
    }

    fn ask(&self, command: Command) {
        self.waiting.set(true);
        // A thread that has ended is told of by `try_next`.
        let _ = self.commands.send(command);
    }

    /// Whether something that was asked for is still to come.
    pub fn is_waiting(&self) -> bool {
        self.waiting.get()
    }

    /// What has come since, one at a time. It never blocks.
    pub fn try_next(&self) -> Option<LogEvent> {
        loop {
            match self.messages.try_recv() {
                Ok(Message::Refs(refs)) => return Some(LogEvent::Refs(refs)),
                Ok(Message::Page { search, page }) => {
                    if search != self.search.get() {
                        continue;
                    }
                    if page.end != PageEnd::Searching {
                        self.waiting.set(false);
                    }
                    return Some(LogEvent::Page(page));
                }
                Ok(Message::Failed(error)) => {
                    self.waiting.set(false);
                    return Some(LogEvent::Failed(error));
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return self.waiting.replace(false).then(|| {
                        LogEvent::Failed("reading the history stopped unexpectedly".to_owned())
                    });
                }
            }
        }
    }
}

/// The side of a [`LogWalk`] that is on the thread.
struct Reader<'a> {
    repo: &'a Repository,
    refs: LogRefs,
    branch_filter: BranchFilter,
    commands: &'a Receiver<Command>,
    messages: &'a Sender<Message>,
    authors: BTreeSet<String>,
    /// Whether `authors` has one the panel was not told of.
    new_author: bool,
}

impl<'a> Reader<'a> {
    fn new(
        repo: &'a Repository,
        branch_filter: BranchFilter,
        commands: &'a Receiver<Command>,
        messages: &'a Sender<Message>,
    ) -> Self {
        Self {
            repo,
            refs: load_refs(repo),
            branch_filter,
            commands,
            messages,
            authors: BTreeSet::new(),
            new_author: false,
        }
    }

    /// Answers until the panel is gone.
    fn run(mut self) -> Result<(), String> {
        let _ = self.messages.send(Message::Refs(self.refs.clone()));
        let mut next = self.wait_for_search();
        while let Some(search) = next {
            next = self.read(&search)?;
        }
        Ok(())
    }

    /// The next search, or `None` when the panel is gone.
    fn wait_for_search(&self) -> Option<Search> {
        loop {
            match self.commands.recv() {
                Ok(Command::Search(search)) => return Some(search),
                Ok(Command::More) => {}
                Err(_) => return None,
            }
        }
    }

    /// Reads the history for `search` until another one takes its place, which it returns, or the panel is gone.
    fn read(&mut self, search: &Search) -> Result<Option<Search>, String> {
        let repo = self.repo;
        let matcher = CommitMatcher::new(&search.filter, search.now_secs);
        let shows_all = search.filter.is_empty();
        let mut layout = GraphLayout::default();
        // The commits that have a row: a parent that is one of them (its clock was wrong) has no row further down.
        let mut shown: HashSet<Oid> = HashSet::new();
        let mut page = PageBuilder::new(search);
        let mut old_in_a_row = 0;

        for oid in self.start()? {
            if page.scanned.is_multiple_of(LogWalk::CHECK_EVERY) {
                match self.commands.try_recv() {
                    Ok(Command::Search(next)) => return Ok(Some(next)),
                    Ok(Command::More) | Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => return Ok(None),
                }
                if page.is_due() {
                    self.send(&mut page, PageEnd::Searching);
                }
            }
            // An error comes again on every later step, so the walk is over: what was read is shown, and then the error.
            let oid = match oid {
                Ok(oid) => oid,
                Err(error) => {
                    self.send(&mut page, PageEnd::Searching);
                    return Err(error.to_string());
                }
            };
            let Ok(commit) = repo.find_commit(oid) else {
                continue;
            };
            page.scanned += 1;
            self.meet_author(&commit);

            if matcher.is_too_old(commit.time().seconds()) {
                old_in_a_row += 1;
                if old_in_a_row == LogWalk::OLD_IN_A_ROW {
                    break;
                }
                continue;
            }
            old_in_a_row = 0;
            let id = oid.to_string();
            if !shows_all && !is_match(&matcher, &id, &commit) {
                continue;
            }

            // A full page is sent when there is a row after it, so that the last page is known to be the last.
            if page.is_full() {
                self.send(&mut page, PageEnd::Paused);
                match self.commands.recv() {
                    Ok(Command::More) => page.ask_more(),
                    Ok(Command::Search(next)) => return Ok(Some(next)),
                    Err(_) => return Ok(None),
                }
            }
            shown.insert(oid);
            let commit_row = self.commit_row(id, &commit);
            let parents: Vec<&str> = commit
                .parent_ids()
                .zip(&commit_row.parents)
                .filter(|(parent, id)| {
                    !shown.contains(parent)
                        && (shows_all
                            || repo
                                .find_commit(*parent)
                                .is_ok_and(|parent| is_match(&matcher, id, &parent)))
                })
                .map(|(_, id)| id.as_str())
                .collect();
            let graph = layout.push(&commit_row, &parents);
            page.push(LogRow {
                commit: commit_row,
                graph,
            });
        }
        self.send(&mut page, PageEnd::Finished);
        Ok(self.wait_for_search())
    }

    /// The commits of the branch filter, newest first.
    fn start(&self) -> Result<Revwalk<'a>, String> {
        let mut walk = self.repo.revwalk().map_err(|e| e.to_string())?;
        // `Sort::TIME` and not `Sort::TOPOLOGICAL`, which reads the whole history before the first commit.
        walk.set_sorting(Sort::TIME)
            .map_err(|e| e.to_string())?;
        // A repository with no commits has no head, and then there is nothing to read.
        match &self.branch_filter {
            BranchFilter::All => {
                let _ = walk.push_head();
                for branch in &self.refs.branches {
                    if branch.kind != RefKind::Tag
                        && let Ok(oid) = Oid::from_str(&branch.target_oid)
                    {
                        let _ = walk.push(oid);
                    }
                }
            }
            BranchFilter::Head => {
                let _ = walk.push_head();
            }
            BranchFilter::Ref { ref_name, .. } => {
                if walk.push_ref(ref_name).is_err() {
                    let _ = walk.push_head();
                }
            }
        }
        Ok(walk)
    }

    fn meet_author(&mut self, commit: &Commit) {
        let author = commit.author();
        let name = author.name().unwrap_or(UNKNOWN_AUTHOR);
        if !self.authors.contains(name) {
            self.authors.insert(name.to_owned());
            self.new_author = true;
        }
    }

    fn commit_row(&self, id: String, commit: &Commit) -> LogCommit {
        let (subject, body) = split_commit_message(commit.message().unwrap_or(""));
        let author = commit.author();
        LogCommit {
            short_id: id.get(..SHORT_ID_LEN).unwrap_or(&id).to_owned(),
            parents: commit
                .parent_ids()
                .map(|parent| parent.to_string())
                .collect(),
            subject: subject.to_owned(),
            body: body.to_owned(),
            author_name: author.name().unwrap_or(UNKNOWN_AUTHOR).to_owned(),
            author_email: author.email().unwrap_or("").to_owned(),
            time_seconds: commit.time().seconds(),
            refs: self
                .refs
                .badges
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            is_head: self.refs.head_oid.as_deref() == Some(id.as_str()),
            id,
        }
    }

    /// Sends the rows `page` has, and goes on with none.
    fn send(&mut self, page: &mut PageBuilder, end: PageEnd) {
        let authors = std::mem::take(&mut self.new_author).then(|| {
            let mut authors: Vec<String> = self.authors.iter().cloned().collect();
            authors.sort_by_key(|author| author.to_lowercase());
            authors
        });
        // The panel may be gone, which the next look at the commands tells.
        let _ = self.messages.send(Message::Page {
            search: page.search,
            page: page.take(authors, end),
        });
    }
}

/// The name of an author whose own is not text.
const UNKNOWN_AUTHOR: &str = "Unknown";

fn is_match(matcher: &CommitMatcher, id: &str, commit: &Commit) -> bool {
    let author = commit.author();
    matcher.matches(CommitText {
        id,
        subject: split_commit_message(commit.message().unwrap_or("")).0,
        author: author.name().unwrap_or(UNKNOWN_AUTHOR),
        time_seconds: commit.time().seconds(),
    })
}

/// The rows of a search that were not sent yet, and how many are still wanted.
struct PageBuilder {
    search: u64,
    rows: Vec<LogRow>,
    scanned: usize,
    /// How many rows until the search waits to be asked for more.
    wanted: usize,
    /// How many rows the first page is held back for.
    held_for: usize,
    is_first: bool,
    sent_at: Instant,
}

impl PageBuilder {
    fn new(search: &Search) -> Self {
        Self {
            search: search.id,
            rows: Vec::new(),
            scanned: 0,
            wanted: search.first_page.max(LogWalk::PAGE),
            held_for: search.first_page,
            is_first: true,
            sent_at: Instant::now(),
        }
    }

    fn push(&mut self, row: LogRow) {
        self.rows.push(row);
        self.wanted -= 1;
    }

    fn is_full(&self) -> bool {
        self.wanted == 0
    }

    fn ask_more(&mut self) {
        self.wanted = LogWalk::PAGE;
        self.sent_at = Instant::now();
    }

    /// Whether it is time to show what there is, though the search goes on.
    fn is_due(&self) -> bool {
        (!self.is_first || self.rows.len() >= self.held_for)
            && self.sent_at.elapsed() >= LogWalk::REPORT_EVERY
    }

    fn take(&mut self, authors: Option<Vec<String>>, end: PageEnd) -> LogPage {
        self.sent_at = Instant::now();
        LogPage {
            is_first: std::mem::take(&mut self.is_first),
            rows: std::mem::take(&mut self.rows),
            scanned: self.scanned,
            authors,
            end,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;
    use std::path::Path;

    const START: i64 = 1_700_000_000;
    const PATIENCE: Duration = Duration::from_secs(30);

    /// Everything a search came to.
    #[derive(Default)]
    pub(crate) struct Read {
        pub refs: LogRefs,
        pub commits: Vec<LogCommit>,
        pub graph: Vec<GraphRow>,
        pub authors: Vec<String>,
        scanned: usize,
        end: Option<PageEnd>,
        error: Option<String>,
    }

    impl Read {
        fn subjects(&self) -> Vec<&str> {
            self.commits
                .iter()
                .map(|commit| commit.subject.as_str())
                .collect()
        }
    }

    /// Takes in what comes until what was asked for is there.
    fn settle(walk: &LogWalk, read: &mut Read) {
        let started = Instant::now();
        while walk.is_waiting() {
            assert!(started.elapsed() < PATIENCE, "the page never came");
            match walk.try_next() {
                Some(LogEvent::Refs(refs)) => read.refs = refs,
                Some(LogEvent::Page(page)) => {
                    if page.is_first {
                        read.commits.clear();
                        read.graph.clear();
                    }
                    for row in page.rows {
                        read.commits.push(row.commit);
                        read.graph.push(row.graph);
                    }
                    if let Some(authors) = page.authors {
                        read.authors = authors;
                    }
                    read.scanned = page.scanned;
                    read.end = Some(page.end);
                }
                Some(LogEvent::Failed(error)) => read.error = Some(error),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    fn settle_all(walk: &LogWalk, read: &mut Read) {
        settle(walk, read);
        while read.end == Some(PageEnd::Paused) {
            walk.more();
            settle(walk, read);
        }
    }

    /// The whole history of `branch_filter`, page after page.
    pub(crate) fn read_all(dir: &Path, branch_filter: BranchFilter) -> Read {
        let walk = LogWalk::open(dir.to_path_buf(), branch_filter);
        let mut read = Read::default();
        walk.search(LogFilter::default(), START, 0);
        settle_all(&walk, &mut read);
        assert_eq!(read.error, None);
        read
    }

    fn query(text: &str) -> LogFilter {
        LogFilter {
            query: text.to_owned(),
            ..LogFilter::default()
        }
    }

    /// A repository to commit into, without files: only the history matters here.
    struct History {
        scratch: Scratch,
        repo: Repository,
    }

    impl History {
        fn new(name: &str) -> Self {
            let scratch = Scratch::new(name);
            let repo = Repository::init(&scratch.0).expect("init");
            Self { scratch, repo }
        }

        /// A line of `count` commits, `commit 0` first, a minute apart and up to `START`. Every tenth is by Bob.
        fn line(name: &str, count: usize) -> Self {
            let history = Self::new(name);
            let mut parent = None;
            for i in 0..count {
                let author = if i % 10 == 0 { "Bob" } else { "Alice" };
                let time = START - 60 * (count - 1 - i) as i64;
                let parents: Vec<Oid> = parent.into_iter().collect();
                parent = Some(history.commit(&format!("commit {i}"), author, time, &parents));
            }
            history.set_head(parent.expect("a commit"));
            history
        }

        fn commit(&self, subject: &str, author: &str, time: i64, parents: &[Oid]) -> Oid {
            let sig = git2::Signature::new(author, "dev@example.com", &git2::Time::new(time, 0))
                .expect("signature");
            let tree = self
                .repo
                .treebuilder(None)
                .and_then(|tree| tree.write())
                .and_then(|tree| self.repo.find_tree(tree))
                .expect("the empty tree");
            let parents: Vec<Commit> = parents
                .iter()
                .map(|parent| self.repo.find_commit(*parent).expect("parent"))
                .collect();
            self.repo
                .commit(None, &sig, &sig, subject, &tree, &parents.iter().collect::<Vec<_>>())
                .expect("commit")
        }

        fn set_head(&self, oid: Oid) {
            let head = self.repo.find_reference("HEAD").expect("HEAD");
            let branch = head.symbolic_target().expect("a branch").to_owned();
            self.repo
                .reference(&branch, oid, true, "test")
                .expect("branch");
        }

        fn walk(&self) -> LogWalk {
            LogWalk::open(self.scratch.0.clone(), BranchFilter::All)
        }
    }

    #[test]
    fn a_history_longer_than_a_page_is_read_to_its_first_commit_with_none_twice_and_none_left_out() {
        let count = LogWalk::PAGE * 2 + 50;
        let history = History::line("log_walk_pages", count);
        let walk = history.walk();
        let mut read = Read::default();
        walk.search(LogFilter::default(), START, 0);
        settle(&walk, &mut read);
        assert_eq!(read.commits.len(), LogWalk::PAGE);
        assert_eq!(read.end, Some(PageEnd::Paused), "it waits to be asked");

        settle_all(&walk, &mut read);
        let expected: Vec<String> = (0..count).rev().map(|i| format!("commit {i}")).collect();
        assert_eq!(read.subjects(), expected);
        assert_eq!(read.end, Some(PageEnd::Finished));
        assert_eq!(read.scanned, count);
        assert_eq!(read.authors, ["Alice", "Bob"]);
    }

    #[test]
    fn a_history_of_exactly_one_page_ends_with_it() {
        let history = History::line("log_walk_exact", LogWalk::PAGE);
        let walk = history.walk();
        let mut read = Read::default();
        walk.search(LogFilter::default(), START, 0);
        settle(&walk, &mut read);
        assert_eq!(read.commits.len(), LogWalk::PAGE);
        assert_eq!(read.end, Some(PageEnd::Finished), "there is no empty page to ask for");
    }

    #[test]
    fn a_repository_without_commits_has_an_empty_history_and_a_folder_outside_one_fails() {
        let history = History::new("log_walk_empty");
        let read = read_all(&history.scratch.0, BranchFilter::All);
        assert!(read.commits.is_empty());
        assert_eq!(read.end, Some(PageEnd::Finished));

        let walk = LogWalk::open(history.scratch.0.join("missing/folder"), BranchFilter::All);
        let mut read = Read::default();
        std::fs::remove_dir_all(history.scratch.0.join(".git")).expect("no repository");
        walk.search(LogFilter::default(), START, 0);
        settle(&walk, &mut read);
        assert!(read.commits.is_empty());
        assert!(read.error.is_some(), "it says why there is nothing");
    }

    #[test]
    fn a_search_finds_a_commit_far_beyond_the_first_page() {
        let history = History::line("log_walk_search", LogWalk::PAGE * 2);
        let walk = history.walk();
        let mut read = Read::default();
        walk.search(query("commit 3"), START, 0);
        settle_all(&walk, &mut read);
        assert_eq!(read.subjects().last(), Some(&"commit 3"), "one of the oldest");

        walk.search(query("no such commit"), START, 0);
        settle_all(&walk, &mut read);
        assert!(read.commits.is_empty(), "the rows of the last search are gone");
        assert_eq!(read.end, Some(PageEnd::Finished));

        walk.search(
            LogFilter {
                user: Some("Bob".to_owned()),
                ..LogFilter::default()
            },
            START,
            0,
        );
        settle_all(&walk, &mut read);
        assert_eq!(read.commits.len(), LogWalk::PAGE * 2 / 10);
        assert_eq!(read.authors, ["Alice", "Bob"], "a filter does not hide the others from the menu");
    }

    #[test]
    fn a_new_search_takes_the_place_of_the_one_before_it() {
        let history = History::line("log_walk_replace", LogWalk::PAGE * 2);
        let walk = history.walk();
        let mut read = Read::default();
        for text in ["c", "co", "com", "commit 79"] {
            walk.search(query(text), START, 0);
        }
        settle_all(&walk, &mut read);
        assert_eq!(read.commits.len(), 11, "79 and 790 to 799");
        assert!(read.commits.iter().all(|c| c.subject.starts_with("commit 79")));
    }

    #[test]
    fn reading_again_brings_as_many_rows_as_there_were_in_one_page() {
        let history = History::line("log_walk_again", LogWalk::PAGE * 3);
        let walk = history.walk();
        walk.search(LogFilter::default(), START, LogWalk::PAGE * 2);
        let started = Instant::now();
        let page = loop {
            assert!(started.elapsed() < PATIENCE, "the page never came");
            match walk.try_next() {
                Some(LogEvent::Page(page)) => break page,
                _ => std::thread::sleep(Duration::from_millis(1)),
            }
        };
        assert!(page.is_first);
        assert_eq!(page.rows.len(), LogWalk::PAGE * 2);
        assert_eq!(page.end, PageEnd::Paused);
    }

    #[test]
    fn a_date_ends_the_search_without_reading_the_rest_and_survives_a_wrong_clock() {
        let history = History::line("log_walk_date", LogWalk::PAGE * 2);
        // On top of the line, a commit whose clock was years behind.
        let head = history.repo.refname_to_id("HEAD").expect("head");
        let wrong = history.commit("wrong clock", "Alice", 1_000, &[head]);
        history.set_head(wrong);
        let walk = history.walk();
        let mut read = Read::default();
        let filter = LogFilter {
            date: crate::log::DateFilter::Last24Hours,
            ..LogFilter::default()
        };
        // The last 100 commits of the line are inside the day.
        walk.search(filter, START + 86_400 - 60 * 99, 0);
        settle_all(&walk, &mut read);
        assert_eq!(read.commits.len(), 100);
        assert_eq!(read.end, Some(PageEnd::Finished));
        assert!(read.scanned < LogWalk::PAGE, "it read {}", read.scanned);
    }

    #[test]
    fn the_graph_goes_on_across_the_pages() {
        let history = History::new("log_walk_graph");
        // Two lines from one commit, one longer than a page, merged at the top.
        let base = history.commit("base", "Alice", START, &[]);
        let side = history.commit("side", "Alice", START + 1, &[base]);
        let mut main = base;
        for i in 0..LogWalk::PAGE as i64 + 20 {
            main = history.commit(&format!("main {i}"), "Alice", START + 2 + i, &[main]);
        }
        let merge = history.commit("merge", "Alice", START + 10_000, &[main, side]);
        history.set_head(merge);

        let read = read_all(&history.scratch.0, BranchFilter::All);
        assert_eq!(read.commits.len(), LogWalk::PAGE + 23);
        assert_eq!(
            read.graph,
            crate::log_graph::compute_graph_layout(&read.commits),
            "as if it had been read in one piece"
        );
        let last_of_page = &read.graph[LogWalk::PAGE - 1];
        assert_eq!(last_of_page.edges_out.len(), 1, "the line goes on into the next page");
        assert_eq!(last_of_page.pass_through.len(), 1, "and so does the one beside it");
    }

    #[test]
    fn a_filter_draws_a_line_only_to_a_parent_that_is_shown() {
        let history = History::new("log_walk_filtered_graph");
        let a = history.commit("fix a", "Alice", START, &[]);
        let b = history.commit("fix b", "Alice", START + 1, &[a]);
        let c = history.commit("other", "Alice", START + 2, &[b]);
        let d = history.commit("fix d", "Alice", START + 3, &[c]);
        history.set_head(d);
        let walk = history.walk();
        let mut read = Read::default();
        walk.search(query("fix"), START, 0);
        settle_all(&walk, &mut read);
        assert_eq!(read.subjects(), ["fix d", "fix b", "fix a"]);
        let lines: Vec<usize> = read.graph.iter().map(|row| row.edges_out.len()).collect();
        assert_eq!(lines, [0, 1, 0]);
    }

    /// Reads the repository named by `REFRACTOR_LOG_REPO` to its end: run it by hand.
    #[test]
    #[ignore = "a measurement, of a repository that is named in the environment"]
    fn measure_a_large_history() {
        let dir = PathBuf::from(std::env::var("REFRACTOR_LOG_REPO").expect("REFRACTOR_LOG_REPO"));
        let walk = LogWalk::open(dir, BranchFilter::All);
        let mut read = Read::default();
        let now = crate::log::now_epoch_seconds();
        let started = Instant::now();
        walk.search(LogFilter::default(), now, 0);
        settle(&walk, &mut read);
        eprintln!("first page: {:?}", started.elapsed());
        let mut slowest = Duration::ZERO;
        let all = Instant::now();
        while read.end == Some(PageEnd::Paused) {
            let page = Instant::now();
            walk.more();
            settle(&walk, &mut read);
            slowest = slowest.max(page.elapsed());
        }
        eprintln!(
            "the other pages: {:?}, slowest {slowest:?}, {} commits",
            all.elapsed(),
            read.commits.len()
        );
        let started = Instant::now();
        walk.search(query("no such commit anywhere"), now, 0);
        settle_all(&walk, &mut read);
        eprintln!("a search that finds nothing: {:?}, {} commits", started.elapsed(), read.scanned);
    }
}
