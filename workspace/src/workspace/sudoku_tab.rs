//! The tab of the game of Sudoku (see [`crate::sudoku`]): one more tab that is not a file, after the files and the diff and before the
//! settings. Closing it keeps the game, so that opening it again goes on with it.

use std::time::Instant;

use crate::sudoku::{Difficulty, Game};

use super::Workspace;

impl Workspace {
    /// The identity of the Sudoku tab. Never collides with documents, [`Self::SETTINGS_TAB`] or [`Self::DIFF_TAB`].
    pub const SUDOKU_TAB: u64 = u64::MAX - 1;

    /// Opens the game in a tab and shows it, or shows the tab if it is open already. The game is the one that was played when the
    /// tab was closed, and a new one the first time.
    pub fn open_sudoku(&mut self) {
        if self.sudoku.is_none() {
            self.sudoku = Some(Game::fresh(Difficulty::default()));
        }
        self.sudoku_open = true;
        self.active = Some(Self::SUDOKU_TAB);
        self.selected_entries.clear();
    }

    /// Whether the game is the tab being shown.
    pub fn sudoku_active(&self) -> bool {
        self.sudoku_open && self.active == Some(Self::SUDOKU_TAB)
    }

    /// The game, once it has been opened.
    pub fn sudoku(&self) -> Option<&Game> {
        self.sudoku.as_ref()
    }

    /// The game, for the player's moves, told what time it is first: a move is judged by whether the game is locked at the time it is
    /// made, and the time that passed since the last tick is played (see [`Game::sync`]).
    pub fn sudoku_mut(&mut self) -> Option<&mut Game> {
        let game = self.sudoku.as_mut()?;
        game.sync(Instant::now());
        Some(game)
    }

    /// Replaces the game by a new one of `difficulty`, and shows it.
    pub fn new_sudoku(&mut self, difficulty: Difficulty) {
        self.sudoku = Some(Game::fresh(difficulty));
        self.open_sudoku();
    }
}

#[cfg(test)]
#[path = "../tests/workspace/sudoku_tab.rs"]
mod tests;
