//! The run button of a test: a press asks what is to run it, and a press with Shift held runs it with the runner of
//! the settings.

use std::rc::Rc;

use aimer::events::element::Modifiers;
use aimer::{ContextMenu, ContextMenuItem, ContextMenuShape, Vec2d};
use refractor_base::settings::TestRunner;

use super::context_menu::style;
use crate::theme::CodeTheme;

/// What runs the test, once it is known with which runner.
type Run = Rc<dyn Fn(TestRunner)>;

/// Does a press of a run button: `run` with `default` at once where Shift is held, and otherwise the menu of the
/// runners, at `at`.
pub(super) fn press(theme: CodeTheme, at: Vec2d, default: TestRunner, run: Run) {
    // A press of a marker says nothing of the keys that are held: they are asked for.
    if Modifiers::current().shift {
        run(default);
        return;
    }
    let _ = ContextMenu::new()
        .shape(ContextMenuShape::List)
        .style(style(theme))
        .at(at)
        .items(items(default, run))
        .show();
}

/// The rows of the menu: what it is for, and a row for each runner.
fn items(default: TestRunner, run: Run) -> Vec<ContextMenuItem> {
    // A row that cannot be chosen is the heading: the menu has no other.
    let heading = ContextMenuItem::new("Run test with").enabled(false);
    std::iter::once(heading)
        .chain(TestRunner::ALL.into_iter().map(|runner| {
            let run = Rc::clone(&run);
            let item = ContextMenuItem::new(runner.label()).on_select(move || run(runner));
            let item = if runner == default {
                item.hint("\u{21e7} click")
            } else {
                item
            };
            item.separator_before(runner == TestRunner::ALL[0])
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A `Run` that keeps what it was asked to run with.
    fn kept() -> (Run, Rc<RefCell<Vec<TestRunner>>>) {
        let ran: Rc<RefCell<Vec<TestRunner>>> = Rc::default();
        let into = Rc::clone(&ran);
        (Rc::new(move |runner| into.borrow_mut().push(runner)), ran)
    }

    #[test]
    fn a_press_with_shift_runs_with_the_runner_of_the_settings_and_one_without_it_runs_nothing_yet()
    {
        for default in TestRunner::ALL {
            let (run, ran) = kept();
            Modifiers::set_current(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
            press(
                CodeTheme::dark(),
                Vec2d::default(),
                default,
                Rc::clone(&run),
            );
            Modifiers::set_current(Modifiers::default());
            assert_eq!(*ran.borrow(), [default]);
            press(CodeTheme::dark(), Vec2d::default(), default, run);
            assert_eq!(*ran.borrow(), [default], "the menu asks first");
        }
    }

    #[test]
    fn the_menu_says_what_it_is_for_and_marks_the_runner_that_shift_takes() {
        for default in TestRunner::ALL {
            let items = items(default, kept().0);
            let rows: Vec<_> = items
                .iter()
                .map(|item| {
                    (
                        item.label(),
                        item.is_enabled(),
                        item.has_action(),
                        item.hint_text(),
                    )
                })
                .collect();
            let hint = |runner| (runner == default).then_some("\u{21e7} click");
            assert_eq!(
                rows,
                [
                    ("Run test with", false, false, None),
                    ("cargo test", true, true, hint(TestRunner::Cargo)),
                    ("nextest", true, true, hint(TestRunner::Nextest)),
                ]
            );
        }
    }
}
