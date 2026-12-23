//! What the language server last said of a document. It is kept with the document, so that a pane that is made again,
//! because another tab or another workspace was shown, draws it at once and does not wait to be told it anew.

use std::cell::RefCell;
use std::rc::Rc;

use refractor_lsp::SemanticTokens;

use crate::{color_squares, hints, problem_lines, usages};

/// The last answer of one kind, shared by the document and the pane that asks for it.
pub(crate) type Kept<T> = Rc<RefCell<Option<T>>>;

/// The last answers for one document, and the colors that were last found in it. Only the answers are kept: what asks and what listens is made with each pane.
#[derive(Default)]
pub(crate) struct PaneAnswers {
    pub hints: Kept<hints::Loaded>,
    pub colors: Kept<color_squares::Found>,
    pub semantic: Kept<SemanticTokens>,
    pub problems: Kept<problem_lines::Loaded>,
    pub usages: Kept<Rc<usages::Loaded>>,
}
