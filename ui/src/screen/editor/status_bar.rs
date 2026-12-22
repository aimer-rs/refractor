use super::breadcrumb::{Breadcrumb, text_width};
use super::context_menu::show_target_menu;
use super::read_only_button::ReadOnlyButton;
use super::svg_toggle::SvgToggle;
use super::workspace_label::WorkspaceLabel;
use crate::components::icon::{icon, icon_stroked};
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::notifications::BellButton;
use crate::theme::CodeTheme;
use aimer::animation::AnimatedSwitcher;
use aimer::console::info;
use aimer::decoration::Decoration;
use aimer::events::pointer::PointerButton;
use aimer::input::ControllerListener;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::share::ShareRef;
use aimer::style::{BorderRadius, LayoutSpacing, TextOverflow, Theme};
use aimer::text::Text;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Color, Column, Container, Dimension, Expanded, Icons,
    Key, ProviderContext, ProviderHandle, Row, SizedBox, State, StateUpdater, StateView,
    StatefulWidget, StatelessWidget, Venus, Widget, ZeroSizedBox, list,
};
use refractor_base::image_file;
use refractor_base::language::Language;
use refractor_lsp::{Status, Summary};
use refractor_text::document::Document;
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::workspace::Workspace;
use std::rc::Rc;

/// How tall the bar is.
const HEIGHT: u32 = 26;
/// Delay before showing the progress bar for transient ready->working bursts (e.g. instant check on save).
const BUSY_DEBOUNCE: Duration = Duration::from_millis(250);
/// How long working is kept up after the server says it is at rest, in case it is only between two jobs: a server starting up is at
/// rest for a few milliseconds between one job and the next, many times, and ready is not what it is.
const BUSY_HOLD: Duration = Duration::from_millis(600);

/// What the status bar shows for the language server.
#[derive(Clone, Debug, PartialEq)]
enum LspIndicator {
    /// No server is active or it has stopped.
    None,
    /// Server is starting up: shown immediately as an indeterminate progress bar.
    Starting,
    /// Server is indexing or checking: debounced briefly when transitioning from `Ready`.
    Working(Option<f32>),
    /// Ready and idle: shown as a light-pink sparkles icon.
    Ready,
    /// Failed to start or exited unexpectedly.
    Failed(String),
}

fn lsp_indicator(summary: Option<&Summary>) -> LspIndicator {
    let Some(summary) = summary else {
        return LspIndicator::None;
    };
    match summary.status.as_ref() {
        None | Some(Status::Stopped) => LspIndicator::None,
        Some(Status::Starting) => LspIndicator::Starting,
        Some(Status::Ready) if summary.progress.is_some() => LspIndicator::Working(
            summary
                .progress_percentage
                .filter(|&pct| pct > 0)
                .map(|pct| (pct as f32 / 100.0).clamp(0.0, 1.0)),
        ),
        Some(Status::Ready) => LspIndicator::Ready,
        Some(Status::Failed(why)) => LspIndicator::Failed(format!("Language server failed: {why}")),
    }
}

/// Returns `true` when transitioning from `displayed` to `next` should wait [`BUSY_DEBOUNCE`]
/// so brief checks (like an instant check on save) do not flicker the status bar.
fn should_debounce_busy(displayed: &LspIndicator, next: &LspIndicator) -> bool {
    matches!(displayed, LspIndicator::Ready) && matches!(next, LspIndicator::Working(_))
}

/// Returns `true` when going from `displayed` to `next` should wait [`BUSY_HOLD`] for work to come back: the server was working and says
/// it is at rest, which at the start of a project it is between jobs and not at the end of its work.
fn should_hold_busy(displayed: &LspIndicator, next: &LspIndicator) -> bool {
    matches!(displayed, LspIndicator::Working(_)) && matches!(next, LspIndicator::Ready)
}

/// Soft light pink for the ready sparkles icon, tuned for dark and light status bars.
fn light_pink(theme: &CodeTheme) -> Color {
    let (r, _, _, _) = theme.bar.to_rgba();
    if r < 128 {
        Color::Rgb(255, 156, 196)
    } else {
        Color::Rgb(236, 102, 158)
    }
}

/// What the items of the bar other than the breadcrumb take of its width, in logical pixels, which is how the room that the
/// breadcrumb is left is known: the framework gives a widget the width of the window and not of the place it is in, so the room is
/// what is left of the window after what is measured here. It is an estimate, which is kept on the safe side.
struct Taken<'a, 'b> {
    ctx: &'a BuildContext<'b>,
    window: f32,
    left: f32,
    left_count: usize,
    right: f32,
    right_count: usize,
}

impl<'a, 'b> Taken<'a, 'b> {
    /// What a button takes round its content: its padding on each side.
    const BUTTON: f32 = 12.0;
    /// The space between two items of a group.
    const GAP: f32 = 6.0;
    /// The space between the groups, the padding of the bar on each side, and what is kept over for what is not counted.
    const BETWEEN: f32 = 18.0;
    const PADDING: f32 = 24.0;
    const MARGIN: f32 = 16.0;

    fn new(ctx: &'a BuildContext<'b>) -> Self {
        // Watched, so that the line is given its room again when the window is resized.
        let window = ctx.select_window_metrics(|metrics| {
            (metrics.physical_size.width as f64 / metrics.scale_factor).round() as u32
        });
        Self {
            ctx,
            window: window as f32,
            left: 0.0,
            left_count: 0,
            right: 0.0,
            right_count: 0,
        }
    }

    /// How wide `text` is at `size`.
    fn text(&self, text: &str, size: u32) -> f32 {
        text_width(self.ctx, text, size)
    }

    fn left(&mut self, width: f32) {
        self.left += width;
        self.left_count += 1;
    }

    fn right(&mut self, width: f32) {
        self.right += width;
        self.right_count += 1;
    }

    /// What is left for the breadcrumb.
    fn room(&self) -> f32 {
        // The breadcrumb is an item of the left group as well, so there is a gap before it for each item there is.
        let gaps = Self::GAP * (self.left_count + self.right_count.saturating_sub(1)) as f32;
        (self.window - self.left - self.right - gaps - Self::BETWEEN - Self::PADDING - Self::MARGIN)
            .max(0.0)
    }
}

/// The bar along the bottom of the window: the branch and what went wrong, if anything, on the
/// left, and what is known of the file being edited on the right.
#[derive(Clone, StatelessWidget)]
pub struct StatusBar;

impl StatelessWidget for StatusBar {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let document =
            ctx.select::<Workspace, Option<Rc<Document>>>(|space| space.active_document().cloned());

        let server =
            ctx.select::<Workspace, Option<refractor_lsp::Summary>>(|space| space.lsp_summary());
        let target = ctx.select::<Workspace, Option<String>>(|space| space.lsp_target());
        let terminal_count = ctx.select::<Workspace, usize>(|space| space.terminals().len());
        let small = fonts::ui().font_size(12).color(theme.muted);

        let mut left = Vec::new();

        // Which workspace this is, and how many others are open.
        let name = ctx.select::<Workspace, String>(|space| space.name());
        let others = match ProviderHandle::<OpenWorkspaces>::try_of(ctx) {
            Some(_) => ctx.select::<OpenWorkspaces, usize>(|open| open.other_count()),
            None => 0,
        };
        let workspace = WorkspaceLabel::text(&name, others);
        left.push(WorkspaceLabel::new(&name, others).boxed());

        let has_git = ctx.select::<Workspace, bool>(|space| space.branch.is_some());
        if has_git {
            let (branch, git_dirty) = ctx.select::<Workspace, (String, bool)>(|space| {
                space
                    .branch
                    .clone()
                    .map(|branch| (branch, space.git_dirty()))
                    .unwrap_or(("master".into(), false))
            });
            let git_log_open = ctx.select::<Workspace, bool>(|space| space.git_log_open);
            left.push(GitLogStatusButton::new(git_log_open, branch, git_dirty).boxed());
        }

        // let indicator = lsp_indicator(server.as_ref());
        // if indicator != LspIndicator::None {
        //     left.push(LspStatusSlot::new(indicator.clone()).boxed());
        // }
        let is_rust = document
            .as_ref()
            .is_some_and(|doc| doc.language == Language::Rust);
        // What the other items of the bar take, which is how much room the breadcrumb is left (see `Taken`).
        let mut taken = Taken::new(ctx);
        taken.left((2 * WorkspaceLabel::PADDING) as f32 + taken.text(&workspace, 12));
        if has_git {
            let label =
                ctx.select::<Workspace, String>(|space| space.branch.clone().unwrap_or_default());
            taken.left(Taken::BUTTON + 13.0 + 4.0 + taken.text(&format!("{label}*"), 12));
        }
        // match &indicator {
        //     LspIndicator::None => {}
        //     LspIndicator::Failed(why) => taken.left(taken.text(why, 12)),
        //     // The wording changes as the server goes on, so the room is kept for the widest of it.
        //     _ => taken.left(taken.text("Language server: Starting\u{2026}", 12)),
        // }
        // Where the file is, and what holds the caret in it, takes the room that is left.
        if let Some(document) = &document {
            let path = ctx.select::<Workspace, std::path::PathBuf>({
                let file = document.path.clone();
                move |space| space.relative(&file)
            });
            left.push(
                Expanded::new()
                    .child(Breadcrumb::new(Rc::clone(document), path, taken.room()))
                    .boxed(),
            );
        }
        let mut right_items = Vec::new();

        if terminal_count > 0 {
            taken.right(Taken::BUTTON + 13.0 + 4.0 + taken.text(&terminal_count.to_string(), 12));
            right_items.push(TerminalStatusButton::new(terminal_count).boxed());
        }
        let (center_open, unread) = ctx.select::<Workspace, (bool, usize)>(|space| {
            (space.notifications_open, space.notifications.unread_count())
        });
        // An SVG file has a button for the picture beside its text.
        if let Some(document) = document
            .as_ref()
            .filter(|document| image_file::is_svg(&document.path))
        {
            let id = document.id;
            let open = ctx.select::<Workspace, bool>(move |space| space.svg_preview_open(id));
            taken.right(Taken::BUTTON + 12.0 + 4.0 + taken.text("Preview", 11));
            right_items.push(SvgToggle::new(id, open).boxed());
        }
        // A file that is not to be edited says so, and is unlocked from here.
        let locked = ctx.select::<Workspace, bool>(|space| {
            space
                .active_document()
                .is_some_and(|document| document.is_read_only())
        });
        if let Some(document) = document
            .as_ref()
            .filter(|document| locked && !document.is_image())
        {
            taken.right(Taken::BUTTON + 12.0 + 4.0 + taken.text(ReadOnlyButton::LABEL, 12));
            right_items.push(ReadOnlyButton::new(Rc::clone(document)).boxed());
        }
        // A picture has no caret, line ending or encoding to say: its footer says what there is to know.
        if let Some(document) = document.filter(|document| !document.is_image()) {
            taken.right(CaretStatus::width(&taken, &document));
            right_items.push(CaretStatus::new(document).boxed());
            if is_rust {
                let triple = target
                    .as_deref()
                    .map_or(0.0, |triple| 4.0 + taken.text(triple, 12));
                taken.right(Taken::BUTTON + 13.0 + triple);
                right_items.push(TargetButton::new(target).boxed());
            }
        }
        let count = if unread > 0 {
            4.0 + taken.text(&unread.to_string(), 12)
        } else {
            0.0
        };
        taken.right(Taken::BUTTON + 13.0 + count);
        right_items.push(BellButton::new(center_open, unread).boxed());
        let right = Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .gaps(LayoutSpacing::all(6))
            .children(right_items);
        Column::new().children([
            rule::horizontal(theme.divider).boxed(),
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(HEIGHT)
                .color(theme.bar)
                .padding(pad(0, 12, 0, 12))
                .box_child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(18))
                        .children([
                            Expanded::new()
                                .child(
                                    Row::new()
                                        .vertical_alignment(BoxAlignment::Center)
                                        .gaps(LayoutSpacing::all(6))
                                        .children(left),
                                )
                                .boxed(),
                            right.boxed(),
                        ]),
                ),
        ])
    }
}

/// Clickable terminal button placed at the left of the right-side status bar group, styled to
/// match [`TargetButton`]; clicking it toggles the terminal panel.
#[derive(Clone, StatefulWidget)]
struct TerminalStatusButton {
    key: Option<Key>,
    count: usize,
}

impl TerminalStatusButton {
    fn new(count: usize) -> Self {
        Self {
            key: Some(Key::from("status-bar-terminal-button")),
            count,
        }
    }
}

struct TerminalStatusButtonState {
    count: usize,
    hovered: bool,
}

impl State<TerminalStatusButton> for TerminalStatusButtonState {
    fn create(widget: TerminalStatusButton) -> Self {
        Self {
            count: widget.count,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.count = new.count;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (fg, bg) = target_button_colors(theme, this.hovered);
        let enter = this.clone();
        let exit = this.clone();
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            store.update(|space| space.toggle_terminal());
                        }
                    })
                    .child(
                        Container::new()
                            .margin(pad(4, 0, 4, 0))
                            .padding(pad(2, 5, 2, 5))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children([
                                        icon(Icons::TERMINAL, 13, fg).boxed(),
                                        Text::new(this.count.to_string())
                                            .text_style(fonts::ui().font_size(12).color(fg))
                                            .boxed(),
                                    ]),
                            ),
                    ),
            )
    }
}

/// Status-bar button toggling the independent Git Log bottom panel (`CmdOrCtrl+Shift+G`).
#[derive(Clone, StatefulWidget)]
struct GitLogStatusButton {
    key: Option<Key>,
    open: bool,
    branch: String,
    git_dirty: bool,
}

impl GitLogStatusButton {
    fn new(open: bool, branch: String, git_dirty: bool) -> Self {
        Self {
            key: Some(Key::from("status-bar-git-log-button")),
            branch,
            open,
            git_dirty,
        }
    }
}

struct GitLogStatusButtonState {
    open: bool,
    hovered: bool,
    branch: String,
    git_dirty: bool,
}

impl State<GitLogStatusButton> for GitLogStatusButtonState {
    fn create(widget: GitLogStatusButton) -> Self {
        Self {
            open: widget.open,
            hovered: false,
            branch: widget.branch,
            git_dirty: widget.git_dirty,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.open = new.open;
        self.git_dirty = new.git_dirty;
        self.branch = new.branch;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (fg, bg) = if this.open {
            (theme.marker, theme.marker.with_alpha(0.16))
        } else {
            target_button_colors(theme, this.hovered)
        };
        let enter = this.clone();
        let exit = this.clone();
        let name = &this.branch;
        let dirty = this.git_dirty;

        // info!("Dirty: {dirty}");

        //     left.push(icon(Icons::GIT_BRANCH, 13, theme.muted).boxed());
        //     // A `*` after the name says something in the repository is changed.
        //     left.push(

        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            store.update(|space| space.toggle_git_log());
                        }
                    })
                    .child(
                        Container::new()
                            .margin(pad(4, 0, 4, 0))
                            .padding(pad(2, 6, 2, 6))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children([
                                        icon(Icons::GIT_MERGE, 13, fg).boxed(),
                                        Text::new(if dirty {
                                            format!("{name}*")
                                        } else {
                                            name.to_string()
                                        })
                                        .text_style(fonts::ui().font_size(12).color(fg))
                                        .boxed(),
                                    ]),
                            ),
                    ),
            )
    }
}

/// Debounces short ready -> working bursts so quick LSP checks (e.g. instant check on save)
/// do not flicker the sparkles icon into a progress bar and back.
#[derive(Clone, StatefulWidget)]
struct LspStatusSlot {
    key: Option<Key>,
    indicator: LspIndicator,
}

impl LspStatusSlot {
    fn new(indicator: LspIndicator) -> Self {
        Self {
            key: Some(Key::from("status-bar-lsp-slot")),
            indicator,
        }
    }
}

struct LspStatusSlotState {
    actual: LspIndicator,
    displayed: LspIndicator,
    debounce_gen: u64,
    updater: Option<StateUpdater<Self>>,
}

impl LspStatusSlotState {
    /// Shows what the server says now after `delay`, unless something has been shown meanwhile.
    fn schedule_settle(&mut self, delay: Duration) {
        self.debounce_gen += 1;
        let ticket = self.debounce_gen;
        let Some(updater) = self.updater.clone() else {
            return;
        };
        let Some(venus) = Venus::current() else {
            return;
        };
        let sleeper = venus.clone();
        venus.spawn(async move {
            let _ = sleeper.sleep(delay).await;
            updater.try_set_state(move |state| state.settled(ticket));
            aimer::events::window::request_animation_frame();
        });
    }

    /// The wait that `ticket` was given is over: what the server says is shown, if nothing was shown since.
    fn settled(&mut self, ticket: u64) {
        if self.debounce_gen == ticket {
            self.displayed = self.actual.clone();
        }
    }
}

impl State<LspStatusSlot> for LspStatusSlotState {
    fn create(widget: LspStatusSlot) -> Self {
        Self {
            actual: widget.indicator.clone(),
            displayed: widget.indicator,
            debounce_gen: 0,
            updater: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, new: Self) {
        if self.actual == new.actual {
            return;
        }
        self.actual = new.actual.clone();
        if should_debounce_busy(&self.displayed, &new.actual) {
            self.schedule_settle(BUSY_DEBOUNCE);
        } else if should_hold_busy(&self.displayed, &new.actual) {
            self.schedule_settle(BUSY_HOLD);
        } else {
            self.debounce_gen += 1;
            self.displayed = new.actual;
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);

        match &this.displayed {
            LspIndicator::None => ZeroSizedBox.notype(),
            // How far it is is in the notification of the start; the bar is not drawn here.
            LspIndicator::Starting => status_text("Language server: Starting\u{2026}", theme),
            LspIndicator::Working(_) => status_text("Language server: Working\u{2026}", theme),
            LspIndicator::Ready => status_text("Language server: Ready", theme),
            LspIndicator::Failed(why) => Text::new(why.clone())
                .text_style(
                    fonts::ui()
                        .font_size(12)
                        .color(theme.warning)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .notype(),
        }
    }
}

/// A line of the status bar about the language server, quiet like the rest of it.
fn status_text(text: &str, theme: CodeTheme) -> AnyWidget {
    Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .children([Text::new(text.to_owned())
            .text_style(
                fonts::ui()
                    .font_size(12)
                    .color(theme.muted)
                    .text_overflow(TextOverflow::Ellipsis),
            )
            .notype()])
        .notype()
}

/// What the status bar says of the file being edited: the caret's line and column, the indent, the
/// encoding, the line endings and the language. It follows the document's controller itself, so a
/// keystroke rebuilds this line and not the bar. Keyed by the document.
#[derive(Clone, StatefulWidget)]
struct CaretStatus {
    key: Option<Key>,
    document: Rc<Document>,
}

impl CaretStatus {
    fn new(document: Rc<Document>) -> Self {
        Self {
            key: Some(Key::from(("caret-status", document.id))),
            document,
        }
    }
}

impl CaretStatus {
    /// How wide the line is, as `build` sets it, with the widest column it may say.
    fn width(taken: &Taken, document: &Document) -> f32 {
        let (line, column) = document.controller.cursor_position();
        let parts = [
            format!("{line}:{column}"),
            "UTF-8".to_owned(),
            document.line_ending().to_owned(),
            document.language.label().to_owned(),
        ];
        parts
            .iter()
            .map(|part| taken.text(part, 12))
            .sum::<f32>()
            + 8.0 * (parts.len() - 1) as f32
    }
}

struct CaretStatusState {
    document: Rc<Document>,
    /// The caret's line and column, counted from one.
    position: (usize, usize),
    /// Keeps the status following the controller for as long as the bar is on screen.
    listener: Option<ControllerListener>,
}

impl State<CaretStatus> for CaretStatusState {
    fn create(widget: CaretStatus) -> Self {
        let position = widget.document.controller.cursor_position();
        Self {
            document: widget.document,
            position,
            listener: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        let document = Rc::clone(&self.document);
        self.listener = Some(self.document.controller.listen(move |_| {
            let position = document.controller.cursor_position();
            // The line is rebuilt when the position changes, not for each change of the text.
            updater.try_set_state(move |state| {
                if state.position != position {
                    state.position = position;
                }
            });
        }));
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let small = fonts::ui().font_size(12).color(theme.muted);
        let (line, column) = this.position;
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .gaps(LayoutSpacing::all(8))
            .children([
                Text::new(format!("{line}:{column}"))
                    .text_style(small)
                    .boxed(),
                Text::new("UTF-8").text_style(small).boxed(),
                Text::new(this.document.line_ending())
                    .text_style(small)
                    .boxed(),
                Text::new(this.document.language.label())
                    .text_style(small)
                    .boxed(),
            ])
    }
}

/// Returns `(foreground, background)` colors for the status-bar target button.
pub(super) fn target_button_colors(theme: CodeTheme, hovered: bool) -> (Color, Color) {
    if hovered {
        (theme.muted, theme.hover.with_alpha(0.05))
    } else {
        (theme.muted, Color::Transparent)
    }
}

/// Clickable CPU button placed after `Rust` in the status bar to switch the project-wide
/// `rustup` target used by `rust-analyzer`.
#[derive(Clone, StatefulWidget)]
struct TargetButton {
    key: Option<Key>,
    target: Option<String>,
}

impl TargetButton {
    fn new(target: Option<String>) -> Self {
        Self {
            key: Some(Key::from("status-bar-target-button")),
            target,
        }
    }
}

struct TargetButtonState {
    target: Option<String>,
    hovered: bool,
}

impl State<TargetButton> for TargetButtonState {
    fn create(widget: TargetButton) -> Self {
        Self {
            target: widget.target,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.target = new.target;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (fg, bg) = target_button_colors(theme, this.hovered);
        let mut children = vec![icon(Icons::CPU, 13, fg).boxed()];
        if let Some(triple) = &this.target {
            children.push(
                Text::new(triple.clone())
                    .text_style(fonts::ui().font_size(12).color(fg))
                    .boxed(),
            );
        }
        let enter = this.clone();
        let exit = this.clone();
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            show_target_menu(theme, pointer.pos, store);
                        }
                    })
                    .child(
                        Container::new()
                            .margin(pad(4, 0, 4, 0))
                            .padding(pad(2, 5, 2, 5))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children(children),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(
        status: Option<Status>,
        progress: Option<&str>,
        progress_percentage: Option<u32>,
    ) -> Summary {
        Summary {
            server: String::new(),
            status,
            progress: progress.map(str::to_owned),
            progress_percentage,
            fill_pending: false,
            errors: 0,
            warnings: 0,
        }
    }

    #[test]
    fn status_bar_shows_progress_bar_while_starting_or_working_and_sparkles_when_ready() {
        assert_eq!(lsp_indicator(None), LspIndicator::None);
        assert_eq!(
            lsp_indicator(Some(&summary(None, None, None))),
            LspIndicator::None
        );
        assert_eq!(
            lsp_indicator(Some(&summary(Some(Status::Stopped), None, None))),
            LspIndicator::None
        );
        assert_eq!(
            lsp_indicator(Some(&summary(Some(Status::Starting), None, None))),
            LspIndicator::Starting
        );
        assert_eq!(
            lsp_indicator(Some(&summary(Some(Status::Ready), Some("Working"), None))),
            LspIndicator::Working(None)
        );
        assert_eq!(
            lsp_indicator(Some(&summary(
                Some(Status::Ready),
                Some("Indexing 42%"),
                Some(42)
            ))),
            LspIndicator::Working(Some(0.42))
        );
        assert_eq!(
            lsp_indicator(Some(&summary(Some(Status::Ready), None, None))),
            LspIndicator::Ready
        );
        assert_eq!(
            lsp_indicator(Some(&summary(
                Some(Status::Failed("crashed".into())),
                None,
                None
            ))),
            LspIndicator::Failed("Language server failed: crashed".into())
        );
    }

    #[test]
    fn brief_ready_to_working_bursts_are_debounced_while_startup_and_recovery_are_immediate() {
        let mut slot = LspStatusSlotState::create(LspStatusSlot::new(LspIndicator::Ready));
        slot.adopt_config_from(LspStatusSlotState::create(LspStatusSlot::new(
            LspIndicator::Working(None),
        )));
        assert_eq!(
            slot.displayed,
            LspIndicator::Ready,
            "stays on sparkles during the debounce window for short checks"
        );
        // If LSP finishes before the debounce expires, sparkles never flickers.
        slot.adopt_config_from(LspStatusSlotState::create(LspStatusSlot::new(
            LspIndicator::Ready,
        )));
        assert_eq!(slot.displayed, LspIndicator::Ready);

        // Initial startup shows the progress bar immediately without debounce.
        let mut starting = LspStatusSlotState::create(LspStatusSlot::new(LspIndicator::None));
        starting.adopt_config_from(LspStatusSlotState::create(LspStatusSlot::new(
            LspIndicator::Starting,
        )));
        assert_eq!(starting.displayed, LspIndicator::Starting);
    }

    #[test]
    fn working_is_held_through_the_gap_between_two_jobs_and_ready_follows_only_when_no_work_comes_back()
     {
        let make = |indicator| LspStatusSlotState::create(LspStatusSlot::new(indicator));
        let mut slot = make(LspIndicator::Working(None));
        slot.adopt_config_from(make(LspIndicator::Ready));
        assert_eq!(
            slot.displayed,
            LspIndicator::Working(None),
            "at rest for a moment: still working"
        );
        let waiting = slot.debounce_gen;
        // The next job begins within the hold: working goes on, and the wait that was started is not to put ready up.
        slot.adopt_config_from(make(LspIndicator::Working(Some(0.3))));
        assert_eq!(slot.displayed, LspIndicator::Working(Some(0.3)));
        slot.settled(waiting);
        assert_eq!(
            slot.displayed,
            LspIndicator::Working(Some(0.3)),
            "a wait that was given up changes nothing"
        );

        // At rest for the whole hold: ready.
        slot.adopt_config_from(make(LspIndicator::Ready));
        assert_eq!(slot.displayed, LspIndicator::Working(Some(0.3)));
        slot.settled(slot.debounce_gen);
        assert_eq!(slot.displayed, LspIndicator::Ready);
    }

    #[test]
    fn only_working_that_ends_is_held_and_everything_else_is_shown_at_once() {
        let working = LspIndicator::Working(None);
        assert!(should_hold_busy(&working, &LspIndicator::Ready));
        assert!(should_hold_busy(
            &LspIndicator::Working(Some(0.5)),
            &LspIndicator::Ready
        ));
        assert!(!should_hold_busy(
            &LspIndicator::Starting,
            &LspIndicator::Ready
        ));
        assert!(
            !should_hold_busy(&working, &LspIndicator::Failed("x".into())),
            "a failure is not held"
        );
        assert!(
            !should_hold_busy(&working, &LspIndicator::None),
            "nor is a server that is gone"
        );
        assert!(!should_hold_busy(&LspIndicator::Ready, &working));
        let mut slot = LspStatusSlotState::create(LspStatusSlot::new(working));
        slot.adopt_config_from(LspStatusSlotState::create(LspStatusSlot::new(
            LspIndicator::Failed("boom".into()),
        )));
        assert_eq!(slot.displayed, LspIndicator::Failed("boom".into()));
    }

    #[test]
    fn ready_sparkles_color_is_light_pink_in_both_themes() {
        for theme in [CodeTheme::dark(), CodeTheme::light()] {
            let (r, g, b, _) = light_pink(&theme).to_rgba();
            assert!(
                r > b && b > g,
                "light pink has red > blue > green: ({r}, {g}, {b})"
            );
        }
    }

    #[test]
    fn target_button_uses_marker_accent_when_overridden_and_tracks_target_updates() {
        let theme = CodeTheme::dark();
        assert_eq!(
            target_button_colors(theme, false),
            (theme.muted, Color::Transparent)
        );
        assert_eq!(target_button_colors(theme, true), (theme.text, theme.hover));
        let (fg_override, bg_override) = target_button_colors(theme, false);
        assert_eq!(fg_override, theme.marker);
        assert_ne!(bg_override, Color::Transparent);

        let mut state = TargetButtonState::create(TargetButton::new(None));
        state.hovered = true;
        state.adopt_config_from(TargetButtonState::create(TargetButton::new(Some(
            "x86_64-pc-windows-msvc".into(),
        ))));
        assert_eq!(state.target.as_deref(), Some("x86_64-pc-windows-msvc"));
        assert!(
            state.hovered,
            "hover state is preserved across target updates"
        );
    }
}
