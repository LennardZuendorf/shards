fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "shards_call",
            "shards_agent",
            "shards_open",
            "host_pick_vault",
            "shards_set_unsaved",
            "shards_setup_status",
            "shards_setup",
            "shards_pick_folder",
        ]),
    ))
    .unwrap_or_else(|e| panic!("tauri build: {e}"));
}
