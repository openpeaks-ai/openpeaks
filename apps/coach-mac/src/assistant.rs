//! Tauri commands for the chat-first assistant surface: conversations, chat
//! runs, projects, artifacts, scheduled tasks, approvals, search and links.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use openpeaks_core::artifact;
use openpeaks_core::assistant::{RunSource, SendRequest};
use openpeaks_core::error::CoreError;
use openpeaks_core::events::{AssistantEvent, ChatSendResult, ConversationDetail};
use openpeaks_core::model::ModelProvider;
use openpeaks_core::schedule::Schedule;
use openpeaks_core::store::{
    Approval, ApprovalStatus, Artifact, Conversation, Project, ProjectInput, SearchHit, Task,
    TaskInput, TaskRun,
};
use openpeaks_core::telemetry::UsageEvent;
use openpeaks_core::workout::targetless_default_targets;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::AppState;

/// Accepts only absolute `https` links with a host. The error never echoes the URL.
fn validate_external_url(input: &str) -> Result<Url, CoreError> {
    let url = Url::parse(input)
        .map_err(|_| CoreError::Config("only https links can be opened".to_owned()))?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err(CoreError::Config(
            "only https links can be opened".to_owned(),
        ));
    }
    Ok(url)
}

/// Chooses where an export lands: the debug data-directory override, then the
/// system download directory, then `~/Downloads`.
fn export_dir(
    data_dir_override: Option<&Path>,
    download_dir: Option<&Path>,
    home_dir: Option<&Path>,
) -> Result<PathBuf, CoreError> {
    if let Some(dir) = data_dir_override {
        return Ok(dir.join("exports"));
    }
    if let Some(dir) = download_dir {
        return Ok(dir.to_path_buf());
    }
    home_dir
        .map(|home| home.join("Downloads"))
        .ok_or_else(|| CoreError::Config("could not resolve a downloads directory".to_owned()))
}

/// First unused path for `file_name` in `dir`: `name.ext`, `name (2).ext`, ...
fn unique_export_path(dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(file_name);
    let extension = path.extension().and_then(|value| value.to_str());
    let mut counter = 2u32;
    loop {
        let name = match extension {
            Some(extension) => format!("{stem} ({counter}).{extension}"),
            None => format!("{stem} ({counter})"),
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
        counter = counter.saturating_add(1);
    }
}

/// Resolves the directory exports land in for this app instance.
fn export_directory(app: &AppHandle) -> Result<PathBuf, CoreError> {
    #[cfg(debug_assertions)]
    let data_dir_override = crate::debug_data_dir();
    #[cfg(not(debug_assertions))]
    let data_dir_override: Option<PathBuf> = None;
    let download_dir = app.path().download_dir().ok();
    let home_dir = app.path().home_dir().ok();
    export_dir(
        data_dir_override.as_deref(),
        download_dir.as_deref(),
        home_dir.as_deref(),
    )
}

fn existing_file(path: &Path) -> Result<&Path, CoreError> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(CoreError::Config(
            "path must be an existing file".to_owned(),
        ))
    }
}

/// Creates `dir`, writes the export under a collision-free name and returns
/// the absolute path as a string.
fn write_export(dir: &Path, file_name: &str, content: &str) -> Result<String, CoreError> {
    std::fs::create_dir_all(dir).map_err(|err| {
        CoreError::Config(format!("could not create the export directory: {err}"))
    })?;
    let path = unique_export_path(dir, file_name);
    std::fs::write(&path, content)
        .map_err(|err| CoreError::Config(format!("could not write the export: {err}")))?;
    let absolute = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map_err(|err| CoreError::Config(format!("could not resolve the export path: {err}")))?
            .join(path)
    };
    Ok(absolute.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) async fn conversation_list(
    state: State<'_, AppState>,
) -> Result<Vec<Conversation>, CoreError> {
    state.store.list_conversations(None)
}

#[tauri::command]
pub(crate) async fn conversation_detail(
    id: String,
    state: State<'_, AppState>,
) -> Result<ConversationDetail, CoreError> {
    let conversation = state.store.get_conversation(&id)?;
    let messages = state.store.list_messages(&id)?;
    let artifacts = state.store.list_conversation_artifacts(&id)?;
    let approvals = state.store.list_approvals(&id)?;
    let run = state.engine.current_run(&id);
    let running = run.is_some();
    let run_id = run.as_ref().map(|(run_id, _)| run_id.clone());
    let started_at =
        run.map(|(_, started_at)| started_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    Ok(ConversationDetail {
        conversation,
        messages,
        artifacts,
        approvals,
        running,
        run_id,
        started_at,
    })
}

#[tauri::command]
pub(crate) async fn conversation_rename(
    id: String,
    title: String,
    state: State<'_, AppState>,
) -> Result<Conversation, CoreError> {
    let conversation = state.store.rename_conversation(&id, &title)?;
    (state.emit)(AssistantEvent::Conversation {
        conversation: conversation.clone(),
    });
    Ok(conversation)
}

#[tauri::command]
pub(crate) async fn conversation_move(
    id: String,
    project_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Conversation, CoreError> {
    let conversation = state.store.move_conversation(&id, project_id.as_deref())?;
    (state.emit)(AssistantEvent::Conversation {
        conversation: conversation.clone(),
    });
    Ok(conversation)
}

#[tauri::command]
pub(crate) async fn conversation_delete(
    id: String,
    state: State<'_, AppState>,
) -> Result<(), CoreError> {
    state.store.delete_conversation(&id)
}

#[tauri::command]
pub(crate) async fn conversation_mark_read(
    id: String,
    state: State<'_, AppState>,
) -> Result<Conversation, CoreError> {
    state.store.set_conversation_unread(&id, false)
}

#[tauri::command]
pub(crate) async fn chat_send(
    conversation_id: Option<String>,
    project_id: Option<String>,
    provider: ModelProvider,
    model: String,
    text: String,
    athlete_ids: Vec<u64>,
    state: State<'_, AppState>,
) -> Result<ChatSendResult, CoreError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CoreError::Config("message cannot be empty".to_owned()));
    }
    state.store.require_model_enabled(provider, &model)?;
    let engine = state.engine.clone();
    engine
        .send(
            SendRequest {
                conversation_id,
                project_id,
                provider,
                model,
                text: text.to_owned(),
                athlete_ids,
                source: RunSource::Chat,
            },
            state.emit.clone(),
        )
        .await
}

#[tauri::command]
pub(crate) fn chat_cancel(conversation_id: String, state: State<'_, AppState>) -> bool {
    state.engine.cancel(&conversation_id)
}

#[tauri::command]
pub(crate) async fn project_list(state: State<'_, AppState>) -> Result<Vec<Project>, CoreError> {
    state.store.list_projects()
}

#[tauri::command]
pub(crate) async fn project_save(
    id: Option<String>,
    input: ProjectInput,
    state: State<'_, AppState>,
) -> Result<Project, CoreError> {
    match id {
        Some(id) => state.store.update_project(&id, &input),
        None => state.store.create_project(&input),
    }
}

#[tauri::command]
pub(crate) async fn project_delete(
    id: String,
    state: State<'_, AppState>,
) -> Result<(), CoreError> {
    state.store.delete_project(&id)
}

#[tauri::command]
pub(crate) async fn artifact_list(
    project_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Artifact>, CoreError> {
    state.store.list_artifacts(project_id.as_deref())
}

#[tauri::command]
pub(crate) async fn artifact_refresh(
    id: String,
    state: State<'_, AppState>,
) -> Result<Artifact, CoreError> {
    let engine = state.engine.clone();
    engine.refresh_artifact(&id).await
}

#[tauri::command]
pub(crate) async fn artifact_compose_dashboard(
    title: String,
    artifact_ids: Vec<String>,
    athlete_id: u64,
    state: State<'_, AppState>,
) -> Result<Artifact, CoreError> {
    let engine = state.engine.clone();
    engine
        .compose_dashboard(&title, &artifact_ids, athlete_id)
        .await
}

#[tauri::command]
pub(crate) async fn artifact_compose_blockers(
    state: State<'_, AppState>,
) -> Result<HashMap<String, String>, CoreError> {
    let mut blockers = HashMap::new();
    for artifact in state.store.list_artifacts(None)? {
        if let Some(reason) = artifact::compose_blocker(&artifact.spec) {
            blockers.insert(artifact.id, reason);
        }
    }
    Ok(blockers)
}

#[tauri::command]
pub(crate) async fn artifact_set_athlete(
    id: String,
    athlete_id: u64,
    state: State<'_, AppState>,
) -> Result<Artifact, CoreError> {
    let engine = state.engine.clone();
    engine.set_dashboard_athlete(&id, athlete_id).await
}

#[tauri::command]
pub(crate) async fn artifact_delete(
    id: String,
    state: State<'_, AppState>,
) -> Result<(), CoreError> {
    state.store.delete_artifact(&id)
}

#[tauri::command]
pub(crate) async fn artifact_export(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, CoreError> {
    let artifact = state.store.get_artifact(&id)?;
    let (file_name, content) = artifact::export_text(&artifact);
    let dir = export_directory(&app)?;
    write_export(&dir, &file_name, &content)
}

#[tauri::command]
pub(crate) async fn artifact_export_html(
    title: String,
    html: String,
    app: AppHandle,
) -> Result<String, CoreError> {
    let dir = export_directory(&app)?;
    let file_name = format!("{}.html", artifact::safe_filename(&title));
    write_export(&dir, &file_name, &html)
}

#[tauri::command]
pub(crate) async fn reveal_path(path: String, app: AppHandle) -> Result<(), CoreError> {
    let path = PathBuf::from(path);
    let path = existing_file(&path)?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|_| CoreError::Config("could not reveal the file in Finder".to_owned()))?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn schedule_preview(schedule: Schedule) -> Result<Option<String>, CoreError> {
    let now = Utc::now();
    openpeaks_core::schedule::validate_at(&schedule, now)?;
    Ok(openpeaks_core::schedule::next_after(&schedule, now)
        .map(|next| next.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)))
}

#[tauri::command]
pub(crate) async fn task_list(state: State<'_, AppState>) -> Result<Vec<Task>, CoreError> {
    state.store.list_tasks()
}

#[tauri::command]
pub(crate) async fn task_save(
    id: Option<String>,
    input: TaskInput,
    state: State<'_, AppState>,
) -> Result<Task, CoreError> {
    let now = Utc::now();
    let saved = match &id {
        Some(id) => Some(state.store.get_task(id)?.input),
        None => None,
    };
    let keeps_saved_model =
        saved.is_some_and(|saved| saved.provider == input.provider && saved.model == input.model);
    if !keeps_saved_model {
        state
            .store
            .require_model_enabled(input.provider, &input.model)?;
    }
    match id {
        Some(id) => state.store.update_task(&id, &input, now),
        None => state.store.create_task(&input, now),
    }
}

#[tauri::command]
pub(crate) async fn task_delete(id: String, state: State<'_, AppState>) -> Result<(), CoreError> {
    state.store.delete_task(&id)
}

#[tauri::command]
pub(crate) async fn task_set_enabled(
    id: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<Task, CoreError> {
    let task = state.store.get_task(&id)?;
    let mut input = task.input;
    input.enabled = enabled;
    state.store.update_task(&id, &input, Utc::now())
}

#[tauri::command]
pub(crate) async fn task_run_now(
    id: String,
    state: State<'_, AppState>,
) -> Result<TaskRun, CoreError> {
    let task = state.store.get_task(&id)?;
    let run = state.store.start_task_run_now(&id, Utc::now())?;
    (state.emit)(AssistantEvent::TaskRun {
        task: task.clone(),
        run: run.clone(),
    });
    let engine = state.engine.clone();
    engine.run_scheduled(task, run.clone(), state.emit.clone());
    Ok(run)
}

#[tauri::command]
pub(crate) async fn task_runs(
    task_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<TaskRun>, CoreError> {
    state.store.list_task_runs(&task_id, 20)
}

#[tauri::command]
pub(crate) async fn approval_targets(
    approval_id: String,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, CoreError> {
    let approval = state.store.get_approval(&approval_id)?;
    let proposal = &approval.proposal;
    let context = state.tp.athlete_context(proposal.athlete_id).await.ok();
    let targets = targetless_default_targets(
        &proposal.draft,
        context.as_ref().map(|context| context.zones.as_slice()),
        context.as_ref().and_then(|context| context.ftp_watts),
    );
    Ok(serde_json::json!({ "steps": targets }))
}

#[tauri::command]
pub(crate) async fn approval_decide(
    id: String,
    approve: bool,
    state: State<'_, AppState>,
) -> Result<Approval, CoreError> {
    let approval = state.engine.decide_approval(&id, approve).await?;
    let event = match approval.status {
        ApprovalStatus::Uploaded | ApprovalStatus::Unknown => {
            approve.then_some(UsageEvent::WorkoutUploaded)
        }
        ApprovalStatus::Failed => approve.then_some(UsageEvent::WorkoutUploadFailed),
        ApprovalStatus::Pending | ApprovalStatus::Uploading | ApprovalStatus::Rejected => None,
    };
    if let Some(event) = event {
        state.telemetry.record(event, Utc::now().date_naive());
    }
    Ok(approval)
}

#[tauri::command]
pub(crate) async fn search(
    query: String,
    state: State<'_, AppState>,
) -> Result<Vec<SearchHit>, CoreError> {
    state.store.search(query.trim(), 30)
}

#[tauri::command]
pub(crate) async fn open_external(url: String, app: AppHandle) -> Result<(), CoreError> {
    let url = validate_external_url(&url)?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| CoreError::Config("could not open the system browser".to_owned()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_url_requires_https_and_host() {
        assert!(validate_external_url("https://example.com/path?q=1").is_ok());
        assert!(validate_external_url("http://example.com").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///tmp/x").is_err());
        assert!(validate_external_url("not a url").is_err());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("").is_err());
    }

    #[test]
    fn export_dir_prefers_override_then_downloads() {
        let override_dir = export_dir(
            Some(Path::new("/data")),
            Some(Path::new("/downloads")),
            Some(Path::new("/home/user")),
        )
        .unwrap();
        assert_eq!(override_dir, PathBuf::from("/data/exports"));

        let downloads = export_dir(
            None,
            Some(Path::new("/downloads")),
            Some(Path::new("/home/user")),
        )
        .unwrap();
        assert_eq!(downloads, PathBuf::from("/downloads"));

        let fallback = export_dir(None, None, Some(Path::new("/home/user"))).unwrap();
        assert_eq!(fallback, PathBuf::from("/home/user/Downloads"));

        assert!(export_dir(None, None, None).is_err());
    }

    #[test]
    fn write_export_avoids_overwriting_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("exports");
        let first = write_export(&target, "report.md", "one").unwrap();
        let second = write_export(&target, "report.md", "two").unwrap();
        let third = write_export(&target, "report.md", "three").unwrap();
        assert!(first.ends_with("report.md"));
        assert!(second.ends_with("report (2).md"));
        assert!(third.ends_with("report (3).md"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(&third).unwrap(), "three");
    }

    #[test]
    fn existing_file_accepts_only_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("export.html");
        std::fs::write(&file, "x").unwrap();
        assert!(existing_file(&file).is_ok());
        assert!(existing_file(dir.path()).is_err());
        assert!(existing_file(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn unique_export_path_handles_extensionless_names() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("export");
        std::fs::write(&first, "x").unwrap();
        let next = unique_export_path(dir.path(), "export");
        assert_eq!(next, dir.path().join("export (2)"));
    }
}
