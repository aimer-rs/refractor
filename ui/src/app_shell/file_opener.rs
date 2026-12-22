use super::link_opener::PlaceLinks;
use aimer::dnd::{DragTargetState, DropZone};
use aimer::events::file_open::{self, FileGuard};
use aimer::events::link::{self, LinkGuard};
use aimer::file_picker::FilePicker;
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, ProviderHandle, State, StateView, StatefulWidget,
    StatelessWidget, Venus, Widget,
};
use refractor_base::settings::Settings;
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::recent_workspaces::RecentWorkspaces;
use refractor_workspace::session::Session;
use refractor_workspace::workspace::{notifier, refresh_status};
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
    /// Keeps the handler of the app's links registered for as long as the app has this screen.
    links: Option<LinkGuard>,
}

impl State<FileOpener> for FileOpenerState {
    fn create(widget: FileOpener) -> Self {
        Self {
            child: widget.child,
            registration: None,
            links: None,
        }
    }

    fn init_state(&mut self) {
        let windows = ProviderHandle::<OpenWorkspaces>::of(BuildContext::current().get());
        let settings = ProviderHandle::<Settings>::of(BuildContext::current().get());
        // The workspace the app was started with, if it was given a folder.
        let store = windows.read().shown();

        self.registration = Some(file_open::register(move |paths: &[PathBuf]| {
            open(&windows, &settings, paths, false, Accept::Sources)
        }));

        self.links = Some(link::register(PlaceLinks::new(windows, settings)));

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
            Session::keep(store);
            // The server of a Cargo project reads it from the start, not from the first file that is opened.
            store.read().lsp().start();
            refresh_status(&store);
        }

        // The store is not changed while the tree is still being built: the file that launched the app
        // is claimed once this frame is done.
        if let Some(venus) = Venus::current() {
            venus.spawn(async move {
                file_open::claim_waiting_files(|paths| {
                    open(&windows, &settings, paths, true, Accept::Sources)
                });
                // The same for the link that launched the app.
                let links = PlaceLinks::new(windows, settings);
                link::claim_waiting_link(|url| links.open(url));
            });
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        DropToOpen::new(this.child.clone())
    }
}

/// Opens the files and folders that are dragged onto the window from another application, unless a part of the window takes them:
/// the file tree copies them into the folder they are dropped on.
#[derive(Clone, StatelessWidget)]
struct DropToOpen {
    child: ChildBuilder,
}

impl DropToOpen {
    fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

impl StatelessWidget for DropToOpen {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let windows = ProviderHandle::<OpenWorkspaces>::of(ctx);
        let settings = ProviderHandle::<Settings>::of(ctx);
        let child = self.child.clone();
        DropZone::new()
            .on_drop(move |paths: Vec<PathBuf>| {
                open(&windows, &settings, &paths, false, Accept::Any);
            })
            .child(move |_zone: DragTargetState| AnyWidget::from(child.clone().boxed()))
    }
}

/// What to do with a folder the app is asked to open.
#[derive(Debug, PartialEq, Eq)]
enum FolderAction {
    /// It is the folder already open: nothing to do.
    Keep,
    /// It becomes the folder of this window.
    Adopt,
    /// It is another folder: it is opened as one more workspace of this window, or shown if it is open.
    Open,
}

/// Decides what a dropped `folder` means for a window showing `current`. The folder that launches the
/// app (`launching`) arrives after the window chose its starting folder, so it takes its place, and is not
/// opened beside it.
fn folder_action(current: &Path, folder: &Path, launching: bool) -> FolderAction {
    if current == folder {
        FolderAction::Keep
    } else if launching {
        FolderAction::Adopt
    } else {
        FolderAction::Open
    }
}

/// Asks for a folder and starts another instance of the editor on it, which is how a folder is opened in a window of
/// its own. Does nothing when the picker is dismissed or there is no runtime.
pub(crate) fn pick_folder_for_new_window() {
    let Some(venus) = Venus::current() else {
        return;
    };
    venus.spawn(async move {
        if let Ok(Some(picked)) = FilePicker::new()
            .title("Open Folder in New Window")
            .folder(true)
            .pick_one()
            .await
            && let Some(folder) = picked.path()
            && !open_new_window(folder)
        {
            aimer::console::warn!("Could not start the editor on {}", folder.display());
        }
    });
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

/// Which files are opened.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Accept {
    /// The kinds of file the app declares it opens, which is what the system offers it: a path that is not one is left for whatever
    /// else may take it.
    Sources,
    /// Any file: what a person drops on the window means to open it, and the workspace says why a file cannot be.
    Any,
}

impl Accept {
    fn takes(self, path: &Path) -> bool {
        match self {
            Self::Sources => is_source(path),
            Self::Any => path.is_file(),
        }
    }
}

/// Opens what `paths` hold: a folder becomes a workspace of the window, or is shown if it is one already. A file that `accept` takes opens in a tab of the shown
/// workspace. Returns whether any was taken. A path that is neither is left for whatever else may take it.
fn open(
    windows: &ProviderHandle<OpenWorkspaces>,
    settings: &ProviderHandle<Settings>,
    paths: &[PathBuf],
    launching: bool,
    accept: Accept,
) -> bool {
    let shown = || windows.read().shown();
    let mut taken = false;
    for path in paths {
        if path.is_dir() {
            let (has_workspace, current) = {
                let store = shown();
                let space = store.read();
                (space.has_workspace, space.root.clone())
            };
            if !has_workspace {
                taken |= OpenWorkspaces::open(windows, &settings.read(), path.clone()).is_some();
            } else {
                match folder_action(&current, path, launching) {
                    FolderAction::Keep => taken = true,
                    FolderAction::Adopt => {
                        OpenWorkspaces::replace_shown(windows, &settings.read(), path.clone());
                        taken = true;
                    }
                    FolderAction::Open => {
                        taken |=
                            OpenWorkspaces::open(windows, &settings.read(), path.clone()).is_some();
                    }
                }
            }
        } else if accept.takes(path) {
            if !shown().read().has_workspace
                && let Some(parent) = path.parent()
            {
                OpenWorkspaces::open(windows, &settings.read(), parent.to_path_buf());
            }
            let store = shown();
            let notify = notifier(&store);
            store.update(|space| taken |= space.open_or_resolve(path, notify).is_ok());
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
    fn another_folder_is_opened_in_the_window_and_takes_the_place_of_the_first_when_it_launches_the_app()
     {
        let here = Path::new("/work/a");
        assert_eq!(folder_action(here, here, false), FolderAction::Keep);
        assert_eq!(folder_action(here, here, true), FolderAction::Keep);
        assert_eq!(
            folder_action(here, Path::new("/work/b"), false),
            FolderAction::Open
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

    /// The app's editor screen in a window, as it is shown, with files that are dragged in from another application dropped on it.
    mod dropping {
        use super::*;
        use crate::screen::editor::EditorScreen;
        use crate::theme::CodeTheme;
        use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
        use aimer::quiver::winit::event::{DeviceId, WindowEvent};
        use aimer::quiver::{HeadlessAimerApp, HeadlessOptions};
        use aimer::style::AnimatedTheme;
        use aimer::time::Duration;
        use aimer::{AimerApp, Provider};
        use refractor_base::scratch::Scratch;
        use refractor_base::settings::Settings;
        use refractor_workspace::workspace::Workspace;
        use std::cell::RefCell;
        use std::rc::Rc;

        #[derive(Clone, StatelessWidget)]
        struct Harness {
            slot: Rc<RefCell<Option<ProviderHandle<Workspace>>>>,
        }

        impl StatelessWidget for Harness {
            fn build(&self, ctx: &BuildContext) -> impl Widget {
                *self.slot.borrow_mut() = Some(ProviderHandle::<Workspace>::of(ctx));
                DropToOpen::new(EditorScreen)
            }
        }

        /// Where rows of the tree are in the window: the folder `alpha`, the folder `beta` and the file `main.rs`, one under another.
        const ALPHA: (f64, f64) = (100.0, 54.0);
        const BETA: (f64, f64) = (100.0, 78.0);
        const MAIN: (f64, f64) = (100.0, 102.0);
        /// The tree under its last row, and the editor beside it.
        const BLANK_TREE: (f64, f64) = (100.0, 300.0);
        const EDITOR: (f64, f64) = (600.0, 300.0);

        struct Window {
            app: HeadlessAimerApp<aimer::modal::ModalHost<AnyWidget>>,
            store: ProviderHandle<Workspace>,
            root: PathBuf,
            /// Where what is dragged in comes from: not in the workspace.
            outside: PathBuf,
            _scratch: Scratch,
        }

        impl Window {
            fn new(name: &str) -> Self {
                let scratch = Scratch::new(name);
                let root = scratch.0.join("project");
                std::fs::create_dir_all(root.join("alpha")).unwrap();
                std::fs::create_dir_all(root.join("beta")).unwrap();
                std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
                let outside = scratch.0.join("downloads");
                std::fs::create_dir_all(&outside).unwrap();
                let windows = OpenWorkspaces::new(Workspace::new(root.clone()));
                let shown = windows.shown_store();
                let slot = Rc::new(RefCell::new(None));
                let harness = Harness {
                    slot: Rc::clone(&slot),
                };
                let widget: AnyWidget = AnimatedTheme::new()
                    .data(CodeTheme::dark())
                    .duration(Duration::ZERO)
                    .child(
                        Provider::new()
                            .create(Settings::default)
                            .store(shown)
                            .create(move || windows)
                            .child(harness),
                    )
                    .boxed();
                let mut app = AimerApp::start_headless_with(
                    widget,
                    HeadlessOptions {
                        size: PhysicalSize::new(1000, 600),
                        scale_factor: 1.0,
                    },
                );
                app.pump_frames(3);
                let store = (*slot.borrow()).expect("the workspace was provided");
                Self {
                    app,
                    store,
                    root,
                    outside,
                    _scratch: scratch,
                }
            }

            fn file(&self, name: &str, content: &[u8]) -> PathBuf {
                let path = self.outside.join(name);
                std::fs::write(&path, content).unwrap();
                path
            }

            /// Drags `files` over the window to `at` and drops them there, as the platform reports it: a hover and a drop for each.
            fn drop_at(&mut self, at: (f64, f64), files: &[PathBuf]) {
                self.app
                    .send_window_event(WindowEvent::CursorMoved {
                        device_id: DeviceId::dummy(),
                        position: PhysicalPosition::new(at.0, at.1),
                    });
                for file in files {
                    self.app
                        .send_window_event(WindowEvent::HoveredFile(file.clone()));
                }
                self.app.pump_frames(2);
                for file in files {
                    self.app
                        .send_window_event(WindowEvent::DroppedFile(file.clone()));
                }
                self.app.pump_frames(4);
            }

            fn tabs(&self) -> Vec<PathBuf> {
                self.store
                    .read()
                    .documents
                    .iter()
                    .map(|document| document.path.clone())
                    .collect()
            }

            /// Presses and releases the primary button at `at`, as a click.
            fn click(&mut self, at: (f64, f64)) {
                use aimer::quiver::winit::event::{ElementState, MouseButton};
                self.app
                    .send_window_event(WindowEvent::CursorMoved {
                        device_id: DeviceId::dummy(),
                        position: PhysicalPosition::new(at.0, at.1),
                    });
                self.app.pump_frames(2);
                for state in [ElementState::Pressed, ElementState::Released] {
                    self.app
                        .send_window_event(WindowEvent::MouseInput {
                            device_id: DeviceId::dummy(),
                            state,
                            button: MouseButton::Left,
                        });
                }
                self.app.pump_frames(3);
            }

            fn said(&self) -> Vec<String> {
                self.store
                    .read()
                    .notifications
                    .items()
                    .iter()
                    .map(|n| n.message.clone())
                    .collect()
            }
        }

        #[test]
        fn a_click_on_a_file_of_the_tree_opens_it_and_one_on_a_folder_opens_the_folder() {
            let mut window = Window::new("click-tree");
            std::fs::write(window.root.join("alpha/inner.rs"), "fn inner() {}\n").unwrap();
            window.store.update(|space| space.refresh());
            window.app.pump_frames(2);
            window.click(MAIN);
            assert_eq!(
                window.tabs(),
                vec![window.root.join("main.rs")],
                "the file opens"
            );
            window.click(ALPHA);
            assert!(
                window
                    .store
                    .read()
                    .rows()
                    .iter()
                    .any(|row| row.path == window.root.join("alpha/inner.rs")),
                "the folder is opened and shows what is in it"
            );
        }

        #[test]
        fn a_click_on_the_blank_space_of_the_tree_still_clears_the_selection() {
            let mut window = Window::new("click-blank");
            window.click(BETA);
            assert!(
                !window.store.read().selected_entries.is_empty(),
                "a click selects the row"
            );
            window.click(BLANK_TREE);
            assert!(
                window.store.read().selected_entries.is_empty(),
                "and one on the blank space clears it"
            );
        }

        #[test]
        fn files_dropped_on_a_folder_of_the_tree_are_copied_into_it_and_not_opened() {
            let mut window = Window::new("drop-folder");
            let (a, b) = (window.file("a.txt", b"a"), window.file("b.txt", b"b"));
            window.drop_at(ALPHA, &[a.clone(), b.clone()]);
            assert_eq!(
                std::fs::read(window.root.join("alpha/a.txt")).unwrap(),
                b"a"
            );
            assert_eq!(
                std::fs::read(window.root.join("alpha/b.txt")).unwrap(),
                b"b"
            );
            assert!(
                a.is_file() && b.is_file(),
                "the originals stay where they were"
            );
            assert!(window.tabs().is_empty(), "copying is not opening");
            assert!(!window.root.join("a.txt").exists());
        }

        #[test]
        fn a_file_dropped_on_another_folder_goes_to_that_one() {
            let mut window = Window::new("drop-other-folder");
            let file = window.file("c.txt", b"c");
            window.drop_at(BETA, &[file]);
            assert!(window.root.join("beta/c.txt").is_file());
            assert!(!window.root.join("alpha/c.txt").exists());
        }

        #[test]
        fn a_file_dropped_on_a_file_of_the_tree_is_copied_into_the_folder_that_file_is_in() {
            let mut window = Window::new("drop-file-row");
            let file = window.file("d.txt", b"d");
            window.drop_at(MAIN, &[file]);
            assert!(window.root.join("d.txt").is_file());
        }

        #[test]
        fn a_file_dropped_on_the_blank_space_of_the_tree_is_copied_into_the_workspace_folder() {
            let mut window = Window::new("drop-blank");
            let file = window.file("e.txt", b"e");
            window.drop_at(BLANK_TREE, &[file]);
            assert!(window.root.join("e.txt").is_file());
            assert!(window.tabs().is_empty());
        }

        #[test]
        fn what_is_copied_is_told_and_a_name_that_is_taken_is_not_overwritten() {
            let mut window = Window::new("drop-told");
            std::fs::write(window.root.join("alpha/a.txt"), "mine").unwrap();
            let file = window.file("a.txt", b"theirs");
            window.drop_at(ALPHA, &[file]);
            assert_eq!(
                std::fs::read_to_string(window.root.join("alpha/a.txt")).unwrap(),
                "mine"
            );
            assert_eq!(
                std::fs::read_to_string(window.root.join("alpha/a copy.txt")).unwrap(),
                "theirs"
            );
            assert!(
                window
                    .said()
                    .iter()
                    .any(|m| m.contains("Copied")),
                "{:?}",
                window.said()
            );
        }

        #[test]
        fn a_folder_dropped_on_the_tree_is_copied_with_what_is_in_it() {
            let mut window = Window::new("drop-folder-tree");
            let folder = window.outside.join("assets");
            std::fs::create_dir_all(folder.join("deep")).unwrap();
            std::fs::write(folder.join("deep/x.txt"), "x").unwrap();
            window.drop_at(BETA, &[folder]);
            assert_eq!(
                std::fs::read_to_string(window.root.join("beta/assets/deep/x.txt")).unwrap(),
                "x"
            );
        }

        #[test]
        fn files_dropped_on_the_editor_are_opened_where_they_are_and_not_copied() {
            let mut window = Window::new("drop-editor");
            let (text, picture) = (
                window.file("notes.txt", b"hello"),
                window.file("logo.png", &[0x89, b'P', b'N', b'G', 1, 2]),
            );
            window.drop_at(EDITOR, &[text.clone(), picture.clone()]);
            let tabs = window.tabs();
            assert!(tabs.contains(&text) && tabs.contains(&picture), "{tabs:?}");
            assert!(
                window
                    .store
                    .read()
                    .documents
                    .iter()
                    .any(|d| d.path == picture && d.is_image())
            );
            assert!(
                !window.root.join("notes.txt").exists(),
                "opening is not copying"
            );
        }

        #[test]
        fn a_file_that_cannot_be_opened_is_told_and_is_not_copied_either() {
            let mut window = Window::new("drop-binary");
            let binary = window.file("blob.bin", &[0xff, 0xfe, 0x00]);
            window.drop_at(EDITOR, &[binary]);
            assert!(window.tabs().is_empty());
            assert!(
                window
                    .said()
                    .iter()
                    .any(|m| m.contains("blob.bin")),
                "{:?}",
                window.said()
            );
            assert!(!window.root.join("blob.bin").exists());
        }

        #[test]
        fn a_drop_that_names_a_file_that_is_not_there_does_nothing() {
            let mut window = Window::new("drop-gone");
            let gone = window.outside.join("gone.txt");
            window.drop_at(EDITOR, &[gone]);
            assert!(window.tabs().is_empty());
        }
    }

    #[test]
    fn what_a_drop_opens_is_any_file_and_what_the_system_offers_is_a_source_file() {
        let scratch = refractor_base::scratch::Scratch::new("accept");
        let (text, image) = (scratch.file("a.txt", "x"), scratch.file("a.png", "x"));
        assert!(Accept::Sources.takes(Path::new("/a/main.rs")));
        assert!(!Accept::Sources.takes(&image));
        assert!(Accept::Any.takes(&text) && Accept::Any.takes(&image));
        assert!(
            !Accept::Any.takes(scratch.0.as_path()),
            "a folder is not a file"
        );
        assert!(!Accept::Any.takes(&scratch.0.join("missing.txt")));
    }
}
