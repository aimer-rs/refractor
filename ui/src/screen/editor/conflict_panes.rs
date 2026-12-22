//! The panes of the conflict resolver, built from what [`super::conflict_view::ConflictView`] keeps.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::{ContextMenuExtras, TextHighlighter};
use aimer::input::mouse_region::MouseRegion;
use aimer::input::{TextArea, TextEditingController};
use aimer::style::TextStyle;
use aimer::{
    AnyWidget, Color, ContextMenuItem, CustomPaint, Dimension, FocusNode, ScrollAxis,
    ScrollBehavior, ScrollController, Scrollable, SizedBox, Stack, Vec2d, Widget,
};

use crate::components::frame_watch::Scale;
use crate::fonts;
use crate::screen::editor::conflict_canvas::{
    GutterAction, GutterSide, MergeColors, MergeResultBgPainter, MergeRows, MergeSidePanePainter,
    hit_test_pane_actions, result_scroll_y,
};
use crate::screen::editor::conflict_feed::{Follow, Follower, View, ViewFeed};
use crate::screen::editor::conflict_selection::PaneHit;
use crate::screen::editor::conflict_toolbar::ConflictTool;
use crate::screen::editor::context_menu;
use crate::screen::editor::diff_canvas::MONO_ADVANCE_RATIO;
use crate::screen::editor::diff_highlight::LineToken;
use crate::screen::editor::diff_selection::{
    DiffPointerAction, DiffPointerLayer, DiffPointerState, DiffSelection,
};
use crate::screen::editor::pointer_track::PointerTrack;
use crate::theme::CodeTheme;
use refractor_text::merge::MergeModel;

/// What the `Result` pane is built from, apart from the [`View`].
pub(super) struct ResultPane {
    pub(super) model: Rc<RefCell<MergeModel>>,
    pub(super) controller: TextEditingController,
    pub(super) focus: FocusNode,
    pub(super) syntax: Option<TextHighlighter>,
    pub(super) feed: Rc<ViewFeed>,
    pub(super) scroll_x: ScrollController,
    pub(super) scroll_y: ScrollController,
    pub(super) theme: CodeTheme,
    pub(super) colors: MergeColors,
    pub(super) font_size: f32,
    pub(super) tab_spaces: usize,
    pub(super) line_height: f32,
    /// What the menu's Edit as Text does: opens the file's text, markers and all.
    pub(super) edit_as_text: Rc<dyn Fn()>,
}

pub(super) fn build_result_pane(pane: &ResultPane, feed: &Rc<ViewFeed>, view: View) -> AnyWidget {
    let theme = pane.theme;
    let focused = view.focused;
    let (focus_feed, blur_feed) = (Rc::clone(&pane.feed), Rc::clone(&pane.feed));
    let mut area = TextArea::new()
        .controller(pane.controller.clone())
        .focus_node(pane.focus.clone())
        .expand(false)
        .wrap(false)
        .min_lines(1)
        .decoration(Color::Transparent)
        .text_style(
            TextStyle::new()
                .font_family(fonts::code_family())
                .font_size(pane.font_size as u32)
                .color(theme.code),
        )
        .selection_color(theme.selection.with_alpha(0.16))
        .selection_radius(CodeTheme::SELECTION_RADIUS)
        // The line of the caret is marked only while the text has the focus: without it there is no caret.
        .current_line(focused.then_some(theme.current_line))
        .on_focus(move |_: String| focus_feed.set_focused(true))
        .on_blur(move |_: String| blur_feed.set_focused(false))
        .tab_spaces(pane.tab_spaces)
        .padding([0, 10])
        .context_menu_items({
            let edit_as_text = Rc::clone(&pane.edit_as_text);
            move |_| ContextMenuExtras {
                before: Vec::new(),
                after: vec![edit_as_text_item(&edit_as_text)],
            }
        })
        .context_menu_style(context_menu::style(theme));
    if let Some(highlighter) = &pane.syntax {
        area = area.highlighter(highlighter.clone());
    }

    // The bands follow the text, and not the size: the text area beside them is not rebuilt for it.
    let (model, colors, line_height) = (Rc::clone(&pane.model), pane.colors, pane.line_height);
    let result_bg = Follower::new(feed, Follow::LAYOUT, move |view| {
        CustomPaint::new()
            .width(Dimension::Percent(100.0))
            .height(view.size.y)
            .painter(MergeResultBgPainter {
                model: Rc::clone(&model),
                theme,
                colors,
                line_height,
            })
            .boxed()
    });

    // The vertical `Scrollable` is the innermost one. A `Scrollable` tells its child which part
    // of it is on screen (`visible_rect`) in terms of its own viewport, and the `TextArea` lays
    // out only the lines of that part. Wrapped the other way round, the horizontal `Scrollable`
    // (as tall as the whole file) said that all of the file was on screen: every scroll frame
    // laid out thousands of lines, and the text drifted away from the bands behind it.
    Scrollable::new()
        .controller(pane.scroll_x.clone())
        .axis(ScrollAxis::Horizontal)
        .scroll_behavior(ScrollBehavior::no_bounce())
        .child(
            SizedBox::new()
                .width(view.size.x)
                .height(Dimension::Percent(100.0))
                .box_child(
                    Scrollable::new()
                        .controller(pane.scroll_y.clone())
                        .axis(ScrollAxis::Vertical)
                        .scroll_behavior(ScrollBehavior::no_bounce())
                        .vertical_scroll_bar(None)
                        .child(
                            SizedBox::new()
                                .width(Dimension::Percent(100.0))
                                .height(view.size.y)
                                .box_child(
                                    Stack::new().add_child(result_bg).add_child(
                                        SizedBox::new()
                                            .width(Dimension::Percent(100.0))
                                            .height(view.size.y)
                                            .box_child(area),
                                    ),
                                ),
                        ),
                ),
        )
        .boxed()
}

/// The menu row that opens the file's text, as the diff view's Jump to Source does, with its key.
pub(super) fn edit_as_text_item(edit_as_text: &Rc<dyn Fn()>) -> ContextMenuItem {
    let edit_as_text = Rc::clone(edit_as_text);
    ContextMenuItem::new("Edit as Text")
        .hint(ConflictTool::EditAsText.shortcut_hint())
        .separated()
        .on_select(move || edit_as_text())
}

/// What a side pane selects with: the selection shown, the pointer layer's drag and click memory
/// (kept across rebuilds), and what is told of a press, a drag and a right-click in the pane.
pub(super) struct PaneSelecting {
    pub(super) selection: Option<DiffSelection>,
    pub(super) pointer: Rc<DiffPointerState>,
    pub(super) on_action: Rc<dyn Fn(GutterSide, DiffPointerAction)>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_interactive_side_pane(
    side: GutterSide,
    model: Rc<RefCell<MergeModel>>,
    tokens: Rc<Vec<Vec<LineToken>>>,
    theme: CodeTheme,
    colors: MergeColors,
    font_size: f32,
    line_height: f32,
    scroll_result_y: f32,
    scroll_x: f32,
    scroll_live: ScrollController,
    scroll_x_live: ScrollController,
    hovered: Option<(GutterSide, usize, GutterAction)>,
    content_height: f32,
    content_width: f32,
    scroll_y_ctrl: ScrollController,
    scroll_x_ctrl: ScrollController,
    ptr: Rc<Cell<Vec2d>>,
    frame: Rc<Cell<(Vec2d, Vec2d)>>,
    set_hovered: Rc<dyn Fn(Option<(GutterSide, usize, GutterAction)>)>,
    apply_model_edit: Rc<dyn Fn(Box<dyn FnOnce(&mut MergeModel) -> bool>)>,
    selecting: PaneSelecting,
    scale: Scale,
    baseline: f32,
) -> AnyWidget {
    // Over the pane, the diff view's pointer layer selects its text; a press on a glyph it leaves to
    // the tap below, and a move that is not a drag to the tracker that finds the glyph under it.
    let select_layer = {
        let hit = PaneHit {
            side,
            model: Rc::clone(&model),
            line_height,
            char_width: font_size * MONO_ADVANCE_RATIO,
            scroll_live: scroll_live.clone(),
            scroll_result_y,
            scroll_x_live: scroll_x_live.clone(),
            scroll_x,
            scale: Rc::clone(&scale),
        };
        let on_action = selecting.on_action;
        DiffPointerLayer::new(Rc::new(hit), selecting.pointer, move |action| {
            on_action(side, action)
        })
    };
    let painter = MergeSidePanePainter {
        model: Rc::clone(&model),
        tokens,
        side,
        theme,
        colors,
        font_size,
        line_height,
        scroll_result_y,
        scroll_x,
        scroll_x_live,
        scroll_live: scroll_live.clone(),
        hovered,
        selection: selecting.selection,
        scale: Rc::clone(&scale),
        baseline,
    };

    // Where the glyphs are, as the painter draws them.
    let pane_rows = {
        let (scroll_live, model, scale) = (scroll_live.clone(), Rc::clone(&model), scale);
        move || {
            let scroll = result_scroll_y(&scroll_live, scroll_result_y);
            MergeRows::new(&model.borrow(), scroll, line_height, scale.get()).side(side)
        }
    };
    let click_rows = pane_rows.clone();
    let click_frame = Rc::clone(&frame);
    let click_model = Rc::clone(&model);
    let on_tap = move |event: GestureEvent| {
        let GestureEvent::Tap { pointer } = event else {
            return;
        };
        if pointer.button != PointerButton::Primary {
            return;
        }
        let (top_left, bottom_right) = click_frame.get();
        let pane_width = (bottom_right.x - top_left.x).max(1.0);
        let local_x = pointer.pos.x - top_left.x;
        let local_y = pointer.pos.y - top_left.y;
        let hit = hit_test_pane_actions(
            &click_model.borrow(),
            side,
            pane_width,
            click_rows(),
            local_x,
            local_y,
        );
        let Some((region_id, action)) = hit else {
            return;
        };
        apply_model_edit(Box::new(move |m| match (side, action) {
            (GutterSide::Left, GutterAction::Accept) => m.accept_left(region_id),
            (GutterSide::Right, GutterAction::Accept) => m.accept_right(region_id),
            (GutterSide::Left, GutterAction::AcceptBoth) => m.accept_both(region_id, true),
            (GutterSide::Right, GutterAction::AcceptBoth) => m.accept_both(region_id, false),
            (_, GutterAction::Revert) => m.revert_region(region_id),
        }));
    };

    let move_model = Rc::clone(&model);
    let move_hover = Rc::clone(&set_hovered);
    let on_move: Rc<dyn Fn(Vec2d, (Vec2d, Vec2d))> =
        Rc::new(move |pos, (top_left, bottom_right)| {
            let pane_width = (bottom_right.x - top_left.x).max(1.0);
            let local_x = pos.x - top_left.x;
            let local_y = pos.y - top_left.y;
            let hit = hit_test_pane_actions(
                &move_model.borrow(),
                side,
                pane_width,
                pane_rows(),
                local_x,
                local_y,
            )
            .map(|(region_id, action)| (side, region_id, action));
            move_hover(hit);
        });

    let exit_hover = set_hovered;
    let v_scroll = vertical_scroll_layer(scroll_y_ctrl, content_height);

    let h_scroll = Scrollable::new()
        .controller(scroll_x_ctrl)
        .axis(ScrollAxis::Horizontal)
        .scroll_behavior(ScrollBehavior::no_bounce())
        .child(
            SizedBox::new()
                .width(content_width)
                .height(Dimension::Percent(100.0)),
        );

    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(Dimension::Percent(100.0))
        .box_child(
            MouseRegion::new()
                .on_hover_exit(move || {
                    if hovered.is_some_and(|(s, _, _)| s == side) {
                        exit_hover(None);
                    }
                })
                .child(
                    Stack::new()
                        .add_child(
                            CustomPaint::new()
                                .width(Dimension::Percent(100.0))
                                .height(Dimension::Percent(100.0))
                                .painter(painter),
                        )
                        .add_child(v_scroll)
                        .add_child(h_scroll)
                        .add_child(
                            GestureDetector::new().on_gesture(on_tap).child(
                                PointerTrack::new(ptr)
                                    .frame(frame)
                                    .on_move(on_move),
                            ),
                        )
                        .add_child(select_layer),
                ),
        )
        .boxed()
}

/// A transparent vertical `Scrollable` laid over a painted pane: it takes the wheel and the
/// scroll bar, and the pane paints from the offset it reports.
pub(super) fn vertical_scroll_layer(
    controller: ScrollController,
    content_height: f32,
) -> impl Widget {
    Scrollable::new()
        .controller(controller)
        .axis(ScrollAxis::Vertical)
        .scroll_behavior(ScrollBehavior::no_bounce())
        .vertical_scroll_bar(None)
        .child(
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(content_height),
        )
}
