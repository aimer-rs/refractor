use super::*;
use refractor_base::scratch::Scratch;
use std::rc::Rc;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

fn space_with_file() -> (Scratch, Workspace, u64) {
    let scratch = Scratch::new("sudoku-tab");
    let file = scratch.file("a.txt", "text\n");
    let mut space = Workspace::new(scratch.0.clone());
    space.open(&file, notify()).expect("opens");
    let id = space.documents[0].id;
    (scratch, space, id)
}

#[test]
fn a_workspace_begins_without_the_tab_and_the_action_opens_it_and_shows_it() {
    let (_scratch, mut space, file) = space_with_file();
    assert!(!space.sudoku_open && space.sudoku().is_none());
    assert_eq!(space.active, Some(file));
    space.open_sudoku();
    assert!(space.sudoku_open && space.sudoku_active());
    assert_eq!(space.active, Some(Workspace::SUDOKU_TAB));
    assert!(
        space
            .sudoku()
            .is_some_and(|game| game.clues() > 0),
        "with a puzzle to play"
    );
    space.activate(file);
    assert!(
        !space.sudoku_active() && space.sudoku_open,
        "still open when another tab is shown"
    );
    space.activate(Workspace::SUDOKU_TAB);
    assert!(space.sudoku_active());
}

#[test]
fn the_tab_cannot_be_shown_when_it_is_not_open() {
    let (_scratch, mut space, file) = space_with_file();
    space.activate(Workspace::SUDOKU_TAB);
    assert_eq!(space.active, Some(file));
}

#[test]
fn opening_it_again_shows_the_same_game_and_closing_the_tab_keeps_it_for_the_next_time() {
    let (_scratch, mut space, file) = space_with_file();
    space.open_sudoku();
    space.sudoku_mut().expect("a game").select(40);
    let game = space.sudoku().cloned().expect("a game");
    space.activate(file);
    space.open_sudoku();
    assert_eq!(space.sudoku(), Some(&game), "not a new one");
    space.request_close(Workspace::SUDOKU_TAB);
    assert!(!space.sudoku_open, "closed at once: nothing in it is lost");
    assert_eq!(space.active, Some(file), "the file before it is shown");
    space.open_sudoku();
    assert_eq!(space.sudoku(), Some(&game), "where the player left it");
}

#[test]
fn a_new_game_replaces_the_one_that_was_played() {
    let (_scratch, mut space, _) = space_with_file();
    space.open_sudoku();
    let before = space.sudoku().cloned().expect("a game");
    space.new_sudoku(Difficulty::Hard);
    let after = space.sudoku().expect("a game");
    assert_eq!(after.difficulty(), Difficulty::Hard);
    assert_ne!(after, &before);
    assert!(space.sudoku_active(), "and it is shown");
}

#[test]
fn closing_it_shows_what_is_left_in_the_order_of_the_tab_bar() {
    let (_scratch, mut space, _) = space_with_file();
    space.close(space.documents[0].id);
    space.open_settings();
    space.open_sudoku();
    space.close(Workspace::SUDOKU_TAB);
    assert!(
        space.settings_active(),
        "the settings when there is no file"
    );
    space.close(Workspace::SETTINGS_TAB);
    space.open_sudoku();
    space.close(Workspace::SUDOKU_TAB);
    assert_eq!(space.active, None, "nothing is left");
}

#[test]
fn it_is_not_a_file_to_pin_or_move_and_it_counts_as_a_tab_to_close() {
    let (_scratch, mut space, file) = space_with_file();
    space.open_sudoku();
    space.pin_tab(Workspace::SUDOKU_TAB);
    assert!(!space.is_pinned(Workspace::SUDOKU_TAB));
    assert!(!space.reorder_tab(Workspace::SUDOKU_TAB, file));
    assert!(!space.reorder_tab(file, Workspace::SUDOKU_TAB));
    let facts = space.tab_menu_facts(Workspace::SUDOKU_TAB);
    assert!(!facts.can_pin);
    assert_eq!((facts.unpinned_tabs, facts.other_unpinned_tabs), (2, 1));
    let on_file = space.tab_menu_facts(file);
    assert_eq!((on_file.unpinned_tabs, on_file.other_unpinned_tabs), (2, 1));
}

#[test]
fn closing_all_tabs_closes_it_and_closing_the_others_keeps_the_one_asked_for() {
    let (_scratch, mut space, _) = space_with_file();
    space.open_sudoku();
    space.close_other_tabs(Workspace::SUDOKU_TAB);
    assert!(space.sudoku_open && space.documents.is_empty());
    assert_eq!(space.active, Some(Workspace::SUDOKU_TAB));

    let (_scratch2, mut space, file) = space_with_file();
    space.open_sudoku();
    space.close_other_tabs(file);
    assert!(!space.sudoku_open, "it is another tab");
    assert_eq!(space.active, Some(file));

    space.open_sudoku();
    space.close_all_tabs();
    assert!(!space.sudoku_open && space.documents.is_empty() && space.active.is_none());
}

#[test]
fn a_workspace_that_is_closed_has_no_tab() {
    let (_scratch, mut space, _) = space_with_file();
    space.open_sudoku();
    space.close_workspace();
    assert!(!space.sudoku_open);
}
