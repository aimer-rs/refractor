use super::*;
use std::time::{Duration, Instant};

/// A well-known puzzle with one solution.
const PUZZLE: &str =
    "53..7....6..195....98....6.8...6...34..8.3..17...2...6.6....28....419..5....8..79";
const SOLUTION: &str =
    "534678912672195348198342567859761423426853791713924856961537284287419635345286179";

fn game() -> Game {
    Game::from_digits(PUZZLE).expect("a puzzle with a solution")
}

fn digits(cells: &[u8; CELLS]) -> String {
    cells
        .iter()
        .map(|digit| char::from(b'0' + digit))
        .collect()
}

/// Whether every row, column and box of the full grid `cells` holds the digits 1 to 9 once.
fn is_valid_grid(cells: &[u8; CELLS]) -> bool {
    let units: Vec<[usize; 9]> = (0..9)
        .flat_map(|n| {
            let row = std::array::from_fn(|k| n * 9 + k);
            let column = std::array::from_fn(|k| k * 9 + n);
            let boxed = std::array::from_fn(|k| (n / 3 * 3 + k / 3) * 9 + n % 3 * 3 + k % 3);
            [row, column, boxed]
        })
        .collect();
    units.iter().all(|unit| {
        let mut seen = [false; 10];
        unit.iter().all(|&at| {
            let digit = usize::from(cells[at]);
            let fresh = (1..=9).contains(&digit) && !seen[digit];
            seen[digit] = true;
            fresh
        })
    })
}

#[test]
fn a_puzzle_is_read_from_its_digits_and_solved() {
    let game = game();
    assert_eq!(game.digit(0), 5);
    assert_eq!(game.digit(2), 0);
    assert!(game.is_given(0) && !game.is_given(2));
    assert_eq!(digits(&game.solution), SOLUTION);
    assert!(!game.is_solved());
    assert_eq!(
        game.clues(),
        PUZZLE
            .chars()
            .filter(|c| c.is_ascii_digit())
            .count()
    );
}

#[test]
fn what_is_not_a_puzzle_is_not_read() {
    assert!(Game::from_digits("").is_none());
    assert!(Game::from_digits(&PUZZLE[1..]).is_none(), "80 cells");
    assert!(
        Game::from_digits(&format!("{PUZZLE}1")).is_none(),
        "82 cells"
    );
    assert!(
        Game::from_digits(&PUZZLE.replacen('.', "x", 1)).is_none(),
        "not a digit"
    );
    // Two 5s in the first row: nothing solves it.
    assert!(Game::from_digits(&format!("55{}", ".".repeat(79))).is_none());
    // Many solutions: not a puzzle.
    assert!(Game::from_digits(&".".repeat(81)).is_none());
    // The full solution is a puzzle of nothing to do, and is solved.
    assert!(Game::from_digits(SOLUTION).is_some_and(|game| game.is_solved()));
}

#[test]
fn a_solved_grid_is_valid_and_the_same_seed_makes_the_same_one() {
    for seed in 0..20 {
        let grid = solved_grid(&mut Rng::new(seed));
        assert!(is_valid_grid(&grid), "seed {seed}: {}", digits(&grid));
    }
    assert_eq!(solved_grid(&mut Rng::new(7)), solved_grid(&mut Rng::new(7)));
    assert_ne!(solved_grid(&mut Rng::new(7)), solved_grid(&mut Rng::new(8)));
}

#[test]
fn solutions_are_counted_up_to_a_limit() {
    let mut empty = [0; CELLS];
    assert_eq!(count_solutions(&empty, 2), 2, "stops at the limit");
    assert_eq!(count_solutions(&empty, 1), 1);
    empty[0] = 5;
    empty[1] = 5;
    assert_eq!(count_solutions(&empty, 2), 0, "a row with two 5s");
    let mut full = [0; CELLS];
    for (at, c) in SOLUTION.bytes().enumerate() {
        full[at] = c - b'0';
    }
    assert_eq!(
        count_solutions(&full, 2),
        1,
        "a solved grid is its own solution"
    );
    full[0] = 9;
    assert_eq!(
        count_solutions(&full, 2),
        0,
        "and not when it breaks a rule"
    );
    let mut dead_end = [0; CELLS];
    // The first cell has 1 to 8 in its row and a 9 in its column: nothing is left for it.
    for (at, digit) in [1, 2, 3, 4, 5, 6, 7, 8].into_iter().enumerate() {
        dead_end[at + 1] = digit;
    }
    dead_end[9 * 8] = 9;
    assert_eq!(count_solutions(&dead_end, 2), 0, "a cell that nothing fits");
}

#[test]
fn a_new_game_has_one_solution_that_its_givens_belong_to() {
    for (seed, difficulty) in [
        (1, Difficulty::Easy),
        (2, Difficulty::Medium),
        (3, Difficulty::Hard),
    ] {
        let game = Game::new(seed, difficulty);
        assert!(is_valid_grid(&game.solution), "{difficulty:?}");
        let mut puzzle = [0; CELLS];
        for at in 0..CELLS {
            if game.is_given(at) {
                assert_eq!(
                    game.digit(at),
                    game.solution[at],
                    "a given is the solution's"
                );
                puzzle[at] = game.digit(at);
            } else {
                assert_eq!(game.digit(at), 0, "the rest is empty");
            }
        }
        assert_eq!(
            count_solutions(&puzzle, 2),
            1,
            "{difficulty:?}: more than one way to solve it"
        );
        assert!(
            game.clues() >= difficulty.clues(),
            "{difficulty:?}: {} clues",
            game.clues()
        );
        assert!(game.clues() < 81 && !game.is_solved());
        assert_eq!(game.difficulty(), difficulty);
    }
}

#[test]
fn a_harder_game_has_fewer_givens() {
    let clues = |difficulty| Game::new(5, difficulty).clues();
    assert!(clues(Difficulty::Easy) > clues(Difficulty::Medium));
    assert!(clues(Difficulty::Medium) > clues(Difficulty::Hard));
}

#[test]
fn the_same_seed_is_the_same_game_and_another_is_another() {
    assert_eq!(
        Game::new(9, Difficulty::Medium),
        Game::new(9, Difficulty::Medium)
    );
    assert_ne!(
        Game::new(9, Difficulty::Medium).cells,
        Game::new(10, Difficulty::Medium).cells
    );
}

#[test]
fn a_digit_is_put_in_the_cell_that_is_selected_unless_it_is_a_given() {
    let mut game = game();
    assert!(!game.set_digit(4), "nothing is selected");
    game.select(2);
    assert_eq!(game.selected(), Some(2));
    assert!(game.set_digit(4));
    assert_eq!(game.digit(2), 4);
    assert!(game.set_digit(9), "replaced");
    assert_eq!(game.digit(2), 9);
    assert!(
        !game.set_digit(0) && !game.set_digit(10),
        "a digit is 1 to 9"
    );
    assert_eq!(game.digit(2), 9);
    game.select(0);
    assert!(!game.set_digit(1), "a given does not change");
    assert!(!game.clear());
    assert_eq!(game.digit(0), 5);
    game.select(2);
    assert!(game.clear());
    assert_eq!(game.digit(2), 0);
    assert!(!game.clear(), "nothing to clear");
    game.select(81);
    assert_eq!(game.selected(), Some(2), "past the board is not a cell");
}

#[test]
fn the_selection_moves_by_a_cell_and_stops_at_the_edges() {
    let mut game = game();
    game.step(1, 0);
    assert_eq!(
        game.selected(),
        Some(0),
        "the first move selects the first cell"
    );
    game.step(-1, 0);
    game.step(0, -1);
    assert_eq!(game.selected(), Some(0));
    game.step(0, 1);
    game.step(1, 0);
    assert_eq!(game.selected(), Some(10));
    for _ in 0..20 {
        game.step(1, 1);
    }
    assert_eq!(game.selected(), Some(80));
}

#[test]
fn a_digit_that_is_twice_in_a_row_a_column_or_a_box_is_a_conflict_in_both_cells() {
    let mut game = game();
    // Row 0 has 5, 3 and 7 given. A 3 in the third cell is the second 3 of the row.
    game.select(2);
    game.set_digit(3);
    assert!(
        game.conflicts(2) && game.conflicts(1),
        "the cell and the given it meets"
    );
    assert!(!game.conflicts(0));
    // A 5 in the empty cell two under the first 5: the same column.
    game.select(18);
    game.set_digit(5);
    assert!(game.conflicts(18) && game.conflicts(0));
    // The right digit is no conflict, and an empty cell is none.
    game.select(2);
    game.set_digit(4);
    assert!(!game.conflicts(2) && !game.conflicts(1));
    assert!(!game.conflicts(3), "an empty cell");
}

#[test]
fn two_cells_share_a_unit_when_they_are_in_one_row_column_or_box() {
    assert!(shares_a_unit(0, 8), "a row");
    assert!(shares_a_unit(0, 72), "a column");
    assert!(shares_a_unit(0, 20), "a box");
    assert!(shares_a_unit(40, 40), "a cell is with itself");
    assert!(!shares_a_unit(0, 31), "none");
    assert!(!shares_a_unit(2, 21), "the box beside it is another box");
}

#[test]
fn the_game_is_solved_when_every_cell_is_the_solutions() {
    let mut game = game();
    for at in 0..CELLS {
        game.select(at);
        game.set_digit(game.solution[at]);
    }
    assert!(game.is_solved());
    game.select(2);
    game.set_digit(1);
    assert!(!game.is_solved());
    game.clear();
    assert!(!game.is_solved(), "a cell is empty");
}

#[test]
fn a_digit_is_used_up_when_nine_of_it_are_on_the_board() {
    let mut game = game();
    assert_eq!(game.remaining(5), 9 - 3, "three 5s are given");
    game.select(2);
    game.set_digit(5);
    assert_eq!(game.remaining(5), 9 - 4);
    assert_eq!(game.remaining(0), 0, "no such digit");
    assert_eq!(game.remaining(10), 0);
}

#[test]
fn a_game_does_not_say_it_is_solved_by_a_board_that_is_valid_but_is_not_its_solution() {
    // A game of an empty-ish puzzle with one solution cannot have another valid full board, so this is the contract of `is_solved`:
    // it asks for the solution, and a full board with a conflict is not it.
    let mut game = game();
    for at in 0..CELLS {
        game.select(at);
        game.set_digit(game.solution[at]);
    }
    game.select(2);
    game.set_digit(5);
    assert!(!game.is_solved());
}

#[test]
#[ignore = "a measurement: cargo nextest run -p refractor-workspace --run-ignored only generating_a_puzzle --no-capture"]
fn generating_a_puzzle_in_the_debug_build_takes() {
    for difficulty in [Difficulty::Easy, Difficulty::Medium, Difficulty::Hard] {
        let started = std::time::Instant::now();
        let games = 20;
        for seed in 0..games {
            std::hint::black_box(Game::new(seed + 100, difficulty));
        }
        let per_game = started.elapsed().as_secs_f64() * 1000.0 / games as f64;
        println!("{difficulty:?}: {per_game:.1} ms a game");
    }
}

#[test]
fn a_typed_digit_goes_in_the_selected_cell_and_a_zero_takes_it_out() {
    let mut game = game();
    game.select(2);
    assert!(game.type_char('4'));
    assert_eq!(game.digit(2), 4);
    assert!(
        game.type_char('9'),
        "a digit replaces the one that was there"
    );
    assert_eq!(game.digit(2), 9);
    assert!(game.type_char('0'));
    assert_eq!(game.digit(2), 0);
    assert!(!game.type_char('0'), "there is nothing left to take out");
}

#[test]
fn what_is_typed_and_is_no_digit_changes_nothing() {
    let mut game = game();
    game.select(2);
    for typed in [
        'x', ' ', '-', '\u{8}', '\u{7f}', '\u{0661}', '\u{ff14}', '\u{301}',
    ] {
        assert!(!game.type_char(typed), "{typed:?}");
        assert_eq!(game.digit(2), 0, "{typed:?}");
    }
    let before = game.clone();
    game.select(0);
    assert!(!game.type_char('7'), "a cell of the puzzle is not changed");
    assert!((0..CELLS).all(|cell| game.digit(cell) == before.digit(cell)));
}

/// The digits that are noted in `cell`, in order.
fn noted(game: &Game, cell: usize) -> Vec<u8> {
    (1..=9)
        .filter(|digit| game.has_note(cell, *digit))
        .collect()
}

#[test]
fn the_notes_mode_is_off_until_n_is_typed_and_n_again_turns_it_off() {
    let mut game = game();
    assert!(!game.notes_mode());
    assert!(game.type_char('n'), "typing it changes the game");
    assert!(game.notes_mode());
    assert!(game.type_char('N'), "in either case");
    assert!(!game.notes_mode());
    game.toggle_notes();
    assert!(game.notes_mode());
}

#[test]
fn in_the_notes_mode_a_digit_is_noted_in_the_cell_and_the_same_digit_takes_the_note_out() {
    let mut game = game();
    game.select(2);
    game.toggle_notes();
    assert!(game.enter(7));
    assert!(game.enter(1));
    assert!(game.type_char('9'), "typed as well");
    assert_eq!(noted(&game, 2), [1, 7, 9]);
    assert_eq!(game.digit(2), 0, "a note is not a digit");
    assert!(game.enter(7));
    assert_eq!(noted(&game, 2), [1, 9]);
    assert!(noted(&game, 3).is_empty(), "only the cell that is selected");
    assert!(!game.is_solved());
    assert!(
        !game.conflicts(2),
        "a note is not in conflict with anything"
    );
}

#[test]
fn a_note_cannot_be_put_in_a_cell_of_the_puzzle_a_cell_with_a_digit_or_with_no_cell_selected() {
    let mut game = game();
    game.toggle_notes();
    assert!(!game.enter(4), "no cell is selected");
    game.select(0);
    assert!(game.is_given(0));
    assert!(!game.enter(4));
    assert!(noted(&game, 0).is_empty());
    game.select(2);
    assert!(game.enter(4), "the notes mode is still on");
    game.toggle_notes();
    assert!(game.enter(6), "out of the notes mode it is a digit");
    game.toggle_notes();
    assert!(!game.enter(5), "a cell with a digit takes no note");
    assert!(
        noted(&game, 2).is_empty(),
        "the digit took the notes the cell had"
    );
    assert_eq!(game.digit(2), 6);
    assert!(!game.enter(0) && !game.enter(10), "no digit, no note");
}

#[test]
fn a_digit_that_is_put_in_takes_the_notes_of_its_cell_and_taking_it_out_does_not_bring_them_back() {
    let mut game = game();
    game.select(2);
    game.toggle_notes();
    game.enter(1);
    game.enter(2);
    game.toggle_notes();
    game.enter(4);
    assert!(noted(&game, 2).is_empty());
    assert!(game.clear());
    assert_eq!(game.digit(2), 0);
    assert!(noted(&game, 2).is_empty());
}

#[test]
fn emptying_a_cell_takes_out_its_notes_when_it_has_no_digit() {
    let mut game = game();
    game.select(2);
    game.toggle_notes();
    game.enter(3);
    game.enter(8);
    assert!(game.type_char('0'), "in the notes mode too");
    assert!(noted(&game, 2).is_empty());
    assert!(!game.clear(), "there is nothing left to take out");
    game.select(0);
    assert!(!game.clear(), "a cell of the puzzle");
}

#[test]
fn a_new_game_begins_without_notes_and_out_of_the_notes_mode() {
    let mut game = game();
    game.select(2);
    game.toggle_notes();
    game.enter(5);
    let other = Game::new(1, Difficulty::Easy);
    assert!(!other.notes_mode());
    assert!((0..CELLS).all(|cell| noted(&other, cell).is_empty()));
    assert!(
        !game.has_note(CELLS, 5) && !game.has_note(2, 0) && !game.has_note(2, 10),
        "not on the board"
    );
}

#[test]
fn w_a_s_and_d_move_the_selection_up_left_down_and_right_in_either_case() {
    let mut game = game();
    game.select(40);
    assert!(game.type_char('w'));
    assert_eq!(game.selected(), Some(31));
    assert!(game.type_char('A'));
    assert_eq!(game.selected(), Some(30));
    assert!(game.type_char('s'));
    assert_eq!(game.selected(), Some(39));
    assert!(game.type_char('D'));
    assert_eq!(game.selected(), Some(40));
    assert_eq!(game.digit(40), 0, "a move changes no cell");
}

#[test]
fn the_selection_stops_at_the_edges_and_a_move_that_stays_put_changes_nothing() {
    let mut game = game();
    game.select(0);
    assert!(!game.type_char('w') && !game.type_char('a'));
    assert_eq!(game.selected(), Some(0));
    game.select(80);
    assert!(!game.type_char('s') && !game.type_char('d'));
    assert_eq!(game.selected(), Some(80));
    game.select(8);
    assert!(
        !game.type_char('d') && !game.type_char('w'),
        "the top right corner"
    );
    assert!(game.type_char('a') && game.type_char('s'));
    assert_eq!(game.selected(), Some(16));
}

#[test]
fn with_no_cell_selected_a_move_selects_the_first_and_the_notes_mode_does_not_stop_it() {
    let mut game = game();
    assert_eq!(game.selected(), None);
    assert!(game.type_char('d'));
    assert_eq!(game.selected(), Some(0));
    game.toggle_notes();
    assert!(game.type_char('d'));
    assert_eq!(game.selected(), Some(1));
    assert!(game.notes_mode(), "a move is not the key of the mode");
    assert!(
        (1..=9).all(|digit| !game.has_note(1, digit)),
        "and it notes nothing"
    );
}

/// A game that has been told the time `start`, which is a long way from when it was made, so that none of the time since is played.
fn timed() -> (Game, Instant) {
    let mut game = game();
    let start = Instant::now() + Duration::from_secs(60);
    game.sync(start);
    (game, start)
}

/// A point of time `seconds` after `start`.
fn at(start: Instant, seconds: u64) -> Instant {
    start + Duration::from_secs(seconds)
}

/// The digit that is wrong in the empty `cell` of `game`: one that is not in the solution.
fn wrong_for(cell: usize) -> u8 {
    let right = SOLUTION.as_bytes()[cell] - b'0';
    right % 9 + 1
}

/// Puts the wrong digit in `cell`, as the player does.
fn miss(game: &mut Game, cell: usize) -> bool {
    game.select(cell);
    game.set_digit(wrong_for(cell))
}

/// The cells of `PUZZLE` that are empty, in order.
fn empty_cells() -> Vec<usize> {
    (0..CELLS)
        .filter(|cell| PUZZLE.as_bytes()[*cell] == b'.')
        .collect()
}

#[test]
fn the_time_played_is_what_passes_between_the_ticks_that_are_close() {
    let (mut game, start) = timed();
    assert_eq!(game.elapsed(), Duration::ZERO);
    game.sync(at(start, 1));
    game.sync(at(start, 2));
    assert_eq!(game.elapsed(), Duration::from_secs(2));
    game.sync(at(start, 2));
    game.sync(at(start, 1));
    assert_eq!(
        game.elapsed(),
        Duration::from_secs(2),
        "time does not go back"
    );
}

#[test]
fn time_that_passes_while_nobody_is_ticking_is_not_time_played() {
    let (mut game, start) = timed();
    game.sync(at(start, 1));
    let away = 1 + Game::MAX_GAP.as_secs() + 1;
    game.sync(at(start, away));
    assert_eq!(
        game.elapsed(),
        Duration::from_secs(1),
        "the tab was not shown"
    );
    game.sync(at(start, away + 1));
    assert_eq!(
        game.elapsed(),
        Duration::from_secs(2),
        "it counts again once it ticks"
    );
}

#[test]
fn the_time_stops_when_the_game_is_solved() {
    let (mut game, start) = timed();
    for cell in empty_cells() {
        game.select(cell);
        game.set_digit(SOLUTION.as_bytes()[cell] - b'0');
    }
    assert!(game.is_solved());
    game.sync(at(start, 1));
    game.sync(at(start, 2));
    assert_eq!(game.elapsed(), Duration::ZERO);
}

#[test]
fn a_new_game_has_no_time_played_and_no_mistakes() {
    let game = Game::new(5, Difficulty::Hard);
    assert_eq!(
        (game.elapsed(), game.mistakes(), game.is_locked()),
        (Duration::ZERO, 0, false)
    );
    assert_eq!(game.locked_for(), None);
}

#[test]
fn a_digit_that_is_not_the_one_of_the_solution_is_a_mistake_and_the_right_one_is_not() {
    let mut game = game();
    let cell = empty_cells()[0];
    game.select(cell);
    assert!(game.set_digit(SOLUTION.as_bytes()[cell] - b'0'));
    assert_eq!((game.mistakes(), game.is_wrong(cell)), (0, false));
    assert!(miss(&mut game, cell));
    assert_eq!((game.mistakes(), game.is_wrong(cell)), (1, true));
    assert!(
        !game.set_digit(wrong_for(cell)),
        "the same digit again is no change"
    );
    assert_eq!(game.mistakes(), 1, "and no new mistake");
    let other = empty_cells()[1];
    assert!(miss(&mut game, other));
    assert_eq!(game.mistakes(), 2);
    game.select(cell);
    assert!(game.clear());
    assert_eq!(
        (game.mistakes(), game.is_wrong(cell)),
        (2, false),
        "taking the digit out does not take the mistake back"
    );
    assert!(
        !game.is_wrong(0) && !game.is_wrong(CELLS),
        "a cell of the puzzle, and one that is not on the board"
    );
}

#[test]
fn a_note_is_not_a_mistake_whatever_it_is() {
    let mut game = game();
    let cell = empty_cells()[0];
    game.select(cell);
    game.toggle_notes();
    assert!(game.enter(wrong_for(cell)));
    assert_eq!(game.mistakes(), 0);
}

#[test]
fn the_last_mistake_locks_the_game_for_ten_minutes_and_nothing_is_changed_while_it_is() {
    let (mut game, start) = timed();
    let cells = empty_cells();
    for cell in &cells[..Game::MAX_MISTAKES as usize] {
        assert!(!game.is_locked());
        assert!(miss(&mut game, *cell));
    }
    assert!(game.is_locked());
    assert_eq!(game.mistakes(), Game::MAX_MISTAKES);
    assert_eq!(game.locked_for(), Some(Game::LOCK));
    assert_eq!(Game::LOCK, Duration::from_secs(10 * 60));

    game.select(cells[10]);
    assert!(
        !game.set_digit(SOLUTION.as_bytes()[cells[10]] - b'0'),
        "not even the right digit"
    );
    assert!(!game.enter(3) && !game.type_char('3'));
    assert_eq!(game.digit(cells[10]), 0);
    game.select(cells[0]);
    assert!(!game.clear(), "the digit that is wrong stays");
    game.toggle_notes();
    game.select(cells[11]);
    assert!(!game.enter(2), "no note either");
    assert!(game.type_char('d'), "the selection can still be moved");
}

#[test]
fn the_lock_counts_down_and_ends_after_ten_minutes_with_no_mistakes_and_the_game_as_it_was() {
    let (mut game, start) = timed();
    let cells = empty_cells();
    for cell in &cells[..3] {
        miss(&mut game, *cell);
    }
    game.sync(at(start, 1));
    assert_eq!(game.locked_for(), Some(Game::LOCK - Duration::from_secs(1)));
    for second in (2..600).step_by(2) {
        game.sync(at(start, second));
    }
    assert!(game.is_locked(), "a second before it ends");
    assert_eq!(
        game.elapsed(),
        Duration::ZERO,
        "the time stands still while it is locked"
    );
    game.sync(at(start, 601));
    assert!(!game.is_locked());
    assert_eq!(game.mistakes(), 0);
    assert!(
        game.is_wrong(cells[0]) && game.is_wrong(cells[1]),
        "what was put in is still there"
    );
    game.select(cells[5]);
    assert!(game.set_digit(SOLUTION.as_bytes()[cells[5]] - b'0'));
    game.sync(at(start, 602));
    assert_eq!(
        game.elapsed(),
        Duration::from_secs(1),
        "and it is played again"
    );
}

#[test]
fn a_game_is_the_same_game_at_another_time_and_another_when_it_is_locked_or_has_a_mistake() {
    let start = Instant::now();
    let (mut early, mut late) = (game(), game());
    early.sync(start);
    late.sync(start);
    late.sync(at(start, 1));
    assert_eq!(early, late, "the time that passed is not what a game is");
    assert_ne!(early.elapsed(), late.elapsed());
    miss(&mut late, empty_cells()[0]);
    assert_ne!(early, late);
}

#[test]
fn a_box_is_completed_when_its_nine_cells_have_the_digits_of_the_solution() {
    let mut game = game();
    assert_eq!(
        game.completed_boxes(),
        0,
        "the puzzle has no box that is full"
    );
    let in_box = |cell: usize| cell / 27 * 3 + cell % 9 / 3;
    let first: Vec<usize> = empty_cells()
        .into_iter()
        .filter(|cell| in_box(*cell) == 0)
        .collect();
    for cell in &first[..first.len() - 1] {
        game.select(*cell);
        game.set_digit(SOLUTION.as_bytes()[*cell] - b'0');
    }
    assert_eq!(game.completed_boxes(), 0, "one cell is missing");
    let last = first[first.len() - 1];
    miss(&mut game, last);
    assert_eq!(
        game.completed_boxes(),
        0,
        "a wrong digit does not complete it"
    );
    game.select(last);
    game.set_digit(SOLUTION.as_bytes()[last] - b'0');
    assert_eq!(game.completed_boxes(), 0b1, "the box at the top left");
    game.select(last);
    game.clear();
    assert_eq!(
        game.completed_boxes(),
        0,
        "and it is not when a digit is taken out"
    );
}

#[test]
fn every_box_is_completed_when_the_game_is_solved() {
    let mut game = game();
    for cell in empty_cells() {
        game.select(cell);
        game.set_digit(SOLUTION.as_bytes()[cell] - b'0');
    }
    assert_eq!(game.completed_boxes(), 0b1_1111_1111);
}

/// Puts the digit of the solution in each of `cells` that is empty in `PUZZLE`.
fn fill(game: &mut Game, cells: impl IntoIterator<Item = usize>) {
    for cell in cells {
        game.select(cell);
        game.set_digit(SOLUTION.as_bytes()[cell] - b'0');
    }
}

#[test]
fn a_line_that_is_completed_lights_its_cells_in_the_order_it_is_read() {
    assert_eq!(
        Line::Row(2).cells(),
        (18..27).collect::<Vec<_>>(),
        "left to right"
    );
    assert_eq!(
        Line::Column(4).cells(),
        (0..9)
            .map(|row| row * 9 + 4)
            .collect::<Vec<_>>(),
        "top to bottom"
    );
    assert_eq!(
        Line::Box(5).cells(),
        [33, 34, 35, 42, 43, 44, 51, 52, 53],
        "row by row, the box at the right of the middle"
    );
    assert_eq!(Line::Board.cells(), (0..CELLS).collect::<Vec<_>>());
    for line in [Line::Row(8), Line::Column(0), Line::Box(8)] {
        let mut cells = line.cells();
        cells.sort_unstable();
        cells.dedup();
        assert_eq!(cells.len(), 9, "{line:?}: nine different cells");
        assert!(cells.iter().all(|cell| *cell < CELLS));
    }
}

#[test]
fn the_rows_and_the_columns_that_are_completed_are_the_ones_whose_cells_all_have_the_solution() {
    let mut game = game();
    let progress = game.progress();
    assert_eq!(
        (
            progress.rows,
            progress.columns,
            progress.boxes,
            progress.solved
        ),
        (0, 0, 0, false)
    );
    let first_row: Vec<usize> = empty_cells()
        .into_iter()
        .filter(|cell| cell / 9 == 0)
        .collect();
    fill(&mut game, first_row.iter().copied());
    assert_eq!(game.progress().rows, 0b1, "the first row");
    assert_eq!(game.progress().columns, 0);
    let last = *first_row
        .last()
        .expect("the first row has empty cells");
    game.select(last);
    game.clear();
    assert_eq!(game.progress().rows, 0, "and not when a digit is taken out");
    assert!(miss(&mut game, last));
    assert_eq!(game.progress().rows, 0, "nor when a digit is wrong");
}

#[test]
fn what_a_move_finishes_is_what_is_complete_after_it_and_was_not_before() {
    let mut game = game();
    // Column 2 of the puzzle is empty at the rows 0, 1, 3, 4, 5, 6, 7 and 8 but one: fill all but its last cell.
    let column: Vec<usize> = empty_cells()
        .into_iter()
        .filter(|cell| cell % 9 == 2)
        .collect();
    let (last, rest) = column
        .split_last()
        .expect("the column has empty cells");
    fill(&mut game, rest.iter().copied());
    let before = game.progress();
    assert!(
        before.newly_done(before).is_empty(),
        "nothing is new when nothing changed"
    );
    fill(&mut game, [*last]);
    let done = game.progress().newly_done(before);
    assert!(done.contains(&Line::Column(2)), "{done:?}");
    assert!(!done.contains(&Line::Board));
    let again = game.progress().newly_done(game.progress());
    assert!(again.is_empty(), "it is told once");
    assert!(
        before.newly_done(game.progress()).is_empty(),
        "what was lost is not new"
    );
}

#[test]
fn the_move_that_solves_the_game_finishes_the_board_and_nothing_else_is_told() {
    let mut game = game();
    let cells = empty_cells();
    let (last, rest) = cells
        .split_last()
        .expect("the puzzle has empty cells");
    fill(&mut game, rest.iter().copied());
    let before = game.progress();
    assert!(!before.solved);
    fill(&mut game, [*last]);
    assert!(game.progress().solved);
    assert_eq!(
        game.progress().newly_done(before),
        [Line::Board],
        "not also its row, its column and its box"
    );
    assert_eq!(
        (
            game.progress().rows,
            game.progress().columns,
            game.progress().boxes
        ),
        (0x1ff, 0x1ff, 0x1ff)
    );
}

#[test]
fn a_line_whose_cells_were_all_given_is_not_something_the_player_did() {
    // The first row of the solution is given, so the game begins with a row that is full and right.
    let puzzle = format!("{}{}", &SOLUTION[..9], &PUZZLE[9..]);
    let mut game = Game::from_digits(&puzzle).expect("a puzzle with a solution");
    let progress = game.progress();
    assert_eq!(
        progress.rows, 0,
        "it is not told as done, so that a new game does not celebrate it"
    );
    assert_eq!(progress.newly_done(progress), []);
    // The box at the top left holds the three given cells of that row and three the player fills.
    let cells: Vec<usize> = Line::Box(0)
        .cells()
        .into_iter()
        .filter(|cell| !game.is_given(*cell))
        .collect();
    assert_eq!(cells.len(), 3, "{cells:?}");
    let before = game.progress();
    fill(&mut game, cells);
    assert_eq!(game.progress().newly_done(before), [Line::Box(0)]);
}
