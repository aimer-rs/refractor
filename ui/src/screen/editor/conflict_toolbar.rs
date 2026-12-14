//! Top toolbar and 3-column subheader for [`super::conflict_view::ConflictView`].

use std::path::Path;
use std::rc::Rc;

use aimer::Padding;
use aimer::input::button::Button;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow,
};
use aimer::{
    AnyWidget, BoxAlignment, Center, Color, Column, Container, Dimension, Expanded, FontWeight, Icons, Row, SizedBox,
    Widget, list,
};
use aimer::svg::StaticSvg;
use aimer::text::Text;

use crate::components::frame_watch::{Frame, FrameWatch};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::components::width_watch::WidthWatch;
use crate::fonts;
use crate::screen::editor::conflict_canvas::{MERGE_LEFT_GUTTER_WIDTH, MERGE_RIGHT_GUTTER_WIDTH};
use crate::screen::editor::diff_toolbar::{SUBHEADER_HEIGHT, TOOLBAR_HEIGHT};
use crate::theme::CodeTheme;

const BTN_HEIGHT: u32 = 26;

/// How the toolbar words its status and its buttons: in full when the pane has room for every word,
/// short when it has not. Narrower still, the navigation on the left is clipped; the actions on the
/// right never are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarLabels {
    Full,
    Short,
}

impl ToolbarLabels {
    /// The width the toolbar needs for its full labels, padding included, in logical pixels. Measured
    /// in the running app: 803 with the widest status ("All conflicts resolved") and a file counter of
    /// "1 / 1" (the status had a fill then, and 8 more of padding), and room for a counter of two
    /// digits each side. The labels' font is fixed (it does not follow the editor's font size), so the
    /// measure holds.
    pub const FULL_WIDTH: f32 = 830.0;

    /// The labels for a toolbar `width` logical pixels wide.
    pub fn for_width(width: f32) -> Self {
        if width >= Self::FULL_WIDTH {
            Self::Full
        } else {
            Self::Short
        }
    }

    fn status(self, unresolved: usize) -> String {
        match (self, unresolved) {
            (Self::Full, 0) => "All conflicts resolved".to_owned(),
            (Self::Full, 1) => "1 conflict left".to_owned(),
            (Self::Full, n) => format!("{n} conflicts left"),
            (Self::Short, 0) => "Resolved".to_owned(),
            (Self::Short, n) => format!("{n} left"),
        }
    }

    /// Takes every change only one side made: what git calls merging cleanly.
    fn non_conflicting(self) -> &'static str {
        match self {
            Self::Full => "Non-Conflicting",
            Self::Short => "Clean",
        }
    }

    fn all_left(self) -> &'static str {
        match self {
            Self::Full => "Accept All Left",
            Self::Short => "All Left",
        }
    }

    fn all_right(self) -> &'static str {
        match self {
            Self::Full => "Accept All Right",
            Self::Short => "All Right",
        }
    }
}

/// A button of the toolbar that is an icon alone, and so has a tooltip to say what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictTool {
    PrevConflict,
    NextConflict,
    EditAsText,
    PrevFile,
    NextFile,
}

impl ConflictTool {
    /// What the button does.
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::PrevConflict => "Previous conflict",
            Self::NextConflict => "Next conflict",
            Self::EditAsText => "Edit as text",
            Self::PrevFile => "Previous conflicted file",
            Self::NextFile => "Next conflicted file",
        }
    }

    /// The key that does it as well, as the resolver binds it.
    pub fn shortcut_hint(self) -> &'static str {
        let mac = cfg!(target_os = "macos");
        match self {
            Self::PrevConflict if mac => "\u{2325}\u{2191}",
            Self::NextConflict if mac => "\u{2325}\u{2193}",
            Self::PrevFile if mac => "\u{2325}\u{2190}",
            Self::NextFile if mac => "\u{2325}\u{2192}",
            Self::PrevConflict => "Alt+Up",
            Self::NextConflict => "Alt+Down",
            Self::PrevFile => "Alt+Left",
            Self::NextFile => "Alt+Right",
            Self::EditAsText => "F4",
        }
    }
}

/// Callbacks wired from [`super::conflict_view::ConflictView`] into the conflict toolbar.
#[derive(Clone)]
pub struct ConflictToolbarActions {
    pub on_prev_conflict: Rc<dyn Fn()>,
    pub on_next_conflict: Rc<dyn Fn()>,
    pub on_accept_non_conflicting: Rc<dyn Fn()>,
    pub on_accept_all_left: Rc<dyn Fn()>,
    pub on_accept_all_right: Rc<dyn Fn()>,
    pub on_jump_to_source: Rc<dyn Fn()>,
    pub on_prev_file: Rc<dyn Fn()>,
    pub on_next_file: Rc<dyn Fn()>,
    pub on_apply: Rc<dyn Fn()>,
    /// Told the toolbar's width after a layout that changed it, to choose its [`ToolbarLabels`].
    pub on_width: Rc<dyn Fn(f32)>,
    /// Told of an icon button the pointer moved onto, with the left edge of the button in the window
    /// (in logical pixels), or off (`None`). Moving straight from one icon to the next may tell of
    /// the new one before the old one is left.
    pub on_hover: Rc<dyn Fn(ConflictTool, Option<f32>)>,
}

/// Top toolbar for the 3-pane merge conflict resolver.
pub fn conflict_toolbar(
    theme: CodeTheme,
    file_index: usize,
    file_count: usize,
    unresolved_count: usize,
    total_conflicts: usize,
    labels: ToolbarLabels,
    actions: ConflictToolbarActions,
) -> impl Widget {
    let has_conflicts = total_conflicts > 0;
    let has_multi_files = file_count > 1;

    let tool =
        |tool: ConflictTool, glyph: &'static StaticSvg, enabled: bool, on_press: &Rc<dyn Fn()>| {
            icon_btn(
                tool,
                glyph,
                enabled,
                theme,
                Rc::clone(&actions.on_hover),
                Rc::clone(on_press),
            )
        };
    let prev_conflict = tool(
        ConflictTool::PrevConflict,
        Icons::ARROW_UP,
        has_conflicts,
        &actions.on_prev_conflict,
    );
    let next_conflict = tool(
        ConflictTool::NextConflict,
        Icons::ARROW_DOWN,
        has_conflicts,
        &actions.on_next_conflict,
    );

    let status_label = labels.status(unresolved_count);
    let status_color = if unresolved_count > 0 {
        theme.error_line
    } else {
        theme.success
    };

    // The status is its colored words alone, with no fill behind them.
    let status_pill = Container::new()
        .height(24)
        .padding(pad(0, 4, 0, 4))
        .child(
            Center::new().child(
                Text::new(status_label).text_style(
                    fonts::ui()
                        .font_size(11)
                        .font_weight(FontWeight::Bold)
                        .color(status_color)
                        .text_overflow(TextOverflow::Clip),
                ),
            ),
        );

    // A conflicted file opens here and not as text, so this is the way to its text, markers and all.
    let jump_btn = tool(
        ConflictTool::EditAsText,
        Icons::FILE_CODE,
        true,
        &actions.on_jump_to_source,
    );

    let prev_file = tool(
        ConflictTool::PrevFile,
        Icons::CHEVRON_LEFT,
        has_multi_files,
        &actions.on_prev_file,
    );
    let next_file = tool(
        ConflictTool::NextFile,
        Icons::CHEVRON_RIGHT,
        has_multi_files,
        &actions.on_next_file,
    );

    let file_counter = Text::new(if file_count > 0 {
        format!("{} / {}", file_index + 1, file_count)
    } else {
        "0 / 0".to_string()
    })
    .text_style(
        fonts::ui()
            .font_size(11)
            .color(theme.muted)
            .text_overflow(TextOverflow::Clip),
    );

    let accept_non_conflicting = action_btn(
        labels.non_conflicting(),
        theme,
        Rc::clone(&actions.on_accept_non_conflicting),
    );
    let accept_all_left = action_btn(
        labels.all_left(),
        theme,
        Rc::clone(&actions.on_accept_all_left),
    );
    let accept_all_right = action_btn(
        labels.all_right(),
        theme,
        Rc::clone(&actions.on_accept_all_right),
    );

    let apply_btn = {
        let on_apply = Rc::clone(&actions.on_apply);
        let fill = if unresolved_count == 0 {
            theme.marker.darken(0.10)
        } else {
            theme.marker.darken(0.35)
        };
        let hover_fill = theme.marker.darken(0.20);
        Button::new()
            .no_decor()
            .on_press(move || on_apply())
            .build(move |state| {
                let bg = if state.is_hovered { hover_fill } else { fill };
                Container::new()
                    .height(BTN_HEIGHT - 2)
                    .padding(pad(0, 12, 0, 12))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(BorderRadius::all(5)),
                    )
                    .child(
                        Center::new().child(
                            Text::new("Apply").text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .font_weight(FontWeight::Bold)
                                    .color(Color::WHITE.with_alpha(0.8))
                                    .text_overflow(TextOverflow::Clip),
                            ),
                        ),
                    )
            })
    };

    // Two groups, so that a pane too narrow for both takes the space from the navigation on the left
    // (clipped at its end) and never from the actions on the right: Apply always shows whole.
    let navigation = Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(6))
        .children(list![
            prev_conflict,
            next_conflict,
            status_pill,
            toolbar_sep(theme),
            jump_btn,
            toolbar_sep(theme),
            prev_file,
            file_counter,
            next_file,
        ]);
    let resolution = Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(6))
        .children(list![
            accept_non_conflicting,
            accept_all_left,
            accept_all_right,
            toolbar_sep(theme),
            apply_btn,
        ]);

    let bar = Container::new()
        .width(Dimension::Percent(100.0))
        .height(TOOLBAR_HEIGHT)
        .color(theme.bar)
        .padding(pad(0, 10, 0, 8))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(6))
                .children(list![Expanded::new().child(navigation), resolution]),
        );

    Column::new().children([
        WidthWatch::new(Rc::clone(&actions.on_width), bar).boxed(),
        rule::horizontal(theme.divider).boxed(),
    ])
}

/// 3-column revision header bar (`Ours` | `Result (Editable)` | `Theirs`).
pub fn conflict_subheader(
    theme: CodeTheme,
    rel_path: &Path,
    ours_label: &str,
    theirs_label: &str,
) -> impl Widget + use<> {
    let path_str = rel_path.to_string_lossy().into_owned();
    let ours_hdr = pane_header(ours_label.to_string(), Some(path_str), theme.info, theme);
    let center_hdr = pane_header(
        "Result".to_string(),
        Some("Editable".to_string()),
        theme.marker,
        theme,
    );
    let theirs_hdr = pane_header(theirs_label.to_string(), None, theme.success, theme);

    Column::new().children([
        Container::new()
            .width(Dimension::Percent(100.0))
            .height(SUBHEADER_HEIGHT)
            .color(theme.bar.blend(theme.editor, 0.35))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([
                        Expanded::new().child(ours_hdr).boxed(),
                        SizedBox::new()
                            .width(MERGE_LEFT_GUTTER_WIDTH)
                            .height(SUBHEADER_HEIGHT)
                            .boxed(),
                        Expanded::new().child(center_hdr).boxed(),
                        SizedBox::new()
                            .width(MERGE_RIGHT_GUTTER_WIDTH)
                            .height(SUBHEADER_HEIGHT)
                            .boxed(),
                        Expanded::new().child(theirs_hdr).boxed(),
                    ]),
            )
            .boxed(),
        rule::horizontal(theme.divider).boxed(),
    ])
}

fn pane_header(
    label: String,
    subtitle: Option<String>,
    accent: Color,
    theme: CodeTheme,
) -> AnyWidget {
    let mut items: Vec<AnyWidget> = vec![
        Text::new(label)
            .text_style(
                fonts::ui()
                    .font_size(11)
                    .font_weight(FontWeight::Bold)
                    .color(accent)
                    .text_overflow(TextOverflow::Clip),
            )
            .boxed(),
    ];
    if let Some(sub) = subtitle {
        items.push(
            Expanded::new()
                .child(
                    Text::new(sub).text_style(
                        fonts::ui()
                            .font_size(11)
                            .color(theme.muted)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
                )
                .boxed(),
        );
    }
    Container::new()
        .padding(pad(0, 10, 0, 12))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(8))
                .children(items),
        )
        .boxed()
}

/// An icon button that tells `on_hover` when the pointer moves onto it, with where it is, and off it.
fn icon_btn(
    tool: ConflictTool,
    glyph: &'static StaticSvg,
    enabled: bool,
    theme: CodeTheme,
    on_hover: Rc<dyn Fn(ConflictTool, Option<f32>)>,
    on_press: Rc<dyn Fn()>,
) -> impl Widget {
    let frame: Frame = Rc::default();
    let at = Rc::clone(&frame);
    let exit = Rc::clone(&on_hover);
    let button = Button::new()
        .no_decor()
        .on_press(move || {
            if enabled {
                on_press();
            }
        })
        .build(move |state| {
            let bg = if enabled && state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let fg = if enabled {
                theme.text
            } else {
                theme.muted.with_alpha(0.45)
            };
            Container::new()
                .width(BTN_HEIGHT)
                .height(BTN_HEIGHT)
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(BorderRadius::all(4)),
                )
                .child(Center::new().child(icon(glyph, 14, fg)))
        });
    FrameWatch::new(
        frame,
        MouseRegion::new()
            .on_hover_enter(move || {
                if let Some((start, _)) = at.get() {
                    on_hover(tool, Some(start.x));
                }
            })
            .on_hover_exit(move || exit(tool, None))
            .child(button),
    )
}

fn action_btn(label: &'static str, theme: CodeTheme, on_press: Rc<dyn Fn()>) -> impl Widget {
    let divider = theme.divider;
    let edge = move || {
        BorderSlice::new()
            .color(divider)
            .style(BorderStyle::Solid)
            .stroke(1.0)
    };
    Button::new()
        .no_decor()
        .on_press(move || on_press())
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            Container::new()
                .height(BTN_HEIGHT)
                .padding(pad(0, 8, 0, 8))
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(BorderRadius::all(4))
                        .border(
                            BoxBorder::new()
                                .top(edge())
                                .bottom(edge())
                                .left(edge())
                                .right(edge()),
                        ),
                )
                .child(
                    Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(theme.text)
                                .text_overflow(TextOverflow::Clip),
                        ),
                    ),
                )
        })
}

fn toolbar_sep(theme: CodeTheme) -> impl Widget {
    SizedBox::new()
        .width(1)
        .height(16)
        .color(theme.divider)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
    use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    use aimer::style::AnimatedTheme;
    use aimer::time::Duration;
    use aimer::AimerApp;
    use aimer::quiver::HeadlessOptions;

    #[test]
    fn the_labels_are_full_where_there_is_room_and_short_where_there_is_not() {
        assert_eq!(
            ToolbarLabels::for_width(ToolbarLabels::FULL_WIDTH),
            ToolbarLabels::Full
        );
        assert_eq!(ToolbarLabels::for_width(1600.0), ToolbarLabels::Full);
        assert_eq!(
            ToolbarLabels::for_width(ToolbarLabels::FULL_WIDTH - 1.0),
            ToolbarLabels::Short
        );
        assert_eq!(ToolbarLabels::for_width(0.0), ToolbarLabels::Short);
    }

    #[test]
    fn every_short_label_is_shorter_and_still_says_what_is_left() {
        let (full, short) = (ToolbarLabels::Full, ToolbarLabels::Short);
        for (long, brief) in [
            (full.non_conflicting(), short.non_conflicting()),
            (full.all_left(), short.all_left()),
            (full.all_right(), short.all_right()),
        ] {
            assert!(
                brief.len() < long.len(),
                "{brief:?} is shorter than {long:?}"
            );
        }
        for unresolved in [0, 1, 2, 120] {
            assert!(short.status(unresolved).len() < full.status(unresolved).len());
        }
        assert_eq!(short.status(0), "Resolved");
        assert_eq!(short.status(3), "3 left");
        assert_eq!(full.status(1), "1 conflict left");
    }

    #[test]
    fn every_icon_says_what_it_does_and_the_keys_it_is_bound_to() {
        assert_eq!(ConflictTool::EditAsText.tooltip(), "Edit as text");
        assert_eq!(
            ConflictTool::EditAsText.shortcut_hint(),
            "F4",
            "the diff view's Jump to source key"
        );
        for tool in [
            ConflictTool::EditAsText,
            ConflictTool::PrevConflict,
            ConflictTool::NextConflict,
            ConflictTool::PrevFile,
            ConflictTool::NextFile,
        ] {
            assert!(!tool.tooltip().is_empty());
            assert!(
                !tool.shortcut_hint().is_empty(),
                "{tool:?} is bound to a key"
            );
        }
    }

    /// The toolbar alone, `width` logical pixels wide, with its status at "all resolved" (the widest), and how many times Apply
    /// was pressed and which widths it reported.
    fn toolbar(
        width: u32,
        labels: ToolbarLabels,
    ) -> (
        aimer::quiver::HeadlessAimerApp<impl Widget>,
        Rc<Cell<usize>>,
        Rc<RefCell<Vec<f32>>>,
    ) {
        let (app, applied, widths, _) = toolbar_hovered(width, labels);
        (app, applied, widths)
    }

    /// [`toolbar`], with what the icon buttons told of the pointer.
    #[allow(clippy::type_complexity)]
    fn toolbar_hovered(
        width: u32,
        labels: ToolbarLabels,
    ) -> (
        aimer::quiver::HeadlessAimerApp<impl Widget>,
        Rc<Cell<usize>>,
        Rc<RefCell<Vec<f32>>>,
        Rc<RefCell<Vec<(ConflictTool, Option<f32>)>>>,
    ) {
        let applied = Rc::new(Cell::new(0));
        let widths = Rc::new(RefCell::new(Vec::new()));
        let hovers = Rc::new(RefCell::new(Vec::new()));
        let none: Rc<dyn Fn()> = Rc::new(|| {});
        let actions = ConflictToolbarActions {
            on_prev_conflict: Rc::clone(&none),
            on_next_conflict: Rc::clone(&none),
            on_accept_non_conflicting: Rc::clone(&none),
            on_accept_all_left: Rc::clone(&none),
            on_accept_all_right: Rc::clone(&none),
            on_jump_to_source: Rc::clone(&none),
            on_prev_file: Rc::clone(&none),
            on_next_file: Rc::clone(&none),
            on_apply: {
                let applied = Rc::clone(&applied);
                Rc::new(move || applied.set(applied.get() + 1))
            },
            on_width: {
                let widths = Rc::clone(&widths);
                Rc::new(move |width| widths.borrow_mut().push(width))
            },
            on_hover: {
                let hovers = Rc::clone(&hovers);
                Rc::new(move |tool, x| hovers.borrow_mut().push((tool, x)))
            },
        };
        let widget = AnimatedTheme::new()
            .data(CodeTheme::dark())
            .duration(Duration::ZERO)
            .child(conflict_toolbar(
                CodeTheme::dark(),
                0,
                2,
                0,
                3,
                labels,
                actions,
            ));
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(width, 80),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);
        (app, applied, widths, hovers)
    }

    fn move_to(app: &mut aimer::quiver::HeadlessAimerApp<impl Widget>, x: f64, y: f64) {
        app.send_window_event(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        });
        app.pump_frames(1);
    }

    #[test]
    fn an_icon_tells_it_is_hovered_with_its_left_edge_and_when_it_is_left() {
        let (mut app, _, _, hovers) = toolbar_hovered(900, ToolbarLabels::Full);
        let middle = f64::from(TOOLBAR_HEIGHT) / 2.0;
        // The bar's left padding is 8, and the first two icons are 26 wide and 12 apart (the row's
        // gaps; their centers are 38 apart in the running app too).
        move_to(&mut app, 20.0, middle);
        assert_eq!(
            *hovers.borrow(),
            vec![(ConflictTool::PrevConflict, Some(8.0))]
        );
        move_to(&mut app, 52.0, middle);
        let told = hovers.borrow().clone();
        assert!(
            told.contains(&(ConflictTool::NextConflict, Some(46.0))),
            "{told:?}"
        );
        assert!(
            told.contains(&(ConflictTool::PrevConflict, None)),
            "the first was left: {told:?}"
        );
        move_to(&mut app, 450.0, 70.0);
        assert_eq!(
            hovers.borrow().last().copied(),
            Some((ConflictTool::NextConflict, None)),
            "off the toolbar"
        );
    }

    fn click(app: &mut aimer::quiver::HeadlessAimerApp<impl Widget>, x: f64, y: f64) {
        let device_id = DeviceId::dummy();
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(x, y),
        });
        for state in [ElementState::Pressed, ElementState::Released] {
            app.send_window_event(WindowEvent::MouseInput {
                device_id,
                state,
                button: MouseButton::Left,
            });
        }
        app.pump_frames(1);
    }

    #[test]
    fn apply_sits_whole_at_the_right_edge_of_a_toolbar_too_narrow_for_its_labels() {
        for labels in [ToolbarLabels::Full, ToolbarLabels::Short] {
            for width in [420, 560, 900] {
                let (mut app, applied, widths) = toolbar(width, labels);
                assert_eq!(*widths.borrow(), vec![width as f32], "it tells its width");
                // Just inside the right padding (10 px), and in the middle of the bar's height.
                click(
                    &mut app,
                    f64::from(width) - 14.0,
                    f64::from(TOOLBAR_HEIGHT) / 2.0,
                );
                assert_eq!(
                    applied.get(),
                    1,
                    "Apply is under the right edge at {width} px, {labels:?}"
                );
            }
        }
    }
}
