pub mod error;
pub mod postgres;
pub mod profiles;
pub mod query;
pub mod secrets;
pub mod session;
pub mod sql_span;
mod storage;

#[cfg(feature = "desktop")]
mod ipc;

#[cfg(feature = "desktop")]
pub fn run() {
    use std::sync::Arc;
    use tauri::Manager;

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&data)?;
            #[cfg(windows)]
            let secrets = Arc::new(secrets::WindowsSecrets);
            #[cfg(not(windows))]
            let secrets = Arc::new(secrets::MemorySecrets::default());
            app.manage(Arc::new(profiles::Profiles::open(
                &data.join("workspace.sqlite"),
                secrets,
            )?));
            app.manage(Arc::new(session::Sessions::default()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc::app_info,
            ipc::list_profiles,
            ipc::save_profile,
            ipc::test_connection,
            ipc::open_ca_file,
            ipc::resolve_statement,
            ipc::open_sql_file,
            ipc::save_sql_file,
            ipc::open_session,
            ipc::close_session,
            ipc::start_query,
            ipc::ack_rows,
            ipc::cancel_query,
        ])
        .run(tauri::generate_context!())
        .expect("run Rowquill desktop application");
}
