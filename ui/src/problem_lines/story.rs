//! A problem that is about several places of the text, such as a borrow, what needs it to last longer, and where the value is
//! freed: which places they are, which of what the server said repeats them, and what is shown of one while it is looked at.

use std::collections::HashSet;
use std::ops::{Range, RangeInclusive};

use aimer::input::input::TextSnapshot;
use refractor_lsp::{Link, Weight};

use super::{Mark, under};

/// What happens at a place, as far as what rustc says of it tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// A borrow that can change the value.
    MutableBorrow,
    /// A borrow that can only read it.
    SharedBorrow,
    /// A borrow that is not said to be either.
    Borrow,
    /// Where the variable is bound: declared, or first given a value.
    Binding,
    /// The value is moved away.
    Move,
    /// The variable is assigned to.
    Assign,
    /// What was borrowed or moved is used afterwards.
    Use,
    /// What says how long a borrow has to last.
    Requirement,
    /// The value goes: freed or dropped.
    End,
    /// None of these, such as what a type is expected for.
    Other,
}

impl PlaceKind {
    /// What happens at the place the error is, by the first line of the error, which says what could not be done there.
    pub fn of_error(message: &str) -> Self {
        let said = Self::words(message);
        if said.starts_with("cannot borrow") {
            // The line may name both ways of borrowing: the first is the one that was tried here.
            return match (said.find("as mutable"), said.find("as immutable")) {
                (Some(mutable), Some(shared)) if shared < mutable => Self::SharedBorrow,
                (Some(_), _) => Self::MutableBorrow,
                (None, Some(_)) => Self::SharedBorrow,
                (None, None) => Self::Borrow,
            };
        }
        let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
        if has(&["cannot assign"]) {
            Self::Assign
        } else if has(&["cannot move"]) {
            Self::Move
        } else if has(&["use of moved", "borrow of moved"]) {
            Self::Use
        } else if has(&["does not live long enough", "borrowed", "borrows"]) {
            Self::Borrow
        } else {
            Self::Other
        }
    }

    /// What happens at a place the error is linked to, by what is said of the place.
    pub fn of_linked(message: &str) -> Self {
        let said = Self::words(message);
        let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
        // In this order: "immutable borrow later used here" is a use, and "immutable borrow" has "mutable borrow" in it.
        if has(&["used here", "after move"]) {
            Self::Use
        } else if has(&["declared here", "first assignment", "move occurs because"]) {
            Self::Binding
        } else if has(&["freed", "dropped"]) {
            Self::End
        } else if has(&["requires", "outlive"]) {
            Self::Requirement
        } else if has(&["assigned", "assignment"]) {
            Self::Assign
        } else if has(&["immutable borrow"]) {
            Self::SharedBorrow
        } else if has(&["mutable borrow"]) {
            Self::MutableBorrow
        } else if has(&["move"]) {
            Self::Move
        } else if has(&["borrow"]) {
            Self::Borrow
        } else {
            Self::Other
        }
    }

    /// The first line of `message` without what is between backticks: names and types, which say nothing of what is done.
    fn words(message: &str) -> String {
        message
            .lines()
            .next()
            .unwrap_or("")
            .split('`')
            .step_by(2)
            .collect()
    }
}

/// One place of a story, in the text the server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The bytes on the first line of what the place is about: a place of many lines is underlined and found there alone.
    pub range: Range<usize>,
    pub kind: PlaceKind,
    /// Whether it is where the server says the problem is, and not a place that is linked to it.
    pub origin: bool,
    /// Whether it is advice or a remark about the problem, which is written but is no stage of what happened.
    pub aside: bool,
    /// The first line of what the server said of it.
    pub message: String,
}

/// A problem with its places, in the order of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Story {
    /// Which of the marks is the problem.
    pub mark: usize,
    pub places: Vec<Place>,
}

impl Story {
    /// The most places of one problem: as many as there are circled digits to number them with.
    pub const MOST_PLACES: usize = 9;
}

/// A place of what is shown, in the text as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownPlace {
    /// The line it starts on, counted from zero.
    pub line: usize,
    pub kind: PlaceKind,
    /// Whether it is where the problem is.
    pub origin: bool,
    /// Whether it is advice or a remark about the problem, and no stage of what happened.
    pub aside: bool,
    pub message: String,
}

/// The problem that is looked at: its places, in the order of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub weight: Weight,
    /// Never empty, and has the place where the problem is unless an edit has taken it away.
    pub places: Vec<ShownPlace>,
}

impl Shown {
    /// The places that are the stages of what happened, in the order of the text: all but the advice.
    pub fn stages(&self) -> impl DoubleEndedIterator<Item = &ShownPlace> {
        self.places.iter().filter(|place| !place.aside)
    }

    /// The lines from the first stage to the last.
    pub fn lines(&self) -> RangeInclusive<usize> {
        let first = self
            .stages()
            .next()
            .map_or(0, |place| place.line);
        first
            ..=self
                .stages()
                .next_back()
                .map_or(first, |place| place.line)
    }

    /// What is written after each line that has a place, in the order of the text. `numbered` puts a circled number before
    /// each stage, which says in what order they are read. A line with several places has them all in one note.
    pub fn labels(&self, numbered: bool) -> Vec<(usize, String)> {
        let mut labels: Vec<(usize, String)> = Vec::with_capacity(self.places.len());
        let mut numbers = '\u{2460}'..;
        for place in &self.places {
            let number = (numbered && !place.aside)
                .then(|| numbers.next())
                .flatten();
            let text = match number {
                Some(number) => format!("{number} {}", place.message),
                None => place.message.clone(),
            };
            match labels.last_mut() {
                Some((line, said)) if *line == place.line => {
                    said.push_str("  \u{b7}  ");
                    said.push_str(&text);
                }
                _ => labels.push((place.line, text)),
            }
        }
        labels
    }
}

/// What rust-analyzer links to a problem that comes of a macro, to say where the macro is: no place of what happened.
const OF_MACRO: [&str; 2] = [
    "Actual error occurred here",
    "Error originated from macro call here",
];

/// What the hint says that links to a problem from the whole of the macro call it comes of, and says the problem again.
const IN_MACRO: &str = "Exact error occurred here";

/// The stories of `marks`, which are of `text`, in the order of their marks, and for each mark whether it is no more than a place of one of them said again,
/// which rust-analyzer does for each place, and is not to be drawn on its own.
pub(super) fn stories_of(marks: &[Mark], text: &TextSnapshot) -> (Vec<Story>, Vec<bool>) {
    let mut stories = Vec::new();
    let mut said: HashSet<(usize, usize, &str)> = HashSet::new();
    for (index, mark) in marks.iter().enumerate() {
        if mark.weight == Weight::Weak || mark.unused {
            continue;
        }
        let mut linked: Vec<(Range<usize>, &Link)> = Vec::new();
        for link in &mark.related {
            if OF_MACRO.contains(&link.message.as_str()) {
                continue;
            }
            let Some(range) = under(&link.range, text) else {
                continue;
            };
            // What is said of the very place the problem is at is not another place of it.
            if range != mark.range && linked.len() + 1 < Story::MOST_PLACES {
                said.insert((range.start, range.end, link.message.as_str()));
                linked.push((range, link));
            }
        }
        if linked.is_empty() {
            continue;
        }
        let mut places = vec![place(&mark.range, &mark.message, true, false, text)];
        places.extend(
            linked
                .into_iter()
                .map(|(range, link)| place(&range, &link.message, false, link.aside, text)),
        );
        places.sort_by_key(|place| (place.range.start, place.range.end));
        stories.push(Story {
            mark: index,
            places,
        });
    }
    let problems: HashSet<&str> = stories
        .iter()
        .map(|story: &Story| marks[story.mark].message.as_str())
        .collect();
    let echoes = marks
        .iter()
        .map(|mark| {
            mark.weight == Weight::Weak
                && (said.contains(&(mark.range.start, mark.range.end, mark.message.as_str()))
                    || problems.contains(mark.message.as_str())
                        && mark
                            .related
                            .iter()
                            .any(|link| link.message == IN_MACRO))
        })
        .collect();
    (stories, echoes)
}

/// The part of `range` that is on the line it starts on, without the line break.
pub(super) fn first_line_of(range: &Range<usize>, text: &TextSnapshot) -> Range<usize> {
    let line = text.line_range(text.byte_to_line(range.start));
    let mut end = range.end.min(line.end);
    while end > range.start && matches!(text.byte_at(end - 1), Some(b'\n' | b'\r')) {
        end -= 1;
    }
    // A range that is only a line break stays as it is: a place has to be somewhere.
    if end > range.start {
        range.start..end
    } else {
        range.clone()
    }
}

fn place(
    range: &Range<usize>,
    message: &str,
    origin: bool,
    aside: bool,
    text: &TextSnapshot,
) -> Place {
    Place {
        range: first_line_of(range, text),
        kind: if origin {
            PlaceKind::of_error(message)
        } else {
            PlaceKind::of_linked(message)
        },
        origin,
        aside,
        message: message
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_owned(),
    }
}

#[cfg(test)]
#[path = "../tests/problem_story.rs"]
mod tests;
