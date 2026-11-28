use refractor_workspace::recent_workspaces::RecentWorkspaces;
use refractor_workspace::session::Session;
use refractor_workspace::workspace::{Workspace, notifier, open_workspace, refresh_status};
use aimer::events::file_open::{self, FileGuard};
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, ProviderHandle, State, StateView, StatefulWidget, Venus,
    Widget,
};
use std::path::{Path, PathBuf};

/// What a file may be called to be opened in the editor.
const SOURCE_EXTENSIONS: [&str; 5] = ["rs", "toml", "md", "markdown", "txt"];

/// Opens the files the app is asked to open: one dropped on the app's icon, chosen in "Open With", or
/// double-clicked. The kinds of file the system offers the app are declared under `[[documents]]` in
/// `Aimer.toml`.
///
/// It draws only its child. The file that *launched* the app arrived before there was a tree to take
/// it, so it is claimed here as the first screen is built.
#[derive(Clone, StatefulWidget)]
pub struct FileOpener {
    child: ChildBuilder,
}

impl FileOpener {
    pub fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

struct FileOpenerState {
    child: ChildBuilder,
    /// Keeps the handler registered for as long as the app has this screen.
    registration: Option<FileGuard>,
}

impl State<FileOpener> for FileOpenerState {
    fn create(widget: FileOpener) -> Self {
        Self {
            child: widget.child,
            registration: None,
        }
    }

    fn init_state(&mut self) {
        let store = ProviderHandle::<Workspace>::of(BuildContext::current().get());

        let handler_store = store.clone();
        self.registration = Some(file_open::register(move |paths: &[PathBuf]| {
            open(&handler_store, paths, false)
        }));

        // Only restore session and watch git/session when a workspace is already open on launch;
        // otherwise the Workspaces welcome screen waits for the user to pick or open a folder.
        if store.read().has_workspace {
            let root = store.read().root.clone();
            RecentWorkspaces::record_and_save(&root);
            if !Session::restore_from_disk(&store) {
                let notify = notifier(&store);
                store.update(|space| {
                    let main = space.root.join("src").join("main.rs");
                    if space.documents.is_empty() && main.is_file() {
                        let _ = space.open(&main, notify);
                    }
                });
            }
            Session::keep(store.clone());
            refresh_status(&store);
        }

        // The store is not changed while the tree is still being built: the file that launched the app
        // is claimed once this frame is done.
        if let Some(venus) = Venus::current() {
            venus.spawn(async move {
                file_open::claim_waiting_files(|paths| open(&store, paths, true));
            });
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        AnyWidget::from(this.child.clone().boxed())
    }
}

/// What to do with a folder the app is asked to open.
#[derive(Debug, PartialEq, Eq)]
enum FolderAction {
    /// It is the folder already open: nothing to do.
    Keep,
    /// It becomes the folder of this window.
    Adopt,
    /// It is another folder: it gets a window of its own.
    NewWindow,
}

/// Decides what a dropped `folder` means for a window showing `current`. The folder that launches the
/// app (`launching`) arrives after the window chose its starting folder, so it is adopted, not given a
/// second window.
fn folder_action(current: &Path, folder: &Path, launching: bool) -> FolderAction {
    if current == folder {
        FolderAction::Keep
    } else if launching {
        FolderAction::Adopt
    } else {
        FolderAction::NewWindow
    }
}

/// Starts another instance of the app on `folder`; `Workspace::initial` reads it as its first argument.
fn open_new_window(folder: &Path) -> bool {
    std::env::current_exe()
        .and_then(|exe| {
            std::process::Command::new(exe)
                .arg(folder)
                .spawn()
        })
        .is_ok()
}

/// Opens what `paths` hold: a folder becomes the folder of the tree, or of a new window when another
/// folder is already open, and a file that is a source file opens in a tab. Returns whether any was
/// taken. A path that is neither is left for whatever else may take it.
fn open(store: &ProviderHandle<Workspace>, paths: &[PathBuf], launching: bool) -> bool {
    let mut taken = false;
    for path in paths {
        if path.is_dir() {
            let (has_workspace, current) = {
                let space = store.read();
                (space.has_workspace, space.root.clone())
            };
            if !has_workspace {
                open_workspace(store, path.clone());
                taken = true;
            } else {
                match folder_action(&current, path, launching) {
                    FolderAction::Keep => taken = true,
                    FolderAction::Adopt => {
                        open_workspace(store, path.clone());
                        taken = true;
                    }
                    FolderAction::NewWindow => taken |= open_new_window(path),
                }
            }
        } else if is_source(path) {
            if !store.read().has_workspace
                && let Some(parent) = path.parent()
            {
                open_workspace(store, parent.to_path_buf());
            }
            let notify = notifier(store);
            store.update(|space| taken |= space.open(path, notify).is_ok());
        }
    }
    taken
}

fn is_source(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            SOURCE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_folder_gets_a_window_unless_it_launches_the_app() {
        let here = Path::new("/work/a");
        assert_eq!(folder_action(here, here, false), FolderAction::Keep);
        assert_eq!(folder_action(here, here, true), FolderAction::Keep);
        assert_eq!(
            folder_action(here, Path::new("/work/b"), false),
            FolderAction::NewWindow
        );
        assert_eq!(
            folder_action(here, Path::new("/work/b"), true),
            FolderAction::Adopt
        );
    }

    #[test]
    fn source_files_are_what_the_app_offers_to_open() {
        assert!(is_source(Path::new("/a/main.rs")));
        assert!(is_source(Path::new("/a/Cargo.TOML")));
        assert!(is_source(Path::new("c.txt")));
        assert!(!is_source(Path::new("/a/picture.png")));
        assert!(!is_source(Path::new("/a/rs")));
    }
}
