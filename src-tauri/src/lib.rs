mod ai;
mod commands;
mod context;
mod git;
mod lsp;
mod mobile_companion;
mod orchestration;
mod repository;
mod scheduler;
mod session;
mod settings;
mod setup;
mod state;
mod terminal;
mod watcher;

use commands::{
    ai as ai_commands, context as context_commands, failover as failover_commands,
    git as git_commands, pull_requests as pr_commands, repository as repository_commands, schedule as schedule_commands, search as search_commands, session as session_commands, setup as setup_commands,
    terminal as terminal_commands,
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
        .message("앱을 종료하면 실행 중인 터미널이 닫히고 Auto Agent 작업은 일시 중지됩니다.")
        .title("Flowdeck 종료")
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
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            app.manage(ExitConfirmation {
                pending: AtomicBool::new(false),
                approved: AtomicBool::new(false),
            });
            app.manage(Workspace::new());
            app.manage(setup::Jobs::default());
            app.manage(lsp::catalog::Installs::default());
            app.manage(mobile_companion::MobileCompanion::default());
            app.manage(mobile_companion::MobileTerminals::default());
            match app
                .path()
                .app_data_dir()
                .map_err(|error| error.to_string())
                .and_then(|path| {
                    let directory = path.join("auto-agent");
                    orchestration::Manager::open(directory.clone()).map(|manager| (manager, directory))
                })
            {
                Ok((manager, directory)) => {
                    app.manage(manager);
                    match scheduler::Scheduler::open(directory) {
                        Ok(scheduler) => {
                            app.manage(scheduler);
                        }
                        Err(error) => tracing::error!(%error, "scheduler store"),
                    }
                }
                Err(error) => tracing::error!(%error, "auto agent journal"),
            }
            if let Err(error) = repository_commands::restore(app.handle()) {
                tracing::error!(%error, "workspace restore");
            }
            if app.try_state::<orchestration::Manager>().is_some() {
                orchestration::Manager::monitor_usage(app.handle().clone());
            }
            if app.try_state::<scheduler::Scheduler>().is_some() {
                scheduler::Scheduler::spawn(app.handle().clone());
            }
            mobile_companion::resume(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            mobile_companion::mobile_companion_status,
            mobile_companion::mobile_companion_start,
            mobile_companion::mobile_companion_set_origin,
            mobile_companion::mobile_companion_open_approval,
            mobile_companion::mobile_companion_open_tailscale,
            mobile_companion::mobile_companion_pair,
            mobile_companion::mobile_companion_revoke,
            mobile_companion::mobile_companion_set_terminal,
            mobile_companion::mobile_companion_set_preview,
            mobile_companion::mobile_companion_stop,
            mobile_companion::mobile_companion_set_web,
            mobile_companion::mobile_companion_set_direct_only,
            mobile_companion::mobile_companion_invite,
            mobile_companion::mobile_companion_decide,
            mobile_companion::mobile_companion_remove_device,
            mobile_companion::mobile_companion_rename_device,
            commands::agent_review::agent_review_load,
            commands::agent_review::agent_review_save,
            commands::agent_review::agent_review_renames,
            commands::review_delivery::deliver_diff_review,
            repository_commands::repository_add,
            repository_commands::repository_list,
            repository_commands::repository_validate,
            repository_commands::repository_remove,
            repository_commands::repository_activate,
            repository_commands::repository_rename,
            repository_commands::repository_list_directory,
            repository_commands::repository_preview_file,
            repository_commands::repository_save_file,
            repository_commands::repository_open_file,
            repository_commands::repository_open_folder,
            search_commands::search_files,
            search_commands::search_text,
            lsp::editor_lsp_server,
            lsp::editor_lsp_install,
            lsp::editor_lsp_start,
            lsp::editor_lsp_send,
            lsp::editor_lsp_stop,
            lsp::editor_lsp_resolve_file,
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
            pr_commands::pr_remotes,
            pr_commands::pr_list,
            pr_commands::pr_branches,
            pr_commands::pr_compare,
            pr_commands::pr_compare_file,
            pr_commands::pr_detail,
            pr_commands::pr_diff,
            pr_commands::pr_open,
            pr_commands::pr_create,
            pr_commands::pr_publish,
            pr_commands::pr_post_review,
            pr_commands::pr_merge,
            pr_commands::pr_ai_draft,
            pr_commands::pr_ai_review,
            settings::settings_load,
            settings::settings_save,
            failover_commands::failover_get_settings,
            failover_commands::failover_update_settings,
            failover_commands::notification_test,
            failover_commands::notification_test_webhook,
            failover_commands::failover_get_agent_status,
            failover_commands::failover_refresh_agent_status,
            failover_commands::failover_list_tasks,
            failover_commands::failover_list_approvals,
            failover_commands::failover_answer_approval,
            failover_commands::failover_answer_question,
            failover_commands::failover_create_task,
            failover_commands::failover_resume,
            failover_commands::failover_pause,
            failover_commands::failover_set_task_automation,
            failover_commands::failover_cancel,
            failover_commands::failover_switch_agent,
            failover_commands::failover_list_models,
            failover_commands::failover_read_attachment,
            failover_commands::failover_checkout_busy,
            failover_commands::failover_create_task_in_worktree,
            setup_commands::setup_check,
            setup_commands::setup_run,
            setup_commands::setup_cancel,
            failover_commands::failover_read_context,
            failover_commands::failover_read_output,
            failover_commands::failover_delete_task,
            schedule_commands::schedule_workspace_path,
            schedule_commands::schedule_workspace_prepare,
            schedule_commands::schedule_list,
            schedule_commands::schedule_create,
            schedule_commands::schedule_update,
            schedule_commands::schedule_set_enabled,
            schedule_commands::schedule_delete,
            schedule_commands::schedule_run_now,
            schedule_commands::schedule_resolve_missed,
            schedule_commands::schedule_executions,
            schedule_commands::schedule_preview,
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
            session_commands::session_fork_capabilities,
            session_commands::session_plan_fork,
            session_commands::session_attach_fork,
            session_commands::session_note_fork_session,
            session_commands::session_fork_lineage,
        ])
        .build(tauri::generate_context!())
        .expect("could not build Flowdeck");
    app.run(|handle, event| {
        let workspace = handle.state::<Workspace>();
        let managed = handle.try_state::<orchestration::Manager>();
        let running = || {
            workspace.terminals.has_running()
                || managed.as_ref().is_some_and(|state| state.has_running())
        };
        match event {
            RunEvent::WindowEvent {
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if running() => {
                api.prevent_close();
                confirm_terminal_exit(handle);
            }
            RunEvent::ExitRequested { api, .. }
                if running()
                    && !handle
                        .state::<ExitConfirmation>()
                        .approved
                        .load(Ordering::Acquire) =>
            {
                api.prevent_exit();
                confirm_terminal_exit(handle);
            }
            RunEvent::Exit => {
                tauri::async_runtime::block_on(
                    handle.state::<mobile_companion::MobileCompanion>().close(),
                );
                handle.state::<mobile_companion::MobileTerminals>().close_all();
                if let Some(manager) = managed {
                    manager.shutdown();
                }
                ai::shutdown();
                workspace.language_servers.close_all();
                workspace.terminals.close_all();
            }
            _ => {}
        }
    });
}
