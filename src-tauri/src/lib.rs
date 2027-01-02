pub mod audit;
#[cfg(any(feature = "desktop", test))]
mod background_refresh;
pub mod backup;
pub mod catalog;
pub mod column_filters;
mod console_safety;
#[cfg(any(feature = "desktop", test))]
mod dashboards;
pub mod data_tools;
mod deadline;
pub mod debugger;
pub mod driver;
mod editor_catalog;
mod entra;
pub mod error;
pub mod export;
mod favorites;
pub mod git_workspace;
pub mod hover;
mod impact;
mod index_advisor;
pub mod join_completion;
pub mod masking;
pub mod monitor;
pub mod outline;
pub mod postgres;
#[cfg(any(feature = "desktop", test))]
mod presets;
#[cfg(test)]
mod production_tests;
pub mod profiles;
pub mod query;
pub(crate) mod query_builder;
mod review;
pub mod roles;
pub mod run_history;
pub mod schema_tools;
pub mod secrets;
pub mod session;
mod sql_actions;
pub mod sql_assist;
#[cfg(any(feature = "desktop", test))]
mod sql_generate;
pub mod sql_ide;
mod sql_parameters;
pub mod sql_span;
pub mod ssh;
mod storage;
mod table_designer;
pub mod targets;
#[cfg(any(feature = "desktop", test))]
mod templates;
mod transaction_events;
#[cfg(any(feature = "desktop", test))]
mod view_rules;
pub mod workspace;
pub mod write_policy;
#[cfg(any(feature = "desktop", test))]
mod xlsx;

#[cfg(feature = "desktop")]
mod ipc;
#[cfg(feature = "desktop")]
mod ipc_backup;
#[cfg(feature = "desktop")]
mod ipc_cross_source;
#[cfg(feature = "desktop")]
mod ipc_data_management;
#[cfg(feature = "desktop")]
mod ipc_debugger;
#[cfg(feature = "desktop")]
mod ipc_design_advice;
#[cfg(feature = "desktop")]
mod ipc_designs;
#[cfg(feature = "desktop")]
mod ipc_entra;
#[cfg(feature = "desktop")]
mod ipc_management;
#[cfg(feature = "desktop")]
mod ipc_operations;
#[cfg(feature = "desktop")]
mod ipc_safety;
#[cfg(feature = "desktop")]
mod ipc_tools;

#[cfg(feature = "desktop")]
pub fn run() {
    use std::sync::Arc;
    use tauri::Manager;

    // Tauri shares reqwest with the Entra client on desktop.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let acceptance = std::env::var_os("ROWQUILL_ACCEPTANCE_WORKSPACE");
    let mut builder = tauri::Builder::default();
    // Two instances overwrite each other's drafts. Acceptance runs use their own workspace.
    if acceptance.is_none() {
        // Must stay the first plugin, so a second start exits before anything else runs.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                if let Some(sessions) = webview.try_state::<Arc<session::Sessions>>() {
                    sessions.close_owner(webview.label());
                }
                if let Some(jobs) = webview.try_state::<ipc_management::SearchJobs>() {
                    jobs.close_owner(webview.label());
                }
                if let Some(jobs) = webview.try_state::<ipc_backup::BackupJobs>() {
                    jobs.close_owner(webview.label());
                }
                if let Some(jobs) = webview.try_state::<ipc_data_management::DataManagementJobs>() {
                    jobs.close_owner(webview.label());
                }
                if let Some(jobs) = webview.try_state::<ipc_debugger::DebuggerJobs>() {
                    jobs.close_owner(webview.label());
                }
                if let Some(jobs) = webview.try_state::<background_refresh::RefreshJobs>() {
                    jobs.close_owner(webview.label());
                }
                if let Some(safety) = webview.try_state::<write_policy::Safety>() {
                    safety.close_owner(webview.label());
                }
            }
        })
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            if acceptance.is_some()
                && let Some(window) = app.get_webview_window("main")
            {
                use webkit2gtk::{SettingsExt, WebViewExt};
                window.with_webview(|webview| {
                    if let Some(settings) = webview.inner().settings() {
                        settings.set_enable_write_console_messages_to_stdout(true);
                    }
                })?;
            }
            let data = match acceptance {
                Some(path) => {
                    let path = std::path::PathBuf::from(path);
                    if !path.is_absolute() || !path.is_dir() {
                        return Err(Box::new(error::AppError::new(
                            "acceptance_workspace",
                            "Choose an existing absolute directory for the acceptance workspace.",
                            false,
                        )));
                    }
                    path
                }
                None => app.path().app_local_data_dir()?,
            };
            std::fs::create_dir_all(&data)?;
            #[cfg(any(windows, target_os = "macos"))]
            let secrets = Arc::new(secrets::NativeSecrets);
            #[cfg(not(any(windows, target_os = "macos")))]
            let secrets = Arc::new(secrets::MemorySecrets::default());
            app.manage(Arc::new(profiles::Profiles::open(
                &data.join("workspace.sqlite"),
                secrets,
            )?));
            app.manage(Arc::new(session::Sessions::default()));
            app.manage(catalog::Catalog::default());
            app.manage(ipc::HoverRequests::default());
            let workspace = workspace::Workspace::open(&data.join("workspace.sqlite"))?;
            workspace.interrupt_pending_runs()?;
            let safety = write_policy::Safety::new(workspace.clone());
            let watchdog = safety.clone();
            tauri::async_runtime::spawn(async move {
                let mut timer = tokio::time::interval(std::time::Duration::from_secs(2));
                timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    timer.tick().await;
                    watchdog.tick();
                }
            });
            app.manage(safety);
            app.manage(workspace);
            app.manage(ipc::OpenedSqlFiles::default());
            app.manage(Arc::new(export::ResultCache::default()));
            app.manage(ipc::WorkbookExports::default());
            app.manage(ipc_tools::ImportDraft::default());
            app.manage(ipc_management::SearchJobs::default());
            app.manage(ipc_backup::BackupJobs::default());
            app.manage(ipc_data_management::DataManagementJobs::default());
            app.manage(ipc_tools::ExportJobs::default());
            app.manage(ipc_operations::GitSelection::default());
            app.manage(background_refresh::RefreshJobs::default());
            app.manage(ipc_cross_source::CrossSourceJobs::default());
            app.manage(ipc_debugger::DebuggerJobs::default());
            app.manage(ipc_entra::EntraJobs::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc::app_info,
            ipc_management::prepare_database_search,
            ipc_management::run_database_search,
            ipc_management::cancel_database_search,
            ipc_management::list_database_roles,
            ipc_management::preview_database_grant,
            ipc_backup::prepare_database_backup,
            ipc_backup::run_database_backup,
            ipc_backup::cancel_database_backup,
            ipc_designs::access_diagram_layout,
            ipc_designs::export_diagram,
            ipc_designs::build_query_draft,
            ipc_designs::access_query_design,
            ipc_design_advice::preview_table_design,
            ipc_design_advice::open_table_design_draft,
            ipc_design_advice::advise_plan_indexes,
            ipc_design_advice::open_index_advice_draft,
            ipc_data_management::data_management_table,
            ipc_data_management::preview_data_generator,
            ipc_data_management::apply_data_generator,
            ipc_data_management::save_data_generator_script,
            ipc_data_management::preview_data_transfer,
            ipc_data_management::apply_data_transfer,
            ipc_data_management::cancel_data_transfer,
            ipc_data_management::data_transfer_progress,
            ipc::list_profiles,
            ipc::save_profile,
            ipc::test_connection,
            ipc_safety::safety_settings,
            ipc_safety::save_safety_settings,
            ipc_safety::release_hidden_data,
            ipc_safety::safety_status,
            ipc_safety::safety_target,
            ipc_safety::list_audit,
            ipc_safety::clear_audit,
            ipc_safety::export_audit,
            ipc_entra::begin_entra_sign_in,
            ipc_entra::finish_entra_sign_in,
            ipc_entra::open_entra_verification,
            ipc_entra::cancel_entra_sign_in,
            ipc_entra::forget_entra_sign_in,
            ipc_entra::remove_connection,
            ipc::open_ca_file,
            ipc::choose_ssh_file,
            ipc::choose_sqlite_file,
            ipc::resolve_statement,
            ipc::query_parameter_names,
            ipc::parameter_presets,
            ipc::query_templates,
            ipc::open_sql_file,
            ipc::sql_file_unchanged,
            ipc_operations::choose_git_workspace,
            ipc_operations::git_workspace_status,
            ipc_operations::git_workspace_diff,
            ipc_operations::open_git_sql,
            ipc_operations::inspect_server_activity,
            ipc_operations::prepare_refresh,
            ipc_operations::run_refresh,
            ipc_operations::cancel_refresh,
            ipc_operations::dashboards,
            ipc_cross_source::preview_cross_source,
            ipc_cross_source::run_cross_source,
            ipc_cross_source::cancel_cross_source,
            ipc_debugger::prepare_plpgsql_debugger,
            ipc_debugger::start_plpgsql_debugger,
            ipc_debugger::act_plpgsql_debugger,
            ipc_debugger::stop_plpgsql_debugger,
            ipc_debugger::close_plpgsql_debugger,
            ipc::save_sql_file,
            ipc::open_session,
            ipc::close_session,
            ipc::session_alive,
            ipc::transaction_status,
            ipc::start_query,
            ipc::prepare_write,
            ipc::transaction_action,
            ipc::explain_query,
            ipc::cancel_explain,
            ipc::ack_rows,
            ipc::cancel_query,
            ipc::list_children,
            ipc::search_objects,
            ipc::catalog_revision,
            ipc::complete_sql,
            ipc::describe_sql_symbol,
            ipc::cancel_sql_hover,
            ipc::inspect_sql,
            ipc::sql_outline,
            ipc::rename_sql_symbol,
            ipc::format_sql,
            ipc::get_object_details,
            ipc::preview_object,
            ipc_tools::load_schema,
            ipc_tools::generate_table_sql,
            ipc_tools::compare_schemas,
            ipc_tools::compare_table_data,
            ipc_tools::preview_table_import,
            ipc_tools::discard_table_import,
            ipc_tools::apply_table_import,
            ipc_tools::export_table_csv,
            ipc_tools::cancel_table_export,
            ipc::browse_table,
            ipc::apply_table_edits,
            ipc::export_result_csv,
            ipc::export_result_xlsx,
            ipc::cancel_result_xlsx,
            ipc::export_result_text,
            ipc::release_result,
            ipc::save_workspace,
            ipc::restore_workspace,
            ipc::productivity_settings,
            ipc::grid_preferences,
            ipc::view_rules,
            ipc::change_favorite,
            ipc::save_grid_pins,
            ipc::save_productivity_settings,
            ipc::save_plan,
            ipc::list_plans,
            ipc::load_plan,
            ipc::delete_plan,
            ipc::list_history,
            ipc::clear_history,
        ])
        .run(tauri::generate_context!())
        .expect("run RowQuill desktop application");
}
