//! Does an action that was chosen in Run Anything, and what it leaves for after the workspace was updated.

use refractor_base::settings::Settings;
use refractor_workspace::actions::{ActionId, Later, install_shell_script};
use refractor_workspace::workspace::{
    Workspace, begin_loading, finish_loading, open_git_commit, open_git_push, refresh_status,
    run_cargo_check,
};
use aimer::{ProviderHandle, Venus};

/// Does `action` to the workspace. What reads the disk or opens a modal is done after the update of the workspace is over,
/// not inside it.
pub fn run(
    store: &ProviderHandle<Workspace>,
    settings: &ProviderHandle<Settings>,
    action: ActionId,
) {
    let mut later = Later::Nothing;
    store.update(|space| later = action.run(space));
    match later {
        Later::Nothing => {}
        Later::Save => super::save_active(store),
        Later::Reload => refresh_status(store),
        Later::GitCommit => open_git_commit(store),
        Later::GitPush => open_git_push(store),
        Later::CargoCheck => {
            let auto_navigate = settings.read().cargo_auto_navigate_first_error();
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
                    let store = store.clone();
                    let blocking = venus.clone();
                    venus.spawn(async move {
                        let (level, said) = blocking.spawn_blocking(install_shell_script).await;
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
