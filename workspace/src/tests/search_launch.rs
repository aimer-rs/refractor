use std::cell::RefCell;
use std::rc::Rc;

use super::*;

fn recording() -> (Rc<RefCell<Vec<String>>>, Rc<dyn Fn(String)>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let hook = {
        let seen = Rc::clone(&seen);
        Rc::new(move |query: String| seen.borrow_mut().push(query)) as Rc<dyn Fn(String)>
    };
    (seen, hook)
}

#[test]
fn a_launch_with_nobody_to_open_the_search_is_told_so() {
    let launcher = SearchLauncher::default();
    assert!(!launcher.launch("in:src ".to_owned()));
}

#[test]
fn a_launch_hands_the_query_to_what_opens_the_search() {
    let launcher = SearchLauncher::default();
    let (seen, hook) = recording();
    launcher.set(hook);
    assert!(launcher.launch("in:src ".to_owned()));
    assert!(launcher.launch(String::new()));
    assert_eq!(*seen.borrow(), ["in:src ", ""]);
}

#[test]
fn what_is_set_last_is_the_one_that_opens_the_search() {
    // The layer sets it each time it is built: the one before is not kept.
    let launcher = SearchLauncher::default();
    let (first, hook) = recording();
    launcher.set(hook);
    let (second, hook) = recording();
    launcher.set(hook);
    launcher.launch("a".to_owned());
    assert!(first.borrow().is_empty());
    assert_eq!(*second.borrow(), ["a"]);
}

#[test]
fn what_opens_the_search_may_launch_again_while_it_runs() {
    // It sets the next hook, or launches, in the middle of a launch: nothing is held across the call.
    let launcher = Rc::new(SearchLauncher::default());
    let again = Rc::clone(&launcher);
    let hits = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&hits);
    launcher.set(Rc::new(move |query: String| {
        *counted.borrow_mut() += 1;
        if query == "first" {
            again.launch("second".to_owned());
        }
    }));
    launcher.launch("first".to_owned());
    assert_eq!(*hits.borrow(), 2);
}
