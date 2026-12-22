//! What the panes of the conflict resolver share, and the widgets that follow it.
//!
//! The `Result` pane is a `TextArea`, and a `TextArea` lays out and styles its window of the text
//! again whenever anything above it rebuilds: reconciliation hands it a new element, with no
//! layout cache. So the view does not rebuild as a whole when something small changes. What
//! changes lives in a [`ViewFeed`], and each part of the screen is a [`Follower`] of the parts of
//! the feed it paints from: a scroll frame rebuilds the painted panes, a pointer over a glyph the
//! side pane that holds it, a keystroke the bands and the counts, and the text area is left alone
//! unless its own size or focus changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer::{
    AnyWidget, BuildContext, State, StateUpdater, StateView, StatefulWidget, Vec2d, Widget,
};
use refractor_text::merge::MergeModel;

use crate::components::frame_watch::Scale;
use crate::screen::editor::conflict_canvas::{GutterAction, GutterSide, snap_to_device};
use crate::screen::editor::conflict_toolbar::{ConflictTool, ToolbarLabels};
use crate::screen::editor::diff_canvas::DiffRenderData;
use crate::screen::editor::diff_selection::DiffSelection;

/// Extra blank rows below the file so the bottom breathes when scrolling.
const BOTTOM_PAD_ROWS: f32 = 6.0;
/// The content is as wide as the widest line, rounded up to this many columns: typing at the end
/// of the longest line then widens it once in a while, not on every key, and every width is a
/// rebuild of the text area.
const WIDTH_STEP_COLS: usize = 16;
/// Room right of the longest line, in logical pixels.
const WIDTH_MARGIN: f32 = 120.0;
const MIN_WIDTH: f32 = 600.0;

/// The glyph of a side pane the pointer is over.
pub type Hover = (GutterSide, usize, GutterAction);

/// The parts of the [`ViewFeed`] a [`Follower`] is rebuilt for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Follow(u16);

impl Follow {
    /// The scroll offset moved.
    pub const SCROLL: Self = Self(1);
    /// The glyph under the pointer changed, in the `Ours` pane.
    pub const HOVER_LEFT: Self = Self(1 << 1);
    /// The lines of the result or its regions changed: what is painted from them is stale. A key typed in a line that no
    /// conflict was waiting on is not that.
    pub const LAYOUT: Self = Self(1 << 2);
    /// The size of the content changed.
    pub const SIZE: Self = Self(1 << 3);
    /// The conflict that is stepped to changed.
    pub const CONFLICT: Self = Self(1 << 4);
    /// The `Result` text area gained or lost the focus.
    pub const FOCUS: Self = Self(1 << 5);
    /// The number of conflicts, or of those left, changed.
    pub const COUNTS: Self = Self(1 << 6);
    /// The glyph under the pointer changed, in the `Theirs` pane.
    pub const HOVER_RIGHT: Self = Self(1 << 7);
    /// The toolbar's width moved across the one that decides its [`ToolbarLabels`].
    pub const LABELS: Self = Self(1 << 8);
    /// The toolbar icon under the pointer changed, whose tooltip is shown.
    pub const TOOL: Self = Self(1 << 9);
    /// The text selected in the `Ours` or `Theirs` pane changed.
    pub const SELECTION: Self = Self(1 << 10);

    /// The follow of a side pane's glyph.
    pub const fn hover(side: GutterSide) -> Self {
        match side {
            GutterSide::Left => Self::HOVER_LEFT,
            GutterSide::Right => Self::HOVER_RIGHT,
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOr for Follow {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What a [`Follower`] builds from.
#[derive(Clone, Copy)]
pub struct View {
    /// Where the panes are scrolled to, in logical pixels.
    pub offset: Vec2d,
    pub hovered: Option<Hover>,
    /// The conflict that was stepped to last.
    pub current: Option<usize>,
    pub focused: bool,
    /// The size of the scrolled content, which the three panes share.
    pub size: Vec2d,
    /// Conflicts left, and all of them.
    pub counts: (usize, usize),
    /// How the toolbar words itself, for the width it was last laid out at.
    pub labels: ToolbarLabels,
    /// The toolbar icon under the pointer, and the left edge of it in the window.
    pub tool: Option<(ConflictTool, f32)>,
    /// The text selected in the `Ours` (left) or `Theirs` (right) pane; one at a time.
    pub selection: Option<DiffSelection>,
}

/// What turns a model into a size: the metrics of the font and the width of the other two files.
#[derive(Clone, Copy, Default)]
pub struct Metrics {
    pub line_height: f32,
    pub char_width: f32,
    /// The widest `Ours` or `Theirs` line, in columns.
    pub side_cols: usize,
}

/// The state shared by the parts of the conflict resolver, and the [`Follower`]s to tell when a
/// part of it changes. Every setter wakes the followers of that part only, and none when the value
/// is the one it already had.
pub struct ViewFeed {
    view: Cell<View>,
    metrics: Cell<Metrics>,
    /// The widest `Result` line seen so far, in columns. It does not shrink while the text is
    /// edited: the width follows what was typed, and reading every line to see the longest go
    /// would cost the file on every key.
    result_cols: Cell<usize>,
    followers: RefCell<Vec<(Follow, StateUpdater<FollowerState>)>>,
    /// The display's scale. The panes are drawn at their scroll rounded to a whole device pixel
    /// (as the `Result` text is), so a scroll is a new position when it lands on another one.
    scale: Scale,
}

impl ViewFeed {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            view: Cell::new(View {
                offset: Vec2d::ZERO,
                hovered: None,
                current: None,
                focused: false,
                size: Vec2d::ZERO,
                counts: (0, 0),
                labels: ToolbarLabels::Full,
                tool: None,
                selection: None,
            }),
            metrics: Cell::new(Metrics::default()),
            result_cols: Cell::new(0),
            followers: RefCell::new(Vec::new()),
            scale: Rc::new(Cell::new(1.0)),
        })
    }

    /// The display's scale, for the view to record as it is drawn, and its painters to read.
    pub fn scale(&self) -> Scale {
        Rc::clone(&self.scale)
    }

    /// Whether the offsets `a` and `b` are drawn on different device pixels.
    fn drawn_apart(&self, a: f32, b: f32) -> bool {
        let scale = self.scale.get();
        snap_to_device(a, scale) != snap_to_device(b, scale)
    }

    pub fn view(&self) -> View {
        self.view.get()
    }

    /// Records a vertical offset, and wakes the followers of the scroll if it is drawn on another
    /// device pixel than the offset before; returns whether it did. A move within a pixel wakes
    /// nothing, and is kept: the next one is measured from it, so the panes are never left drawn
    /// a pixel from where the `Result` is.
    pub fn set_y(&self, y: f32) -> bool {
        let mut view = self.view.get();
        let moved = self.drawn_apart(view.offset.y, y);
        view.offset.y = y;
        self.view.set(view);
        if moved {
            self.notify(Follow::SCROLL);
        }
        moved
    }

    /// Records a sideways offset; see [`Self::set_y`].
    pub fn set_x(&self, x: f32) -> bool {
        let mut view = self.view.get();
        let moved = self.drawn_apart(view.offset.x, x);
        view.offset.x = x;
        self.view.set(view);
        if moved {
            self.notify(Follow::SCROLL);
        }
        moved
    }

    pub fn set_hovered(&self, hovered: Option<Hover>) {
        let mut view = self.view.get();
        if view.hovered != hovered {
            // Only the pane the pointer left and the one it entered have anything to repaint.
            let mut woken = Follow(0);
            for side in view
                .hovered
                .iter()
                .chain(hovered.iter())
                .map(|hover| hover.0)
            {
                woken = woken | Follow::hover(side);
            }
            view.hovered = hovered;
            self.view.set(view);
            self.notify(woken);
        }
    }

    pub fn set_current(&self, current: Option<usize>) {
        let mut view = self.view.get();
        if view.current != current {
            view.current = current;
            self.view.set(view);
            self.notify(Follow::CONFLICT);
        }
    }

    pub fn set_focused(&self, focused: bool) {
        let mut view = self.view.get();
        if view.focused != focused {
            view.focused = focused;
            self.view.set(view);
            self.notify(Follow::FOCUS);
        }
    }

    /// Records the width the toolbar was laid out at, and wakes the toolbar if that changes its labels:
    /// a window dragged wider rebuilds it twice at most, not on every pixel. It survives
    /// [`begin_file`](Self::begin_file), so the next file's toolbar starts with the right labels.
    pub fn set_toolbar_width(&self, width: f32) {
        let mut view = self.view.get();
        let labels = ToolbarLabels::for_width(width);
        if view.labels != labels {
            view.labels = labels;
            self.view.set(view);
            self.notify(Follow::LABELS);
        }
    }

    /// Records the text selected in a side pane, and wakes the side panes if it changed.
    pub fn set_selection(&self, selection: Option<DiffSelection>) {
        let mut view = self.view.get();
        if view.selection != selection {
            view.selection = selection;
            self.view.set(view);
            self.notify(Follow::SELECTION);
        }
    }

    /// Records that the pointer moved onto the toolbar icon `tool`, whose left edge in the window is
    /// at `x`, or off it (`None`), and wakes the tooltip if it changed. Leaving an icon that is no
    /// longer the one recorded changes nothing: the pointer went straight to the next one, and that
    /// may be told first.
    pub fn hover_tool(&self, tool: ConflictTool, x: Option<f32>) {
        let mut view = self.view.get();
        let tool = match x {
            Some(x) => Some((tool, x)),
            None if view
                .tool
                .is_some_and(|(shown, _)| shown == tool) =>
            {
                None
            }
            None => return,
        };
        if view.tool != tool {
            view.tool = tool;
            self.view.set(view);
            self.notify(Follow::TOOL);
        }
    }

    /// The text of the result changed in `changed`, the lines of the model that are new, or in an
    /// unknown part of it (`None`). `layout_changed` says whether what is drawn from the regions
    /// has to be drawn again; see [`ResultEdit`](refractor_text::merge::ResultEdit).
    pub fn text_changed(
        &self,
        model: &MergeModel,
        changed: Option<std::ops::Range<usize>>,
        layout_changed: bool,
    ) {
        let before = self.view.get();
        match changed {
            Some(lines) => {
                let lines = lines.start.min(model.result_lines.len())
                    ..lines.end.min(model.result_lines.len());
                let cols = DiffRenderData::compute_max_cols(&model.result_lines[lines]);
                self.result_cols
                    .set(self.result_cols.get().max(cols));
            }
            None => self
                .result_cols
                .set(DiffRenderData::compute_max_cols(&model.result_lines)),
        }
        let after = self.measured(before, model);
        self.view.set(after);
        let mut woken = Follow(0);
        if layout_changed {
            woken = woken | Follow::LAYOUT;
        }
        if after.size != before.size {
            woken = woken | Follow::SIZE;
        }
        if after.counts != before.counts {
            woken = woken | Follow::COUNTS;
        }
        self.notify(woken);
    }

    /// Starts over for a model of another file: scrolled to the top, the pointer off every glyph and
    /// `current` the conflict stepped to. Quiet: it is for a rebuild of the whole view, which builds
    /// every follower anew.
    pub fn begin_file(&self, model: &MergeModel, current: Option<usize>) {
        self.result_cols
            .set(DiffRenderData::compute_max_cols(&model.result_lines));
        let mut view = self.measured(self.view.get(), model);
        view.offset = Vec2d::ZERO;
        view.hovered = None;
        view.selection = None;
        view.current = current;
        self.view.set(view);
    }

    /// Takes the metrics a build measured, and sizes the content by them. Quiet, like
    /// [`begin_file`](Self::begin_file).
    pub fn set_metrics(&self, metrics: Metrics, model: &MergeModel) {
        self.metrics.set(metrics);
        let view = self.measured(self.view.get(), model);
        self.view.set(view);
    }

    fn measured(&self, mut view: View, model: &MergeModel) -> View {
        let metrics = self.metrics.get();
        let cols = self.result_cols.get().max(metrics.side_cols);
        let cols = cols.div_ceil(WIDTH_STEP_COLS) * WIDTH_STEP_COLS;
        view.size = Vec2d {
            x: (cols as f32 * metrics.char_width + WIDTH_MARGIN).max(MIN_WIDTH),
            y: ((model.result_lines.len() as f32 + BOTTOM_PAD_ROWS) * metrics.line_height)
                .max(metrics.line_height * 8.0),
        };
        view.counts = (
            model.unresolved_conflict_count(),
            model.total_conflict_count(),
        );
        view
    }

    fn follow(&self, follow: Follow, follower: StateUpdater<FollowerState>) {
        self.followers
            .borrow_mut()
            .push((follow, follower));
    }

    /// Rebuilds the followers of `parts` that are still in the tree, and forgets those that are not.
    fn notify(&self, parts: Follow) {
        self.followers
            .borrow_mut()
            .retain(|(follow, follower)| {
                !follow.intersects(parts) || follower.try_set_state(|_| {}).is_some()
            });
    }
}

/// A widget built from the [`View`], which is rebuilt when a part of it that it follows changes, and
/// not when what holds it is rebuilt for another reason.
#[derive(Clone, StatefulWidget)]
pub struct Follower {
    feed: Rc<ViewFeed>,
    follow: Follow,
    build: Rc<dyn Fn(View) -> AnyWidget>,
}

impl Follower {
    pub fn new(
        feed: &Rc<ViewFeed>,
        follow: Follow,
        build: impl Fn(View) -> AnyWidget + 'static,
    ) -> Self {
        Self {
            feed: Rc::clone(feed),
            follow,
            build: Rc::new(build),
        }
    }
}

pub struct FollowerState {
    feed: Rc<ViewFeed>,
    follow: Follow,
    build: Rc<dyn Fn(View) -> AnyWidget>,
}

impl State<Follower> for FollowerState {
    fn create(widget: Follower) -> Self {
        Self {
            feed: widget.feed,
            follow: widget.follow,
            build: widget.build,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.feed.follow(self.follow, updater);
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.build = new.build;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        (this.build)(this.feed.view())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: Metrics = Metrics {
        line_height: 20.0,
        char_width: 10.0,
        side_cols: 0,
    };

    /// A feed for a file of `lines` short lines with a conflict at line 1.
    fn fed(lines: usize) -> (Rc<ViewFeed>, MergeModel) {
        let text = |middle: &str| {
            (0..lines)
                .map(|row| {
                    if row == 1 {
                        format!("{middle}\n")
                    } else {
                        format!("line {row}\n")
                    }
                })
                .collect::<String>()
        };
        let model = MergeModel::compute(Some(&text("base")), &text("ours"), &text("theirs"));
        let feed = ViewFeed::new();
        feed.begin_file(&model, None);
        feed.set_metrics(METRICS, &model);
        (feed, model)
    }

    #[test]
    fn sizes_the_content_by_the_lines_and_the_floor_of_the_width() {
        let (feed, model) = fed(30);
        let size = feed.view().size;
        assert_eq!(
            size.y,
            (model.result_lines.len() as f32 + BOTTOM_PAD_ROWS) * 20.0
        );
        assert_eq!(
            size.x, MIN_WIDTH,
            "short lines leave the width at its floor"
        );
    }

    #[test]
    fn a_short_file_is_at_least_eight_lines_tall() {
        let (feed, _) = fed(2);
        assert_eq!(feed.view().size.y, 8.0 * 20.0);
    }

    #[test]
    fn counts_follow_the_conflicts() {
        let (feed, mut model) = fed(30);
        assert_eq!(feed.view().counts, (1, 1));
        model.accept_all_left();
        feed.text_changed(&model, None, true);
        assert_eq!(feed.view().counts, (0, 1));
    }

    #[test]
    fn widens_in_steps_for_the_lines_that_changed_and_never_narrows() {
        let (feed, mut model) = fed(30);
        let wide = "x".repeat(100);

        let new_text = model_text_with(&model, 5, &wide);
        let changed = model.sync_result_text(&new_text);
        feed.text_changed(&model, changed.map(|edit| edit.lines), true);
        let widened = feed.view().size.x;
        // 100 columns at 10 px, rounded up to a step of 16 columns, and the margin.
        assert_eq!(widened, 112.0 * 10.0 + WIDTH_MARGIN);

        // A key at the end of that line stays inside the same step: the text area is not rebuilt.
        let new_text = model_text_with(&model, 5, &format!("{wide}x"));
        let changed = model.sync_result_text(&new_text);
        feed.text_changed(&model, changed.map(|edit| edit.lines), true);
        assert_eq!(feed.view().size.x, widened);

        // The line is short again, and the width stays where it was.
        let new_text = model_text_with(&model, 5, "y");
        let changed = model.sync_result_text(&new_text);
        feed.text_changed(&model, changed.map(|edit| edit.lines), true);
        assert_eq!(feed.view().size.x, widened);
    }

    #[test]
    fn begin_file_measures_the_new_file_from_scratch() {
        let (feed, mut model) = fed(30);
        let wide = "x".repeat(100);
        let new_text = model_text_with(&model, 5, &wide);
        let changed = model.sync_result_text(&new_text);
        feed.text_changed(&model, changed.map(|edit| edit.lines), true);
        assert!(feed.view().size.x > MIN_WIDTH);

        let (other, shorter) = fed(30);
        feed.begin_file(&shorter, Some(7));
        assert_eq!(feed.view().size.x, other.view().size.x);
        assert_eq!(feed.view().current, Some(7));
        assert_eq!(feed.view().offset.y, 0.0);
    }

    #[test]
    fn the_sides_are_wider_than_a_short_result() {
        let (feed, model) = fed(30);
        feed.set_metrics(
            Metrics {
                side_cols: 200,
                ..METRICS
            },
            &model,
        );
        assert_eq!(feed.view().size.x, 208.0 * 10.0 + WIDTH_MARGIN);
    }

    #[test]
    fn a_glyph_of_a_side_wakes_that_side_only() {
        assert!(Follow::hover(GutterSide::Left).intersects(Follow::HOVER_LEFT));
        assert!(!Follow::hover(GutterSide::Left).intersects(Follow::HOVER_RIGHT));
        assert!(Follow::hover(GutterSide::Right).intersects(Follow::HOVER_RIGHT));
        assert!(
            !(Follow::SCROLL | Follow::LAYOUT).intersects(Follow::HOVER_LEFT | Follow::HOVER_RIGHT)
        );
    }

    #[test]
    fn the_toolbar_width_sets_its_labels_and_a_new_file_keeps_them() {
        let (feed, model) = fed(30);
        assert_eq!(feed.view().labels, ToolbarLabels::Full);
        feed.set_toolbar_width(ToolbarLabels::FULL_WIDTH - 100.0);
        assert_eq!(feed.view().labels, ToolbarLabels::Short);
        feed.begin_file(&model, None);
        assert_eq!(
            feed.view().labels,
            ToolbarLabels::Short,
            "the pane is as narrow as it was"
        );
        feed.set_toolbar_width(ToolbarLabels::FULL_WIDTH + 100.0);
        assert_eq!(feed.view().labels, ToolbarLabels::Full);
        assert!(!Follow::LABELS.intersects(Follow::COUNTS | Follow::SCROLL | Follow::LAYOUT));
    }

    #[test]
    fn the_hovered_icon_is_kept_and_wakes_only_its_tooltip() {
        let (feed, _) = fed(30);
        assert_eq!(feed.view().tool, None);
        feed.hover_tool(ConflictTool::EditAsText, Some(120.0));
        assert_eq!(feed.view().tool, Some((ConflictTool::EditAsText, 120.0)));
        feed.hover_tool(ConflictTool::EditAsText, None);
        assert_eq!(feed.view().tool, None);

        // Straight from one icon to the next: the next is told before the first is left.
        feed.hover_tool(ConflictTool::PrevFile, Some(200.0));
        feed.hover_tool(ConflictTool::NextFile, Some(260.0));
        feed.hover_tool(ConflictTool::PrevFile, None);
        assert_eq!(
            feed.view().tool,
            Some((ConflictTool::NextFile, 260.0)),
            "the next one stays"
        );
        assert!(!Follow::TOOL.intersects(
            Follow::COUNTS | Follow::LABELS | Follow::SCROLL | Follow::LAYOUT | Follow::HOVER_LEFT
        ));
    }

    #[test]
    fn a_selection_wakes_the_side_panes_only_and_a_new_file_drops_it() {
        use crate::screen::editor::diff_selection::{DiffPos, DiffSide};
        let (feed, model) = fed(30);
        let caret = DiffPos { row: 2, byte: 1 };
        let selection = DiffSelection {
            side: DiffSide::Left,
            anchor: caret,
            focus: caret,
        };
        feed.set_selection(Some(selection));
        assert_eq!(feed.view().selection, Some(selection));
        feed.begin_file(&model, None);
        assert_eq!(feed.view().selection, None, "another file has other lines");
        assert!(!Follow::SELECTION.intersects(
            Follow::COUNTS | Follow::LABELS | Follow::TOOL | Follow::SCROLL | Follow::LAYOUT
        ));
    }

    #[test]
    fn a_scroll_wakes_the_panes_each_time_it_lands_on_another_device_pixel() {
        let (feed, _) = fed(30);
        feed.scale().set(2.0);
        assert!(feed.set_y(10.0));
        assert!(!feed.set_y(10.2), "20.4 device pixels is drawn where 20 is");
        assert_eq!(feed.view().offset.y, 10.2, "the offset is kept as it is");
        assert!(
            feed.set_y(10.3),
            "20.6 is drawn on the next pixel, though it moved less than a quarter"
        );
        assert!(!feed.set_y(10.3));
        assert!(feed.set_x(4.0));
        assert!(!feed.set_x(4.2));
        assert!(feed.set_x(4.3));
        feed.scale().set(1.0);
        assert!(!feed.set_y(10.45), "at 1x, 10.45 is drawn where 10.3 is");
        assert!(feed.set_y(10.55));
    }

    /// The result text of `model` with line `row` replaced by `line`.
    fn model_text_with(model: &MergeModel, row: usize, line: &str) -> String {
        let mut lines = model.result_lines.clone();
        lines[row] = line.to_string();
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect()
    }
}
