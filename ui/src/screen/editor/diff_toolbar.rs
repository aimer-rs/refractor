//! Top toolbar, hover tooltip pill, and revision sub-header bar for [`super::diff_view::DiffView`].

use std::path::Path;
use std::rc::Rc;

use aimer::input::button::Button;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow,
};
use aimer::svg::StaticSvg;
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, Center, Color, Column, Container, Dimension, Expanded, FontWeight,
    Icons, Positioned, ProviderHandle, Row, SizedBox, Widget, list,
};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::screen::editor::diff_canvas::SIDE_GUTTER_WIDTH;
use crate::theme::CodeTheme;
use refractor_workspace::workspace::Workspace;
use refractor_workspace::workspace::diff::DiffViewMode;

pub const TOOLBAR_HEIGHT: u32 = 36;
pub const SUBHEADER_HEIGHT: u32 = 28;
const BTN_HEIGHT: u32 = 26;

/// Which toolbar button is currently hovered, for displaying its tooltip pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButtonId {
    PrevHunk,
    NextHunk,
    JumpToSource,
    PrevFile,
    NextFile,
    ToggleCollapse,
    SideBySide,
    Unified,
}

impl ToolbarButtonId {
    /// All toolbar buttons in left-to-right display order.
    pub const ALL: [Self; 8] = [
        Self::PrevHunk,
        Self::NextHunk,
        Self::JumpToSource,
        Self::PrevFile,
        Self::NextFile,
        Self::ToggleCollapse,
        Self::SideBySide,
        Self::Unified,
    ];

    pub fn tooltip(self, collapse_active: bool) -> &'static str {
        match self {
            Self::PrevHunk => "Previous difference",
            Self::NextHunk => "Next difference",
            Self::JumpToSource => "Jump to source",
            Self::PrevFile => "Previous changed file",
            Self::NextFile => "Next changed file",
            Self::ToggleCollapse => {
                if collapse_active {
                    "Expand unchanged lines"
                } else {
                    "Collapse unchanged lines"
                }
            }
            Self::SideBySide => "Side-by-side viewer",
            Self::Unified => "Unified viewer",
        }
    }

    /// Keybinding chord passed to [`aimer::Shortcuts::bind_str`].
    pub fn shortcut_chord(self) -> &'static str {
        match self {
            Self::PrevHunk => "Alt+Up",
            Self::NextHunk => "Alt+Down",
            Self::JumpToSource => "CmdOrCtrl+Down",
            Self::PrevFile => "Alt+Left",
            Self::NextFile => "Alt+Right",
            Self::ToggleCollapse => "Alt+C",
            Self::SideBySide => "Alt+1",
            Self::Unified => "Alt+2",
        }
    }

    /// Compact platform-formatted shortcut hint shown inside the hover tooltip pill.
    pub fn shortcut_hint(self) -> &'static str {
        if cfg!(target_os = "macos") {
            match self {
                Self::PrevHunk => "\u{2325}\u{2191}",
                Self::NextHunk => "\u{2325}\u{2193}",
                Self::JumpToSource => "\u{2318}\u{2193}",
                Self::PrevFile => "\u{2325}\u{2190}",
                Self::NextFile => "\u{2325}\u{2192}",
                Self::ToggleCollapse => "\u{2325}C",
                Self::SideBySide => "\u{2325}1",
                Self::Unified => "\u{2325}2",
            }
        } else {
            match self {
                Self::PrevHunk => "Alt+Up",
                Self::NextHunk => "Alt+Down",
                Self::JumpToSource => "Ctrl+Down",
                Self::PrevFile => "Alt+Left",
                Self::NextFile => "Alt+Right",
                Self::ToggleCollapse => "Alt+C",
                Self::SideBySide => "Alt+1",
                Self::Unified => "Alt+2",
            }
        }
    }

    /// Horizontal anchor for the floating tooltip pill: `Left(x)` or `Right(x)`.
    fn anchor(self) -> TooltipAnchor {
        match self {
            Self::PrevHunk => TooltipAnchor::Left(8.0),
            Self::NextHunk => TooltipAnchor::Left(38.0),
            Self::JumpToSource => TooltipAnchor::Left(68.0),
            Self::PrevFile => TooltipAnchor::Left(102.0),
            Self::NextFile => TooltipAnchor::Left(182.0),
            Self::ToggleCollapse => TooltipAnchor::Left(216.0),
            Self::SideBySide => TooltipAnchor::Right(10.0),
            Self::Unified => TooltipAnchor::Right(10.0),
        }
    }
}

enum TooltipAnchor {
    Left(f32),
    Right(f32),
}

/// Callbacks wired from [`super::diff_view::DiffView`] into the toolbar controls.
#[derive(Clone)]
pub struct DiffToolbarActions {
    pub on_prev_hunk: Rc<dyn Fn()>,
    pub on_next_hunk: Rc<dyn Fn()>,
    pub on_jump_to_source: Rc<dyn Fn()>,
    pub on_hover: Rc<dyn Fn(Option<ToolbarButtonId>)>,
}

/// How tall [`tooltip_pill`] is.
pub const TOOLTIP_PILL_HEIGHT: u32 = 24;

/// How wide [`tooltip_pill`] draws `label` and `hint`, for what places it.
pub fn tooltip_pill_width(label: &str, hint: &str) -> u32 {
    let total_chars = label.chars().count() + hint.chars().count();
    (total_chars as u32 * 6 + 34).max(80)
}

/// The pill a toolbar's tooltip is drawn in: `label`, then the shortcut `hint` (if any) in a quieter
/// color, on the bar's color with a divider-colored edge. Shared by the diff view's and the conflict
/// resolver's toolbars, and the Git panel's stash rows.
pub fn tooltip_pill(
    label: &'static str,
    hint: &'static str,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let width = tooltip_pill_width(label, hint);
    let mut parts: Vec<AnyWidget> = vec![
        Text::new(label)
            .text_style(fonts::ui().font_size(11).color(theme.text))
            .boxed(),
    ];
    if !hint.is_empty() {
        parts.push(
            Text::new(hint)
                .text_style(fonts::ui().font_size(11).color(theme.muted))
                .boxed(),
        );
    }
    SizedBox::new()
        .width(width)
        .height(TOOLTIP_PILL_HEIGHT)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .padding(pad(0, 8, 0, 8))
                .decoration(
                    BoxDecoration::new()
                        .background_color(theme.bar)
                        .border_radius(6.0)
                        .border(BoxBorder::all(
                            BorderSlice::new()
                                .color(theme.divider)
                                .style(BorderStyle::Solid)
                                .stroke(1.0),
                        )),
                )
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(8))
                        .children(parts),
                ),
        )
}

/// Builds the floating hover tooltip pill (matching [`super::lsp_badge`]'s tooltip style) anchored
/// cleanly below the diff toolbar.
pub fn diff_toolbar_tooltip(
    button: ToolbarButtonId,
    collapse_active: bool,
    theme: CodeTheme,
) -> AnyWidget {
    let pill = tooltip_pill(
        button.tooltip(collapse_active),
        button.shortcut_hint(),
        theme,
    );
    let top = (TOOLBAR_HEIGHT + 4) as f32;
    match button.anchor() {
        TooltipAnchor::Left(left) => Positioned::new()
            .top(top)
            .left(left)
            .child(pill)
            .boxed(),
        TooltipAnchor::Right(right) => Positioned::new()
            .top(top)
            .right(right)
            .child(pill)
            .boxed(),
    }
}

/// Builds the top diff toolbar: diff navigation, jump-to-source, file pager, collapse toggle,
/// difference count, and side-by-side / unified toggle.
#[allow(clippy::too_many_arguments)]
pub fn diff_toolbar(
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    file_index: usize,
    file_count: usize,
    diff_count: usize,
    current_hunk: Option<usize>,
    mode: DiffViewMode,
    collapse_unchanged: bool,
    actions: DiffToolbarActions,
) -> impl Widget {
    let on_hover = Rc::clone(&actions.on_hover);

    let prev_hunk_btn = toolbar_icon_btn(
        ToolbarButtonId::PrevHunk,
        Icons::ARROW_UP,
        theme,
        false,
        diff_count > 0,
        Rc::clone(&on_hover),
        move || (actions.on_prev_hunk)(),
    );
    let next_hunk_btn = toolbar_icon_btn(
        ToolbarButtonId::NextHunk,
        Icons::ARROW_DOWN,
        theme,
        false,
        diff_count > 0,
        Rc::clone(&on_hover),
        move || (actions.on_next_hunk)(),
    );
    let jump_btn = toolbar_icon_btn(
        ToolbarButtonId::JumpToSource,
        Icons::ARROW_UP_RIGHT,
        theme,
        false,
        file_count > 0,
        Rc::clone(&on_hover),
        move || (actions.on_jump_to_source)(),
    );

    let prev_file_btn = {
        let store = store;
        toolbar_icon_btn(
            ToolbarButtonId::PrevFile,
            Icons::ARROW_LEFT,
            theme,
            false,
            file_count > 1,
            Rc::clone(&on_hover),
            move || {
                store.update(|space| space.diff_step_file(-1));
            },
        )
    };
    let next_file_btn = {
        let store = store;
        toolbar_icon_btn(
            ToolbarButtonId::NextFile,
            Icons::ARROW_RIGHT,
            theme,
            false,
            file_count > 1,
            Rc::clone(&on_hover),
            move || {
                store.update(|space| space.diff_step_file(1));
            },
        )
    };

    let files_label = if file_count == 0 {
        "0/0 files".to_string()
    } else {
        format!("{}/{file_count} files", file_index + 1)
    };

    let collapse_btn = {
        let store = store;
        toolbar_icon_btn(
            ToolbarButtonId::ToggleCollapse,
            Icons::CHEVRONS_DOWN_UP,
            theme,
            collapse_unchanged,
            true,
            Rc::clone(&on_hover),
            move || {
                store.update(|space| space.diff_toggle_collapse());
            },
        )
    };

    let diff_label = match (diff_count, current_hunk) {
        (0, _) => "No differences".to_string(),
        (1, Some(idx)) => format!("{}/1 difference", idx + 1),
        (1, None) => "1 difference".to_string(),
        (n, Some(idx)) => format!("{}/{n} differences", idx + 1),
        (n, None) => format!("{n} differences"),
    };

    let side_btn = {
        let store = store;
        mode_toggle_btn(
            ToolbarButtonId::SideBySide,
            Icons::COLUMNS_2,
            theme,
            mode == DiffViewMode::SideBySide,
            Rc::clone(&on_hover),
            move || store.update(|space| space.diff_set_mode(DiffViewMode::SideBySide)),
        )
    };
    let unified_btn = {
        let store = store;
        mode_toggle_btn(
            ToolbarButtonId::Unified,
            Icons::SQUARE,
            theme,
            mode == DiffViewMode::Unified,
            on_hover,
            move || store.update(|space| space.diff_set_mode(DiffViewMode::Unified)),
        )
    };

    let mode_group = SizedBox::new().height(BTN_HEIGHT).box_child(
        Container::new()
            .height(Dimension::Percent(100.0))
            .decoration(
                BoxDecoration::new()
                    .background_color(theme.editor)
                    .border_radius(BorderRadius::all(5))
                    .border(BoxBorder::all(
                        BorderSlice::new()
                            .style(BorderStyle::Solid)
                            .stroke(1)
                            .color(theme.divider),
                    )),
            )
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children(list![side_btn, unified_btn]),
            ),
    );

    let bar = SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(TOOLBAR_HEIGHT)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .color(theme.bar)
                .padding(pad(0, 10, 0, 8))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(4))
                        .children(list![
                            prev_hunk_btn,
                            next_hunk_btn,
                            jump_btn,
                            SizedBox::new().width(4),
                            prev_file_btn,
                            Text::new(files_label).text_style(
                                fonts::ui()
                                    .font_size(12)
                                    .color(theme.accent)
                                    .font_weight(FontWeight::Bold),
                            ),
                            next_file_btn,
                            SizedBox::new().width(4),
                            collapse_btn,
                            Expanded::new().child(SizedBox::new().width(1)),
                            Text::new(diff_label)
                                .text_style(fonts::ui().font_size(12).color(theme.text),),
                            SizedBox::new().width(8),
                            mode_group,
                        ]),
                ),
        );

    Column::new().children([bar.boxed(), rule::horizontal(theme.divider).boxed()])
}

/// Builds the revision sub-header bar showing the read-only lock, commit/revision label, and
/// repository-relative file path.
pub fn diff_subheader(
    theme: CodeTheme,
    mode: DiffViewMode,
    rel_path: &Path,
    left_label: &str,
    right_label: &str,
) -> impl Widget + use<> {
    let path_str = rel_path.to_string_lossy().into_owned();
    let content: AnyWidget = match mode {
        DiffViewMode::SideBySide => Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children(list![
                Expanded::new().child(revision_cell(theme, left_label, Some(&path_str),)),
                SizedBox::new().width(SIDE_GUTTER_WIDTH as u32),
                Expanded::new().child(revision_cell(theme, right_label, None)),
            ])
            .boxed(),
        DiffViewMode::Unified => revision_cell(
            theme,
            &format!("{left_label}  \u{2192}  {right_label}"),
            Some(&path_str),
        )
        .boxed(),
    };

    let strip = SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(SUBHEADER_HEIGHT)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .color(theme.bar.blend(theme.editor, 0.35))
                .padding(pad(0, 10, 0, 10))
                .child(content),
        );

    Column::new().children([strip.boxed(), rule::horizontal(theme.divider).boxed()])
}

fn revision_cell(theme: CodeTheme, rev: &str, path: Option<&str>) -> impl Widget + use<> {
    let mut children: Vec<AnyWidget> = vec![
        icon(Icons::LOCK, 12, theme.muted).boxed(),
        Text::new(rev.to_string())
            .text_style(
                fonts::ui()
                    .font_size(12)
                    .color(theme.text)
                    .font_weight(FontWeight::Bold),
            )
            .boxed(),
    ];
    if let Some(path) = path {
        children.push(
            Expanded::new()
                .child(
                    Text::new(path.to_string()).text_style(
                        fonts::ui()
                            .font_size(12)
                            .color(theme.muted)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
                )
                .boxed(),
        );
    }
    Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(6))
        .children(children)
}

fn toolbar_icon_btn(
    id: ToolbarButtonId,
    glyph: &'static StaticSvg,
    theme: CodeTheme,
    active: bool,
    enabled: bool,
    on_hover: Rc<dyn Fn(Option<ToolbarButtonId>)>,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    let enter = Rc::clone(&on_hover);
    let exit = on_hover;
    MouseRegion::new()
        .on_hover_enter(move || enter(Some(id)))
        .on_hover_exit(move || exit(None))
        .child(
            Button::new()
                .no_decor()
                .on_press(move || {
                    if enabled {
                        on_press();
                    }
                })
                .build(move |state| {
                    let bg = if active {
                        theme.marker.with_alpha(0.20)
                    } else if enabled && state.is_hovered {
                        theme.hover
                    } else {
                        Color::Transparent
                    };
                    let fg = if active {
                        theme.marker
                    } else if enabled {
                        theme.text
                    } else {
                        theme.muted.with_alpha(0.45)
                    };
                    SizedBox::new()
                        .width(26)
                        .height(BTN_HEIGHT)
                        .box_child(
                            Container::new()
                                .width(Dimension::Percent(100.0))
                                .height(Dimension::Percent(100.0))
                                .decoration(
                                    BoxDecoration::new()
                                        .background_color(bg)
                                        .border_radius(BorderRadius::all(4)),
                                )
                                .child(Center::new().child(icon(glyph, 14, fg))),
                        )
                }),
        )
}

fn mode_toggle_btn(
    id: ToolbarButtonId,
    glyph: &'static StaticSvg,
    theme: CodeTheme,
    active: bool,
    on_hover: Rc<dyn Fn(Option<ToolbarButtonId>)>,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    let enter = Rc::clone(&on_hover);
    let exit = on_hover;
    MouseRegion::new()
        .on_hover_enter(move || enter(Some(id)))
        .on_hover_exit(move || exit(None))
        .child(
            Button::new()
                .no_decor()
                .on_press(on_press)
                .build(move |state| {
                    let bg = if active {
                        theme.marker.with_alpha(0.22)
                    } else if state.is_hovered {
                        theme.hover
                    } else {
                        Color::Transparent
                    };
                    let fg = if active { theme.marker } else { theme.muted };
                    SizedBox::new()
                        .width(32)
                        .height(BTN_HEIGHT - 2)
                        .box_child(
                            Container::new()
                                .width(Dimension::Percent(100.0))
                                .height(Dimension::Percent(100.0))
                                .decoration(
                                    BoxDecoration::new()
                                        .background_color(bg)
                                        .border_radius(BorderRadius::all(4)),
                                )
                                .child(Center::new().child(icon(glyph, 14, fg))),
                        )
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_toolbar_button_has_unique_chord_tooltip_and_hint() {
        let mut chords = HashSet::new();
        for btn in ToolbarButtonId::ALL {
            assert!(!btn.tooltip(false).is_empty());
            assert!(!btn.tooltip(true).is_empty());
            assert!(!btn.shortcut_hint().is_empty());
            assert!(
                chords.insert(btn.shortcut_chord()),
                "duplicate diff toolbar shortcut chord: {}",
                btn.shortcut_chord()
            );
        }
    }
}
