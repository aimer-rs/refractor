//! Text selection in the `Ours` and `Theirs` panes of the conflict resolver: what a point of a pane
//! is, and the text a selection covers. The panes select as the diff view does, with its pointer
//! layer and its [`DiffSelection`]: `Ours` is its left side and `Theirs` its right.

use std::cell::RefCell;
use std::rc::Rc;

use aimer::{ResolvedSize, ScrollController, Vec2d};
use refractor_text::merge::MergeModel;

use crate::components::frame_watch::Scale;
use crate::screen::editor::conflict_canvas::{
    GutterSide, MergeRows, hit_test_pane_actions, result_scroll_x, result_scroll_y, snap_to_device,
};
use crate::screen::editor::diff_canvas::CODE_PAD_LEFT;
use crate::screen::editor::diff_selection::{
    DiffPos, DiffSelection, DiffSide, HitTarget, PointerHit, byte_at_x,
};

/// The side of a [`DiffSelection`] that is the pane `side`.
pub fn diff_side(side: GutterSide) -> DiffSide {
    match side {
        GutterSide::Left => DiffSide::Left,
        GutterSide::Right => DiffSide::Right,
    }
}

/// The lines of the pane `side` of `model`.
pub fn pane_lines(model: &MergeModel, side: GutterSide) -> &[String] {
    match side {
        GutterSide::Left => &model.ours_lines,
        GutterSide::Right => &model.theirs_lines,
    }
}

/// The pane a selection is in.
fn pane_of(selection: DiffSelection) -> GutterSide {
    match selection.side {
        DiffSide::Right => GutterSide::Right,
        DiffSide::Left | DiffSide::Unified => GutterSide::Left,
    }
}

/// The text `selection` covers of its pane of `model`, lines joined with `\n`.
pub fn selected_text(selection: DiffSelection, model: &MergeModel) -> String {
    let lines = pane_lines(model, pane_of(selection));
    selection.text_of(lines.len(), |row| lines.get(row).map(String::as_str))
}

/// A selection of the whole of the pane `side` of `model`, or `None` for a pane with no lines.
pub fn select_all(side: GutterSide, model: &MergeModel) -> Option<DiffSelection> {
    let lines = pane_lines(model, side);
    DiffSelection::all_of(
        diff_side(side),
        lines.len(),
        lines.last().map_or(0, String::len),
    )
}

/// What a point of a side pane is: a glyph of a change (left to the pane's own press, as a
/// [`HitTarget::Gutter`]), or a place in its text. Scrolled as the pane paints, from the `Result`
/// pane's scrollers.
pub struct PaneHit {
    pub side: GutterSide,
    pub model: Rc<RefCell<MergeModel>>,
    pub line_height: f32,
    pub char_width: f32,
    pub scroll_live: ScrollController,
    pub scroll_result_y: f32,
    pub scroll_x_live: ScrollController,
    pub scroll_x: f32,
    /// The display's scale, which the pane's rows are drawn on whole device pixels of.
    pub scale: Scale,
}

impl PointerHit for PaneHit {
    fn hit_test(
        &self,
        local: Vec2d,
        viewport: ResolvedSize,
        constrain_side: Option<DiffSide>,
    ) -> HitTarget {
        let model = self.model.borrow();
        let scroll_y = result_scroll_y(&self.scroll_live, self.scroll_result_y);
        let rows =
            MergeRows::new(&model, scroll_y, self.line_height, self.scale.get()).side(self.side);
        // A drag goes on over the glyphs, and a press on one is the glyph's.
        if constrain_side.is_none()
            && hit_test_pane_actions(&model, self.side, viewport.width, rows, local.x, local.y)
                .is_some()
        {
            return HitTarget::Gutter;
        }
        let lines = pane_lines(&model, self.side);
        let Some(last) = lines.len().checked_sub(1) else {
            return HitTarget::Gutter;
        };
        let row = rows
            .row_at(local.y)
            .floor()
            .clamp(0.0, last as f32) as usize;
        let code_x = CODE_PAD_LEFT
            - snap_to_device(
                result_scroll_x(&self.scroll_x_live, self.scroll_x),
                self.scale.get(),
            );
        let byte = byte_at_x(&lines[row], local.x - code_x, self.char_width);
        HitTarget::Code {
            side: diff_side(self.side),
            pos: DiffPos { row, byte },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE_H: f32 = 20.0;
    const CHAR_W: f32 = 8.0;
    const PANE: ResolvedSize = ResolvedSize {
        width: 300.0,
        height: 200.0,
    };

    fn model() -> Rc<RefCell<MergeModel>> {
        Rc::new(RefCell::new(MergeModel::compute(
            Some("alpha\nbase\ncharlie\n"),
            "alpha\nours one\ncharlie\n",
            "alpha\ntheirs\ncharlie\n",
        )))
    }

    fn hit(side: GutterSide, scroll_x: f32) -> PaneHit {
        PaneHit {
            side,
            model: model(),
            line_height: LINE_H,
            char_width: CHAR_W,
            scroll_live: ScrollController::new(),
            scroll_result_y: 0.0,
            scroll_x_live: ScrollController::new(),
            scroll_x,
            scale: Rc::new(std::cell::Cell::new(1.0)),
        }
    }

    fn code(side: DiffSide, row: usize, byte: usize) -> HitTarget {
        HitTarget::Code {
            side,
            pos: DiffPos { row, byte },
        }
    }

    #[test]
    fn a_point_is_the_row_under_it_and_the_character_nearest_it() {
        let ours = hit(GutterSide::Left, 0.0);
        // Row 1, two characters and a little into "ours one".
        let x = CODE_PAD_LEFT + 2.4 * CHAR_W;
        assert_eq!(
            ours.hit_test(Vec2d { x, y: 1.5 * LINE_H }, PANE, None),
            code(DiffSide::Left, 1, 2)
        );
        // Scrolled two characters sideways, the same point is two characters further on.
        let scrolled = hit(GutterSide::Left, 2.0 * CHAR_W);
        assert_eq!(
            scrolled.hit_test(Vec2d { x, y: 1.5 * LINE_H }, PANE, None),
            code(DiffSide::Left, 1, 4)
        );
        // Below the last line is the last line; left of the text is its start.
        assert_eq!(
            ours.hit_test(Vec2d { x: 1.0, y: 190.0 }, PANE, None),
            code(DiffSide::Left, 2, 0)
        );
        let theirs = hit(GutterSide::Right, 0.0);
        assert_eq!(
            theirs.hit_test(Vec2d { x: 1.0, y: 5.0 }, PANE, None),
            code(DiffSide::Right, 0, 0)
        );
    }

    #[test]
    fn a_glyph_is_left_to_its_press_but_a_drag_goes_on_over_it() {
        let ours = hit(GutterSide::Left, 0.0);
        // The conflict's accept glyph, at the right edge of row 1 (see the canvas's hit test).
        let glyph = Vec2d { x: 262.0, y: 28.0 };
        assert_eq!(ours.hit_test(glyph, PANE, None), HitTarget::Gutter);
        assert_eq!(
            ours.hit_test(glyph, PANE, Some(DiffSide::Left)),
            code(DiffSide::Left, 1, 8)
        );
    }

    #[test]
    fn the_selected_text_and_select_all_are_of_their_own_pane() {
        let model = model();
        let model = model.borrow();
        let sel = DiffSelection {
            side: DiffSide::Left,
            anchor: DiffPos { row: 1, byte: 5 },
            focus: DiffPos { row: 2, byte: 4 },
        };
        assert_eq!(selected_text(sel, &model), "one\nchar");
        let all = select_all(GutterSide::Right, &model).expect("lines");
        assert_eq!(selected_text(all, &model), "alpha\ntheirs\ncharlie");
    }
}
