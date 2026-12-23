const COMMANDS: &[&str] = &[
    "trainingpeaks_status",
    "trainingpeaks_sign_in",
    "trainingpeaks_sign_out",
    "athlete_context",
    "athlete_calendar",
    "completed_session_eco",
    "summarize_calendar",
    "model_status",
    "model_sign_in",
    "model_sign_out",
    "cancel_model_sign_in",
    "build_draft",
    "analyze_draft",
    "upload_workout",
    "whisper_status",
    "whisper_download",
    "whisper_cancel_download",
    "dictation_start",
    "dictation_stop",
    "dictation_cancel",
    "telemetry_status",
    "set_telemetry_enabled",
    "record_usage",
    "update_status",
    "check_for_updates",
    "install_update",
    "set_automatic_updates",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
