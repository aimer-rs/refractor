//! The things the editor can be told to do, which Run Anything lists when what is typed starts with `:`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::notifications::Level;
use crate::workspace::{ProblemsTab, Workspace};
use aimer::memory::{self, Usage};
use refractor_search::{Match, Pattern};

/// What an action does. What it does to the window is not known here: the screen that has the workspace carries it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionId {
    OpenSettings,
    /// End the workspace and what runs for it, and show the one shown before it.
    CloseWorkspace,
    /// Open one more folder in the window.
    OpenWorkspace,
    /// Show another of the open workspaces, or open a recent folder.
    SwitchWorkspace,
    /// Open a folder in another instance of the editor.
    OpenFolderInNewWindow,
    ToggleProblems,
    ProjectProblems,
    ToggleTerminal,
    NewTerminal,
    InstallShellScript,
    ReloadLanguageServer,
    CargoCheck,
    SaveFile,
    CollapseFolders,
    ReloadFolder,
    GitCommit,
    GitPush,
    /// Say what the framework's tracked allocators hold (see [`memory_report`]).
    MemoryUsage,
    /// Open the game of Sudoku in a tab. It is [hidden](Action::HIDDEN): nothing lists it but typing its whole title.
    OpenSudoku,
}

/// An action as it is listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: ActionId,
    pub title: Cow<'static, str>,
    /// Written dimmed at the end of the row: where it is among the things the editor does, or for a folder that is
    /// an argument, the folder that one is in.
    pub detail: Cow<'static, str>,
    /// The folder the action is about, for one that is listed with its argument.
    pub target: Option<PathBuf>,
}

/// What the actions that take an argument can be given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// The open workspaces that are not shown, the one shown last first, and how each is written.
    pub others: Vec<(PathBuf, String)>,
    /// The recent folders that are not open, and how each is written.
    pub recent: Vec<(PathBuf, String)>,
}

impl Choices {
    /// The choices where `others` are open besides `shown`, and `recent` were opened before, open or not. An open
    /// folder is written as `recent` writes it.
    pub fn of(
        others: Vec<PathBuf>,
        shown: Option<&Path>,
        mut recent: Vec<(PathBuf, String)>,
    ) -> Self {
        let others: Vec<(PathBuf, String)> = others
            .into_iter()
            .map(|path| {
                let written = recent
                    .iter()
                    .find(|(known, _)| *known == path)
                    .map_or_else(
                        || path.display().to_string(),
                        |(_, written)| written.clone(),
                    );
                (path, written)
            })
            .collect();
        recent.retain(|(path, _)| {
            Some(path.as_path()) != shown && !others.iter().any(|(open, _)| open == path)
        });
        Self { others, recent }
    }
}

impl Action {
    const OPEN_WORKSPACE: &'static str = "Open Workspace";
    const SWITCH_WORKSPACE: &'static str = "Switch Workspace";

    /// What is typed in Run Anything for it to list what can be switched to.
    pub const SWITCHER: &'static str = ":Switch Workspace ";

    /// Every action, in the order they are listed when they fit equally well.
    pub const ALL: [Action; 18] = [
        Action {
            id: ActionId::OpenSettings,
            title: Cow::Borrowed("Open Settings"),
            detail: Cow::Borrowed("Editor"),
            target: None,
        },
        Action {
            id: ActionId::CloseWorkspace,
            title: Cow::Borrowed("Close Workspace"),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::SwitchWorkspace,
            title: Cow::Borrowed(Self::SWITCH_WORKSPACE),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::OpenWorkspace,
            title: Cow::Borrowed(Self::OPEN_WORKSPACE),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::OpenFolderInNewWindow,
            title: Cow::Borrowed("Open Folder in New Window"),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::SaveFile,
            title: Cow::Borrowed("Save File"),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::ToggleProblems,
            title: Cow::Borrowed("Toggle Problems Panel"),
            detail: Cow::Borrowed("View"),
            target: None,
        },
        Action {
            id: ActionId::ProjectProblems,
            title: Cow::Borrowed("Project Problems"),
            detail: Cow::Borrowed("View"),
            target: None,
        },
        Action {
            id: ActionId::ToggleTerminal,
            title: Cow::Borrowed("Toggle Terminal"),
            detail: Cow::Borrowed("View"),
            target: None,
        },
        Action {
            id: ActionId::NewTerminal,
            title: Cow::Borrowed("New Terminal"),
            detail: Cow::Borrowed("Terminal"),
            target: None,
        },
        Action {
            id: ActionId::InstallShellScript,
            title: Cow::Borrowed("Install Shell Script"),
            detail: Cow::Borrowed("Terminal"),
            target: None,
        },
        Action {
            id: ActionId::ReloadLanguageServer,
            title: Cow::Borrowed("Reload Language Server"),
            detail: Cow::Borrowed("Editor"),
            target: None,
        },
        Action {
            id: ActionId::CargoCheck,
            title: Cow::Borrowed("Cargo Check"),
            detail: Cow::Borrowed("Cargo"),
            target: None,
        },
        Action {
            id: ActionId::CollapseFolders,
            title: Cow::Borrowed("Collapse All Folders"),
            detail: Cow::Borrowed("View"),
            target: None,
        },
        Action {
            id: ActionId::ReloadFolder,
            title: Cow::Borrowed("Reload Folder from Disk"),
            detail: Cow::Borrowed("File"),
            target: None,
        },
        Action {
            id: ActionId::GitCommit,
            title: Cow::Borrowed("Git: Commit\u{2026}"),
            detail: Cow::Borrowed("Git"),
            target: None,
        },
        Action {
            id: ActionId::GitPush,
            title: Cow::Borrowed("Git: Push\u{2026}"),
            detail: Cow::Borrowed("Git"),
            target: None,
        },
        Action {
            id: ActionId::MemoryUsage,
            title: Cow::Borrowed("Memory Usage"),
            detail: Cow::Borrowed("Editor"),
            target: None,
        },
    ];

    /// The actions that are not in [`ALL`](Self::ALL), and so are in no list and no completion: [`list`](Self::list) offers one only
    /// when what was typed is its whole title, in any case of letters.
    pub const HIDDEN: [Action; 1] = [Action {
        id: ActionId::OpenSudoku,
        title: Cow::Borrowed("Open Sudoku"),
        detail: Cow::Borrowed("Game"),
        target: None,
    }];

    /// What is typed in Run Anything starts with this to ask for the actions, not a command.
    pub const PREFIX: char = ':';

    /// What follows the [`PREFIX`](Self::PREFIX) of `typed`, or `None` when `typed` is a command, not a request for the actions.
    pub fn query(typed: &str) -> Option<&str> {
        typed.strip_prefix(Self::PREFIX)
    }

    /// The actions whose titles fit `typed` (what follows the prefix), the best first, with where in the title the letters
    /// are. Nothing typed yet lists them all, in the order of [`ALL`](Self::ALL) and with no letters marked.
    pub fn list(typed: &str) -> Vec<(Action, Match)> {
        Self::list_with(typed, &Choices::default())
    }

    /// [`Self::list`], or, where `typed` is `Switch Workspace` (or `Open Workspace`) and a space, what can be
    /// switched to: the open workspaces, then the folder picker, then the recent folders. What follows the space is
    /// looked for in them. They are listed only when asked for, for the recent folders are many.
    pub fn list_with(typed: &str, choices: &Choices) -> Vec<(Action, Match)> {
        let wanted = Self::argument_of(typed, Self::SWITCH_WORKSPACE)
            .or_else(|| Self::argument_of(typed, Self::OPEN_WORKSPACE));
        if let Some(wanted) = wanted {
            return Self::folders(wanted, choices);
        }
        let pattern = Pattern::new(typed.trim());
        let mut found: Vec<(Action, Match)> = Self::ALL
            .iter()
            .filter_map(|action| {
                let found = if pattern.is_empty() {
                    Some(Match {
                        score: 0,
                        ranges: Vec::new(),
                    })
                } else {
                    pattern.matches(&action.title)
                };
                found.map(|found| (action.clone(), found))
            })
            .collect();
        // A stable sort: the ones that fit equally well stay in the order of the list.
        found.sort_by_key(|(_, found)| std::cmp::Reverse(found.score));
        // A hidden action is the first of what is listed, and is not listed for anything that is not its whole title.
        let hidden = Self::HIDDEN
            .iter()
            .filter(|action| typed.trim().eq_ignore_ascii_case(&action.title))
            .filter_map(|action| Some((action.clone(), pattern.matches(&action.title)?)));
        hidden.chain(found).collect()
    }

    /// What is typed after `title` and a space, however its letters are cased, or `None` if it is not that.
    fn argument_of<'a>(typed: &'a str, title: &str) -> Option<&'a str> {
        let (head, rest) = typed
            .trim_start()
            .split_at_checked(title.len())?;
        (head.eq_ignore_ascii_case(title) && rest.starts_with(char::is_whitespace))
            .then(|| rest.trim())
    }

    /// The rows of the switcher that `wanted` fits, by name first and then by path, the open workspaces before the
    /// recent folders. With nothing wanted they are all listed, with the picker between the two.
    fn folders(wanted: &str, choices: &Choices) -> Vec<(Action, Match)> {
        let unmarked = |score| Match {
            score,
            ranges: Vec::new(),
        };
        let open = choices
            .others
            .iter()
            .map(|(path, shown)| Self::folder(ActionId::SwitchWorkspace, path, shown));
        let recent = choices
            .recent
            .iter()
            .map(|(path, shown)| Self::folder(ActionId::OpenWorkspace, path, shown));
        if wanted.is_empty() {
            let picker = Self::ALL
                .iter()
                .find(|action| action.id == ActionId::OpenWorkspace)
                .cloned();
            return open
                .chain(picker)
                .chain(recent)
                .map(|action| (action, unmarked(0)))
                .collect();
        }
        let pattern = Pattern::new(wanted);
        let mut found: Vec<_> = open
            .chain(recent)
            .filter_map(|folder| {
                let path = folder.written_path();
                // What was completed to is first, however well the others fit it.
                let exact = path == wanted;
                let by_name = pattern.matches(&folder.title);
                let is_open = folder.id == ActionId::SwitchWorkspace;
                let rank = (exact, by_name.is_some(), is_open);
                let found = match by_name {
                    Some(found) => found,
                    None => unmarked(pattern.matches(&path)?.score),
                };
                Some((rank, folder, found))
            })
            .collect();
        // A stable sort: the ones that fit equally well stay in the order they were opened in.
        found.sort_by_key(|(rank, _, found)| std::cmp::Reverse((*rank, found.score)));
        found
            .into_iter()
            .map(|(_, folder, found)| (folder, found))
            .collect()
    }

    /// The row that does `id` to the folder `target`, written `shown`: its name, with the folder it is in beside it.
    fn folder(id: ActionId, target: &Path, shown: &str) -> Action {
        let written = Path::new(shown);
        let (title, detail) = match (written.file_name(), written.parent()) {
            (Some(name), Some(parent)) => (
                name.to_string_lossy().into_owned(),
                parent.display().to_string(),
            ),
            _ => (shown.to_owned(), String::new()),
        };
        Action {
            id,
            title: Cow::Owned(title),
            detail: Cow::Owned(detail),
            target: Some(target.to_path_buf()),
        }
    }

    /// The path of the row of a folder, put back together from what it shows.
    fn written_path(&self) -> String {
        Path::new(self.detail.as_ref())
            .join(self.title.as_ref())
            .display()
            .to_string()
    }

    /// Whether choosing this row lists what it can be given, in place of doing something.
    pub fn opens_list(&self) -> bool {
        self.id == ActionId::SwitchWorkspace && self.target.is_none()
    }

    /// What `Tab` puts after the prefix for this row.
    pub fn completion(&self) -> String {
        match (self.id, &self.target) {
            // The space after the title is what lists the folders.
            (ActionId::OpenWorkspace | ActionId::SwitchWorkspace, None) => {
                format!("{} ", self.title)
            }
            (ActionId::OpenWorkspace | ActionId::SwitchWorkspace, Some(_)) => {
                format!("{} {}", Self::SWITCH_WORKSPACE, self.written_path())
            }
            _ => self.title.to_string(),
        }
    }
}

/// What is left to do after an action was done to the workspace, which the workspace cannot do by itself: it is told by what
/// reads the disk or opens a modal, which is not done inside an update of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Later {
    Nothing,
    /// Save the file that is shown.
    Save,
    /// Read the folder again for what is on disk, and what git says of it.
    Reload,
    /// Open the Git Commit modal.
    GitCommit,
    /// Open the Git Push modal.
    GitPush,
    /// Install the `refractor` command for the terminal, and say how it went (see [`install_shell_script`]).
    InstallShellScript,
    /// Stop the language servers and run them again (see [`Lsp::restart`](refractor_lsp::Lsp::restart)).
    ReloadLanguageServer,
    /// Run `rust-analyzer`'s integrated `cargo check` into the read-only Cargo output panel.
    CargoCheck,
    /// Open the folder of the action's target, or ask for one, as one more workspace.
    OpenWorkspace,
    /// Close the workspace (see [`OpenWorkspaces`](crate::open_workspaces::OpenWorkspaces)).
    CloseWorkspace,
    /// Show the workspace of the action's target.
    SwitchWorkspace,
    /// Ask for a folder and open it in another instance of the editor.
    OpenFolderInNewWindow,
}

impl ActionId {
    /// Does what the action asks of `space`, and says what is left for the caller to do.
    pub fn run(self, space: &mut Workspace) -> Later {
        match self {
            ActionId::OpenSettings => space.open_settings(),
            ActionId::CloseWorkspace => return Later::CloseWorkspace,
            ActionId::OpenWorkspace => return Later::OpenWorkspace,
            ActionId::SwitchWorkspace => return Later::SwitchWorkspace,
            ActionId::OpenFolderInNewWindow => return Later::OpenFolderInNewWindow,
            ActionId::ToggleProblems => space.toggle_problems(),
            // Reading the counts is a few atomics, so it is done here and not left for later.
            ActionId::MemoryUsage => space.notify_info(memory_report(&memory::report())),
            ActionId::OpenSudoku => space.open_sudoku(),
            ActionId::ProjectProblems => space.toggle_problems_tab(ProblemsTab::Project),
            ActionId::ToggleTerminal => space.toggle_terminal(),
            ActionId::NewTerminal => space.new_terminal(),
            ActionId::CollapseFolders => space.collapse_all(),
            ActionId::SaveFile => return Later::Save,
            ActionId::ReloadFolder => {
                space.refresh();
                return Later::Reload;
            }
            ActionId::GitCommit => return Later::GitCommit,
            ActionId::GitPush => return Later::GitPush,
            ActionId::InstallShellScript => return Later::InstallShellScript,
            ActionId::ReloadLanguageServer => return Later::ReloadLanguageServer,
            ActionId::CargoCheck => return Later::CargoCheck,
        }
        Later::Nothing
    }
}

/// What each of `tags` holds now and has held at most, as one short sentence for a notification: `now/peak` in the unit of
/// the peak. A tag that was never used is left out. Only what the framework moved to a tracked allocator is counted, which the
/// sentence says by calling it tracked: it is not all the memory of the app.
fn memory_report(tags: &[(&str, Usage)]) -> String {
    let used: Vec<String> = tags
        .iter()
        .filter(|(_, usage)| usage.peak_bytes > 0)
        .map(|(name, usage)| {
            let (unit, size, decimals) = match usage.peak_bytes {
                0..1024 => ("B", 1.0, 0),
                1024..1_048_576 => ("KB", 1024.0, 1),
                _ => ("MB", 1_048_576.0, 1),
            };
            let (now, peak) = (usage.bytes as f64 / size, usage.peak_bytes as f64 / size);
            format!("{name} {now:.decimals$}/{peak:.decimals$} {unit}")
        })
        .collect();
    if used.is_empty() {
        "Tracked memory: nothing yet".to_owned()
    } else {
        format!("Tracked now/peak: {}", used.join(", "))
    }
}

/// Installs the `refractor` and `refrac` commands for the app that is running, and says how it went: the level of the notification,
/// and the sentence of it. It writes to the disk, so it is not done inside an update of the workspace (see [`Later`]).
pub fn install_shell_script() -> (Level, String) {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    shell_script_report(refractor_base::cli_install::install(), home.as_deref())
}

/// How installing the shell script went, as a notification. The folder is written from the home folder (`~/.local/bin`) when it
/// is in it.
fn shell_script_report(
    result: std::io::Result<std::path::PathBuf>,
    home: Option<&std::path::Path>,
) -> (Level, String) {
    use refractor_base::cli_install::{COMMAND, SHORT};
    match result {
        Ok(dir) => {
            let shown = home
                .and_then(|home| dir.strip_prefix(home).ok())
                .map_or_else(
                    || dir.display().to_string(),
                    |rest| format!("~/{}", rest.display()),
                );
            (
                Level::Success,
                format!(
                    "Installed `{COMMAND}` and `{SHORT}` in {shown}: run `{SHORT} .` in a terminal (the folder has to be on your PATH)"
                ),
            )
        }
        Err(error) => (
            Level::Error,
            format!("Could not install the shell script: {error}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    fn ids(found: &[(Action, Match)]) -> Vec<ActionId> {
        found
            .iter()
            .map(|(action, _)| action.id)
            .collect()
    }

    #[test]
    fn an_action_is_found_by_the_letters_of_its_title() {
        let found = Action::list("settings");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0.id, ActionId::OpenSettings);
        assert_eq!(&found[0].0.title[found[0].1.ranges[0].clone()], "Settings");
        let found = Action::list("tpp");
        assert_eq!(found[0].0.id, ActionId::ToggleProblems);
    }

    #[test]
    fn the_game_is_listed_only_when_its_whole_title_is_typed_and_never_in_what_completes() {
        let sudoku = |found: &[(Action, Match)]| ids(found).contains(&ActionId::OpenSudoku);
        for typed in [
            "",
            " ",
            "o",
            "open",
            "Open S",
            "Open Su",
            "sudoku",
            "Sudok",
            "Open Sudok",
            "Open Sudoku x",
            "OpenSudoku",
            "su",
        ] {
            assert!(!sudoku(&Action::list(typed)), "{typed:?} lists it");
            assert!(
                !sudoku(&Action::list_with(typed, &Choices::default())),
                "{typed:?} lists it"
            );
        }
        assert!(
            !Action::ALL
                .iter()
                .any(|action| action.id == ActionId::OpenSudoku),
            "it is no action of the list"
        );
        for typed in [
            "Open Sudoku",
            "open sudoku",
            "OPEN SUDOKU",
            "  Open Sudoku  ",
        ] {
            let found = Action::list(typed);
            assert_eq!(
                ids(&found)
                    .iter()
                    .filter(|id| **id == ActionId::OpenSudoku)
                    .count(),
                1,
                "{typed:?}"
            );
            assert_eq!(
                found[0].0.id,
                ActionId::OpenSudoku,
                "the first, whatever else fits"
            );
            assert_eq!(found[0].0.title, "Open Sudoku");
            assert_eq!(
                found[0].1.ranges,
                [0..4, 5..11],
                "both words are marked, as the letters that were typed"
            );
        }
        assert_eq!(Action::list("Open Sudoku")[0].0.completion(), "Open Sudoku");
    }

    #[test]
    fn running_the_game_opens_its_tab() {
        let scratch = Scratch::new("action-sudoku");
        let mut space = Workspace::new(scratch.0.clone());
        assert_eq!(ActionId::OpenSudoku.run(&mut space), Later::Nothing);
        assert!(space.sudoku_open && space.sudoku_active());
    }

    #[test]
    fn nothing_typed_lists_every_action_in_order_and_letters_that_fit_nothing_list_none() {
        let all = Action::list("");
        assert_eq!(all.len(), Action::ALL.len());
        assert_eq!(
            ids(&all),
            Action::ALL
                .iter()
                .map(|action| action.id)
                .collect::<Vec<_>>()
        );
        assert!(
            all.iter()
                .all(|(_, found)| found.ranges.is_empty())
        );
        assert_eq!(
            ids(&Action::list("   ")),
            ids(&all),
            "spaces are not letters"
        );
        assert!(Action::list("zzzz").is_empty());
    }

    #[test]
    fn the_better_fit_comes_first_and_the_titles_are_all_different() {
        let found = Action::list("all");
        assert_eq!(found[0].0.id, ActionId::CollapseFolders);
        let mut titles: Vec<_> = Action::ALL
            .iter()
            .map(|action| action.title.as_ref())
            .collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), Action::ALL.len());
    }

    #[test]
    fn only_what_starts_with_the_prefix_asks_for_actions() {
        assert_eq!(Action::query(":"), Some(""));
        assert_eq!(Action::query(":Close Workspace"), Some("Close Workspace"));
        assert_eq!(Action::query("::x"), Some(":x"));
        assert_eq!(Action::query("cargo test"), None);
        assert_eq!(Action::query(""), None);
        assert_eq!(
            Action::query(" :x"),
            None,
            "the prefix is the first letter typed"
        );
    }

    #[test]
    fn what_follows_the_prefix_is_what_the_titles_are_looked_for_by() {
        let found = Action::list(Action::query(":Close Workspace").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::CloseWorkspace);
        let found = Action::list(Action::query(": close").expect("a prefix"));
        assert_eq!(
            found[0].0.id,
            ActionId::CloseWorkspace,
            "a space after the prefix is no letter"
        );
    }

    fn choices(others: &[&str], recent: &[(&str, &str)]) -> Choices {
        Choices {
            others: others
                .iter()
                .map(|path| (std::path::PathBuf::from(path), (*path).to_owned()))
                .collect(),
            recent: recent
                .iter()
                .map(|(path, shown)| (std::path::PathBuf::from(path), (*shown).to_owned()))
                .collect(),
        }
    }

    fn rows(typed: &str, choices: &Choices) -> Vec<(String, Option<String>)> {
        Action::list_with(typed, choices)
            .into_iter()
            .map(|(action, _)| {
                (
                    action.title.into_owned(),
                    action
                        .target
                        .map(|path| path.display().to_string()),
                )
            })
            .collect()
    }

    fn row(title: &str, target: Option<&str>) -> (String, Option<String>) {
        (title.to_owned(), target.map(str::to_owned))
    }

    #[test]
    fn switch_workspace_is_one_row_however_many_are_open() {
        for open in [
            &[][..],
            &["/home/me/ureq"][..],
            &["/home/me/ureq", "/home/me/aimer"][..],
        ] {
            let choices = choices(open, &[]);
            assert_eq!(rows("switch", &choices), [row("Switch Workspace", None)]);
            assert_eq!(Action::list_with("", &choices).len(), Action::ALL.len());
        }
    }

    #[test]
    fn the_switcher_lists_the_open_workspaces_then_the_picker_then_the_recent_folders() {
        let made = choices(
            &["/home/me/ureq", "/home/me/aimer"],
            &[("/home/me/saltty", "~/saltty")],
        );
        let listed = Action::list_with("switch workspace ", &made);
        let found: Vec<_> = listed
            .iter()
            .map(|(action, _)| (action.id, action.title.as_ref()))
            .collect();
        assert_eq!(
            found,
            [
                (ActionId::SwitchWorkspace, "ureq"),
                (ActionId::SwitchWorkspace, "aimer"),
                (ActionId::OpenWorkspace, "Open Workspace"),
                (ActionId::OpenWorkspace, "saltty"),
            ],
            "the one shown last is first, so that Return goes back to it"
        );
    }

    #[test]
    fn the_switcher_looks_for_what_is_typed_and_puts_the_open_workspaces_first() {
        let made = choices(&["/home/me/aimer_web"], &[("/home/me/aimer", "~/aimer")]);
        assert_eq!(
            rows("switch workspace aim", &made),
            [
                row("aimer_web", Some("/home/me/aimer_web")),
                row("aimer", Some("/home/me/aimer")),
            ]
        );
        assert!(rows("switch workspace zzzz", &made).is_empty());
        for (action, _) in Action::list_with("switch workspace ", &made) {
            if action.target.is_some() {
                let completed = action.completion();
                assert_eq!(
                    Action::list_with(&completed, &made)[0].0.target,
                    action.target,
                    "{completed}"
                );
            }
        }
    }

    #[test]
    fn choosing_switch_workspace_with_no_folder_asks_for_the_list() {
        let switch = &Action::list("switch workspace")[0].0;
        assert!(switch.opens_list());
        assert_eq!(switch.completion(), "Switch Workspace ");
        let made = choices(&["/home/me/ureq"], &[]);
        assert!(
            !Action::list_with("switch workspace ", &made)[0]
                .0
                .opens_list()
        );
    }

    #[test]
    fn a_folder_is_opened_in_a_new_window_by_an_action_of_its_own() {
        let found = Action::list("open folder in new");
        assert_eq!(found[0].0.id, ActionId::OpenFolderInNewWindow);
        let dir = Scratch::new("run-new-window");
        let mut space = Workspace::new(dir.0.clone());
        assert_eq!(
            ActionId::OpenFolderInNewWindow.run(&mut space),
            Later::OpenFolderInNewWindow
        );
    }

    /// The title of each row and what is written dimmed at its end.
    fn written(typed: &str, choices: &Choices) -> Vec<(String, String)> {
        Action::list_with(typed, choices)
            .into_iter()
            .map(|(action, _)| (action.title.into_owned(), action.detail.into_owned()))
            .collect()
    }

    fn said(title: &str, detail: &str) -> (String, String) {
        (title.to_owned(), detail.to_owned())
    }

    #[test]
    fn open_workspace_lists_no_folder_until_a_space_asks_for_one() {
        let recent = choices(
            &[],
            &[
                ("/home/me/ureq", "~/ureq"),
                ("/home/me/code/aimer", "~/code/aimer"),
            ],
        );
        assert_eq!(
            rows("open workspace", &recent),
            [row("Open Workspace", None)]
        );
        assert!(
            rows("aimer", &recent).is_empty(),
            "a folder is not found by itself"
        );
        assert!(
            rows("workspace", &recent)
                .iter()
                .all(|(_, target)| target.is_none())
        );
        assert_eq!(
            written("Open Workspace ", &recent),
            [
                said("Open Workspace", "File"),
                said("ureq", "~"),
                said("aimer", "~/code")
            ],
            "a folder by its name, and where it is beside it"
        );
        assert_eq!(
            rows("open workspace ", &recent)[0],
            row("Open Workspace", None),
            "Return is still the picker"
        );
    }

    #[test]
    fn what_follows_open_workspace_is_looked_for_in_the_names_and_then_in_the_paths() {
        let recent = choices(
            &[],
            &[
                ("/home/me/code/ureq", "~/code/ureq"),
                ("/home/me/aimer", "~/aimer"),
            ],
        );
        assert_eq!(
            rows("open workspace aim", &recent),
            [row("aimer", Some("/home/me/aimer"))]
        );
        assert_eq!(
            rows("open workspace code/ur", &recent),
            [row("ureq", Some("/home/me/code/ureq"))]
        );
        assert!(rows("open workspace zzzz", &recent).is_empty());
        let (_, found) = &Action::list_with("open workspace aim", &recent)[0];
        assert_eq!(found.ranges, [0..3], "the letters of the name are marked");
    }

    #[test]
    fn what_tab_completes_to_has_the_folder_it_was_on_first() {
        // Every letter of the second is in the first, and the two of one name differ only in where they are.
        let recent = choices(
            &[],
            &[
                ("/home/me/x/aimer_inspector", "~/x/aimer_inspector"),
                ("/home/me/aimer", "~/aimer"),
                ("/home/me/old/aimer", "~/old/aimer"),
            ],
        );
        let listed = Action::list_with("open workspace ", &recent);
        assert_eq!(
            listed[0].0.completion(),
            "Open Workspace ",
            "the picker row lists the folders again"
        );
        for (action, _) in &listed[1..] {
            let completed = action.completion();
            assert_eq!(
                Action::list_with(&completed, &recent)[0]
                    .0
                    .target,
                action.target,
                "{completed}"
            );
        }
    }

    #[test]
    fn an_open_folder_is_offered_once_to_be_switched_to_and_the_shown_one_not_at_all() {
        // `recent` of the choices is what is not open: see `Choices::of`.
        let open = [std::path::PathBuf::from("/home/me/ureq")];
        let recent = vec![
            (
                std::path::PathBuf::from("/home/me/shown"),
                "~/shown".to_owned(),
            ),
            (open[0].clone(), "~/ureq".to_owned()),
            (
                std::path::PathBuf::from("/home/me/aimer"),
                "~/aimer".to_owned(),
            ),
        ];
        let made = Choices::of(
            open.to_vec(),
            Some(std::path::Path::new("/home/me/shown")),
            recent,
        );
        assert_eq!(
            written("switch workspace ", &made),
            [
                said("ureq", "~"),
                said("Open Workspace", "File"),
                said("aimer", "~")
            ],
            "an open folder is written as a recent one is"
        );
    }

    #[test]
    fn the_actions_of_the_workspace_are_done_and_the_ones_that_read_the_disk_are_left_for_later() {
        let dir = Scratch::new("run-actions");
        let mut space = Workspace::new(dir.0.clone());
        assert_eq!(ActionId::OpenSettings.run(&mut space), Later::Nothing);
        assert!(space.settings_open);
        assert!(!space.problems_open);
        ActionId::ToggleProblems.run(&mut space);
        assert!(space.problems_open);
        ActionId::ToggleProblems.run(&mut space);
        assert!(!space.problems_open);
        assert_eq!(ActionId::SaveFile.run(&mut space), Later::Save);
        assert_eq!(ActionId::ReloadFolder.run(&mut space), Later::Reload);
        assert_eq!(ActionId::CollapseFolders.run(&mut space), Later::Nothing);
        assert_eq!(ActionId::GitCommit.run(&mut space), Later::GitCommit);
        assert_eq!(ActionId::GitPush.run(&mut space), Later::GitPush);
        assert_eq!(ActionId::CargoCheck.run(&mut space), Later::CargoCheck);
        assert_eq!(
            ActionId::InstallShellScript.run(&mut space),
            Later::InstallShellScript,
            "it writes to the disk, so it is left for after the update"
        );
        for (action, later) in [
            (ActionId::OpenWorkspace, Later::OpenWorkspace),
            (ActionId::CloseWorkspace, Later::CloseWorkspace),
            (ActionId::SwitchWorkspace, Later::SwitchWorkspace),
        ] {
            assert_eq!(action.run(&mut space), later, "it is the window's to do");
            assert!(space.has_workspace);
        }
    }

    #[test]
    fn the_shell_script_is_an_action_found_by_its_title() {
        let found = Action::list(Action::query(":install shell").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::InstallShellScript);
        assert_eq!(found[0].0.title, "Install Shell Script");
        assert_eq!(
            ids(&Action::list("script"))[0],
            ActionId::InstallShellScript
        );
    }

    #[test]
    fn reloading_the_language_server_is_an_action_found_by_its_title_and_is_left_for_later() {
        let found = Action::list(Action::query(":reload lang").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::ReloadLanguageServer);
        assert_eq!(found[0].0.title, "Reload Language Server");
        assert_eq!(found[0].0.detail, "Editor");
        let dir = Scratch::new("run-reload-lsp");
        let mut space = Workspace::new(dir.0.clone());
        assert_eq!(
            ActionId::ReloadLanguageServer.run(&mut space),
            Later::ReloadLanguageServer,
            "it stops and runs a process: not inside the update"
        );
    }

    #[test]
    fn memory_usage_is_an_action_that_says_what_is_tracked() {
        let found = Action::list(Action::query(":memory").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::MemoryUsage);
        assert_eq!(
            (found[0].0.title.as_ref(), found[0].0.detail.as_ref()),
            ("Memory Usage", "Editor")
        );

        let dir = Scratch::new("run-memory-usage");
        let mut space = Workspace::new(dir.0.clone());
        assert_eq!(ActionId::MemoryUsage.run(&mut space), Later::Nothing);
        let said = space
            .notifications
            .items()
            .last()
            .expect("a notification");
        assert_eq!(said.level, Level::Info);
        assert!(said.message.starts_with("Tracked "), "{}", said.message);
    }

    #[test]
    fn the_memory_report_gives_each_used_tag_as_now_over_peak_in_the_unit_of_the_peak() {
        let usage = |bytes, peak_bytes| Usage {
            bytes,
            blocks: 1,
            peak_bytes,
        };
        assert_eq!(
            memory_report(&[
                ("text layout", usage(45_298_483, 52_533_658)),
                ("text shaping", usage(2048, 1_048_576)),
                ("arena", Usage::default()),
            ]),
            "Tracked now/peak: text layout 43.2/50.1 MB, text shaping 0.0/1.0 MB",
            "a tag that was never used is left out"
        );
        // The edges of the units, and a tag that holds nothing now but did.
        assert_eq!(
            memory_report(&[
                ("a", usage(0, 1023)),
                ("b", usage(512, 1024)),
                ("c", usage(1_048_575, 1_048_575))
            ]),
            "Tracked now/peak: a 0/1023 B, b 0.5/1.0 KB, c 1024.0/1024.0 KB"
        );
        assert_eq!(
            memory_report(&[("arena", Usage::default())]),
            "Tracked memory: nothing yet"
        );
        assert_eq!(memory_report(&[]), "Tracked memory: nothing yet");
    }

    /// A toast shows two lines of about forty letters: more is cut off.
    #[test]
    fn the_memory_report_of_the_two_text_tags_fits_a_toast() {
        let large = Usage {
            bytes: 150_000_000,
            blocks: 1,
            peak_bytes: 900_000_000,
        };
        let said = memory_report(&[("text layout", large), ("text shaping", large)]);
        assert!(
            said.chars().count() <= 80,
            "{} letters: {said}",
            said.chars().count()
        );
    }

    #[test]
    fn how_the_install_went_is_said_with_the_folder_and_what_to_run() {
        use std::path::{Path, PathBuf};
        let (level, said) = shell_script_report(
            Ok(PathBuf::from("/Users/me/.local/bin")),
            Some(Path::new("/Users/me")),
        );
        assert_eq!(level, Level::Success);
        assert!(said.contains("in ~/.local/bin"), "{said}");
        assert!(
            said.contains("`refractor`") && said.contains("`refrac .`"),
            "{said}"
        );
        let (_, said) =
            shell_script_report(Ok(PathBuf::from("/opt/bin")), Some(Path::new("/Users/me")));
        assert!(
            said.contains("in /opt/bin"),
            "outside the home folder it is written whole: {said}"
        );
        let (_, said) = shell_script_report(Ok(PathBuf::from("/opt/bin")), None);
        assert!(said.contains("in /opt/bin"), "{said}");
        let failed = std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "/x/refrac exists and was not installed by Refractor",
        );
        let (level, said) = shell_script_report(Err(failed), None);
        assert_eq!(level, Level::Error);
        assert_eq!(
            said,
            "Could not install the shell script: /x/refrac exists and was not installed by Refractor"
        );
    }
}
