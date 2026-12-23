//! The commits [`super::git_log_panel::GitLogPanel`] shows: it asks a [`LogWalk`] for the history a page at a time, as the
//! list is scrolled to its end, and joins the pages into one list.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::ScrollController;

use super::git_log_graph::{COMMIT_ROW_HEIGHT, CommitListItem};
use refractor_git::log::{
    BranchFilter, LogFilter, LogRefs, format_commit_date, now_epoch_seconds,
};
use refractor_git::log_walk::{LogEvent, LogPage, LogWalk, PageEnd};

/// What is drawn. Everything in it is shared, so a rebuild takes a copy of it for nothing.
#[derive(Clone, Default)]
pub struct LogView {
    pub refs: Rc<LogRefs>,
    /// The authors met so far, for the `User ▾` filter.
    pub authors: Rc<Vec<String>>,
    pub items: Rc<Vec<Rc<CommitListItem>>>,
    /// The most lanes a row has, which is how wide the graph is.
    pub max_lanes: usize,
    /// The time the dates of `items` were written for.
    pub now_secs: i64,
}

/// The first page of a history, kept while the panel is closed.
struct CachedView {
    root: PathBuf,
    branch_filter: BranchFilter,
    view: LogView,
}

thread_local! {
    /// The history last shown, so that a panel opened again has something to show on its first frame.
    static LAST_VIEW: RefCell<Option<CachedView>> = const { RefCell::new(None) };
}

fn cached_view(root: &Path, branch_filter: &BranchFilter) -> Option<LogView> {
    LAST_VIEW.with_borrow(|last| {
        last.as_ref()
            .filter(|last| last.root == root && last.branch_filter == *branch_filter)
            .map(|last| last.view.clone())
    })
}

fn store_view(root: PathBuf, branch_filter: BranchFilter, view: LogView) {
    LAST_VIEW.set(Some(CachedView {
        root,
        branch_filter,
        view,
    }));
}

/// Which history is read.
#[derive(Clone, PartialEq, Eq)]
pub struct LogSource {
    pub root: PathBuf,
    pub branch_filter: BranchFilter,
    /// Goes up when the user asks to read it again.
    pub reload: u64,
}

/// Where the commit that was last looked for is in the list.
struct Located {
    id: String,
    index: Option<usize>,
    /// How many rows were looked through: only the ones after them are new.
    searched: usize,
}

pub struct LogFeed {
    walk: Option<Rc<LogWalk>>,
    source: Option<LogSource>,
    filter: LogFilter,
    view: LogView,
    scroll: ScrollController,
    scanned: usize,
    /// How the last page of the current search ended, or `None` before its first one.
    end: Option<PageEnd>,
    error: Option<String>,
    located: Option<Located>,
}

impl LogFeed {
    /// The next page is asked for when fewer rows than this are left below the viewport.
    const ROWS_AHEAD: f32 = 150.0;
    /// The tallest the list can be, in logical pixels.
    const VIEWPORT: f32 = super::git_log_panel::PANEL_MAX;

    /// `scroll` is the position of the list that shows the commits.
    pub fn new(scroll: ScrollController) -> Self {
        Self {
            walk: None,
            source: None,
            filter: LogFilter::default(),
            view: LogView::default(),
            scroll,
            scanned: 0,
            end: None,
            error: None,
            located: None,
        }
    }

    pub fn view(&self) -> &LogView {
        &self.view
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// How many commits the current search has looked at.
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    pub fn is_waiting(&self) -> bool {
        self.walk.as_ref().is_some_and(|walk| walk.is_waiting())
    }

    /// Whether the search has been going on for long enough to say so.
    pub fn is_searching(&self) -> bool {
        self.end == Some(PageEnd::Searching) && self.is_waiting()
    }

    /// Shows `source` through `filter`. What was shown stays until the first page of it is there. Returns the walk to listen
    /// to when nobody does yet.
    pub fn show(&mut self, source: LogSource, filter: LogFilter) -> Option<Rc<LogWalk>> {
        let same_source = self.source.as_ref() == Some(&source);
        if same_source && self.filter == filter {
            return None;
        }
        let same_root = self
            .source
            .as_ref()
            .is_some_and(|shown| shown.root == source.root);
        let read_again = same_root
            && self.filter == filter
            && self
                .source
                .as_ref()
                .is_some_and(|shown| shown.branch_filter == source.branch_filter);
        let first_page = if read_again { self.view.items.len() } else { 0 };
        if !same_root {
            self.view = LogView::default();
            self.located = None;
            if filter.is_empty()
                && let Some(view) = cached_view(&source.root, &source.branch_filter)
            {
                self.view = view;
            }
        }

        let kept = self.walk.take().filter(|_| same_source && self.error.is_none());
        let walk = kept.unwrap_or_else(|| {
            Rc::new(LogWalk::open(
                source.root.clone(),
                source.branch_filter.clone(),
            ))
        });
        let is_listened_to = walk.is_waiting();
        let now_secs = now_epoch_seconds();
        walk.search(filter.clone(), now_secs, first_page);
        self.view.now_secs = now_secs;
        self.source = Some(source);
        self.filter = filter;
        self.scanned = 0;
        self.end = None;
        self.error = None;
        self.walk = Some(Rc::clone(&walk));
        (!is_listened_to).then_some(walk)
    }

    /// Asks for the next page when the list is scrolled near the end of what there is. Returns the walk to listen to when it
    /// did.
    pub fn load_more(&mut self) -> Option<Rc<LogWalk>> {
        let walk = self.walk.as_ref()?;
        if self.end != Some(PageEnd::Paused) || walk.is_waiting() {
            return None;
        }
        let bottom = self.scroll.offset().y + Self::VIEWPORT;
        let rows_below = self.view.items.len() as f32 - bottom / COMMIT_ROW_HEIGHT;
        if rows_below >= Self::ROWS_AHEAD {
            return None;
        }
        walk.more();
        Some(Rc::clone(walk))
    }

    /// Takes in what the walk had to tell.
    pub fn apply(&mut self, event: LogEvent) {
        match event {
            LogEvent::Refs(refs) => self.view.refs = Rc::new(refs),
            LogEvent::Page(page) => self.add_page(page),
            LogEvent::Failed(error) => {
                // Rows of the search before this one are not what was asked for.
                if self.end.is_none() {
                    self.clear_rows();
                }
                self.end = None;
                self.error = Some(error);
            }
        }
    }

    fn add_page(&mut self, page: LogPage) {
        if page.is_first {
            self.clear_rows();
        }
        let now_secs = self.view.now_secs;
        // The list on screen holds the rows too, so this copies the handles, and never a commit.
        let items = Rc::make_mut(&mut self.view.items);
        for row in page.rows {
            self.view.max_lanes = self.view.max_lanes.max(row.graph.lane_count);
            items.push(Rc::new(CommitListItem {
                formatted_date: format_commit_date(row.commit.time_seconds, now_secs),
                commit: row.commit,
                graph: row.graph,
            }));
        }
        if let Some(authors) = page.authors {
            self.view.authors = Rc::new(authors);
        }
        self.scanned = page.scanned;
        self.end = Some(page.end);
        if page.is_first
            && self.filter.is_empty()
            && let Some(source) = &self.source
        {
            store_view(
                source.root.clone(),
                source.branch_filter.clone(),
                self.view.clone(),
            );
        }
    }

    fn clear_rows(&mut self) {
        self.view.items = Rc::default();
        self.view.max_lanes = 0;
        self.located = None;
    }

    /// The row of the commit `id`. Asked on every rebuild, so a row that was looked at is not looked at again.
    pub fn index_of(&mut self, id: &str) -> Option<usize> {
        let items = &self.view.items;
        let located = match &mut self.located {
            Some(located) if located.id == id => located,
            other => other.insert(Located {
                id: id.to_owned(),
                index: None,
                searched: 0,
            }),
        };
        if located.index.is_none() && located.searched < items.len() {
            located.index = items[located.searched..]
                .iter()
                .position(|item| item.commit.id == id)
                .map(|index| located.searched + index);
            located.searched = items.len();
        }
        located.index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::Vec2d;
    use refractor_git::log::LogCommit;
    use refractor_git::log_graph::compute_graph_layout;
    use refractor_git::log_walk::LogRow;

    fn page(range: std::ops::Range<usize>, is_first: bool, end: PageEnd) -> LogEvent {
        let commits: Vec<LogCommit> = range
            .map(|i| LogCommit {
                id: format!("{i:040x}"),
                short_id: format!("{i:08x}"),
                parents: vec![format!("{:040x}", i + 1)],
                subject: format!("commit {i}"),
                body: String::new(),
                author_name: "Alice".into(),
                author_email: String::new(),
                time_seconds: 0,
                refs: Vec::new(),
                is_head: i == 0,
            })
            .collect();
        let graph = compute_graph_layout(&commits);
        LogEvent::Page(LogPage {
            is_first,
            scanned: commits.len(),
            rows: commits
                .into_iter()
                .zip(graph)
                .map(|(commit, graph)| LogRow { commit, graph })
                .collect(),
            authors: is_first.then(|| vec!["Alice".to_owned()]),
            end,
        })
    }

    fn source(root: &str, reload: u64) -> LogSource {
        LogSource {
            root: PathBuf::from(root),
            branch_filter: BranchFilter::All,
            reload,
        }
    }

    /// Lets the walk of a folder that is not a repository answer, so that nothing is waited for.
    fn settle(walk: &LogWalk) {
        let started = std::time::Instant::now();
        while walk.is_waiting() {
            assert!(started.elapsed().as_secs() < 30, "the walk never answered");
            if walk.try_next().is_none() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn the_next_page_is_asked_for_near_the_end_and_only_when_there_is_one() {
        let scroll = ScrollController::new();
        let mut feed = LogFeed::new(scroll.clone());
        let walk = feed
            .show(source("/no/such/repo-feed", 0), LogFilter::default())
            .expect("a new walk to listen to");
        settle(&walk);
        feed.apply(page(0..400, true, PageEnd::Paused));

        assert!(feed.load_more().is_none(), "the top of the list is far from its end");
        scroll.jump_to(Vec2d { x: 0.0, y: 300.0 * COMMIT_ROW_HEIGHT });
        assert!(feed.load_more().is_some());
        assert!(feed.load_more().is_none(), "it is asked for once");

        settle(&walk);
        feed.apply(page(400..450, false, PageEnd::Finished));
        assert_eq!(feed.view().items.len(), 450);
        assert!(feed.load_more().is_none(), "the history is at its end");
    }

    #[test]
    fn a_page_goes_after_the_rows_there_are_and_a_first_page_replaces_them() {
        let mut feed = LogFeed::new(ScrollController::new());
        feed.apply(page(0..400, true, PageEnd::Paused));
        let shown = Rc::clone(&feed.view().items);
        feed.apply(page(400..800, false, PageEnd::Paused));
        assert_eq!(shown.len(), 400, "the list on screen is not changed under it");
        let items = Rc::clone(&feed.view().items);
        assert_eq!(items.len(), 800);
        assert!(Rc::ptr_eq(&items[0], &shown[0]), "a commit is not copied");
        assert_eq!(items[799].commit.subject, "commit 799");

        feed.apply(page(5..7, true, PageEnd::Finished));
        assert_eq!(feed.view().items.len(), 2);
    }

    #[test]
    fn the_selected_commit_is_found_when_its_page_comes() {
        let mut feed = LogFeed::new(ScrollController::new());
        let id = format!("{:040x}", 450);
        feed.apply(page(0..400, true, PageEnd::Paused));
        assert_eq!(feed.index_of(&id), None);
        feed.apply(page(400..800, false, PageEnd::Paused));
        assert_eq!(feed.index_of(&id), Some(450));
        feed.apply(page(440..460, true, PageEnd::Finished));
        assert_eq!(feed.index_of(&id), Some(10), "the rows were replaced");
    }

    #[test]
    fn a_failure_is_told_and_leaves_what_was_read_of_this_search_only() {
        let mut feed = LogFeed::new(ScrollController::new());
        feed.apply(page(0..400, true, PageEnd::Searching));
        feed.apply(LogEvent::Failed("broken".into()));
        assert_eq!(feed.error(), Some("broken"));
        assert_eq!(feed.view().items.len(), 400, "what was read is still true");

        feed.apply(LogEvent::Failed("broken".into()));
        assert!(feed.view().items.is_empty(), "the search after it got nowhere");
    }

    #[test]
    fn the_last_view_is_kept_for_its_folder_and_branch_only() {
        let (a, b) = (Path::new("/tmp/repo-a"), Path::new("/tmp/repo-b"));
        let mut feed = LogFeed::new(ScrollController::new());
        feed.show(
            LogSource {
                root: a.to_path_buf(),
                branch_filter: BranchFilter::All,
                reload: 0,
            },
            LogFilter::default(),
        );
        feed.apply(page(0..400, true, PageEnd::Paused));
        let hit = cached_view(a, &BranchFilter::All).expect("the same folder and branch");
        assert!(Rc::ptr_eq(&hit.items, &feed.view().items));
        assert_eq!(*hit.authors, ["Alice"]);
        assert!(cached_view(a, &BranchFilter::Head).is_none());
        assert!(cached_view(b, &BranchFilter::All).is_none());

        feed.apply(page(400..800, false, PageEnd::Paused));
        let hit = cached_view(a, &BranchFilter::All).expect("still there");
        assert_eq!(hit.items.len(), 400, "the first page only");
    }
}
