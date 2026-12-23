//! Completion: what the word before the caret could be. The items come from the language server, which is asked
//! when a word is begun, and are filtered here as the word grows; where there is no server, the keywords of the
//! language are what is offered.

mod call;
mod completer;
mod generics;
mod include;
mod keywords;
mod label;
mod lsp_source;
mod menu;
mod package;
mod rank;
pub mod unstable;
mod web_names;
mod web_source;
mod word;

pub use call::Call;
pub use completer::{Completer, Source};
pub use include::IncludeSource;
pub use label::Label;
pub use lsp_source::LspSource;
pub use menu::{CompletionDoc, Menu, MenuCell};
pub use web_names::Pages;
pub(crate) use web_names::script_texts;
pub use web_source::WebSource;
