//! Does an action that was chosen in Run Anything, and what it leaves for after the workspace was updated.

use aimer::file_picker::FilePicker;
use aimer::{ProviderHandle, Venus};
use refractor_base::settings::Settings;
use refractor_workspace::actions::{Action, Later, install_shell_script};
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::workspace::{
    Workspace, begin_loading, finish_loading, open_git_commit, open_git_push, refresh_status,
    run_cargo_check,
};

/// Does `action` to the workspace, or to the window's workspaces, `windows`. What reads the disk or opens a modal is done
/// after the update of the workspace is over, not inside it.
pub fn run(
    store: &ProviderHandle<Workspace>,
    settings: &ProviderHandle<Settings>,
    windows: Option<ProviderHandle<OpenWorkspaces>>,
    action: &Action,
) {
    let mut later = Later::Nothing;
    store.update(|space| later = action.id.run(space));
    match later {
        Later::OpenWorkspace => {
            if let Some(windows) = windows {
                open_workspace_of(windows, *settings, action.target.clone());
            }
        }
        Later::CloseWorkspace => {
            if let Some(windows) = windows {
                // What would be lost is said by the workspace, and choosing it again does it.
                OpenWorkspaces::close_shown(&windows);
            }
        }
        Later::SwitchWorkspace => {
            if let Some(windows) = windows
                && let Some(folder) = &action.target
            {
                OpenWorkspaces::switch_to(&windows, folder);
            }
        }
        Later::OpenFolderInNewWindow => crate::app_shell::pick_folder_for_new_window(),
        Later::Nothing => {}
        Later::Save => super::save_active(store),
        Later::Reload => refresh_status(store),
        Later::GitCommit => open_git_commit(store),
        Later::GitPush => open_git_push(store),
        Later::CargoCheck => {
            let auto_navigate = settings
                .read()
                .cargo_auto_navigate_first_error();
            run_cargo_check(store, auto_navigate);
        }
        Later::ReloadLanguageServer => {
            // It stops and runs a process, and drops what waited on the old server: not inside an update of the workspace.
            let lsp = store.read().lsp();
            lsp.restart();
            store.update(|space| space.touch());
        }
        Later::InstallShellScript => {
            let notice = begin_loading(store, "Installing the shell script\u{2026}");
            match Venus::current() {
                // It writes to the disk: off the thread that draws.
                Some(venus) => {
                    let store = *store;
                    let blocking = venus.clone();
                    venus.spawn(async move {
                        let (level, said) = blocking
                            .spawn_blocking(install_shell_script)
                            .await;
                        finish_loading(&store, notice, level, said);
                    });
                }
                None => {
                    let (level, said) = install_shell_script();
                    finish_loading(store, notice, level, said);
                }
            }
        }
    }
}

/// Opens `folder` as one more workspace, or the folder that is picked when there is none given.
fn open_workspace_of(
    windows: ProviderHandle<OpenWorkspaces>,
    settings: ProviderHandle<Settings>,
    folder: Option<std::path::PathBuf>,
) {
    if let Some(folder) = folder {
        OpenWorkspaces::open(&windows, &settings.read(), folder);
        return;
    }
    let Some(venus) = Venus::current() else {
        return;
    };
    venus.spawn(async move {
        if let Ok(Some(picked)) = FilePicker::new()
            .title("Open Workspace")
            .folder(true)
            .pick_one()
            .await
            && let Some(folder) = picked.path()
        {
            OpenWorkspaces::open(&windows, &settings.read(), folder.to_path_buf());
        }
    });
}
