//! Asking the server what a macro expands to, which is a question of rust-analyzer's own.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde_json::Value;

use super::client::Lsp;
use super::protocol;

/// What came of asking what a macro expands to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expanded {
    /// The code it expands to, with all the macros in it expanded too.
    Code(String),
    /// The server has nothing to expand there: it is no macro, or one that it does not expand, such as a standard derive.
    Nothing,
    /// The server could not be asked, or could not say: it is not running for the file, or is not ready.
    Unavailable,
}

impl Lsp {
    /// Asks the server what the macro whose name is at the byte `at` of the open file `path` expands to. It has to be the
    /// name: of a macro that is called, of an attribute, or of one trait of a derive. `done` is not called from inside
    /// this unless it is with [`Expanded::Unavailable`].
    pub fn expand_macro(&self, path: &Path, at: usize, done: impl FnOnce(Expanded) + 'static) {
        let Some(text) = self.snapshot(path) else {
            done(Expanded::Unavailable);
            return;
        };
        // The parameters are those of every question about a place.
        let params = protocol::definition_params(path, self.position_of_for(path, &text, at));
        self.ask_for(path, Self::EXPAND_MACRO, params, move |reply| {
            done(Expanded::of(reply.as_ref()));
        });
    }

    /// Asks about each macro whose name is at one of `asks`, as [`expand_macro`](Self::expand_macro) does, and calls
    /// `done` once, when all are answered: with the expansions of those that have one, in the order of `asks`. It is
    /// [`Expanded::Nothing`] where none has, and [`Expanded::Unavailable`] where the server could not say of one, so
    /// that a part is never taken for the whole.
    pub fn expand_macros(
        &self,
        path: &Path,
        asks: &[usize],
        done: impl FnOnce(Result<Vec<String>, Expanded>) + 'static,
    ) {
        if asks.is_empty() {
            done(Err(Expanded::Nothing));
            return;
        }
        // What is said of each so far, how many are waited for, and what is told of all.
        let gathered = Rc::new(RefCell::new((
            vec![Expanded::Unavailable; asks.len()],
            asks.len(),
            Some(done),
        )));
        for (index, &at) in asks.iter().enumerate() {
            let gathered = Rc::clone(&gathered);
            self.expand_macro(path, at, move |said| {
                let mut gathered = gathered.borrow_mut();
                gathered.0[index] = said;
                gathered.1 -= 1;
                if gathered.1 > 0 {
                    return;
                }
                let (answers, done) = (std::mem::take(&mut gathered.0), gathered.2.take());
                drop(gathered);
                if let Some(done) = done {
                    done(Self::all_of(answers));
                }
            });
        }
    }

    fn all_of(answers: Vec<Expanded>) -> Result<Vec<String>, Expanded> {
        if answers.contains(&Expanded::Unavailable) {
            return Err(Expanded::Unavailable);
        }
        let code: Vec<String> = answers
            .into_iter()
            .filter_map(|said| match said {
                Expanded::Code(code) => Some(code),
                _ => None,
            })
            .collect();
        if code.is_empty() {
            Err(Expanded::Nothing)
        } else {
            Ok(code)
        }
    }

    /// The method that asks for the expansion.
    const EXPAND_MACRO: &str = "rust-analyzer/expandMacro";
}

impl Expanded {
    /// What the server's answer says, none where there was none.
    fn of(reply: Option<&Value>) -> Self {
        match reply {
            None => Self::Unavailable,
            Some(reply) => match reply.get("expansion").and_then(Value::as_str) {
                Some(code) if !code.trim().is_empty() => Self::Code(code.to_owned()),
                _ => Self::Nothing,
            },
        }
    }
}

#[cfg(test)]
#[path = "tests/expand.rs"]
mod tests;
