//! What a notification that is going on says, with how far it is: `Indexing 47%`, the number gliding with the bar under it instead of
//! changing with each report the server makes.

use super::chase::{self, Chaser};
use aimer::animation::AnimatedBuilder;
use aimer::style::TextStyle;
use aimer::text::Text;
use aimer::{AnyWidget, BuildContext, Key, State, StateView, StatefulWidget, Widget};

/// `message` and, after it, `fraction` as a percentage: `Indexing` and `0.474` are `Indexing 47%`.
pub fn with_percent(message: &str, fraction: f32) -> String {
    let percent = (fraction.clamp(0.0, 1.0) * 100.0).round() as i32;
    if message.is_empty() {
        format!("{percent}%")
    } else {
        format!("{message} {percent}%")
    }
}

/// A message and, when it is known how far what it tells of has got, the percentage after it, which glides to what it is told as the
/// bar of [`super::progress_bar::ProgressBar`] does. It is the plain message when it is not known. Keyed by what it is the text of, so
/// that two of them on screen keep their own number.
#[derive(Clone, StatefulWidget)]
pub struct ProgressText {
    key: Option<Key>,
    message: String,
    fraction: Option<f32>,
    style: TextStyle,
    wrapped: bool,
}

impl ProgressText {
    pub fn new(message: impl Into<String>, fraction: Option<f32>, style: TextStyle) -> Self {
        Self {
            key: None,
            message: message.into(),
            fraction: fraction
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 1.0)),
            style,
            wrapped: false,
        }
    }

    /// Breaks the text over lines where it is longer than the room it has.
    pub fn wrapped(mut self) -> Self {
        self.wrapped = true;
        self
    }

    /// Tells this text from another on screen at the same time.
    pub fn with_key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

struct ProgressTextState {
    message: String,
    fraction: Option<f32>,
    style: TextStyle,
    wrapped: bool,
    /// The number, which glides to the fraction it is told of.
    number: Chaser,
}

impl ProgressTextState {
    /// What is said now: the message, and the number where it is on its way.
    fn said(&self) -> String {
        match self.fraction {
            None => self.message.clone(),
            Some(_) => with_percent(&self.message, self.number.value()),
        }
    }
}

impl State<ProgressText> for ProgressTextState {
    fn create(widget: ProgressText) -> Self {
        Self {
            number: Chaser::new(widget.fraction.unwrap_or(0.0)),
            message: widget.message,
            fraction: widget.fraction,
            style: widget.style,
            wrapped: widget.wrapped,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.message = new.message;
        self.style = new.style;
        self.wrapped = new.wrapped;
        match (self.fraction, new.fraction) {
            (_, None) => {}
            // It was not known and is: it starts at what it is told, and does not glide up from nothing.
            (None, Some(target)) => self.number = Chaser::new(target),
            (Some(_), Some(target)) => self.number.retarget(target),
        }
        self.fraction = new.fraction;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let text = |said: String, style: &TextStyle, wrapped: bool| -> AnyWidget {
            let text = Text::new(said).text_style(style.clone());
            if wrapped {
                text.wrapped().boxed()
            } else {
                text.boxed()
            }
        };
        match this.fraction {
            None => text(this.message.clone(), &this.style, this.wrapped),
            Some(_) => {
                let (from, to) = this.number.span();
                let (message, style, wrapped) =
                    (this.message.clone(), this.style.clone(), this.wrapped);
                AnimatedBuilder::new(this.number.controller(), move |progress| {
                    text(
                        with_percent(&message, chase::glide(from, to, progress)),
                        &style,
                        wrapped,
                    )
                })
                .boxed()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(fraction: Option<f32>) -> ProgressTextState {
        ProgressTextState::create(ProgressText::new(
            "Indexing",
            fraction,
            TextStyle::default(),
        ))
    }

    #[test]
    fn the_percentage_is_the_fraction_rounded_and_kept_between_none_and_all() {
        assert_eq!(with_percent("Indexing", 0.474), "Indexing 47%");
        assert_eq!(with_percent("Indexing", 0.476), "Indexing 48%");
        assert_eq!(with_percent("Indexing", 0.0), "Indexing 0%");
        assert_eq!(with_percent("Indexing", 1.0), "Indexing 100%");
        assert_eq!(with_percent("Indexing", 7.0), "Indexing 100%");
        assert_eq!(with_percent("Indexing", -1.0), "Indexing 0%");
        assert_eq!(with_percent("", 0.5), "50%", "no message, no stray space");
    }

    #[test]
    fn a_message_whose_progress_is_not_known_is_said_as_it_is() {
        assert_eq!(state(None).said(), "Indexing");
    }

    #[test]
    fn a_message_whose_progress_is_known_says_how_far_it_is() {
        assert_eq!(state(Some(0.3)).said(), "Indexing 30%");
    }

    #[test]
    fn the_number_glides_to_a_new_fraction_instead_of_changing_with_it() {
        let mut shown = state(Some(0.2));
        shown.adopt_config_from(state(Some(0.9)));
        assert_eq!(
            shown.said(),
            "Indexing 20%",
            "a glide has not gone yet when it is told"
        );
        shown.number.controller().set_value(0.3);
        let number = |shown: &ProgressTextState| -> i32 {
            shown
                .said()
                .trim_start_matches("Indexing ")
                .trim_end_matches('%')
                .parse()
                .expect("a number")
        };
        let early = number(&shown);
        assert!(early > 20 && early < 90, "{early}");
        shown.number.controller().set_value(1.0);
        assert_eq!(number(&shown), 90, "and it arrives");
    }

    #[test]
    fn a_progress_that_becomes_known_starts_at_what_it_is_and_one_that_is_lost_says_the_message() {
        let mut shown = state(None);
        shown.adopt_config_from(state(Some(0.4)));
        assert_eq!(shown.said(), "Indexing 40%");
        shown.adopt_config_from(state(None));
        assert_eq!(shown.said(), "Indexing");
    }

    #[test]
    fn a_message_that_changes_keeps_the_number_where_it_was() {
        let mut shown = state(Some(0.5));
        let mut next = state(Some(0.5));
        next.message = "Loading".to_owned();
        shown.adopt_config_from(next);
        assert_eq!(shown.said(), "Loading 50%");
    }
}
