//! The chat-first coaching assistant: the run loop, system prompt and tools.
//!
//! Model output is untrusted. Numbers come from `analytics`, artifacts hold
//! queries only, and nothing reaches TrainingPeaks without a stored approval
//! the coach clicks.

mod prompt;
mod tools;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDate, Utc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::analytics::{AthleteSessions, MetricQuery, resolve_range};
use crate::artifact::{
    Artifact, ArtifactSpec, ResolvedVisual, Visual, athlete_dashboard, bound_visuals, visuals,
};
use crate::dataset::{
    Coverage, DEFAULT_MAX_WORKOUTS, DataInput, DataSource, MAX_WORKOUTS, WorkoutRecord, build_laps,
    build_peaks, build_samples, build_workouts, build_zones, resolve_data_visual,
};
use crate::error::CoreError;
use crate::events::{AssistantEvent, ChatSendResult, RunEnd};
use crate::model::chat::{ChatMessage, ChatModel, ChatRequest, ChatRole, ContentBlock, StopReason};
use crate::model::{ModelProvider, WorkoutModel};
use crate::store::{
    Approval, ApprovalStatus, Conversation, Project, ProjectAthlete, RunStatus, Store, Task,
    TaskRun, UploadOutcome,
};
use crate::trainingpeaks::{Athlete, AthleteContext, TrainingPeaksClient, UploadReceipt};
use crate::workout::WorkoutDraft;

/// Event sink the app shell uses to forward `assistant-event` to the window.
pub type Emit = Arc<dyn Fn(AssistantEvent) + Send + Sync>;

/// Where a run came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunSource {
    Chat,
    Scheduled,
}

/// One `chat_send` request. `conversation_id: None` creates a conversation.
#[derive(Debug, Clone)]
pub struct SendRequest {
    pub conversation_id: Option<String>,
    /// Project for a newly created conversation.
    pub project_id: Option<String>,
    pub provider: ModelProvider,
    pub model: String,
    pub text: String,
    /// Athletes the coach attached to this message; empty uses the project's.
    pub athlete_ids: Vec<u64>,
    pub source: RunSource,
}

/// Why an athlete could not be read, for the note a coach sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnavailableKind {
    /// HTTP 403: this account cannot read the athlete.
    NoAccess,
    /// Timeouts, 5xx, 429 and other unreadable failures.
    Unreadable,
}

impl UnavailableKind {
    pub(crate) fn note(self, display_name: &str) -> String {
        match self {
            UnavailableKind::NoAccess => format!("Not included: {display_name} (no access)"),
            UnavailableKind::Unreadable => {
                format!("Not included: {display_name} (could not be read, try Refresh)")
            }
        }
    }
}

/// An athlete that could not be read during a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnavailableAthlete {
    pub athlete_id: u64,
    pub display_name: String,
    pub reason: String,
    pub kind: UnavailableKind,
}

pub(crate) const SIGN_IN_EXPIRED_TOOL_ERROR: &str =
    "your TrainingPeaks sign-in has expired; sign in again in Settings";

pub(crate) fn is_sign_in_expired(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::CredentialExpired
            | CoreError::TrainingPeaksSignedOut
            | CoreError::Request { status: 401, .. }
    )
}

/// Classifies an athlete read failure; expired sign-in aborts the whole read.
pub(crate) fn unavailable_athlete(
    athlete_id: u64,
    display_name: String,
    error: &CoreError,
) -> Result<UnavailableAthlete, CoreError> {
    if is_sign_in_expired(error) {
        return Err(error.clone());
    }
    let kind = match error {
        CoreError::Request { status: 403, .. } => UnavailableKind::NoAccess,
        _ => UnavailableKind::Unreadable,
    };
    Ok(UnavailableAthlete {
        athlete_id,
        display_name,
        reason: error.to_string(),
        kind,
    })
}

/// A display name that is always readable and never a numeric-id placeholder.
pub(crate) fn usable_display_name(athlete_id: u64, name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == format!("Athlete {athlete_id}") {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Chooses the roster display name, then the stored project name, then a
/// readable fallback. Never returns `Athlete <id>`.
pub(crate) fn display_name_for(
    athlete_id: u64,
    roster: &[Athlete],
    project: Option<&Project>,
) -> String {
    if let Some(name) = roster
        .iter()
        .find(|athlete| athlete.id == athlete_id)
        .and_then(|athlete| usable_display_name(athlete_id, &athlete.display_name))
    {
        return name;
    }
    if let Some(name) = project
        .and_then(|project| {
            project
                .athletes
                .iter()
                .find(|athlete| athlete.athlete_id == athlete_id)
        })
        .and_then(|athlete| usable_display_name(athlete_id, &athlete.display_name))
    {
        return name;
    }
    "Unknown athlete".to_owned()
}

/// Resolves attached athlete ids to stored id + display-name records.
pub(crate) async fn resolve_attached_athletes(
    store: &Store,
    tp: &TrainingPeaksClient,
    conversation: &Conversation,
    athlete_ids: &[u64],
) -> Vec<ProjectAthlete> {
    if athlete_ids.is_empty() {
        return Vec::new();
    }
    let project = project_for(store, conversation);
    let roster = tp.roster().await.unwrap_or_default();
    let mut unique: Vec<u64> = Vec::with_capacity(athlete_ids.len());
    for id in athlete_ids {
        if !unique.contains(id) {
            unique.push(*id);
        }
    }
    unique
        .into_iter()
        .map(|athlete_id| ProjectAthlete {
            athlete_id,
            display_name: display_name_for(athlete_id, &roster, project.as_ref()),
        })
        .collect()
}

/// Shared engine. One instance lives in the app state.
pub struct AssistantEngine {
    store: Arc<Store>,
    model: Arc<dyn ChatModel>,
    workouts: Arc<dyn WorkoutModel>,
    tp: Arc<TrainingPeaksClient>,
    runs: Mutex<HashMap<String, RunHandle>>,
}

struct RunHandle {
    run_id: String,
    started_at: DateTime<Utc>,
    cancel: CancellationToken,
}

struct RunGuard {
    engine: Arc<AssistantEngine>,
    conversation_id: String,
    active: bool,
}

impl RunGuard {
    fn new(engine: Arc<AssistantEngine>, conversation_id: String) -> Self {
        Self {
            engine,
            conversation_id,
            active: true,
        }
    }

    fn release(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let mut runs = match self.engine.runs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        runs.remove(&self.conversation_id);
    }

    /// Keeps the reserved slot but hands its release to the spawned run loop.
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        self.release();
    }
}

enum RunOutcome {
    Completed,
    Cancelled,
    Failed(String),
}

impl RunOutcome {
    fn end_status(&self) -> RunEnd {
        match self {
            RunOutcome::Completed => RunEnd::Completed,
            RunOutcome::Cancelled => RunEnd::Cancelled,
            RunOutcome::Failed(_) => RunEnd::Failed,
        }
    }

    fn error(&self) -> Option<String> {
        match self {
            RunOutcome::Failed(message) => Some(message.clone()),
            _ => None,
        }
    }
}

struct RunState {
    conversation: Conversation,
    run_id: String,
    provider: ModelProvider,
    model: String,
    source: RunSource,
    attached_athlete_ids: Vec<u64>,
    cancel: CancellationToken,
    emit: Emit,
}

const MAX_ROUNDS: usize = 12;
const CONTEXT_LIMIT_CHARS: usize = 180_000;
const KEEP_RECENT_MESSAGES: usize = 12;
const OMITTED_TOOL_RESULT: &str = "[older tool result omitted]";

impl AssistantEngine {
    pub fn new(
        store: Arc<Store>,
        model: Arc<dyn ChatModel>,
        workouts: Arc<dyn WorkoutModel>,
        tp: Arc<TrainingPeaksClient>,
    ) -> Self {
        Self {
            store,
            model,
            workouts,
            tp,
            runs: Mutex::new(HashMap::new()),
        }
    }

    /// Claims `conversation_id`'s run slot, returning a guard that releases it
    /// unless disarmed.
    fn reserve_run(
        self: &Arc<Self>,
        conversation_id: &str,
        run_id: &str,
        cancel: &CancellationToken,
    ) -> Result<RunGuard, CoreError> {
        let mut runs = match self.runs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if runs.contains_key(conversation_id) {
            return Err(CoreError::Conflict("a reply is already running".into()));
        }
        runs.insert(
            conversation_id.to_owned(),
            RunHandle {
                run_id: run_id.to_owned(),
                started_at: Utc::now(),
                cancel: cancel.clone(),
            },
        );
        drop(runs);
        Ok(RunGuard::new(Arc::clone(self), conversation_id.to_owned()))
    }

    /// Saves the user message (creating the conversation if needed), then
    /// runs the assistant on the tokio runtime and returns immediately. One
    /// run at a time per conversation: a second `send` while running fails
    /// with `CoreError::Conflict`.
    pub async fn send(
        self: &Arc<Self>,
        request: SendRequest,
        emit: Emit,
    ) -> Result<ChatSendResult, CoreError> {
        let run_id = Uuid::new_v4().to_string();
        let cancel = CancellationToken::new();
        // Reserve the conversation's single run slot before any await or write:
        // resolving roster names is a network round trip, and a second send
        // arriving meanwhile must conflict instead of slipping past and
        // persisting a message the run would never answer.
        let (mut conversation, is_new, reservation) = match &request.conversation_id {
            Some(conversation_id) => {
                let guard = self.reserve_run(conversation_id, &run_id, &cancel)?;
                let conversation = self.store.get_conversation(conversation_id)?;
                self.recover_unanswered_tool_calls(&conversation.id)?;
                (conversation, false, guard)
            }
            None => {
                let conversation = self.store.create_conversation(
                    request.project_id.as_deref(),
                    None,
                    request.provider,
                    "New chat",
                )?;
                let guard = self.reserve_run(&conversation.id, &run_id, &cancel)?;
                (conversation, true, guard)
            }
        };

        if is_new {
            emit(AssistantEvent::Conversation {
                conversation: conversation.clone(),
            });
        }

        let attached_athletes =
            resolve_attached_athletes(&self.store, &self.tp, &conversation, &request.athlete_ids)
                .await;
        let user_message = self.store.append_message_with_athletes(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: request.text.clone(),
            }],
            &attached_athletes,
        )?;

        if (conversation.title == "New chat" || conversation.title.is_empty())
            && let Some(title) = derive_title(&request.text)
        {
            conversation = self.store.rename_conversation(&conversation.id, &title)?;
            emit(AssistantEvent::Conversation {
                conversation: conversation.clone(),
            });
        }

        // The spawned run loop owns the slot from here and releases it.
        let mut reservation = reservation;
        reservation.disarm();

        let conversation_id = conversation.id.clone();
        let state = RunState {
            conversation,
            run_id: run_id.clone(),
            provider: request.provider,
            model: request.model,
            source: request.source,
            attached_athlete_ids: request.athlete_ids,
            cancel,
            emit: emit.clone(),
        };
        let engine = Arc::clone(self);
        let done_emit = emit.clone();
        let done_conversation_id = conversation_id.clone();
        let done_run_id = run_id.clone();
        tokio::spawn(async move {
            let outcome = engine.run_loop(state).await;
            done_emit(AssistantEvent::Done {
                conversation_id: done_conversation_id,
                run_id: done_run_id,
                status: outcome.end_status(),
                error: outcome.error(),
            });
        });

        Ok(ChatSendResult {
            conversation_id,
            run_id,
            user_message,
        })
    }

    /// Cancels the conversation's active run, if any; returns whether one was
    /// running. The run saves a partial message and emits `Done`.
    pub fn cancel(&self, conversation_id: &str) -> bool {
        let runs = match self.runs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        match runs.get(conversation_id) {
            Some(handle) => {
                let _ = &handle.run_id;
                handle.cancel.cancel();
                true
            }
            None => false,
        }
    }

    pub fn is_running(&self, conversation_id: &str) -> bool {
        let runs = match self.runs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        runs.contains_key(conversation_id)
    }

    /// The active run's id and start time for a conversation, if one is running.
    pub fn current_run(&self, conversation_id: &str) -> Option<(String, DateTime<Utc>)> {
        let runs = match self.runs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        runs.get(conversation_id)
            .map(|handle| (handle.run_id.clone(), handle.started_at))
    }

    fn persist_stopped(&self, state: &RunState) {
        const STOPPED: &str = "Stopped by you.";
        let already_stopped = self
            .store
            .list_messages(&state.conversation.id)
            .ok()
            .and_then(|messages| messages.last().cloned())
            .is_some_and(|last| {
                last.role == ChatRole::Assistant
                    && last.blocks.len() == 1
                    && matches!(
                        &last.blocks[0],
                        ContentBlock::Text { text } if text == STOPPED
                    )
            });
        if already_stopped {
            return;
        }
        let blocks = vec![ContentBlock::Text {
            text: STOPPED.to_owned(),
        }];
        if let Ok(message) =
            self.store
                .append_message(&state.conversation.id, ChatRole::Assistant, &blocks)
        {
            (state.emit)(AssistantEvent::Message {
                conversation_id: state.conversation.id.clone(),
                run_id: state.run_id.clone(),
                message,
            });
        }
    }

    /// Saves tool results gathered before cancellation, persists `Stopped by
    /// you.` and ends the run as cancelled.
    fn finish_cancelled_tools(
        &self,
        state: &RunState,
        tool_results: Vec<ContentBlock>,
    ) -> RunOutcome {
        let message =
            match self
                .store
                .append_message(&state.conversation.id, ChatRole::User, &tool_results)
            {
                Ok(message) => message,
                Err(error) => return RunOutcome::Failed(error.to_string()),
            };
        (state.emit)(AssistantEvent::Message {
            conversation_id: state.conversation.id.clone(),
            run_id: state.run_id.clone(),
            message,
        });
        self.persist_stopped(state);
        RunOutcome::Cancelled
    }

    /// Runs a scheduled task (created by `Store::start_due_runs`) in a new
    /// unread conversation linked to the task, emits events, then finishes
    /// the run in the store and emits `AssistantEvent::TaskRun`.
    pub fn run_scheduled(self: &Arc<Self>, task: Task, run: TaskRun, emit: Emit) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            engine.run_scheduled_inner(task, run, emit).await;
        });
    }

    async fn run_scheduled_inner(self: &Arc<Self>, task: Task, run: TaskRun, emit: Emit) {
        let conversation = match self.store.create_conversation(
            task.input.project_id.as_deref(),
            Some(&task.id),
            task.input.provider,
            &task.input.title,
        ) {
            Ok(conversation) => conversation,
            Err(error) => {
                self.finish_failed_scheduled(&task, &run, error, &emit);
                return;
            }
        };
        let conversation = match self.store.set_conversation_unread(&conversation.id, true) {
            Ok(conversation) => conversation,
            Err(error) => {
                self.finish_failed_scheduled(&task, &run, error, &emit);
                return;
            }
        };
        emit(AssistantEvent::Conversation {
            conversation: conversation.clone(),
        });

        let attached_athletes = resolve_attached_athletes(
            &self.store,
            &self.tp,
            &conversation,
            &task.input.athlete_ids,
        )
        .await;
        if let Err(error) = self.store.append_message_with_athletes(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: task.input.prompt.clone(),
            }],
            &attached_athletes,
        ) {
            self.finish_failed_scheduled(&task, &run, error, &emit);
            return;
        }

        let run_id = Uuid::new_v4().to_string();
        let cancel = CancellationToken::new();
        {
            let mut runs = match self.runs.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            runs.insert(
                conversation.id.clone(),
                RunHandle {
                    run_id: run_id.clone(),
                    started_at: Utc::now(),
                    cancel: cancel.clone(),
                },
            );
        }

        let conversation_id = conversation.id.clone();
        let state = RunState {
            conversation,
            run_id: run_id.clone(),
            provider: task.input.provider,
            model: task.input.model.clone(),
            source: RunSource::Scheduled,
            attached_athlete_ids: task.input.athlete_ids.clone(),
            cancel,
            emit: emit.clone(),
        };
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = engine.run_loop(state).await;
            let (status, run_error, done_status, done_error) = match &outcome {
                RunOutcome::Completed => (RunStatus::Succeeded, None, RunEnd::Completed, None),
                RunOutcome::Cancelled => (
                    RunStatus::Failed,
                    Some("cancelled".to_owned()),
                    RunEnd::Cancelled,
                    None,
                ),
                RunOutcome::Failed(message) => (
                    RunStatus::Failed,
                    Some(message.clone()),
                    RunEnd::Failed,
                    Some(message.clone()),
                ),
            };
            if let Ok(updated) = engine.store.set_conversation_unread(&conversation_id, true) {
                emit(AssistantEvent::Conversation {
                    conversation: updated,
                });
            }
            let finished = match engine.store.finish_task_run(
                &run.id,
                status,
                Some(&conversation_id),
                run_error.as_deref(),
                Utc::now(),
            ) {
                Ok(finished) => finished,
                Err(error) => {
                    emit(AssistantEvent::Done {
                        conversation_id: conversation_id.clone(),
                        run_id: run_id.clone(),
                        status: RunEnd::Failed,
                        error: Some(error.to_string()),
                    });
                    return;
                }
            };
            let updated_task = engine.store.get_task(&task.id).unwrap_or(task.clone());
            emit(AssistantEvent::TaskRun {
                task: updated_task,
                run: finished,
            });
            emit(AssistantEvent::Done {
                conversation_id,
                run_id,
                status: done_status,
                error: done_error,
            });
        });
    }

    fn finish_failed_scheduled(&self, task: &Task, run: &TaskRun, error: CoreError, emit: &Emit) {
        let message = error.to_string();
        let finished = match self.store.finish_task_run(
            &run.id,
            RunStatus::Failed,
            None,
            Some(&message),
            Utc::now(),
        ) {
            Ok(finished) => finished,
            Err(_) => TaskRun {
                id: run.id.clone(),
                task_id: run.task_id.clone(),
                conversation_id: None,
                scheduled_for: run.scheduled_for,
                started_at: run.started_at,
                finished_at: Some(Utc::now()),
                status: RunStatus::Failed,
                error: Some(message.clone()),
            },
        };
        let updated_task = self.store.get_task(&task.id).unwrap_or(task.clone());
        emit(AssistantEvent::TaskRun {
            task: updated_task,
            run: finished,
        });
    }

    /// Executes the coach's decision on an approval. Approve begins the upload
    /// atomically (only `Pending`/`Failed` may upload), uploads exactly the
    /// stored proposal, and records the outcome.
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        approve: bool,
    ) -> Result<Approval, CoreError> {
        let now = Utc::now();
        if !approve {
            return self.store.reject_approval(approval_id, now);
        }
        let approval = self.store.begin_approval(approval_id, now)?;
        let proposal = &approval.proposal;
        let outcome = self
            .tp
            .upload_workout(
                proposal.athlete_id,
                proposal.day,
                proposal.start_time.clone(),
                &proposal.draft,
            )
            .await;
        apply_upload_outcome(&self.store, &approval, &outcome)
    }

    /// Uploads a Builder draft bound to its source approval. The approval is
    /// claimed atomically before any network call, so a second Builder or chat
    /// upload for the same approval conflicts without posting.
    pub async fn upload_for_approval(
        &self,
        approval_id: &str,
        athlete_id: u64,
        day: NaiveDate,
        start_time: Option<String>,
        draft: &WorkoutDraft,
    ) -> Result<UploadReceipt, CoreError> {
        let approval = self.store.get_approval(approval_id)?;
        if approval.proposal.athlete_id != athlete_id || approval.proposal.day != day {
            return Err(CoreError::Config(
                "the upload does not match the proposal's athlete or day".into(),
            ));
        }
        let approval = self.store.begin_approval(approval_id, Utc::now())?;
        let outcome = self
            .tp
            .upload_workout(athlete_id, day, start_time, draft)
            .await;
        apply_upload_outcome(&self.store, &approval, &outcome)?;
        outcome
    }

    /// Recomputes an artifact's resolved data from fresh TrainingPeaks data.
    pub async fn refresh_artifact(&self, artifact_id: &str) -> Result<Artifact, CoreError> {
        let artifact = self.store.get_artifact(artifact_id)?;
        let resolved = resolve_visuals_with_tp(&self.tp, &bound_visuals(&artifact.spec)).await?;
        self.store
            .replace_artifact_data(&artifact, &artifact.spec, &resolved, Utc::now())
    }

    /// Creates an athlete dashboard from copies of the artifacts' visuals. It
    /// joins the artifacts' project when they all share one.
    pub async fn compose_dashboard(
        &self,
        title: &str,
        artifact_ids: &[String],
        athlete_id: u64,
    ) -> Result<Artifact, CoreError> {
        if title.trim().is_empty() {
            return Err(CoreError::Input("The dashboard needs a title.".into()));
        }
        let mut sources: Vec<Artifact> = Vec::with_capacity(artifact_ids.len());
        for id in artifact_ids {
            if !sources.iter().any(|source| source.id == *id) {
                sources.push(self.store.get_artifact(id)?);
            }
        }
        let copied: Vec<Visual> = sources
            .iter()
            .flat_map(|source| visuals(&source.spec).iter().cloned())
            .collect();
        let roster = self.tp.roster().await?;
        let athlete = roster_athlete(&roster, athlete_id)?;
        let spec = athlete_dashboard(copied, athlete, &roster)?;
        let resolved = resolve_athlete_dashboard(&self.tp, &spec).await?;
        let project_id = sources
            .first()
            .and_then(|source| source.project_id.as_deref())
            .filter(|id| {
                sources
                    .iter()
                    .all(|source| source.project_id.as_deref() == Some(*id))
            });
        self.store
            .create_artifact(project_id, None, title, &spec, &resolved, Utc::now())
    }

    /// Shows an athlete dashboard for another athlete. The stored athlete and
    /// data change together, only once the new data is computed.
    pub async fn set_dashboard_athlete(
        &self,
        artifact_id: &str,
        athlete_id: u64,
    ) -> Result<Artifact, CoreError> {
        let artifact = self.store.get_artifact(artifact_id)?;
        set_dashboard_athlete_with_tp(&self.tp, &self.store, &artifact, athlete_id).await
    }

    /// The athlete's current local date (from their TrainingPeaks time zone).
    pub async fn athlete_today(&self, athlete_id: u64) -> Result<NaiveDate, CoreError> {
        athlete_today_with_tp(&self.tp, athlete_id).await
    }

    /// Repairs a transcript left by a quit between saving an assistant tool
    /// call and its results: unanswered calls get interrupted tool results so
    /// the next provider request stays valid. Only a tail assistant message
    /// can be unanswered, because results are saved before the next round.
    fn recover_unanswered_tool_calls(&self, conversation_id: &str) -> Result<(), CoreError> {
        let messages = self.store.list_messages(conversation_id)?;
        let Some(last) = messages.last() else {
            return Ok(());
        };
        if last.role != ChatRole::Assistant {
            return Ok(());
        }
        let results: Vec<ContentBlock> = last
            .blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::ToolCall { id, .. } => Some(ContentBlock::ToolResult {
                    call_id: id.clone(),
                    content: "Interrupted when the app closed before this tool returned."
                        .to_owned(),
                    is_error: true,
                }),
                _ => None,
            })
            .collect();
        if results.is_empty() {
            return Ok(());
        }
        self.store
            .append_message(conversation_id, ChatRole::User, &results)?;
        Ok(())
    }

    async fn run_loop(self: &Arc<Self>, state: RunState) -> RunOutcome {
        let mut guard = RunGuard::new(Arc::clone(self), state.conversation.id.clone());
        let outcome = self.run_loop_inner(&state).await;
        guard.release();
        outcome
    }

    async fn run_loop_inner(&self, state: &RunState) -> RunOutcome {
        let scheduled = matches!(state.source, RunSource::Scheduled);
        let tool_specs = tools::specs(scheduled);
        let mut tool_state = tools::ToolState::default();

        for _round in 0..MAX_ROUNDS {
            let system = prompt::build(
                &self.store,
                &self.tp,
                &state.conversation,
                &state.attached_athlete_ids,
                state.provider,
                &state.model,
                scheduled,
            )
            .await;
            let stored = match self.store.list_messages(&state.conversation.id) {
                Ok(messages) => messages,
                Err(error) => return RunOutcome::Failed(error.to_string()),
            };
            let messages = build_chat_messages(&stored, state.provider, &state.model);
            let request = ChatRequest {
                model: state.model.clone(),
                system,
                messages,
                tools: tool_specs.clone(),
            };

            let live_text = Mutex::new(String::new());
            let on_text = |delta: &str| {
                (state.emit)(AssistantEvent::TextDelta {
                    conversation_id: state.conversation.id.clone(),
                    run_id: state.run_id.clone(),
                    delta: delta.to_owned(),
                });
                match live_text.lock() {
                    Ok(mut text) => text.push_str(delta),
                    Err(poisoned) => poisoned.into_inner().push_str(delta),
                }
            };

            let stream = self.model.stream_chat(state.provider, &request, &on_text);
            tokio::pin!(stream);
            let result = tokio::select! {
                biased;
                _ = state.cancel.cancelled() => None,
                result = &mut stream => Some(result),
            };

            let turn = match result {
                None => {
                    let partial = match live_text.lock() {
                        Ok(text) => text.clone(),
                        Err(poisoned) => poisoned.into_inner().clone(),
                    };
                    if !partial.is_empty() {
                        let blocks = vec![ContentBlock::Text { text: partial }];
                        if let Ok(message) = self.store.append_message(
                            &state.conversation.id,
                            ChatRole::Assistant,
                            &blocks,
                        ) {
                            (state.emit)(AssistantEvent::Message {
                                conversation_id: state.conversation.id.clone(),
                                run_id: state.run_id.clone(),
                                message,
                            });
                        }
                    }
                    self.persist_stopped(state);
                    return RunOutcome::Cancelled;
                }
                Some(Err(error)) => return RunOutcome::Failed(error.to_string()),
                Some(Ok(turn)) => turn,
            };

            let blocks = turn.blocks;
            let mut save_blocks = blocks.clone();
            if save_blocks.is_empty() && turn.stop_reason == StopReason::EndTurn {
                save_blocks.push(ContentBlock::Text {
                    text: String::new(),
                });
            }
            if !save_blocks.is_empty() {
                let message = match self.store.append_message(
                    &state.conversation.id,
                    ChatRole::Assistant,
                    &save_blocks,
                ) {
                    Ok(message) => message,
                    Err(error) => return RunOutcome::Failed(error.to_string()),
                };
                (state.emit)(AssistantEvent::Message {
                    conversation_id: state.conversation.id.clone(),
                    run_id: state.run_id.clone(),
                    message,
                });
            }

            let tool_calls: Vec<(String, String, serde_json::Value)> = blocks
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::ToolCall { id, name, input } => {
                        Some((id.clone(), name.clone(), input.clone()))
                    }
                    _ => None,
                })
                .collect();

            if turn.stop_reason != StopReason::ToolUse || tool_calls.is_empty() {
                return match turn.stop_reason {
                    StopReason::MaxTokens => RunOutcome::Failed(
                        "The reply stopped because of the model's length limit.".to_owned(),
                    ),
                    StopReason::Refusal => {
                        RunOutcome::Failed("The model declined this request.".to_owned())
                    }
                    _ => RunOutcome::Completed,
                };
            }

            let mut tool_results: Vec<ContentBlock> = Vec::with_capacity(tool_calls.len());
            for (index, (call_id, name, input)) in tool_calls.iter().enumerate() {
                let summary = tools::event_summary(name, input);
                (state.emit)(AssistantEvent::ToolStarted {
                    conversation_id: state.conversation.id.clone(),
                    run_id: state.run_id.clone(),
                    call_id: call_id.clone(),
                    name: name.clone(),
                    summary: summary.clone(),
                });

                if state.cancel.is_cancelled() {
                    (state.emit)(AssistantEvent::ToolFinished {
                        conversation_id: state.conversation.id.clone(),
                        run_id: state.run_id.clone(),
                        call_id: call_id.clone(),
                        name: name.clone(),
                        ok: false,
                        summary: "Cancelled".to_owned(),
                    });
                    push_cancelled_results(&mut tool_results, &tool_calls[index..]);
                    return self.finish_cancelled_tools(state, tool_results);
                }

                let context = tools::ToolContext {
                    store: &self.store,
                    tp: &self.tp,
                    workouts: self.workouts.as_ref(),
                    conversation: &state.conversation,
                    provider: state.provider,
                    model: &state.model,
                    scheduled,
                    run_id: &state.run_id,
                    emit: &state.emit,
                    cancel: &state.cancel,
                };
                // Let the running tool observe the cancel token and return its
                // result (partial for long queries) instead of dropping it.
                let cancelled_during_tool;
                match tools::execute(&context, &mut tool_state, call_id, name, input.clone()).await
                {
                    Ok(content) => {
                        let content = tools::cap_result(content);
                        (state.emit)(AssistantEvent::ToolFinished {
                            conversation_id: state.conversation.id.clone(),
                            run_id: state.run_id.clone(),
                            call_id: call_id.clone(),
                            name: name.clone(),
                            ok: true,
                            summary: summary.clone(),
                        });
                        tool_results.push(ContentBlock::ToolResult {
                            call_id: call_id.clone(),
                            content,
                            is_error: false,
                        });
                        cancelled_during_tool = state.cancel.is_cancelled();
                    }
                    Err(message) => {
                        let content = tools::cap_result(message);
                        cancelled_during_tool = state.cancel.is_cancelled();
                        (state.emit)(AssistantEvent::ToolFinished {
                            conversation_id: state.conversation.id.clone(),
                            run_id: state.run_id.clone(),
                            call_id: call_id.clone(),
                            name: name.clone(),
                            ok: false,
                            summary: if cancelled_during_tool {
                                "Cancelled".to_owned()
                            } else {
                                format!("Failed: {summary}")
                            },
                        });
                        tool_results.push(ContentBlock::ToolResult {
                            call_id: call_id.clone(),
                            content,
                            is_error: true,
                        });
                    }
                }
                if cancelled_during_tool {
                    push_cancelled_results(&mut tool_results, &tool_calls[index + 1..]);
                    return self.finish_cancelled_tools(state, tool_results);
                }
            }

            let message = match self.store.append_message(
                &state.conversation.id,
                ChatRole::User,
                &tool_results,
            ) {
                Ok(message) => message,
                Err(error) => return RunOutcome::Failed(error.to_string()),
            };
            (state.emit)(AssistantEvent::Message {
                conversation_id: state.conversation.id.clone(),
                run_id: state.run_id.clone(),
                message,
            });
        }

        RunOutcome::Failed("The assistant stopped after 12 tool rounds.".to_owned())
    }
}

/// Records one approval upload outcome with the single rule shared by chat
/// approval and Builder upload: success -> Uploaded; uncertain
/// (`CreatedUnverified`/`ReadbackMismatch`/transport) -> Unknown, never resent;
/// other errors (validation/config/4xx) -> Failed, retryable.
fn apply_upload_outcome(
    store: &Store,
    approval: &Approval,
    outcome: &UploadOutcome,
) -> Result<Approval, CoreError> {
    store.finish_approval(&approval.id, outcome, Utc::now())
}

const TITLE_MAX_WORDS: usize = 12;
const TITLE_MAX_CHARS: usize = 80;

fn push_cancelled_results(
    results: &mut Vec<ContentBlock>,
    calls: &[(String, String, serde_json::Value)],
) {
    for (call_id, _, _) in calls {
        results.push(ContentBlock::ToolResult {
            call_id: call_id.clone(),
            content: "Cancelled by the coach before this tool ran.".to_owned(),
            is_error: true,
        });
    }
}

fn derive_title(text: &str) -> Option<String> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut title = String::new();
    let mut truncated = false;
    for (index, word) in words.iter().enumerate() {
        if index == TITLE_MAX_WORDS {
            truncated = true;
            break;
        }
        let extra = word.chars().count() + usize::from(!title.is_empty());
        if title.chars().count() + extra > TITLE_MAX_CHARS {
            truncated = true;
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    if title.is_empty() {
        // A single word longer than the budget keeps its prefix, marked as cut.
        title = words
            .first()
            .copied()
            .unwrap_or_default()
            .chars()
            .take(TITLE_MAX_CHARS - 1)
            .collect();
        truncated = true;
    }
    if truncated {
        while title.chars().count() + 1 > TITLE_MAX_CHARS {
            title.pop();
        }
        title.push('…');
    }
    (!title.is_empty()).then_some(title)
}

fn build_chat_messages(
    stored: &[crate::store::StoredMessage],
    provider: ModelProvider,
    model: &str,
) -> Vec<ChatMessage> {
    let mut messages: Vec<ChatMessage> = Vec::new();
    for message in stored {
        let blocks: Vec<ContentBlock> = message
            .blocks
            .iter()
            .filter(|block| match block {
                ContentBlock::Opaque {
                    provider: block_provider,
                    model: block_model,
                    ..
                } => *block_provider == provider && block_model == model,
                _ => true,
            })
            .cloned()
            .collect();
        if blocks.is_empty() {
            continue;
        }
        if let Some(last) = messages.last_mut()
            && last.role == message.role
        {
            last.blocks.extend(blocks);
            continue;
        }
        messages.push(ChatMessage {
            role: message.role,
            blocks,
        });
    }
    trim_context(&mut messages);
    messages
}

fn serialized_size(messages: &[ChatMessage]) -> usize {
    serde_json::to_string(messages)
        .map(|value| value.len())
        .unwrap_or(0)
}

fn trim_context(messages: &mut [ChatMessage]) {
    let mut total = serialized_size(messages);
    if total <= CONTEXT_LIMIT_CHARS {
        return;
    }
    let editable_end = messages.len().saturating_sub(KEEP_RECENT_MESSAGES);
    for message_index in 0..editable_end {
        if total <= CONTEXT_LIMIT_CHARS {
            break;
        }
        let block_count = messages[message_index].blocks.len();
        for block_index in 0..block_count {
            if total <= CONTEXT_LIMIT_CHARS {
                break;
            }
            if let ContentBlock::ToolResult { content, .. } =
                &mut messages[message_index].blocks[block_index]
                && content != OMITTED_TOOL_RESULT
            {
                *content = OMITTED_TOOL_RESULT.to_owned();
                total = serialized_size(messages);
            }
        }
    }
}

pub(crate) fn roster_athlete(
    roster: &[Athlete],
    athlete_id: u64,
) -> Result<ProjectAthlete, CoreError> {
    roster
        .iter()
        .find(|athlete| athlete.id == athlete_id)
        .map(|athlete| ProjectAthlete {
            athlete_id: athlete.id,
            display_name: athlete.display_name.clone(),
        })
        .ok_or_else(|| CoreError::NotFound("athlete on the TrainingPeaks roster".into()))
}

/// Resolves an athlete dashboard, failing when no visual could be computed so
/// callers never store a dashboard that shows only errors.
pub(crate) async fn resolve_athlete_dashboard(
    tp: &TrainingPeaksClient,
    spec: &ArtifactSpec,
) -> Result<Vec<ResolvedVisual>, CoreError> {
    let resolved = resolve_visuals_with_tp(tp, &bound_visuals(spec)).await?;
    if resolved.iter().all(|visual| visual.error.is_some())
        && let Some(message) = resolved.iter().find_map(|visual| visual.error.clone())
    {
        return Err(CoreError::Config(message));
    }
    Ok(resolved)
}

/// Shared by the engine and the assistant tool.
pub(crate) async fn set_dashboard_athlete_with_tp(
    tp: &TrainingPeaksClient,
    store: &Store,
    artifact: &Artifact,
    athlete_id: u64,
) -> Result<Artifact, CoreError> {
    let ArtifactSpec::AthleteDashboard { visuals, .. } = &artifact.spec else {
        return Err(CoreError::Config(
            "only dashboards with an athlete selector can switch athlete".into(),
        ));
    };
    let athlete = roster_athlete(&tp.roster().await?, athlete_id)?;
    let spec = ArtifactSpec::AthleteDashboard {
        athlete,
        visuals: visuals.clone(),
    };
    let resolved = resolve_athlete_dashboard(tp, &spec).await?;
    store.replace_artifact_data(artifact, &spec, &resolved, Utc::now())
}

/// The athlete's current local date via a TrainingPeaks context fetch.
pub(crate) async fn athlete_today_with_tp(
    tp: &TrainingPeaksClient,
    athlete_id: u64,
) -> Result<NaiveDate, CoreError> {
    let context = tp.athlete_context(athlete_id).await?;
    local_today(&context)
}

pub(crate) fn local_today(context: &AthleteContext) -> Result<NaiveDate, CoreError> {
    let tz: chrono_tz::Tz = context
        .time_zone
        .parse()
        .map_err(|_| CoreError::schema("athlete-settings", "invalid timeZone"))?;
    Ok(Utc::now().with_timezone(&tz).date_naive())
}

/// Fetches calendar sessions over an inclusive day range in chunks of 90 days.
pub(crate) async fn fetch_calendar_range(
    tp: &TrainingPeaksClient,
    athlete_id: u64,
    zones: &[crate::workout::AthleteZoneSet],
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<crate::trainingpeaks::CalendarSession>, CoreError> {
    let mut sessions = Vec::new();
    let mut chunk_start = start;
    while chunk_start <= end {
        let chunk_end = std::cmp::min(chunk_start + chrono::Duration::days(89), end);
        let mut chunk = tp
            .calendar_sessions(athlete_id, chunk_start, chunk_end, zones)
            .await?;
        sessions.append(&mut chunk);
        chunk_start = chunk_end + chrono::Duration::days(1);
    }
    Ok(sessions)
}

/// Resolves visuals from fresh TrainingPeaks data (shared by tools and refresh).
/// Metric-query visuals read calendar sessions; data visuals read workout
/// records (workouts, peaks, zones, laps, samples) through the dataset engine.
pub(crate) async fn resolve_visuals_with_tp(
    tp: &TrainingPeaksClient,
    visuals: &[Visual],
) -> Result<Vec<ResolvedVisual>, CoreError> {
    if visuals.is_empty() {
        return Ok(Vec::new());
    }
    let mut slots: Vec<Option<ResolvedVisual>> = vec![None; visuals.len()];
    let metric_indices: Vec<usize> = visuals
        .iter()
        .enumerate()
        .filter(|(_, visual)| visual.data.is_none())
        .map(|(index, _)| index)
        .collect();
    let data_indices: Vec<usize> = visuals
        .iter()
        .enumerate()
        .filter(|(_, visual)| visual.data.is_some())
        .map(|(index, _)| index)
        .collect();
    if !metric_indices.is_empty() {
        let metric_visuals: Vec<Visual> = metric_indices
            .iter()
            .map(|index| visuals[*index].clone())
            .collect();
        let resolved = resolve_metric_visuals_with_tp(tp, &metric_visuals).await?;
        for (slot, visual) in metric_indices.into_iter().zip(resolved) {
            slots[slot] = Some(visual);
        }
    }
    if !data_indices.is_empty() {
        let mut cache = DataResolveCache::default();
        for index in data_indices {
            let resolved = resolve_data_visual_with_tp(tp, &mut cache, &visuals[index]).await?;
            slots[index] = Some(resolved);
        }
    }
    Ok(slots
        .into_iter()
        .map(|slot| slot.expect("every visual is resolved"))
        .collect())
}

async fn resolve_metric_visuals_with_tp(
    tp: &TrainingPeaksClient,
    visuals: &[Visual],
) -> Result<Vec<ResolvedVisual>, CoreError> {
    if visuals.is_empty() {
        return Ok(Vec::new());
    }
    let mut athlete_ids: Vec<u64> = Vec::new();
    for visual in visuals {
        for query in &visual.queries {
            for athlete_id in &query.athlete_ids {
                if !athlete_ids.contains(athlete_id) {
                    athlete_ids.push(*athlete_id);
                }
            }
        }
    }
    if athlete_ids.is_empty() {
        return Ok(visuals
            .iter()
            .map(|visual| ResolvedVisual {
                title: visual.title.clone(),
                view: visual.view,
                results: Vec::new(),
                table: None,
                encoding: visual.encoding.clone(),
                error: Some("No athletes selected".to_owned()),
            })
            .collect());
    }

    let roster = match tp.roster().await {
        Ok(roster) => roster,
        Err(error) if is_sign_in_expired(&error) => return Err(error),
        Err(_) => Vec::new(),
    };
    let mut contexts: Vec<(u64, AthleteContext)> = Vec::with_capacity(athlete_ids.len());
    let mut unavailable: Vec<UnavailableAthlete> = Vec::new();
    for athlete_id in &athlete_ids {
        match tp.athlete_context(*athlete_id).await {
            Ok(context) => contexts.push((*athlete_id, context)),
            Err(error) => unavailable.push(unavailable_athlete(
                *athlete_id,
                display_name_for(*athlete_id, &roster, None),
                &error,
            )?),
        }
    }
    let Some((_, first_context)) = contexts.first() else {
        let notes: Vec<String> = unavailable
            .iter()
            .map(|athlete| athlete.kind.note(&athlete.display_name))
            .collect();
        let message = format!("No accessible athletes: {}", notes.join("; "));
        return Ok(visuals
            .iter()
            .map(|visual| ResolvedVisual {
                title: visual.title.clone(),
                view: visual.view,
                results: Vec::new(),
                table: None,
                encoding: visual.encoding.clone(),
                error: Some(message.clone()),
            })
            .collect());
    };
    let today = local_today(first_context)?;

    let mut min_start: Option<NaiveDate> = None;
    let mut max_end: Option<NaiveDate> = None;
    for visual in visuals {
        for query in &visual.queries {
            let (start, end) = resolve_range(query.range, today);
            min_start = Some(match min_start {
                Some(current) => std::cmp::min(current, start),
                None => start,
            });
            max_end = Some(match max_end {
                Some(current) => std::cmp::max(current, end),
                None => end,
            });
        }
    }
    let start = min_start.unwrap_or(today) - chrono::Duration::days(180);
    let end = std::cmp::max(max_end.unwrap_or(today), today);

    let mut athletes: Vec<AthleteSessions> = Vec::with_capacity(contexts.len());
    for (athlete_id, context) in &contexts {
        match fetch_calendar_range(tp, *athlete_id, &context.zones, start, end).await {
            Ok(sessions) => athletes.push(AthleteSessions {
                athlete_id: *athlete_id,
                display_name: display_name_for(*athlete_id, &roster, None),
                sessions,
            }),
            Err(error) => unavailable.push(unavailable_athlete(
                *athlete_id,
                display_name_for(*athlete_id, &roster, None),
                &error,
            )?),
        }
    }
    let available_ids: Vec<u64> = athletes.iter().map(|a| a.athlete_id).collect();
    if athletes.is_empty() {
        let notes: Vec<String> = unavailable
            .iter()
            .map(|athlete| athlete.kind.note(&athlete.display_name))
            .collect();
        let message = format!("No accessible athletes: {}", notes.join("; "));
        return Ok(visuals
            .iter()
            .map(|visual| ResolvedVisual {
                title: visual.title.clone(),
                view: visual.view,
                results: Vec::new(),
                table: None,
                encoding: visual.encoding.clone(),
                error: Some(message.clone()),
            })
            .collect());
    }

    Ok(visuals
        .iter()
        .map(|visual| {
            let mut query_notes: Vec<Vec<String>> = Vec::with_capacity(visual.queries.len());
            let mut all_unavailable = false;
            let adjusted_queries: Vec<MetricQuery> = visual
                .queries
                .iter()
                .map(|query| {
                    let notes: Vec<String> = unavailable
                        .iter()
                        .filter(|athlete| query.athlete_ids.contains(&athlete.athlete_id))
                        .map(|athlete| athlete.kind.note(&athlete.display_name))
                        .collect();
                    let mut adjusted = query.clone();
                    adjusted
                        .athlete_ids
                        .retain(|athlete_id| available_ids.contains(athlete_id));
                    if adjusted.athlete_ids.is_empty() && !query.athlete_ids.is_empty() {
                        all_unavailable = true;
                    }
                    query_notes.push(notes);
                    adjusted
                })
                .collect();
            let adjusted_visual = Visual {
                title: visual.title.clone(),
                view: visual.view,
                queries: adjusted_queries,
                data: None,
                encoding: visual.encoding.clone(),
            };
            let mut resolved = crate::artifact::resolve_visual(&adjusted_visual, &athletes, today);
            for (index, result) in resolved.results.iter_mut().enumerate() {
                if let Some(notes) = query_notes.get(index) {
                    result.notes.extend(notes.iter().cloned());
                }
            }
            if resolved.error.is_some() && all_unavailable {
                let notes: Vec<String> = query_notes
                    .iter()
                    .flat_map(|notes| notes.iter().cloned())
                    .collect();
                resolved.error = Some(format!("No accessible athletes: {}", notes.join("; ")));
            }
            resolved
        })
        .collect())
}

/// Per-call caches shared by the data visuals of one resolution.
#[derive(Default)]
pub(crate) struct DataResolveCache {
    roster: Option<Vec<Athlete>>,
    contexts: HashMap<u64, AthleteContext>,
}

/// Loads the records a data query needs and returns them as engine input,
/// with the query's scope (athletes, range, disciplines, workout ids) applied
/// to the tables that `run_query` reads.
struct LoadedData {
    input: DataInput,
    today: NaiveDate,
    coverage: Coverage,
    /// What the loaded records can and cannot show (unreadable or unrecorded
    /// channels), carried to the tool result and the visual notes.
    notes: Vec<String>,
}

enum LoadError {
    /// Sign-in expired or a failure that aborts the whole run.
    Fatal(CoreError),
    /// A per-visual error (no accessible athletes, limits, fetch failure).
    Message(String),
}

impl From<LoadError> for CoreError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Fatal(error) => error,
            LoadError::Message(message) => CoreError::Config(message),
        }
    }
}

async fn load_data(
    tp: &TrainingPeaksClient,
    cache: &mut DataResolveCache,
    data: &crate::dataset::DataQuery,
) -> Result<LoadedData, LoadError> {
    if cache.roster.is_none() {
        let roster = match tp.roster().await {
            Ok(roster) => roster,
            Err(error) if is_sign_in_expired(&error) => return Err(LoadError::Fatal(error)),
            Err(_) => Vec::new(),
        };
        cache.roster = Some(roster);
    }
    let roster = cache.roster.clone().unwrap_or_default();
    let mut unique_ids: Vec<u64> = Vec::new();
    for athlete_id in &data.athlete_ids {
        if !unique_ids.contains(athlete_id) {
            unique_ids.push(*athlete_id);
        }
    }
    let mut contexts: Vec<(u64, AthleteContext)> = Vec::with_capacity(unique_ids.len());
    let mut unavailable: Vec<UnavailableAthlete> = Vec::new();
    for athlete_id in &unique_ids {
        if let Some(context) = cache.contexts.get(athlete_id) {
            contexts.push((*athlete_id, context.clone()));
            continue;
        }
        match tp.athlete_context(*athlete_id).await {
            Ok(context) => {
                cache.contexts.insert(*athlete_id, context.clone());
                contexts.push((*athlete_id, context));
            }
            Err(error) => match unavailable_athlete(
                *athlete_id,
                display_name_for(*athlete_id, &roster, None),
                &error,
            ) {
                Ok(entry) => unavailable.push(entry),
                Err(fatal) => return Err(LoadError::Fatal(fatal)),
            },
        }
    }
    let Some((_, first_context)) = contexts.first() else {
        let notes: Vec<String> = unavailable
            .iter()
            .map(|athlete| athlete.kind.note(&athlete.display_name))
            .collect();
        return Err(LoadError::Message(format!(
            "No accessible athletes: {}",
            notes.join("; ")
        )));
    };
    let today = local_today(first_context).map_err(LoadError::Fatal)?;
    let (start, end) = resolve_range(data.range, today);

    let mut records: Vec<WorkoutRecord> = Vec::new();
    for (athlete_id, _) in &contexts {
        let name = display_name_for(*athlete_id, &roster, None);
        let rows = match fetch_raw_calendar(tp, *athlete_id, start, end).await {
            Ok(rows) => rows,
            Err(error) => {
                match unavailable_athlete(*athlete_id, name, &error) {
                    Ok(entry) => unavailable.push(entry),
                    Err(fatal) => return Err(LoadError::Fatal(fatal)),
                }
                continue;
            }
        };
        match crate::trainingpeaks::workout_data::parse_workouts(
            &serde_json::Value::Array(rows),
            *athlete_id,
            &name,
            start,
            end,
        ) {
            Ok(mut list) => records.append(&mut list),
            Err(error) => match unavailable_athlete(*athlete_id, name, &error) {
                Ok(entry) => unavailable.push(entry),
                Err(fatal) => return Err(LoadError::Fatal(fatal)),
            },
        }
    }

    let scoped: Vec<WorkoutRecord> = records
        .iter()
        .filter(|record| {
            (data.workout_ids.is_empty() || data.workout_ids.contains(&record.workout_id))
                && (data.disciplines.is_empty() || data.disciplines.contains(&record.discipline))
        })
        .cloned()
        .collect();
    let limit = data
        .max_workouts
        .unwrap_or(DEFAULT_MAX_WORKOUTS)
        .min(MAX_WORKOUTS);
    if scoped.len() > limit as usize {
        return Err(LoadError::Message(format!(
            "{} completed workouts matched; at most {limit} are allowed (narrow the range or disciplines, pass workout_ids, or raise max_workouts up to {MAX_WORKOUTS})",
            scoped.len()
        )));
    }

    let mut input = DataInput::empty();
    input.workouts =
        build_workouts(&records).map_err(|error| LoadError::Message(error.to_string()))?;
    let mut missing_detail = 0usize;
    let mut sample_notes: Vec<String> = Vec::new();
    if data.source != DataSource::Workouts {
        let need_details = matches!(data.source, DataSource::Zones);
        let need_detaildata = matches!(
            data.source,
            DataSource::Peaks | DataSource::Laps | DataSource::Samples
        );
        let mut peaks = Vec::new();
        let mut zones = Vec::new();
        let mut laps = Vec::new();
        let mut samples = Vec::new();
        let mut trace_workouts = 0usize;
        let mut unreadable_traces = 0usize;
        let mut power_workouts = 0usize;
        let mut heart_rate_workouts = 0usize;
        let mut both_workouts = 0usize;
        let mut paired_workouts = 0usize;
        for record in &scoped {
            let mut details = None;
            if need_details {
                match tp
                    .workout_details(record.athlete_id, record.workout_id)
                    .await
                {
                    Ok(value) => details = Some(value),
                    Err(error) if is_sign_in_expired(&error) => {
                        return Err(LoadError::Fatal(error));
                    }
                    Err(CoreError::Request {
                        status: 403 | 404, ..
                    }) => missing_detail += 1,
                    Err(error) => {
                        return Err(LoadError::Message(format!(
                            "Could not read workout details: {error}"
                        )));
                    }
                }
            }
            let mut detaildata = None;
            if need_detaildata {
                match crate::trainingpeaks::workout_data::detaildata_cached(
                    tp,
                    record.athlete_id,
                    record.workout_id,
                    record.last_modified.as_deref(),
                )
                .await
                {
                    Ok(value) => detaildata = Some(value),
                    Err(error) if is_sign_in_expired(&error) => {
                        return Err(LoadError::Fatal(error));
                    }
                    Err(CoreError::Request {
                        status: 403 | 404, ..
                    }) => missing_detail += 1,
                    Err(error) => {
                        return Err(LoadError::Message(format!(
                            "Could not read workout data: {error}"
                        )));
                    }
                }
            }
            let (p, z, l, s) = crate::trainingpeaks::workout_data::parse_workout_data(
                details.as_ref(),
                detaildata.as_ref(),
                record.athlete_id,
                &record.athlete,
                record.workout_id,
                record.day,
                record.discipline,
            );
            if data.source == DataSource::Samples {
                let channel = crate::trainingpeaks::workout_data::sample_channel_coverage(
                    detaildata.as_ref(),
                );
                if channel.has_samples {
                    trace_workouts += 1;
                    if (channel.declared > 0 && channel.mapped == 0)
                        || channel.lists_unmapped_reading
                    {
                        unreadable_traces += 1;
                    }
                }
                let power = s.iter().any(|row| row.power_w.is_some());
                let heart_rate = s.iter().any(|row| row.heart_rate_bpm.is_some());
                power_workouts += usize::from(power);
                heart_rate_workouts += usize::from(heart_rate);
                if power && heart_rate {
                    both_workouts += 1;
                    if s.iter()
                        .any(|row| row.power_w.is_some() && row.heart_rate_bpm.is_some())
                    {
                        paired_workouts += 1;
                    }
                }
            }
            peaks.extend(p);
            zones.extend(z);
            laps.extend(l);
            samples.extend(s);
        }
        if data.source == DataSource::Samples && !scoped.is_empty() {
            let readable = trace_workouts - unreadable_traces;
            if unreadable_traces > 0 {
                sample_notes.push(format!(
                    "Recorded trace channels could not be read for {unreadable_traces} of {trace_workouts} workout(s) with samples; this is a read problem, not missing athlete data"
                ));
            }
            if trace_workouts == 0 {
                sample_notes.push(format!(
                    "{} workout(s) in this scope have no recorded sample trace",
                    scoped.len()
                ));
            }
            if readable > 0 && power_workouts == 0 {
                sample_notes.push(format!(
                    "Power is not recorded in the {readable} readable recorded trace(s)"
                ));
            }
            if readable > 0 && heart_rate_workouts == 0 {
                sample_notes.push(format!(
                    "Heart rate is not recorded in the {readable} readable recorded trace(s)"
                ));
            }
            if both_workouts > 0 && paired_workouts == 0 {
                sample_notes.push(format!(
                    "{both_workouts} workout(s) record power and heart rate, but never on the same sample row"
                ));
            }
        }
        input.peaks = build_peaks(&peaks).map_err(|error| LoadError::Message(error.to_string()))?;
        input.zones = build_zones(&zones).map_err(|error| LoadError::Message(error.to_string()))?;
        input.laps = build_laps(&laps).map_err(|error| LoadError::Message(error.to_string()))?;
        input.samples =
            build_samples(&samples).map_err(|error| LoadError::Message(error.to_string()))?;
    }

    let mut missing: Vec<String> = unavailable
        .iter()
        .map(|athlete| format!("{}: {}", athlete.display_name, athlete.reason))
        .collect();
    if missing_detail > 0 {
        missing.push(format!(
            "{missing_detail} workout(s) had no recorded detail data"
        ));
    }
    Ok(LoadedData {
        input,
        today,
        coverage: Coverage {
            requested_athletes: unique_ids.len() as u32,
            included_athletes: contexts.len() as u32,
            missing,
        },
        notes: sample_notes,
    })
}

/// Runs a data query directly (for the `query_data` tool) and returns its table.
pub(crate) async fn query_data_with_tp(
    tp: &TrainingPeaksClient,
    cache: &mut DataResolveCache,
    query: &crate::dataset::DataQuery,
) -> Result<crate::dataset::DataTable, CoreError> {
    let loaded = load_data(tp, cache, query).await?;
    let mut table = crate::dataset::run_query(query, &loaded.input, loaded.today)?;
    table.coverage = Some(loaded.coverage);
    table.notes.extend(loaded.notes);
    Ok(table)
}

fn failed_visual(visual: &Visual, message: String) -> ResolvedVisual {
    ResolvedVisual {
        title: visual.title.clone(),
        view: visual.view,
        results: Vec::new(),
        table: None,
        encoding: visual.encoding.clone(),
        error: Some(message),
    }
}

/// Raw calendar rows for an athlete over an inclusive day range, in 90-day chunks.
async fn fetch_raw_calendar(
    tp: &TrainingPeaksClient,
    athlete_id: u64,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<serde_json::Value>, CoreError> {
    let mut rows = Vec::new();
    let mut chunk_start = start;
    while chunk_start <= end {
        let chunk_end = std::cmp::min(chunk_start + chrono::Duration::days(89), end);
        let value = tp.calendar(athlete_id, chunk_start, chunk_end).await?;
        if let Some(list) = value.as_array() {
            rows.extend(list.iter().cloned());
        }
        chunk_start = chunk_end + chrono::Duration::days(1);
    }
    Ok(rows)
}

/// Resolves one data visual (source records + query engine + encoding check).
async fn resolve_data_visual_with_tp(
    tp: &TrainingPeaksClient,
    cache: &mut DataResolveCache,
    visual: &Visual,
) -> Result<ResolvedVisual, CoreError> {
    let Some(data) = &visual.data else {
        return Ok(failed_visual(
            visual,
            "this visual has no data query".into(),
        ));
    };
    if !visual.queries.is_empty() {
        return Ok(failed_visual(
            visual,
            "a visual takes either queries (calendar metrics) or data + encoding (workout data), not both".into(),
        ));
    }
    if visual.encoding.is_none() {
        return Ok(failed_visual(
            visual,
            "data visuals require encoding: { x: \"<column>\", y: [\"<column>\", ...] }".into(),
        ));
    }
    if data.athlete_ids.is_empty() {
        return Ok(failed_visual(visual, "No athletes selected".into()));
    }
    match load_data(tp, cache, data).await {
        Ok(loaded) => {
            let mut resolved =
                resolve_data_visual(visual, &loaded.input, loaded.today, Some(loaded.coverage));
            if let Some(table) = &mut resolved.table {
                table.notes.extend(loaded.notes);
            }
            Ok(resolved)
        }
        Err(LoadError::Fatal(error)) => Err(error),
        Err(LoadError::Message(message)) => Ok(failed_visual(visual, message)),
    }
}

/// Reads a project for the system prompt, ignoring a missing project.
pub(crate) fn project_for(store: &Store, conversation: &Conversation) -> Option<Project> {
    conversation
        .project_id
        .as_deref()
        .and_then(|project_id| store.get_project(project_id).ok())
}

/// Formats an `ApprovalStatus` in the same snake_case form the UI sees.
pub(crate) fn approval_status_name(status: ApprovalStatus) -> &'static str {
    match status {
        ApprovalStatus::Pending => "pending",
        ApprovalStatus::Uploading => "uploading",
        ApprovalStatus::Uploaded => "uploaded",
        ApprovalStatus::Rejected => "rejected",
        ApprovalStatus::Failed => "failed",
        ApprovalStatus::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_title_is_a_short_message_topic_without_athlete_prefix() {
        assert_eq!(derive_title("   \n "), None);
        assert_eq!(
            derive_title("\n  \nHello coach\nsecond line"),
            Some("Hello coach".to_owned())
        );
        assert_eq!(
            derive_title("Hello   coach\tand\nsecond line"),
            Some("Hello coach and".to_owned())
        );
        assert_eq!(
            derive_title("completed TSS"),
            Some("completed TSS".to_owned())
        );
        let twelve =
            derive_title("one two three four five six seven eight nine ten eleven twelve thirteen")
                .unwrap();
        assert_eq!(
            twelve,
            "one two three four five six seven eight nine ten eleven twelve…"
        );
        let long = derive_title(&format!("prefix {}", "word ".repeat(80))).unwrap();
        assert!(long.chars().count() <= TITLE_MAX_CHARS);
        assert_eq!(long.split_whitespace().count(), TITLE_MAX_WORDS);
        assert!(long.ends_with('…'));
        let full_line =
            derive_title("completed TSS for the whole block and more words here").unwrap();
        assert_eq!(
            full_line,
            "completed TSS for the whole block and more words here"
        );
        let long_word = derive_title(&format!("{} tail", "A".repeat(300))).unwrap();
        assert_eq!(long_word.chars().count(), TITLE_MAX_CHARS);
        assert_eq!(long_word, format!("{}…", "A".repeat(TITLE_MAX_CHARS - 1)));
        // Fit at a word boundary under the character limit.
        let boundary = derive_title(&format!("{} tail", "a".repeat(75))).unwrap();
        assert_eq!(boundary, format!("{} tail", "a".repeat(75)));
        assert_eq!(boundary.chars().count(), TITLE_MAX_CHARS);
        let cut = derive_title(&format!("{} tail", "a".repeat(76))).unwrap();
        assert_eq!(cut, format!("{}…", "a".repeat(76)));
        let words = derive_title(&"abcd ".repeat(30)).unwrap();
        assert!(words.chars().count() <= TITLE_MAX_CHARS);
        assert_eq!(words.split_whitespace().count(), 12);
        assert!(words.ends_with('…'));
    }
}
