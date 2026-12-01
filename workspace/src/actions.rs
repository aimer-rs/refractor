//! The things the editor can be told to do, which Run Anything lists when what is typed starts with `:`.

use crate::notifications::Level;
use crate::workspace::{ProblemsTab, Workspace};
use refractor_search::{Match, Pattern};

/// What an action does. What it does to the window is not known here: the screen that has the workspace carries it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionId {
    OpenSettings,
    CloseWorkspace,
    ToggleProblems,
    ProjectProblems,
    ToggleTerminal,
    NewTerminal,
    InstallShellScript,
    ReloadLanguageServer,
    SaveFile,
    CollapseFolders,
    ReloadFolder,
    GitCommit,
    GitPush,
}

/// An action as it is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: ActionId,
    pub title: &'static str,
    /// Where it is among the things the editor does, written beside it.
    pub group: &'static str,
}

impl Action {
    /// Every action, in the order they are listed when they fit equally well.
    pub const ALL: [Action; 13] = [
        Action {
            id: ActionId::OpenSettings,
            title: "Open Settings",
            group: "Editor",
        },
        Action {
            id: ActionId::CloseWorkspace,
            title: "Close Workspace",
            group: "File",
        },
        Action {
            id: ActionId::SaveFile,
            title: "Save File",
            group: "File",
        },
        Action {
            id: ActionId::ToggleProblems,
            title: "Toggle Problems Panel",
            group: "View",
        },
        Action {
            id: ActionId::ProjectProblems,
            title: "Project Problems",
            group: "View",
        },
        Action {
            id: ActionId::ToggleTerminal,
            title: "Toggle Terminal",
            group: "View",
        },
        Action {
            id: ActionId::NewTerminal,
            title: "New Terminal",
            group: "Terminal",
        },
        Action {
            id: ActionId::InstallShellScript,
            title: "Install Shell Script",
            group: "Terminal",
        },
        Action {
            id: ActionId::ReloadLanguageServer,
            title: "Reload Language Server",
            group: "Editor",
        },
        Action {
            id: ActionId::CollapseFolders,
            title: "Collapse All Folders",
            group: "View",
        },
        Action {
            id: ActionId::ReloadFolder,
            title: "Reload Folder from Disk",
            group: "File",
        },
        Action {
            id: ActionId::GitCommit,
            title: "Git: Commit\u{2026}",
            group: "Git",
        },
        Action {
            id: ActionId::GitPush,
            title: "Git: Push\u{2026}",
            group: "Git",
        },
    ];

    /// What is typed in Run Anything starts with this to ask for the actions, not a command.
    pub const PREFIX: char = ':';

    /// What follows the [`PREFIX`](Self::PREFIX) of `typed`, or `None` when `typed` is a command, not a request for the actions.
    pub fn query(typed: &str) -> Option<&str> {
        typed.strip_prefix(Self::PREFIX)
    }

    /// The actions whose titles fit `typed` (what follows the prefix), the best first, with where in the title the letters
    /// are. Nothing typed yet lists them all, in the order of [`ALL`](Self::ALL) and with no letters marked.
    pub fn list(typed: &str) -> Vec<(Action, Match)> {
        let pattern = Pattern::new(typed.trim());
        if pattern.is_empty() {
            return Self::ALL
                .iter()
                .map(|action| {
                    (
                        *action,
                        Match {
                            score: 0,
                            ranges: Vec::new(),
                        },
                    )
                })
                .collect();
        }
        let mut fits: Vec<(Action, Match)> = Self::ALL
            .iter()
            .filter_map(|action| {
                pattern
                    .matches(action.title)
                    .map(|found| (*action, found))
            })
            .collect();
        // A stable sort: the ones that fit equally well stay in the order of the list.
        fits.sort_by_key(|(_, found)| std::cmp::Reverse(found.score));
        fits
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
}

impl ActionId {
    /// Does what the action asks of `space`, and says what is left for the caller to do.
    pub fn run(self, space: &mut Workspace) -> Later {
        match self {
            ActionId::OpenSettings => space.open_settings(),
            ActionId::CloseWorkspace => space.close_workspace(),
            ActionId::ToggleProblems => space.toggle_problems(),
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
        }
        Later::Nothing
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
                .map_or_else(|| dir.display().to_string(), |rest| format!("~/{}", rest.display()));
            (
                Level::Success,
                format!(
                    "Installed `{COMMAND}` and `{SHORT}` in {shown}: run `{SHORT} .` in a terminal (the folder has to be on your PATH)"
                ),
            )
        }
        Err(error) => (Level::Error, format!("Could not install the shell script: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    fn ids(found: &[(Action, Match)]) -> Vec<ActionId> {
        found.iter().map(|(action, _)| action.id).collect()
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
    fn nothing_typed_lists_every_action_in_order_and_letters_that_fit_nothing_list_none() {
        let all = Action::list("");
        assert_eq!(all.len(), Action::ALL.len());
        assert_eq!(
            ids(&all),
            Action::ALL.iter().map(|action| action.id).collect::<Vec<_>>()
        );
        assert!(all.iter().all(|(_, found)| found.ranges.is_empty()));
        assert_eq!(ids(&Action::list("   ")), ids(&all), "spaces are not letters");
        assert!(Action::list("zzzz").is_empty());
    }

    #[test]
    fn the_better_fit_comes_first_and_the_titles_are_all_different() {
        let found = Action::list("all");
        assert_eq!(found[0].0.id, ActionId::CollapseFolders);
        let mut titles: Vec<_> = Action::ALL
            .iter()
            .map(|action| action.title)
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
        assert_eq!(Action::query(" :x"), None, "the prefix is the first letter typed");
    }

    #[test]
    fn what_follows_the_prefix_is_what_the_titles_are_looked_for_by() {
        let found = Action::list(Action::query(":Close Workspace").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::CloseWorkspace);
        let found = Action::list(Action::query(": close").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::CloseWorkspace, "a space after the prefix is no letter");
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
        assert_eq!(
            ActionId::InstallShellScript.run(&mut space),
            Later::InstallShellScript,
            "it writes to the disk, so it is left for after the update"
        );
        assert_eq!(ActionId::CloseWorkspace.run(&mut space), Later::Nothing);
        assert!(!space.has_workspace);
    }

    #[test]
    fn the_shell_script_is_an_action_found_by_its_title() {
        let found = Action::list(Action::query(":install shell").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::InstallShellScript);
        assert_eq!(found[0].0.title, "Install Shell Script");
        assert_eq!(ids(&Action::list("script"))[0], ActionId::InstallShellScript);
    }

    #[test]
    fn reloading_the_language_server_is_an_action_found_by_its_title_and_is_left_for_later() {
        let found = Action::list(Action::query(":reload lang").expect("a prefix"));
        assert_eq!(found[0].0.id, ActionId::ReloadLanguageServer);
        assert_eq!(found[0].0.title, "Reload Language Server");
        assert_eq!(found[0].0.group, "Editor");
        let dir = Scratch::new("run-reload-lsp");
        let mut space = Workspace::new(dir.0.clone());
        assert_eq!(
            ActionId::ReloadLanguageServer.run(&mut space),
            Later::ReloadLanguageServer,
            "it stops and runs a process: not inside the update"
        );
    }

    #[test]
    fn how_the_install_went_is_said_with_the_folder_and_what_to_run() {
        use std::path::{Path, PathBuf};
        let (level, said) = shell_script_report(Ok(PathBuf::from("/Users/me/.local/bin")), Some(Path::new("/Users/me")));
        assert_eq!(level, Level::Success);
        assert!(said.contains("in ~/.local/bin"), "{said}");
        assert!(said.contains("`refractor`") && said.contains("`refrac .`"), "{said}");
        let (_, said) = shell_script_report(Ok(PathBuf::from("/opt/bin")), Some(Path::new("/Users/me")));
        assert!(said.contains("in /opt/bin"), "outside the home folder it is written whole: {said}");
        let (_, said) = shell_script_report(Ok(PathBuf::from("/opt/bin")), None);
        assert!(said.contains("in /opt/bin"), "{said}");
        let failed = std::io::Error::new(std::io::ErrorKind::AlreadyExists, "/x/refrac exists and was not installed by Refractor");
        let (level, said) = shell_script_report(Err(failed), None);
        assert_eq!(level, Level::Error);
        assert_eq!(said, "Could not install the shell script: /x/refrac exists and was not installed by Refractor");
    }
}
