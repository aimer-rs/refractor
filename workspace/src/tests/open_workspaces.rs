use std::rc::Rc;

use refractor_base::scratch::Scratch;

use crate::workspace::Workspace;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

/// Two folders, each with a file, and a workspace on each with the file open and a terminal tab.
fn two_workspaces() -> (Scratch, Workspace, Workspace) {
    let scratch = Scratch::new("two-workspaces");
    let open = |name: &str| {
        let folder = scratch.0.join(name);
        std::fs::create_dir_all(&folder).expect("a folder in the scratch folder");
        let file = folder.join("a.txt");
        std::fs::write(&file, "text\n").expect("a file in the scratch folder");
        let mut space = Workspace::new(folder);
        space
            .open(&file, notify())
            .expect("a text file opens");
        space.new_terminal();
        space
    };
    let (first, second) = (open("first"), open("second"));
    (scratch, first, second)
}

#[test]
fn the_documents_and_terminals_of_two_workspaces_never_share_an_id() {
    // Widgets are kept by these ids, so a shared one would show one workspace the state of another.
    let (_scratch, first, second) = two_workspaces();
    assert_ne!(first.documents[0].id, second.documents[0].id);
    assert_ne!(first.active_terminal_id(), second.active_terminal_id());
    first
        .terminals()
        .iter()
        .for_each(|tab| tab.session.hang_up());
    second
        .terminals()
        .iter()
        .for_each(|tab| tab.session.hang_up());
}

use std::path::{Path, PathBuf};

use aimer::{ProviderHandle, ProviderStore};
use refractor_base::settings::{AutoSave, Settings};

use crate::notifications::Level;
use crate::open_workspaces::{Closed, OpenWorkspaces};

/// A window with the workspaces of the folders `names` open, each with `a.txt` in a tab, the last one shown.
struct Window {
    scratch: Scratch,
    registry: ProviderStore<OpenWorkspaces>,
}

impl Window {
    fn new(test: &str, names: &[&str]) -> Self {
        let scratch = Scratch::new(test);
        let registry = ProviderStore::new(OpenWorkspaces::new(Workspace::empty()));
        let window = Self { scratch, registry };
        for name in names {
            window.open(name);
        }
        window
    }

    /// Opens the folder `name` as the running app does, but without reading or writing anything of the user's.
    fn open(&self, name: &str) {
        let folder = self.folder(name);
        std::fs::create_dir_all(&folder).expect("a folder in the scratch folder");
        let file = folder.join("a.txt");
        std::fs::write(&file, "text\n").expect("a file in the scratch folder");
        let mut space = Workspace::new(folder.clone());
        space
            .open(&file, notify())
            .expect("a text file opens");
        OpenWorkspaces::adopt(&self.handle(), folder, ProviderStore::new(space));
    }

    fn handle(&self) -> ProviderHandle<OpenWorkspaces> {
        self.registry.handle()
    }

    fn folder(&self, name: &str) -> PathBuf {
        // As the folders are kept: without the link that `/tmp` is on a Mac.
        std::fs::canonicalize(&self.scratch.0)
            .expect("the scratch folder is there")
            .join(name)
    }

    fn shown(&self) -> ProviderHandle<Workspace> {
        self.registry.read().shown()
    }

    fn shown_name(&self) -> Option<String> {
        self.registry.read().shown_root().map(|root| {
            root.file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned()
        })
    }

    fn others(&self) -> Vec<String> {
        self.registry
            .read()
            .others()
            .iter()
            .map(|root| {
                root.file_name()
                    .expect("a name")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    fn type_in_shown(&self, text: &str) {
        self.shown().read().documents[0]
            .controller
            .set_text(text);
    }

    fn text_of_shown(&self) -> String {
        self.shown().read().documents[0]
            .controller
            .value()
            .text()
            .into_owned()
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.folder(name).join("a.txt")).expect("the file is there")
    }
}

#[test]
fn the_welcome_screen_is_shown_until_a_folder_is_and_a_folder_given_at_the_start_is_shown() {
    let window = Window::new("welcome", &[]);
    assert_eq!(window.shown_name(), None);
    assert!(!window.shown().read().has_workspace);
    assert_eq!(window.registry.read().other_count(), 0);

    let scratch = Scratch::new("at-the-start");
    let open = OpenWorkspaces::new(Workspace::new(scratch.0.clone()));
    assert_eq!(open.shown_root(), Some(scratch.0.as_path()));
    assert_eq!(open.other_count(), 0);
}

#[test]
fn opening_another_keeps_the_first_with_its_unsaved_text_and_its_terminals() {
    let window = Window::new("keeps", &["first"]);
    let first = window.shown();
    window.type_in_shown("unsaved");
    first.update(|space| space.new_terminal());
    let terminal = first.read().active_terminal_id();

    window.open("second");

    assert_eq!(window.shown_name().as_deref(), Some("second"));
    assert_eq!(window.others(), ["first"]);
    assert_eq!(window.registry.read().other_count(), 1);
    assert_eq!(window.text_of_shown(), "text\n");

    assert!(OpenWorkspaces::switch_to(
        &window.handle(),
        &window.folder("first")
    ));
    assert_eq!(window.text_of_shown(), "unsaved");
    assert_eq!(window.shown().read().active_terminal_id(), terminal);
    assert_eq!(
        window.file("first"),
        "text\n",
        "nothing was saved: that is not asked for"
    );
    assert_eq!(window.others(), ["second"]);
    first
        .read()
        .terminals()
        .iter()
        .for_each(|tab| tab.session.hang_up());
}

#[test]
fn a_folder_that_is_open_is_switched_to_and_not_opened_again() {
    let window = Window::new("again", &["first", "second"]);
    let first_again = OpenWorkspaces::open(
        &window.handle(),
        &Settings::default(),
        window.folder("first"),
    )
    .expect("an open folder");
    assert_eq!(window.shown_name().as_deref(), Some("first"));
    assert_eq!(
        first_again.read().documents.len(),
        1,
        "it is the workspace that was open"
    );
    assert_eq!(window.registry.read().other_count(), 1);
}

#[test]
fn what_is_not_a_folder_is_not_opened_and_what_is_not_open_is_not_switched_to() {
    let window = Window::new("not-a-folder", &["first"]);
    let settings = Settings::default();
    for path in [
        window.folder("first").join("a.txt"),
        window.folder("nothing"),
    ] {
        assert!(OpenWorkspaces::open(&window.handle(), &settings, path).is_none());
    }
    assert!(!OpenWorkspaces::switch_to(
        &window.handle(),
        Path::new("/nothing")
    ));
    assert_eq!(window.shown_name().as_deref(), Some("first"));
    assert_eq!(window.registry.read().other_count(), 0);
}

#[test]
fn leaving_a_workspace_saves_its_file_when_files_are_saved_on_focus_lost() {
    let window = Window::new("focus-lost", &["first", "second"]);
    OpenWorkspaces::switch_to(&window.handle(), &window.folder("first"));
    let first = window.shown();
    let (auto_save, shown) = {
        let space = first.read();
        (space.auto_save(), space.active)
    };
    auto_save.configure(AutoSave::FocusLost, aimer::time::Duration::from_secs(1));
    auto_save.set_saver(Rc::new(|document| {
        document.save().expect("the file is written")
    }));
    auto_save.switched(shown, first.read().documents.clone());
    window.type_in_shown("changed\n");

    OpenWorkspaces::switch_to(&window.handle(), &window.folder("second"));

    assert_eq!(window.file("first"), "changed\n");
}

#[test]
fn closing_ends_the_workspace_and_shows_the_one_that_was_shown_last() {
    let window = Window::new("close", &["a", "b", "c"]);
    OpenWorkspaces::switch_to(&window.handle(), &window.folder("a"));
    let closed = window.shown();
    closed.update(|space| space.new_terminal());
    let session = closed
        .read()
        .terminals()
        .iter()
        .next()
        .map(|tab| std::sync::Arc::clone(&tab.session));
    let session = session.expect("a terminal tab");

    assert_eq!(
        OpenWorkspaces::close_shown(&window.handle()),
        Closed::Closed
    );

    assert_eq!(window.shown_name().as_deref(), Some("c"));
    assert_eq!(window.others(), ["b"]);
    assert!(
        !OpenWorkspaces::switch_to(&window.handle(), &window.folder("a")),
        "it is not open any more"
    );
    // What still holds its handle finds an empty workspace and not one that is gone.
    assert!(!closed.read().has_workspace);
    assert!(closed.read().documents.is_empty());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while session.is_running() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!session.is_running(), "its shell was told to end");
}

#[test]
fn closing_the_only_workspace_shows_the_welcome_screen_and_nothing_stays_open() {
    let window = Window::new("close-only", &["only"]);

    assert_eq!(
        OpenWorkspaces::close_shown(&window.handle()),
        Closed::Closed
    );

    assert_eq!(window.shown_name(), None);
    assert!(!window.shown().read().has_workspace);
    assert!(window.others().is_empty());
    assert_eq!(window.registry.read().other_count(), 0);
    assert_eq!(
        OpenWorkspaces::close_shown(&window.handle()),
        Closed::Nothing,
        "the welcome screen is not closed"
    );
}

#[test]
fn a_folder_can_be_opened_again_after_it_was_closed() {
    let window = Window::new("close-reopen", &["a", "b"]);
    window.type_in_shown("unsaved");
    OpenWorkspaces::close_shown(&window.handle());
    OpenWorkspaces::close_shown(&window.handle());

    window.open("b");

    assert_eq!(window.shown_name().as_deref(), Some("b"));
    assert_eq!(window.text_of_shown(), "text\n", "it is read anew");
}

#[test]
fn a_workspace_with_unsaved_text_is_closed_only_when_it_is_asked_twice() {
    let window = Window::new("close-unsaved", &["a", "b"]);
    window.type_in_shown("unsaved");
    let asked = window.shown();

    assert_eq!(OpenWorkspaces::close_shown(&window.handle()), Closed::Asked);
    assert_eq!(window.shown_name().as_deref(), Some("b"));
    assert_eq!(window.text_of_shown(), "unsaved");
    let said = asked
        .read()
        .notifications
        .items()
        .last()
        .cloned()
        .expect("a warning");
    assert_eq!(said.level, Level::Warning);
    assert_eq!(
        said.message,
        "b has 1 unsaved file. Close again to discard."
    );

    // Leaving it and coming back is not asking twice in a row.
    OpenWorkspaces::switch_to(&window.handle(), &window.folder("a"));
    OpenWorkspaces::switch_to(&window.handle(), &window.folder("b"));
    assert_eq!(OpenWorkspaces::close_shown(&window.handle()), Closed::Asked);

    assert_eq!(
        OpenWorkspaces::close_shown(&window.handle()),
        Closed::Closed
    );
    assert_eq!(window.shown_name().as_deref(), Some("a"));
    assert_eq!(
        window.file("b"),
        "text\n",
        "what was not saved was let go, as was said"
    );
}

#[test]
fn the_only_workspace_with_unsaved_text_asks_before_it_is_closed() {
    let window = Window::new("close-only-unsaved", &["only"]);
    window.type_in_shown("unsaved");
    assert_eq!(OpenWorkspaces::close_shown(&window.handle()), Closed::Asked);
    assert_eq!(window.shown_name().as_deref(), Some("only"));
    assert_eq!(
        OpenWorkspaces::close_shown(&window.handle()),
        Closed::Closed
    );
    assert_eq!(window.shown_name(), None);
}

/// A toast shows two lines of about forty letters: more is cut off.
#[test]
fn what_is_said_before_closing_fits_a_toast() {
    let said = OpenWorkspaces::warning("refractor", 12, 3);
    assert_eq!(
        said,
        "refractor has 12 unsaved files, 3 running commands. Close again to discard."
    );
    assert!(
        said.chars().count() <= 80,
        "{} letters: {said}",
        said.chars().count()
    );
}
