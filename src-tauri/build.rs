fn main() {
    #[cfg(feature = "desktop")]
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "app_info",
            "list_profiles",
            "save_profile",
            "test_connection",
            "resolve_statement",
            "open_sql_file",
            "save_sql_file",
            "open_ca_file",
            "open_session",
            "close_session",
            "start_query",
            "ack_rows",
            "cancel_query",
            "list_children",
            "search_objects",
            "preview_object",
            "export_result_csv",
            "release_result",
            "save_workspace",
            "restore_workspace",
            "list_history",
            "clear_history",
        ]),
    ))
    .expect("build Rowquill desktop permissions");
}
