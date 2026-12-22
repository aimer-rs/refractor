//! The game of Sudoku that `:Open Sudoku` opens in a tab: a puzzle that has one solution, the cell that is selected, and the digits the
//! player has put in.
//!
//! The board is nine rows of nine cells, counted from the top left; a cell is its index, `row * 9 + column`. A digit is 1 to 9, and 0 is
//! an empty cell. What is drawn, and the keys that play it, are the screen's; this is only the rules.
//!
//! A puzzle is made by filling a grid at random, and then taking digits out, a cell and the one opposite it at a time, for as long as what
//! is left has one solution. Searching is by bit masks, always at the cell with the fewest digits that fit it, so that it costs little
//! even in the debug build (see the measurement at the end of the tests).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The cells of a board.
pub const CELLS: usize = 81;

/// How hard a puzzle is: how many digits are given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Difficulty {
    Easy,
    #[default]
    Medium,
    Hard,
}

impl Difficulty {
    pub const ALL: [Self; 3] = [Self::Easy, Self::Medium, Self::Hard];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }

    /// How many digits are given at least. Taking digits out stops here, or earlier when the puzzle would no longer have one solution.
    pub const fn clues(self) -> usize {
        match self {
            Self::Easy => 40,
            Self::Medium => 32,
            Self::Hard => 26,
        }
    }
}

/// The time a game has been played, and the time it was last told of. It is not what a game is: two games that are the same but for
/// the time that passed are equal, so that a tick of the clock does not make the board something that has to be drawn again.
#[derive(Clone, Copy, Debug)]
struct Timing {
    played: Duration,
    now: Instant,
}

impl PartialEq for Timing {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for Timing {}

/// A game: a puzzle, its solution, what the player has put in, and the cell that is selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    cells: [u8; CELLS],
    given: [bool; CELLS],
    solution: [u8; CELLS],
    selected: Option<usize>,
    difficulty: Difficulty,
    /// The digits that are noted in each cell, as the bits 1 to 9 of a number: the digit `d` is noted when bit `d` is set.
    notes: [u16; CELLS],
    /// Whether the digits that are put in are noted in the cell and not put in it.
    notes_mode: bool,
    timing: Timing,
    /// How many digits that are not the ones of the solution the player has put in since the game began, or since it was last locked.
    mistakes: u8,
    /// When the game is locked, the time at which it is not any more.
    locked_until: Option<Instant>,
}

impl Game {
    /// How many mistakes the player may make: the one after them locks the game.
    pub const MAX_MISTAKES: u8 = 3;
    /// How long a game that is locked stays so. The player can start another game instead of waiting.
    pub const LOCK: Duration = Duration::from_secs(10 * 60);
    /// The longest time between two ticks of the clock that is time played. More than that was spent with the game not shown (the tab was
    /// another one, or the window was asleep), which is not played.
    pub const MAX_GAP: Duration = Duration::from_secs(3);

    /// The same `seed` and `difficulty` are the same game.
    pub fn new(seed: u64, difficulty: Difficulty) -> Self {
        let mut rng = Rng::new(seed);
        let solution = solved_grid(&mut rng);
        let cells = hollowed(&solution, difficulty.clues(), &mut rng);
        Self::of(cells, solution, difficulty)
    }

    /// A game that is not the same as the last: its seed is the time.
    pub fn fresh(difficulty: Difficulty) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        Self::new(nanos as u64, difficulty)
    }

    /// The puzzle of 81 characters: a digit for a given and `.` or `0` for an empty cell. `None` when it is not 81 of those, or has no
    /// solution, or has more than one.
    pub fn from_digits(text: &str) -> Option<Self> {
        let mut cells = [0; CELLS];
        let mut count = 0;
        for character in text.chars() {
            let digit = match character {
                '.' => 0,
                '0'..='9' => character as u8 - b'0',
                _ => return None,
            };
            *cells.get_mut(count)? = digit;
            count += 1;
        }
        if count != CELLS || count_solutions(&cells, 2) != 1 {
            return None;
        }
        let solution = solve(&cells).expect("a puzzle with one solution has it");
        Some(Self::of(cells, solution, Difficulty::default()))
    }

    fn of(cells: [u8; CELLS], solution: [u8; CELLS], difficulty: Difficulty) -> Self {
        Self {
            given: cells.map(|digit| digit != 0),
            cells,
            solution,
            selected: None,
            difficulty,
            notes: [0; CELLS],
            notes_mode: false,
            timing: Timing {
                played: Duration::ZERO,
                now: Instant::now(),
            },
            mistakes: 0,
            locked_until: None,
        }
    }

    pub fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    /// Tells the game what time it is. The time between this and the last tick is time played if it is no longer than
    /// [`MAX_GAP`](Self::MAX_GAP), the game is not solved and it is not locked. A lock that has ended is lifted, and the mistakes that
    /// locked the game are forgiven. A time that is not later than the last is ignored.
    pub fn sync(&mut self, now: Instant) {
        let before = self.timing.now;
        if now <= before {
            return;
        }
        self.timing.now = now;
        if let Some(until) = self.locked_until {
            if now >= until {
                self.locked_until = None;
                self.mistakes = 0;
            }
            // Nothing is played while it is locked, nor in the tick that ends it, which is not known to have been all shown.
            return;
        }
        let passed = now.saturating_duration_since(before);
        if passed <= Self::MAX_GAP && !self.is_solved() {
            self.timing.played += passed;
        }
    }

    /// How long the game has been played, as of the last [`sync`](Self::sync).
    pub fn elapsed(&self) -> Duration {
        self.timing.played
    }

    /// How many mistakes have been made, out of [`MAX_MISTAKES`](Self::MAX_MISTAKES).
    pub fn mistakes(&self) -> u8 {
        self.mistakes
    }

    /// Whether the game cannot be changed, for the mistakes that were made. Moving the selection is still allowed.
    pub fn is_locked(&self) -> bool {
        self.locked_until.is_some()
    }

    /// How much longer the game is locked for, as of the last [`sync`](Self::sync).
    pub fn locked_for(&self) -> Option<Duration> {
        self.locked_until
            .map(|until| until.saturating_duration_since(self.timing.now))
    }

    /// Whether `cell` has a digit of the player's that is not the one of the solution.
    pub fn is_wrong(&self, cell: usize) -> bool {
        self.cells
            .get(cell)
            .is_some_and(|digit| *digit != 0 && !self.given[cell] && *digit != self.solution[cell])
    }

    /// The boxes of three by three that are completed, as the bits 0 to 8 of a number, the box at the top left being bit 0 and the one
    /// at its right bit 1: those whose nine cells all have the digit of the solution.
    pub fn completed_boxes(&self) -> u16 {
        self.progress().boxes
    }

    /// What of the board is done: the rows, the columns and the boxes whose nine cells all have the digit of the solution, and whether
    /// the board is. A line whose cells were all given is not done, as it is not something the player did: a game that begins with
    /// one does not celebrate it.
    pub fn progress(&self) -> Progress {
        let done = |cells: [usize; 9]| {
            cells
                .iter()
                .all(|cell| self.cells[*cell] == self.solution[*cell])
                && cells.iter().any(|cell| !self.given[*cell])
        };
        let mask = |line: fn(u8) -> Line| {
            (0..9u8).fold(0u16, |mask, n| {
                let cells: [usize; 9] = std::array::from_fn(|k| line(n).cell(k));
                mask | (u16::from(done(cells)) << n)
            })
        };
        Progress {
            rows: mask(Line::Row),
            columns: mask(Line::Column),
            boxes: mask(Line::Box),
            solved: self.is_solved() && self.given.iter().any(|given| !given),
        }
    }

    /// The digit in `cell`, or 0 if it is empty (or `cell` is not on the board).
    pub fn digit(&self, cell: usize) -> u8 {
        self.cells.get(cell).copied().unwrap_or(0)
    }

    /// Whether `cell` came with the puzzle, so that it cannot be changed.
    pub fn is_given(&self, cell: usize) -> bool {
        self.given.get(cell).copied().unwrap_or(false)
    }

    /// How many digits came with the puzzle.
    pub fn clues(&self) -> usize {
        self.given
            .iter()
            .filter(|given| **given)
            .count()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Selects `cell`. A cell that is not on the board is not selected.
    pub fn select(&mut self, cell: usize) {
        if cell < CELLS {
            self.selected = Some(cell);
        }
    }

    /// Moves the selection `rows` down and `columns` to the right, and stops at the edges of the board. With no cell selected the first
    /// is.
    pub fn step(&mut self, rows: isize, columns: isize) {
        let Some(cell) = self.selected else {
            self.selected = Some(0);
            return;
        };
        let (row, column) = (cell / 9, cell % 9);
        let row = row.saturating_add_signed(rows).min(8);
        let column = column.saturating_add_signed(columns).min(8);
        self.selected = Some(row * 9 + column);
    }

    /// [`step`](Self::step)s, and says whether the selection is not where it was: it is not when it is at the edge that it stepped to.
    fn moved(&mut self, rows: isize, columns: isize) -> bool {
        let before = self.selected;
        self.step(rows, columns);
        self.selected != before
    }

    /// Puts `digit` (1 to 9) in the selected cell, and takes out the notes that the cell had. Returns whether it did: a cell that came
    /// with the puzzle is not changed, and with no cell selected there is nowhere to put it.
    pub fn set_digit(&mut self, digit: u8) -> bool {
        let Some(cell) = self.selected.filter(|cell| !self.given[*cell]) else {
            return false;
        };
        if !(1..=9).contains(&digit) || self.is_locked() || self.cells[cell] == digit {
            return false;
        }
        self.cells[cell] = digit;
        self.notes[cell] = 0;
        if digit != self.solution[cell] {
            self.mistakes += 1;
            if self.mistakes >= Self::MAX_MISTAKES {
                self.locked_until = Some(self.timing.now + Self::LOCK);
            }
        }
        true
    }

    /// What a digit does when it is entered: in the [notes mode](Self::notes_mode) it is noted in the selected cell (or taken out of the
    /// notes of it, when it is there), and out of it, it is put in the cell. Returns whether the game changed.
    pub fn enter(&mut self, digit: u8) -> bool {
        if self.notes_mode {
            self.note(digit)
        } else {
            self.set_digit(digit)
        }
    }

    /// Notes `digit` (1 to 9) in the selected cell, or takes the note out if it is there. A note is for a cell that is empty: one that has
    /// a digit, or that came with the puzzle, has none, and with no cell selected there is nowhere to put it.
    fn note(&mut self, digit: u8) -> bool {
        let Some(cell) = self
            .selected
            .filter(|cell| !self.given[*cell] && self.cells[*cell] == 0)
        else {
            return false;
        };
        if !(1..=9).contains(&digit) || self.is_locked() {
            return false;
        }
        self.notes[cell] ^= 1 << digit;
        true
    }

    /// Whether `digit` is noted in `cell`. A cell that is not on the board has no notes.
    pub fn has_note(&self, cell: usize, digit: u8) -> bool {
        (1..=9).contains(&digit)
            && self
                .notes
                .get(cell)
                .is_some_and(|notes| notes & (1 << digit) != 0)
    }

    /// Whether the digits that are entered are noted: they are put in the cell otherwise.
    pub fn notes_mode(&self) -> bool {
        self.notes_mode
    }

    /// Turns the notes mode on, or off if it is on.
    pub fn toggle_notes(&mut self) {
        self.notes_mode = !self.notes_mode;
    }

    /// Empties the selected cell: its digit if it has one of the player's, else its notes. Returns whether there was anything to take
    /// out.
    pub fn clear(&mut self) -> bool {
        let Some(cell) = self.selected.filter(|cell| !self.given[*cell]) else {
            return false;
        };
        if self.is_locked() {
            return false;
        }
        if self.cells[cell] != 0 {
            self.cells[cell] = 0;
        } else if self.notes[cell] != 0 {
            self.notes[cell] = 0;
        } else {
            return false;
        }
        true
    }

    /// What a key that types `typed` does: `1` to `9` enter that digit (see [`enter`](Self::enter)), `0` empties the selected cell, `n`
    /// turns the notes mode on or off, and `w`, `a`, `s` and `d` move the selection up, left, down and right, as the arrow keys do.
    /// Returns whether the game changed (for a move, whether the selection did). Only the ASCII digits count: another script's digit,
    /// or the full-width one, is not a key of the game.
    pub fn type_char(&mut self, typed: char) -> bool {
        match typed {
            '1'..='9' => self.enter(typed as u8 - b'0'),
            '0' => self.clear(),
            'n' | 'N' => {
                self.toggle_notes();
                true
            }
            'w' | 'W' => self.moved(-1, 0),
            's' | 'S' => self.moved(1, 0),
            'a' | 'A' => self.moved(0, -1),
            'd' | 'D' => self.moved(0, 1),
            _ => false,
        }
    }

    /// Whether `cell` has a digit that another cell of its row, its column or its box has too.
    pub fn conflicts(&self, cell: usize) -> bool {
        let digit = self.digit(cell);
        digit != 0
            && (0..CELLS).any(|other| {
                other != cell && self.cells[other] == digit && shares_a_unit(cell, other)
            })
    }

    /// How many more of `digit` are to go on the board: 9 less those that are on it. 0 for what is no digit.
    pub fn remaining(&self, digit: u8) -> usize {
        if !(1..=9).contains(&digit) {
            return 0;
        }
        9usize.saturating_sub(
            self.cells
                .iter()
                .filter(|cell| **cell == digit)
                .count(),
        )
    }

    /// Whether every cell has the digit of the solution. The puzzle has one, so this is the board being full and breaking no rule.
    pub fn is_solved(&self) -> bool {
        self.cells == self.solution
    }
}

/// A set of cells of the board that is done together: a row, a column, a box of three by three, or the whole board. The number is
/// from 0 to 8: the row from the top, the column from the left, the box from the top left, row by row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Row(u8),
    Column(u8),
    Box(u8),
    Board,
}

impl Line {
    /// The `k`th cell (0 to 8, or to 80 for the board) of the line, in the order it is read: a row from the left, a column from the top,
    /// a box row by row.
    pub fn cell(self, k: usize) -> usize {
        match self {
            Line::Row(row) => usize::from(row) * 9 + k,
            Line::Column(column) => k * 9 + usize::from(column),
            Line::Box(square) => {
                (usize::from(square) / 3 * 3 + k / 3) * 9 + usize::from(square) % 3 * 3 + k % 3
            }
            Line::Board => k,
        }
    }

    /// The cells of the line, in the order it is read.
    pub fn cells(self) -> Vec<usize> {
        (0..if self == Line::Board { CELLS } else { 9 })
            .map(|k| self.cell(k))
            .collect()
    }
}

/// The rows, columns and boxes of a board that are done, each as the bits 0 to 8 of a number (see [`Line`]), and whether the board is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub rows: u16,
    pub columns: u16,
    pub boxes: u16,
    pub solved: bool,
}

impl Progress {
    /// What is done in `self` and was not in `before`, the rows first, then the columns, then the boxes. When the board is newly done
    /// it is all that is told: it holds the rest.
    pub fn newly_done(self, before: Progress) -> Vec<Line> {
        if self.solved && !before.solved {
            return vec![Line::Board];
        }
        let new = |now: u16, was: u16| (0..9u8).filter(move |n| now & !was & (1 << n) != 0);
        new(self.rows, before.rows)
            .map(Line::Row)
            .chain(new(self.columns, before.columns).map(Line::Column))
            .chain(new(self.boxes, before.boxes).map(Line::Box))
            .collect()
    }
}

/// Whether the cells `a` and `b` are in one row, one column or one box.
pub fn shares_a_unit(a: usize, b: usize) -> bool {
    let (a_row, a_column) = (a / 9, a % 9);
    let (b_row, b_column) = (b / 9, b % 9);
    a_row == b_row
        || a_column == b_column
        || (a_row / 3 == b_row / 3 && a_column / 3 == b_column / 3)
}

/// A source of numbers that is the same for the same seed: all that a puzzle needs of chance, so there is no crate for it.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // SplitMix64 mixes a seed that is only a little different (a time) into one that is very different.
        let mut mixed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self((mixed ^ (mixed >> 31)) | 1)
    }

    /// xorshift64*.
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number from 0 to `below`, which is not 0. The little bias of a remainder does not matter for a puzzle.
    fn below(&mut self, below: usize) -> usize {
        (self.next() >> 11) as usize % below
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for at in (1..items.len()).rev() {
            items.swap(at, self.below(at + 1));
        }
    }
}

/// A board and, for each row, column and box, the digits it has, as the bits 1 to 9 of a number.
struct Search {
    cells: [u8; CELLS],
    rows: [u16; 9],
    columns: [u16; 9],
    boxes: [u16; 9],
}

impl Search {
    /// All the digits, as bits.
    const ALL: u16 = 0b11_1111_1110;

    /// The search of `cells`, or `None` when a digit is twice in a unit.
    fn of(cells: &[u8; CELLS]) -> Option<Self> {
        let mut search = Self {
            cells: [0; CELLS],
            rows: [0; 9],
            columns: [0; 9],
            boxes: [0; 9],
        };
        for (cell, &digit) in cells.iter().enumerate() {
            if digit == 0 {
                continue;
            }
            if digit > 9 || search.candidates(cell) & (1 << digit) == 0 {
                return None;
            }
            search.put(cell, digit);
        }
        Some(search)
    }

    fn unit_of(cell: usize) -> (usize, usize, usize) {
        let (row, column) = (cell / 9, cell % 9);
        (row, column, row / 3 * 3 + column / 3)
    }

    fn put(&mut self, cell: usize, digit: u8) {
        let (row, column, boxed) = Self::unit_of(cell);
        let bit = 1 << digit;
        self.cells[cell] = digit;
        self.rows[row] |= bit;
        self.columns[column] |= bit;
        self.boxes[boxed] |= bit;
    }

    fn take(&mut self, cell: usize, digit: u8) {
        let (row, column, boxed) = Self::unit_of(cell);
        let bit = !(1u16 << digit);
        self.cells[cell] = 0;
        self.rows[row] &= bit;
        self.columns[column] &= bit;
        self.boxes[boxed] &= bit;
    }

    /// The digits, as bits, that are in no unit of `cell`.
    fn candidates(&self, cell: usize) -> u16 {
        let (row, column, boxed) = Self::unit_of(cell);
        !(self.rows[row] | self.columns[column] | self.boxes[boxed]) & Self::ALL
    }

    /// The empty cell that has the fewest candidates, and them; `None` when no cell is empty.
    fn most_constrained(&self) -> Option<(usize, u16)> {
        let mut best: Option<(usize, u16)> = None;
        for cell in (0..CELLS).filter(|cell| self.cells[*cell] == 0) {
            let candidates = self.candidates(cell);
            let fewer = best.is_none_or(|(_, held)| candidates.count_ones() < held.count_ones());
            if fewer {
                best = Some((cell, candidates));
                if candidates.count_ones() <= 1 {
                    break;
                }
            }
        }
        best
    }

    /// Counts the ways to fill the board, up to `limit`, and keeps the first in `first`.
    fn count(&mut self, limit: usize, found: &mut usize, first: &mut Option<[u8; CELLS]>) {
        let Some((cell, candidates)) = self.most_constrained() else {
            *found += 1;
            first.get_or_insert(self.cells);
            return;
        };
        for digit in 1..=9u8 {
            if candidates & (1 << digit) == 0 {
                continue;
            }
            self.put(cell, digit);
            self.count(limit, found, first);
            self.take(cell, digit);
            if *found >= limit {
                return;
            }
        }
    }

    /// Fills the board with digits in an order that `rng` makes, the first way that is found. Whether there is one.
    fn fill(&mut self, rng: &mut Rng) -> bool {
        let Some((cell, candidates)) = self.most_constrained() else {
            return true;
        };
        let mut digits: Vec<u8> = (1..=9u8)
            .filter(|digit| candidates & (1 << digit) != 0)
            .collect();
        rng.shuffle(&mut digits);
        for digit in digits {
            self.put(cell, digit);
            if self.fill(rng) {
                return true;
            }
            self.take(cell, digit);
        }
        false
    }
}

/// How many ways there are to fill `cells`, up to `limit`: 0 when it breaks a rule or leads nowhere.
fn count_solutions(cells: &[u8; CELLS], limit: usize) -> usize {
    let Some(mut search) = Search::of(cells) else {
        return 0;
    };
    let mut found = 0;
    search.count(limit, &mut found, &mut None);
    found
}

/// The first way to fill `cells`, if there is one.
fn solve(cells: &[u8; CELLS]) -> Option<[u8; CELLS]> {
    let mut search = Search::of(cells)?;
    let mut first = None;
    search.count(1, &mut 0, &mut first);
    first
}

/// A full board that follows the rules, one that `rng` makes.
fn solved_grid(rng: &mut Rng) -> [u8; CELLS] {
    let mut search = Search::of(&[0; CELLS]).expect("an empty board breaks no rule");
    assert!(search.fill(rng), "an empty board can be filled");
    search.cells
}

/// `solution` with digits taken out, a cell and the one opposite it at a time in an order of `rng`, for as long as there are more than
/// `clues` left and the board still has one solution.
fn hollowed(solution: &[u8; CELLS], clues: usize, rng: &mut Rng) -> [u8; CELLS] {
    let mut cells = *solution;
    let mut order: Vec<usize> = (0..CELLS / 2 + 1).collect();
    rng.shuffle(&mut order);
    let mut left = CELLS;
    for cell in order {
        let opposite = CELLS - 1 - cell;
        let taken = if cell == opposite { 1 } else { 2 };
        // A pair that would take it under the number of clues is left, though a cell of a single one might still go.
        if left < clues + taken {
            continue;
        }
        let (kept, kept_opposite) = (cells[cell], cells[opposite]);
        cells[cell] = 0;
        cells[opposite] = 0;
        if count_solutions(&cells, 2) == 1 {
            left -= taken;
        } else {
            cells[cell] = kept;
            cells[opposite] = kept_opposite;
        }
    }
    cells
}

#[cfg(test)]
#[path = "tests/sudoku.rs"]
mod tests;
