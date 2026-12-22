//! Running a test from the margin: the command line for `cargo test` or nextest, and running it in a terminal.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::ProviderHandle;
use refractor_base::settings::TestRunner;
use refractor_lsp::Runnable;
use refractor_text::document::Document;

use crate::notifications::Level;
use crate::workspace::{Workspace, save_document};

/// The test, or the module of tests, whose button was pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestSpot {
    /// The line of its name, from zero.
    pub line: usize,
    pub module: bool,
    pub name: String,
}

impl TestSpot {
    /// The one of `all` that is this one.
    fn among<'a>(&self, all: &'a [Runnable]) -> Option<&'a Runnable> {
        all.iter()
            .find(|one| one.line == self.line && one.module == self.module)
    }
}

/// A test command, word by word.
struct TestCommand {
    /// What `cargo test` is given before `--`.
    cargo: Vec<String>,
    /// What goes after it, to the test program.
    test: Vec<String>,
}

impl TestCommand {
    const MANIFEST: &str = "Cargo.toml";

    /// What the server said runs a test, for a terminal that is in the folder `root`.
    fn of_runnable(runnable: &Runnable, root: &Path) -> Self {
        let mut cargo = runnable.cargo_args.clone();
        if runnable.workspace_root != root && !cargo.is_empty() {
            let manifest = Self::manifest_argument(&runnable.workspace_root, root);
            cargo.splice(1..1, manifest);
        }
        let mut test = runnable.test_args.clone();
        // A module is filtered by the start of the paths in it, and `tests` is the start of `tests_helpers` too.
        if runnable.module
            && let Some(filter) = test.first_mut()
            && !filter.is_empty()
            && !filter.starts_with('-')
            && !filter.ends_with("::")
        {
            filter.push_str("::");
        }
        test.retain(|word| !word.is_empty());
        Self { cargo, test }
    }

    /// Runs every test that has the name of `spot` in the package of `file`, for when the server cannot say which it is.
    fn by_name(spot: &TestSpot, file: &Path, root: &Path) -> Self {
        let mut cargo = vec!["test".to_owned()];
        if let Some(package) = file
            .ancestors()
            .skip(1)
            .find(|folder| folder.join(Self::MANIFEST).is_file())
        {
            cargo.extend(Self::manifest_argument(package, root));
        }
        let test = if spot.module {
            vec![format!("{}::", spot.name), "--nocapture".to_owned()]
        } else {
            // A test that is ignored is run too: it is the one that was asked for.
            vec![
                spot.name.clone(),
                "--nocapture".to_owned(),
                "--include-ignored".to_owned(),
            ]
        };
        Self { cargo, test }
    }

    /// The words that name the manifest of the folder `folder`, from the folder `root` where it is in it.
    fn manifest_argument(folder: &Path, root: &Path) -> [String; 2] {
        let manifest: PathBuf = folder
            .strip_prefix(root)
            .unwrap_or(folder)
            .join(Self::MANIFEST);
        [
            "--manifest-path".to_owned(),
            manifest.to_string_lossy().into_owned(),
        ]
    }

    /// Has the test built with `features`, each written `package/feature`, unless the command already says which.
    fn ask_features(&mut self, features: &[String]) {
        let said = self.cargo.iter().any(|word| {
            word == "--features" || word == "--all-features" || word.starts_with("--features=")
        });
        if !said && !features.is_empty() {
            self.cargo
                .extend(["--features".to_owned(), features.join(",")]);
        }
    }

    /// The line for a shell.
    fn line(&self, runner: TestRunner) -> String {
        let nextest = runner == TestRunner::Nextest
            && self
                .cargo
                .first()
                .is_some_and(|word| word == "test");
        let mut words: Vec<&str> = vec!["cargo"];
        if nextest {
            words.extend(["nextest", "run"]);
            words.extend(self.cargo.iter().skip(1).map(String::as_str));
        } else {
            words.extend(self.cargo.iter().map(String::as_str));
        }
        // nextest takes the flags of the test program after `--` as `cargo test` does, but not this one.
        let shows_output = |word: &&String| nextest && *word == "--show-output";
        if self.test.iter().any(|word| shows_output(&word)) {
            words.extend(["--success-output", "immediate"]);
        }
        let mut after = self
            .test
            .iter()
            .filter(|word| !shows_output(word))
            .peekable();
        if after.peek().is_some() {
            words.push("--");
            words.extend(after.map(String::as_str));
        }
        let mut line = String::new();
        for word in words {
            if !line.is_empty() {
                line.push(' ');
            }
            Self::write_word(&mut line, word);
        }
        line
    }

    /// Writes `word` as a shell reads it back: between quotes where it has more than what every shell takes as it is.
    fn write_word(line: &mut String, word: &str) {
        let plain = !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-./:,+@".contains(&byte));
        if plain {
            line.push_str(word);
        } else {
            line.push('\'');
            line.push_str(&word.replace('\'', "'\\''"));
            line.push('\'');
        }
    }
}

/// Saves what is unsaved, as the test is built from the disk, and runs the test `spot` of the file `path` in a new terminal
/// with `runner`. The language server says which test it is; where it cannot, every test of that name is run.
///
/// Not to be called inside an update of the workspace.
pub fn run_test(
    store: &ProviderHandle<Workspace>,
    runner: TestRunner,
    path: &Path,
    spot: TestSpot,
) {
    let (unsaved, lsp) = {
        let space = store.read();
        let unsaved: Vec<Rc<Document>> = space
            .documents
            .iter()
            .filter(|document| document.is_dirty())
            .cloned()
            .collect();
        (unsaved, space.lsp())
    };
    for document in &unsaved {
        save_document(store, document);
    }
    // A file that could not be saved has been told of, and what is on disk is not what was asked to be tested.
    if unsaved
        .iter()
        .any(|document| document.is_dirty())
    {
        return;
    }
    let (store, path, asking) = (*store, path.to_path_buf(), path.to_path_buf());
    lsp.test_runnables(&asking, move |said| {
        let (root, index, lsp) = {
            let space = store.read();
            (space.root.clone(), space.feature_index(), space.lsp())
        };
        let found = said.as_deref().and_then(|all| spot.among(all));
        let mut command = match found {
            Some(runnable) => TestCommand::of_runnable(runnable, &root),
            None => TestCommand::by_name(&spot, &path, &root),
        };
        if let Some(package) = index.of_file(&root, &path) {
            let features: Vec<String> = package
                .ticked(&lsp.features())
                .into_iter()
                .map(|name| package.spec(name))
                .collect();
            command.ask_features(&features);
        }
        let line = command.line(runner);
        store.update(|space| {
            if found.is_none() {
                space.notify(
                    Level::Info,
                    format!("rust-analyzer cannot say which test this is yet, so every test named `{}` is run", spot.name),
                );
            }
            space.run_command_in_terminal(&line);
        });
    });
}

#[cfg(test)]
#[path = "tests/test_run.rs"]
mod tests;
