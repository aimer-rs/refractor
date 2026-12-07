use super::file_tree::FileTree;
use super::git_panel::GitPanel;
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule::{self};
use crate::screen::editor::tab::Tab;
use crate::theme::CodeTheme;
use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{BorderRadius, BorderSlice, BorderStyle, BoxBorder, LayoutSpacing, Theme};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded,
    Icons, Padding, ProviderContext, ProviderHandle, Row, SizedBox, Stack, StatelessWidget, Widget,
    ZeroSizedBox, list,
};
use refractor_workspace::workspace::refresh_git_panel;
use refractor_workspace::workspace::refresh_status;
use refractor_workspace::workspace::{SidePanelTab, Workspace, toggle_git_panel};

/// How tall the header is: the same as the row of tabs beside it, so the two line up.
pub const HEADER_HEIGHT: u32 = 42;
/// On macOS, the window's traffic-light buttons sit on the left of the header; on other platforms
/// (such as Windows, where caption controls live at the top-right), the header uses a regular inset.
const HEADER_LEFT_INSET: u32 = if cfg!(target_os = "macos") { 84 } else { 10 };

/// The left side: switches between the file tree (`CmdOrCtrl+1`) and the Git panel (`CmdOrCtrl+2`).
#[derive(Clone, StatelessWidget)]
pub struct SidePanel;

impl StatelessWidget for SidePanel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let tab = ctx.select::<Workspace, SidePanelTab>(|space| space.side_panel_tab);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let git_prompt = store.read().git_prompt();

        Container::new().color(theme.sidebar).child(
            Column::new().children([
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .height(Tab::HEIGHT_WITH_PADDING)
                    .padding(pad(6, 10, 6, HEADER_LEFT_INSET))
                    .decoration(
                        BoxBorder::new().bottom(
                            BorderSlice::new()
                                .style(BorderStyle::Solid)
                                .stroke(1)
                                .color(theme.divider),
                        ),
                    )
                    .box_child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::horizontal(4))
                            .children(tabs(tab, theme, store)),
                    ),
                Expanded::new().box_child(
                    Padding::new()
                        .padding(LayoutSpacing::horizontal(6))
                        .child(match tab {
                            SidePanelTab::Files => FileTree.boxed(),
                            SidePanelTab::Git => GitPanel::new(git_prompt).boxed(),
                        }),
                ),
            ]),
        )
    }
}

/// A small button of the header.
fn tool(
    glyph: &'static aimer::StaticSvg,
    active: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            Center::new().child(icon(
                glyph,
                15,
                if state.is_hovered {
                    theme.link_hover
                } else {
                    theme.muted
                },
            ))
        })
        .notype()
}

fn tabs(tab: SidePanelTab, theme: CodeTheme, store: ProviderHandle<Workspace>) -> Vec<AnyWidget> {
    // let files_store = store.clone();
    // let git_store = store.clone();
    let reload = store.clone();
    let collapse = store.clone();
    vec![
        Expanded::new().child(ZeroSizedBox).boxed(),
        // tool(
        //     Icons::FOLDER_OPEN,
        //     tab == SidePanelTab::Files,
        //     theme,
        //     move || {
        //         files_store.update(|space| space.set_side_panel_tab(SidePanelTab::Files));
        //     },
        // ),
        // tool(
        //     Icons::GIT_COMMIT_HORIZONTAL,
        //     tab == SidePanelTab::Git,
        //     theme,
        //     move || {
        //         toggle_git_panel(&git_store);
        //     }
        // ),
        tool(Icons::REFRESH_CW, false, theme, move || {
            reload.update(|space| space.refresh());
            refresh_status(&reload);
            refresh_git_panel(&reload);
        }),
        tool(
            Icons::CHEVRONS_DOWN_UP,
            tab == SidePanelTab::Files,
            theme,
            move || collapse.update(|space| space.collapse_all()),
        ),
    ]
}

/// The line down the right edge of the side panel, between it and the editor.
pub fn edge(theme: CodeTheme) -> impl Widget {
    rule::vertical(theme.divider)
}
