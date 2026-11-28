//! Does an action that was chosen in Run Anything, and what it leaves for after the workspace was updated.

use refractor_workspace::actions::{ActionId, Later, install_shell_script};
use refractor_workspace::workspace::{
    Workspace, open_git_commit, open_git_push, refresh_status,
};
use aimer::ProviderHandle;

/// Does `action` to the workspace. What reads the disk or opens a modal is done after the update of the workspace is over,
/// not inside it.
pub fn run(store: &ProviderHandle<Workspace>, action: ActionId) {
    let mut later = Later::Nothing;
    store.update(|space| later = action.run(space));
    match later {
        Later::Nothing => {}
        Later::Save => super::save_active(store),
        Later::Reload => refresh_status(store),
        Later::GitCommit => open_git_commit(store),
        Later::GitPush => open_git_push(store),
        Later::InstallShellScript => {
            let said = install_shell_script();
            store.update(|space| space.message = Some(said));
        }
    }
}
