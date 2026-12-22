//! The line above the board of the game of Sudoku: how many mistakes were made, and how long the game has been played, or how long it is
//! locked for. It is the one part of the game that changes by itself, once a second, so it is a widget of its own that ticks and draws
//! again, and the board, which does not, is not drawn again with it.

use crate::fonts;
use crate::theme::CodeTheme;
use aimer::style::Theme;
use aimer::text::Text;
use aimer::time::Duration;
use aimer::{
    BoxAlignment, BuildContext, Expanded, ProviderContext, ProviderHandle, Row, State, StateView,
    StatefulWidget, Venus, Widget,
};
use refractor_workspace::sudoku::Game;
use refractor_workspace::workspace::Workspace;
use std::cell::Cell;

/// The clock, with its text `font` points large.
#[derive(Clone, StatefulWidget)]
pub struct SudokuClock {
    font: u32,
}

impl SudokuClock {
    /// How often the clock ticks: the time it shows is in whole seconds.
    pub const TICK: Duration = Duration::from_secs(1);

    pub fn new(font: u32) -> Self {
        Self { font }
    }

    /// `time` as minutes and seconds, such as `07:05`, and with the hours in front of them, `1:02:03`, once there are some. A part of
    /// a second is not shown.
    pub fn text(time: Duration) -> String {
        let seconds = time.as_secs();
        let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes:02}:{seconds:02}")
        }
    }

    /// `time` that is left of a lock, rounded up to the second: the last second says `00:01`, and `00:00` is not seen on a game
    /// that is still locked.
    pub fn countdown(time: Duration) -> String {
        Self::text(Duration::from_secs(
            time.as_secs() + u64::from(time.subsec_nanos() > 0),
        ))
    }
}

struct SudokuClockState {
    font: u32,
    /// Whether the task that ticks was started. It runs for as long as the clock is shown, and ends with it.
    ticking: Cell<bool>,
}

impl State<SudokuClock> for SudokuClockState {
    fn create(widget: SudokuClock) -> Self {
        Self {
            font: widget.font,
            ticking: Cell::new(false),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.font = new.font;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        // What changes with a move, and not with the time, is asked for as the board is: the clock is drawn again when it changes.
        let (mistakes, locked) = ctx.select::<Workspace, (u8, bool)>(|space| {
            space
                .sudoku()
                .map_or((0, false), |game| (game.mistakes(), game.is_locked()))
        });

        if !this.ticking.replace(true)
            && let Some(venus) = Venus::current()
        {
            let updater = this.updater();
            venus.clone().spawn(async move {
                loop {
                    // A runtime that has no timers answers with an error at once, and there is no clock to keep then.
                    if venus.sleep(SudokuClock::TICK).await.is_err() {
                        break;
                    }
                    store.update(|space| {
                        space.sudoku_mut();
                    });
                    if updater.try_set_state(|_| {}).is_none() {
                        break;
                    }
                }
            });
        }

        let (played, locked_for) = {
            let space = store.read();
            let game: Option<&Game> = space.sudoku();
            (
                game.map_or(Duration::ZERO, Game::elapsed),
                game.and_then(Game::locked_for),
            )
        };
        let style = |color| fonts::ui().font_size(this.font).color(color);
        if let Some(left) = locked_for.filter(|_| locked) {
            // The whole line says it, in the color of what went wrong, and takes the place of the other: the board does not move.
            return Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .children([Text::new(format!(
                    "Out of mistakes. Continue in {}, or start a new game.",
                    SudokuClock::countdown(left)
                ))
                .text_style(style(theme.warning))
                .boxed()]);
        }
        let count = if mistakes == 0 {
            theme.muted
        } else {
            theme.text
        };
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children([
                Expanded::new()
                    .child(
                        Text::new(format!("Mistakes {mistakes}/{}", Game::MAX_MISTAKES))
                            .text_style(style(count)),
                    )
                    .boxed(),
                Text::new(SudokuClock::text(played))
                    .text_style(style(theme.muted))
                    .boxed(),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_minutes_and_seconds_with_the_hours_once_there_are_some() {
        let text = |seconds: u64| SudokuClock::text(Duration::from_secs(seconds));
        assert_eq!(text(0), "00:00");
        assert_eq!(text(5), "00:05");
        assert_eq!(text(65), "01:05");
        assert_eq!(text(10 * 60), "10:00");
        assert_eq!(text(59 * 60 + 59), "59:59");
        assert_eq!(text(3600), "1:00:00");
        assert_eq!(text(3600 + 2 * 60 + 3), "1:02:03");
        assert_eq!(
            SudokuClock::text(Duration::from_millis(1999)),
            "00:01",
            "a part of a second is not shown"
        );
    }

    #[test]
    fn a_lock_is_counted_down_to_the_second_above_so_that_a_locked_game_never_says_zero() {
        let left = |millis: u64| SudokuClock::countdown(Duration::from_millis(millis));
        assert_eq!(left(Game::LOCK.as_millis() as u64), "10:00");
        assert_eq!(left(599_001), "10:00");
        assert_eq!(left(599_000), "09:59");
        assert_eq!(left(1), "00:01");
        assert_eq!(left(0), "00:00", "a lock that is over is not counted");
    }
}
