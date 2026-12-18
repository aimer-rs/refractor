use super::tab::Tab;
use super::tab_drag::{TabAutoScroll, TabBarViewport};
use crate::components::rule;
#[cfg(target_os = "windows")]
use crate::components::window_caption_buttons::WindowCaptionButtons;
use crate::theme::CodeTheme;
use aimer::style::Theme;
#[cfg(target_os = "windows")]
use aimer::Expanded;
use aimer::{
    AnyWidget, BuildContext, Column, Dimension, ProviderContext, Row, ScrollBehavior,
    ScrollController, Scrollable, SizedBox, State, StateView, StatefulWidget, Widget,
};
use refractor_workspace::workspace::Workspace;
use std::path::PathBuf;
use std::rc::Rc;

/// The open files, and the settings if they are open, side by side along the top of the editor, and a line under them.
///
/// Only which files are open, and which is shown, are watched here: a tab watches its own changes.
#[derive(Clone, StatefulWidget)]
pub struct TabBar;

struct TabBarState {
    scroll: ScrollController,
    auto_scroll: Rc<TabAutoScroll>,
}

impl State<TabBar> for TabBarState {
    fn create(_widget: TabBar) -> Self {
        let scroll = ScrollController::new();
        let auto_scroll = Rc::new(TabAutoScroll::new(scroll.clone()));
        Self {
            scroll,
            auto_scroll,
        }
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let tabs = ctx.select::<Workspace, Vec<(u64, String, PathBuf, bool, bool)>>(|space| {
            space
                .documents
                .iter()
                .map(|document| {
                    (
                        document.id,
                        document.name.clone(),
                        document.path.clone(),
                        space.active == Some(document.id),
                        space.is_pinned(document.id),
                    )
                })
                .collect()
        });
        // The diff viewer tab, when open: `Some((title, active))`.
        let diff_tab = ctx.select::<Workspace, Option<(String, bool)>>(|space| {
            space
                .diff_tab_title()
                .map(|title| (title, space.diff_active()))
        });
        // The game of Sudoku, when it is open: `Some` of whether it is shown.
        let sudoku = ctx.select::<Workspace, Option<bool>>(|space| {
            space
                .sudoku_open
                .then(|| space.sudoku_active())
        });
        // The settings are the last tab, when they are open: `Some` of whether they are shown.
        let settings = ctx.select::<Workspace, Option<bool>>(|space| {
            space
                .settings_open
                .then(|| space.settings_active())
        });
        let auto_scroll = Rc::clone(&this.auto_scroll);
        let tab_strip = TabBarViewport::new(
            this.auto_scroll.bounds(),
            Scrollable::new()
                .controller(this.scroll.clone())
                .axis(aimer::ScrollAxis::Horizontal)
                .horizontal_scroll_bar(None)
                .scroll_behavior(ScrollBehavior::no_bounce())
                .child(
                    Row::new().children(
                        tabs.into_iter()
                            .enumerate()
                            .map(|(index, (id, name, path, active, pinned))| {
                                Tab::new(
                                    id,
                                    index,
                                    name,
                                    path,
                                    active,
                                    pinned,
                                    Rc::clone(&auto_scroll),
                                )
                                .boxed()
                            })
                            .chain(
                                diff_tab.map(|(title, active)| {
                                    Tab::diff(title, active).boxed()
                                }),
                            )
                            .chain(sudoku.map(|active| Tab::sudoku(active).boxed()))
                            .chain(settings.map(|active| Tab::settings(active).boxed()))
                            .collect::<Vec<_>>(),
                    ),
                ),
        );
        // Reserve room on the right for the Windows caption buttons and a small drag handle gap so
        // open tabs never slide beneath minimize/maximize/close.
        #[cfg(target_os = "windows")]
        let top_row: AnyWidget = Row::new()
            .children([
                Expanded::new().box_child(tab_strip).boxed(),
                SizedBox::new()
                    .width(WindowCaptionButtons::TAB_BAR_RIGHT_INSET)
                    .height(Tab::HEIGHT)
                    .boxed(),
            ])
            .boxed();
        #[cfg(not(target_os = "windows"))]
        let top_row: AnyWidget = tab_strip.boxed();

        // A scrollable takes all the height it is given, so it is given the height of a tab.
        Column::new().children([
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Tab::HEIGHT)
                .color(theme.bar)
                .box_child(top_row),
            rule::horizontal(theme.divider).boxed(),
        ])
    }
}
