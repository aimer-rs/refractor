//! How the model of a popup, a find bar or a menu tells the widget that draws it that it changed.

use std::cell::RefCell;
use std::rc::Rc;

/// What a model of a popup tells the widget that draws it, which sets it, when it changes.
#[derive(Default)]
pub struct Redraw {
    hook: RefCell<Option<Rc<dyn Fn()>>>,
    /// The hooks that say whether what they draw is still there, which are all called, and are dropped when it is not.
    watchers: RefCell<Vec<Rc<dyn Fn() -> bool>>>,
}

impl Redraw {
    /// Sets what is called to draw again, replacing the one before.
    pub fn set(&self, hook: Rc<dyn Fn()>) {
        *self.hook.borrow_mut() = Some(hook);
    }

    /// Adds what is called to draw again, which says whether what it draws is still there. Every one that is added is called,
    /// and one that says it is gone is not called again: a widget that is built again with the pane that holds it is made anew,
    /// and the one before, which may be the only one that is on screen, is not forgotten for the one that was made last.
    pub fn add(&self, hook: Rc<dyn Fn() -> bool>) {
        self.watchers.borrow_mut().push(hook);
    }

    /// Calls what there is.
    pub fn fire(&self) {
        // Cloned out of the cells first: what draws again may read the model, or set another hook.
        let hook = self.hook.borrow().clone();
        if let Some(hook) = hook {
            hook();
        }
        let watchers: Vec<_> = self.watchers.borrow().clone();
        if watchers.is_empty() {
            return;
        }
        let alive: Vec<bool> = watchers
            .iter()
            .map(|watcher| watcher())
            .collect();
        let mut kept = alive.iter();
        self.watchers
            .borrow_mut()
            .retain(|_| kept.next().copied().unwrap_or(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn every_hook_that_was_added_is_called_and_one_that_says_it_is_gone_is_called_no_more() {
        let redraw = Redraw::default();
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (a, b) = (Rc::clone(&first), Rc::clone(&second));
        let second_alive = Rc::new(Cell::new(true));
        let still = Rc::clone(&second_alive);
        redraw.add(Rc::new(move || {
            a.set(a.get() + 1);
            true
        }));
        redraw.add(Rc::new(move || {
            b.set(b.get() + 1);
            still.get()
        }));
        redraw.fire();
        assert_eq!(
            (first.get(), second.get()),
            (1, 1),
            "both are called, and not only the last that was added"
        );
        second_alive.set(false);
        redraw.fire();
        redraw.fire();
        assert_eq!(
            (first.get(), second.get()),
            (3, 2),
            "the one that is gone is called once more, to say so, and no more"
        );
    }

    #[test]
    fn a_model_tells_what_draws_it_once_for_each_call_and_nothing_where_nothing_draws_it() {
        let redraw = Redraw::default();
        redraw.fire();
        let drawn = Rc::new(Cell::new(0));
        let counted = Rc::clone(&drawn);
        redraw.set(Rc::new(move || counted.set(counted.get() + 1)));
        redraw.fire();
        redraw.fire();
        assert_eq!(drawn.get(), 2);
        // What draws again may set the hook again, which is not held against it.
        let again = Rc::new(Redraw::default());
        let inner = Rc::clone(&again);
        again.set(Rc::new(move || inner.set(Rc::new(|| {}))));
        again.fire();
    }
}
