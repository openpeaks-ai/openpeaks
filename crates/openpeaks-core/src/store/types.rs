//! Records the store persists and the UI receives. IDs are UUID strings.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::artifact::{ArtifactSpec, ResolvedVisual};
use crate::error::CoreError;
use crate::model::ModelProvider;
use crate::model::chat::{ChatRole, ContentBlock};
use crate::schedule::Schedule;
use crate::trainingpeaks::UploadReceipt;
use crate::workout::WorkoutDraft;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAthlete {
    pub athlete_id: u64,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInput {
    pub name: String,
    pub instructions: String,
    pub athletes: Vec<ProjectAthlete>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub athletes: Vec<ProjectAthlete>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub project_id: Option<String>,
    /// The scheduled task that started this conversation.
    pub task_id: Option<String>,
    pub title: String,
    pub provider: ModelProvider,
    pub unread: bool,
    /// Athletes attached to the first user message; empty when none.
    #[serde(default)]
    pub athletes: Vec<ProjectAthlete>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: String,
    pub conversation_id: String,
    pub seq: i64,
    pub role: ChatRole,
    pub blocks: Vec<ContentBlock>,
    /// Athletes the coach attached to this user message.
    #[serde(default)]
    pub athletes: Vec<ProjectAthlete>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub project_id: Option<String>,
    pub conversation_id: Option<String>,
    pub title: String,
    /// Starts at 1 and grows with each update; earlier versions are kept.
    pub version: u32,
    pub spec: ArtifactSpec,
    /// The data last resolved for this version.
    pub resolved: Vec<ResolvedVisual>,
    pub resolved_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A model the coach can turn on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub provider: ModelProvider,
    pub id: String,
    pub label: String,
    pub enabled: bool,
    /// `false` when the provider's latest list no longer has it.
    pub listed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskInput {
    pub project_id: Option<String>,
    pub title: String,
    pub prompt: String,
    pub provider: ModelProvider,
    pub model: String,
    pub schedule: Schedule,
    pub enabled: bool,
    /// Athletes the task query includes; empty uses the project's.
    #[serde(default)]
    pub athlete_ids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    #[serde(flatten)]
    pub input: TaskInput,
    /// `None` when disabled or when a one-off has run.
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run: Option<TaskRun>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
    /// The app quit or crashed during the run.
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRun {
    pub id: String,
    pub task_id: String,
    pub conversation_id: Option<String>,
    pub scheduled_for: DateTime<Utc>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub status: RunStatus,
    pub error: Option<String>,
}

/// Exactly what an approval uploads. Immutable once proposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkoutProposal {
    pub athlete_id: u64,
    pub athlete_name: String,
    pub day: NaiveDate,
    /// `HH:MM`, athlete-local.
    pub start_time: Option<String>,
    pub draft: WorkoutDraft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Uploading,
    Uploaded,
    Rejected,
    /// Nothing was created; the coach may approve again.
    Failed,
    /// The upload may have reached TrainingPeaks. Never resent.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub conversation_id: String,
    pub call_id: String,
    pub proposal: WorkoutProposal,
    pub status: ApprovalStatus,
    pub receipt: Option<UploadReceipt>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Project,
    Conversation,
    Artifact,
    Task,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub kind: SearchKind,
    pub id: String,
    pub title: String,
    pub snippet: String,
    #[serde(default)]
    pub context: String,
    pub project_id: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// How an attempted upload ended, for `Store::finish_approval`.
pub type UploadOutcome = Result<UploadReceipt, CoreError>;
