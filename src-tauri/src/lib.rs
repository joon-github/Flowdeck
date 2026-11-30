mod ai;
mod commands;
mod context;
mod git;
mod repository;
mod session;
mod settings;
mod state;
mod terminal;
mod watcher;

use commands::{
    ai as ai_commands, context as context_commands, git as git_commands,
    repository as repository_commands, session as session_commands, terminal as terminal_commands,
};
use state::Workspace;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

struct ExitConfirmation {
    pending: AtomicBool,
    approved: AtomicBool,
}

fn confirm_terminal_exit(app: &AppHandle) {
    let confirmation = app.state::<ExitConfirmation>();
    if confirmation.pending.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = app.clone();
    app.dialog()
        .message("앱을 종료하면 실행 중인 터미널이 종료됩니다.")
        .title("GitWorkspace 종료")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "종료".into(),
            "취소".into(),
        ))
        .show(move |confirmed| {
            if confirmed {
                handle
                    .state::<ExitConfirmation>()
                    .approved
                    .store(true, Ordering::Release);
                handle.exit(0);
            } else {
                handle
                    .state::<ExitConfirmation>()
                    .pending
                    .store(false, Ordering::Release);
            }
        });
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            app.manage(ExitConfirmation {
                pending: AtomicBool::new(false),
                approved: AtomicBool::new(false),
            });
            app.manage(Workspace::new());
            if let Err(error) = repository_commands::restore(app.handle()) {
                tracing::error!(%error, "workspace restore");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            repository_commands::repository_add,
            repository_commands::repository_list,
            repository_commands::repository_validate,
            repository_commands::repository_remove,
            repository_commands::repository_activate,
            repository_commands::repository_rename,
            repository_commands::repository_open_file,
            git_commands::git_status,
            git_commands::git_diff,
            git_commands::git_branches,
            git_commands::git_remotes,
            git_commands::git_operate,
            git_commands::git_apply_partial,
            git_commands::git_conflict,
            git_commands::git_conflict_resolve,
            git_commands::git_stashes,
            git_commands::git_stash_change,
            git_commands::git_worktrees,
            git_commands::git_worktree_create,
            git_commands::git_worktree_open,
            git_commands::git_worktree_remove,
            git_commands::git_history,
            git_commands::git_history_files,
            git_commands::git_history_diff,
            settings::settings_load,
            settings::settings_save,
            terminal_commands::terminal_create,
            terminal_commands::terminal_write,
            terminal_commands::terminal_resize,
            terminal_commands::terminal_close,
            terminal_commands::terminal_list,
            terminal_commands::terminal_detect_agents,
            terminal_commands::terminal_install_docs,
            context_commands::context_list_sessions,
            context_commands::context_preview_handoff,
            context_commands::context_commit_handoff,
            context_commands::context_save_current,
            context_commands::context_delete_handoff,
            ai_commands::ai_generate_commit_message,
            ai_commands::ai_cancel_commit_message,
            ai_commands::ai_clear_cooldown,
            session_commands::session_fork_capabilities,
            session_commands::session_plan_fork,
            session_commands::session_attach_fork,
            session_commands::session_note_fork_session,
            session_commands::session_fork_lineage,
        ])
        .build(tauri::generate_context!())
        .expect("could not build GitWorkspace");
    app.run(|handle, event| {
        let workspace = handle.state::<Workspace>();
        match event {
            RunEvent::WindowEvent {
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if workspace.terminals.has_running() => {
                api.prevent_close();
                confirm_terminal_exit(handle);
            }
            RunEvent::ExitRequested { api, .. }
                if workspace.terminals.has_running()
                    && !handle
                        .state::<ExitConfirmation>()
                        .approved
                        .load(Ordering::Acquire) =>
            {
                api.prevent_exit();
                confirm_terminal_exit(handle);
            }
            RunEvent::Exit => {
                ai::shutdown();
                workspace.terminals.close_all();
            }
            _ => {}
        }
    });
}
