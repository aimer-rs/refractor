//! Asking the server which commands run the tests of a file, which is a question of rust-analyzer's own. It knows the
//! path of each test through the modules, which the path of the file does not say where `#[path]` moves a module.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::client::Lsp;
use super::protocol;

/// How one test, or the tests of one module, are run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    /// The line of the name of the test or the module, from zero.
    pub line: usize,
    /// Whether it is the tests of a module, and not one test.
    pub module: bool,
    /// The folder of the Cargo workspace the command is for.
    pub workspace_root: PathBuf,
    /// What `cargo` is given, the subcommand first: `test --package a --lib`.
    pub cargo_args: Vec<String>,
    /// What goes after `--`, to the test program.
    pub test_args: Vec<String>,
}

impl Lsp {
    /// The method that asks for what can be run.
    const RUNNABLES: &str = "experimental/runnables";

    /// Asks the server for the tests and modules of tests named in the open file `path`. `done` is given `None` where the
    /// server could not be asked, or could not say: not one that is still starting, or one other than rust-analyzer.
    pub fn test_runnables(&self, path: &Path, done: impl FnOnce(Option<Vec<Runnable>>) + 'static) {
        if self.snapshot(path).is_none() {
            done(None);
            return;
        }
        let params = json!({"textDocument": {"uri": protocol::uri_of(path)}});
        let asked = path.to_path_buf();
        self.ask_for(path, Self::RUNNABLES, params, move |reply| {
            done(
                reply
                    .as_ref()
                    .and_then(Value::as_array)
                    .map(|all| {
                        all.iter()
                            .filter_map(|one| Runnable::of(one, &asked))
                            .collect()
                    }),
            );
        });
    }
}

impl Runnable {
    /// The one `said` is, if it runs a test, or the tests of a module, whose name is written in the file `path`.
    fn of(said: &Value, path: &Path) -> Option<Self> {
        let label = said.get("label")?.as_str()?;
        let module = label.starts_with("test-mod ");
        if !module && !label.starts_with("test ") {
            return None;
        }
        let location = said.get("location")?;
        if protocol::path_of(location.get("targetUri")?.as_str()?)? != path {
            return None;
        }
        let name = location.get("targetSelectionRange")?;
        let line_of = |end: &str| name.get(end)?.get("line")?.as_u64();
        let line = line_of("start")?;
        // The module that the file is has no name in it: what is said to be its name is the whole file.
        if line_of("end")? != line {
            return None;
        }
        let args = said.get("args")?;
        let words = |key: &str| -> Option<Vec<String>> {
            args.get(key)?
                .as_array()?
                .iter()
                .map(|word| word.as_str().map(str::to_owned))
                .collect()
        };
        Some(Self {
            line: usize::try_from(line).ok()?,
            module,
            workspace_root: PathBuf::from(args.get("workspaceRoot")?.as_str()?),
            cargo_args: words("cargoArgs")?,
            test_args: words("executableArgs")?,
        })
    }
}

#[cfg(test)]
#[path = "tests/runnables.rs"]
mod tests;
