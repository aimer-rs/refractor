//! How the pane shows a problem that is about several places, such as a borrow and where the value is freed: when it is looked
//! at, the notes after its lines, and the marks of the margin with the line that joins them.

use std::ops::RangeInclusive;
use std::rc::Rc;

use aimer::input::input::{GutterMarker, GutterRule, LineLabel};
use aimer::input::{ControllerListener, TextEditingController};
use aimer::svg::StaticSvg;
use aimer::{Color, Icons};

use crate::components::marker::tinted;
use crate::fonts;
use crate::hover::HoverCell;
use crate::problem_lines::{PlaceKind, ProblemLines, Shown, ShownPlace};
use crate::theme::CodeTheme;
use refractor_base::settings::LinkedErrorVisual;
use refractor_lsp::Weight;

/// Looks again for the problem to show when the caret moves, and when the card for what the pointer rests on comes or goes,
/// and calls `redraw` when that is another thing. The caret is looked at for as long as what is returned is kept.
pub(super) fn watch(
    lines: &Rc<ProblemLines>,
    hover: &Rc<HoverCell>,
    controller: &TextEditingController,
    redraw: Rc<dyn Fn() -> bool>,
) -> ControllerListener {
    let (pointed, card, drawn) = (Rc::clone(lines), Rc::downgrade(hover), Rc::clone(&redraw));
    hover.on_change(Rc::new(move || {
        let Some(card) = card.upgrade() else {
            return false;
        };
        let at = card.with(|card| {
            card.filter(|card| !card.problems.is_empty())
                .map(|card| card.spot.range.start)
        });
        !pointed.follow(at) || drawn()
    }));
    let caret = Rc::clone(lines);
    controller.listen(move |_| {
        if caret.refollow() {
            redraw();
        }
    })
}

/// The notes to write after the lines, which are made once for a build of the pane and found by the line when it is drawn.
#[derive(Default)]
pub(super) struct Notes {
    notes: Vec<(usize, Rc<LineLabel>)>,
}

impl Notes {
    pub(super) fn of(lines: &ProblemLines, theme: CodeTheme) -> Self {
        let Some(shown) = lines.shown() else {
            return Self::default();
        };
        // The line that joins the marks tells the order of the places by itself, and the numbers tell it where there is none.
        let numbered = lines.visual() == LinkedErrorVisual::Inline;
        let notes = shown
            .labels(numbered)
            .into_iter()
            .map(|(line, text)| {
                // A line with a stage and advice on it has the color of the stage; one with advice alone is quiet.
                let color = shown
                    .stages()
                    .find(|place| place.line == line)
                    .map_or(theme.muted, |place| color_of(place, shown.weight, theme));
                let label = LineLabel::new(color)
                    .font_family(fonts::ui_family())
                    .text(text);
                (line, Rc::new(label))
            })
            .collect();
        Self { notes }
    }

    /// The note of line `line`, counted from zero.
    pub(super) fn of_line(&self, line: usize) -> Option<Rc<LineLabel>> {
        let at = self
            .notes
            .binary_search_by_key(&line, |(line, _)| *line)
            .ok()?;
        Some(Rc::clone(&self.notes[at].1))
    }
}

/// The color of a place: that of the problem where it is and where the value goes, and the pink of the theme for the rest.
fn color_of(place: &ShownPlace, weight: Weight, theme: CodeTheme) -> Color {
    if place.origin || place.kind == PlaceKind::End {
        color_of_weight(weight, theme)
    } else {
        theme.marker
    }
}

fn color_of_weight(weight: Weight, theme: CodeTheme) -> Color {
    match weight {
        Weight::Error => theme.error_line,
        Weight::Warning => theme.warning_line,
        Weight::Weak => theme.weak_line,
    }
}

/// The picture of the mark of a place: what happens there, and for a place that none of those names, whether it is where the
/// problem is.
fn icon_of(kind: PlaceKind, origin: bool) -> &'static StaticSvg {
    match kind {
        PlaceKind::MutableBorrow => Icons::PENCIL,
        PlaceKind::SharedBorrow => Icons::EYE,
        PlaceKind::Borrow => Icons::LINK,
        PlaceKind::Binding => Icons::BOX,
        PlaceKind::Move => Icons::FAST_FORWARD,
        PlaceKind::Assign => Icons::EQUAL,
        PlaceKind::Use => Icons::CIRCLE_DOT,
        PlaceKind::Requirement => Icons::HOURGLASS,
        PlaceKind::End => Icons::CIRCLE_X,
        PlaceKind::Other if origin => Icons::CIRCLE_ALERT,
        PlaceKind::Other => Icons::SQUARE,
    }
}

/// What the gutter visual shows, which is nothing for the other visuals.
fn in_gutter(lines: &ProblemLines) -> Option<Rc<Shown>> {
    (lines.visual() == LinkedErrorVisual::Gutter)
        .then(|| lines.shown())
        .flatten()
}

/// The piece beside line `line` of the line that joins the marks, if it goes by it.
pub(super) fn rule(lines: &ProblemLines, line: usize, theme: CodeTheme) -> Option<GutterRule> {
    let shown = in_gutter(lines)?;
    let color = color_of_weight(shown.weight, theme);
    rule_between(shown.lines(), line, color)
}

/// What line `line` has of a rule that joins the marks of the first and the last of the lines `places`.
fn rule_between(places: RangeInclusive<usize>, line: usize, color: Color) -> Option<GutterRule> {
    let (first, last) = places.into_inner();
    if first == last || line < first || line > last {
        None
    } else if line == first {
        Some(GutterRule::starting(color))
    } else if line == last {
        Some(GutterRule::ending(color))
    } else {
        Some(GutterRule::through(color))
    }
}

/// The mark of line `line`, if a place of what is shown starts on it. Pressing it does nothing.
pub(super) fn mark(lines: &ProblemLines, line: usize, theme: CodeTheme) -> Option<GutterMarker> {
    let (icon, color) = look(&*in_gutter(lines)?, line, theme)?;
    Some(GutterMarker::new(
        tinted(icon, color).scene().clone(),
        || {},
    ))
}

/// The picture and the color of the mark of line `line`: those of the stage that starts on it, the one where the problem is if
/// it is among them and else the first; and for a line that has only advice, gold sparkles.
fn look(shown: &Shown, line: usize, theme: CodeTheme) -> Option<(&'static StaticSvg, Color)> {
    let mut here = shown
        .stages()
        .filter(|place| place.line == line);
    let Some(first) = here.next() else {
        return shown
            .places
            .iter()
            .any(|place| place.line == line)
            .then_some((Icons::SPARKLES, theme.advice));
    };
    let place = here.find(|place| place.origin).unwrap_or(first);
    Some((
        icon_of(place.kind, place.origin),
        color_of(place, shown.weight, theme),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::Color;

    #[test]
    fn the_rule_starts_at_the_first_place_goes_through_to_the_last_and_ends_there() {
        let red = Color::Rgb(242, 78, 78);
        let rules: Vec<_> = (35..=43)
            .map(|line| rule_between(36..=42, line, red))
            .collect();
        let through = Some(GutterRule::through(red));
        assert_eq!(
            rules,
            [
                None,
                Some(GutterRule::starting(red)),
                through,
                through,
                through,
                through,
                through,
                Some(GutterRule::ending(red)),
                None
            ]
        );
        assert_eq!(
            rule_between(36..=36, 36, red),
            None,
            "one line has nothing to join"
        );
    }

    #[test]
    fn a_binding_is_marked_with_a_box_and_a_move_with_arrows_going_forward() {
        assert!(std::ptr::eq(icon_of(PlaceKind::Binding, false), Icons::BOX));
        assert!(std::ptr::eq(
            icon_of(PlaceKind::Move, false),
            Icons::FAST_FORWARD
        ));
    }

    #[test]
    fn advice_is_marked_with_sparkles_where_no_stage_is_on_its_line() {
        let theme = CodeTheme::dark();
        let place = |line, kind, aside| ShownPlace {
            line,
            kind,
            origin: false,
            aside,
            message: String::new(),
        };
        // Advice alone on a line, and advice before a stage on one.
        let shown = Shown {
            weight: Weight::Error,
            places: vec![
                place(1, PlaceKind::Borrow, true),
                place(3, PlaceKind::Other, true),
                place(3, PlaceKind::Binding, false),
            ],
        };
        let (icon, color) = look(&shown, 1, theme).expect("marked");
        assert!(std::ptr::eq(icon, Icons::SPARKLES));
        assert_eq!(color, theme.advice, "gold, which no stage is");
        let (icon, _) = look(&shown, 3, theme).expect("marked");
        assert!(
            std::ptr::eq(icon, Icons::BOX),
            "the stage is what the line is marked for"
        );
        assert!(look(&shown, 2, theme).is_none());
    }

    #[test]
    fn each_thing_a_place_does_has_a_mark_of_its_own() {
        use PlaceKind::*;
        let kinds = [
            MutableBorrow,
            SharedBorrow,
            Borrow,
            Binding,
            Move,
            Assign,
            Use,
            Requirement,
            End,
        ];
        let mut icons: Vec<*const StaticSvg> = kinds
            .iter()
            .flat_map(|&kind| [icon_of(kind, true), icon_of(kind, false)])
            .chain([icon_of(Other, true), icon_of(Other, false)])
            .map(|icon| icon as *const _)
            .collect();
        icons.sort();
        icons.dedup();
        assert_eq!(
            icons.len(),
            kinds.len() + 2,
            "the same for the error and a linked place, but for what is neither"
        );
    }
}
