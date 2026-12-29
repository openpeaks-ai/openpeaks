//! Shapes exchanged with the app shell: Tauri command results and the
//! `assistant-event` payload the UI listens to.

use serde::{Deserialize, Serialize};

use crate::artifact::Artifact;
use crate::store::{Approval, Conversation, StoredMessage, Task, TaskRun};

/// Everything the chat view needs to open a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationDetail {
    pub conversation: Conversation,
    pub messages: Vec<StoredMessage>,
    pub artifacts: Vec<Artifact>,
    pub approvals: Vec<Approval>,
    /// Whether a run is active in this conversation right now.
    pub running: bool,
    /// The active run's id, when one is running.
    pub run_id: Option<String>,
    /// When the active run started, RFC3339 UTC.
    pub started_at: Option<String>,
}

/// Returned by `chat_send` right after the user message is saved; the answer
/// streams as `AssistantEvent`s carrying the same `run_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSendResult {
    pub conversation_id: String,
    pub run_id: String,
    pub user_message: StoredMessage,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEnd {
    Completed,
    Cancelled,
    Failed,
}

/// Emitted as `assistant-event` to the main window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssistantEvent {
    TextDelta {
        conversation_id: String,
        run_id: String,
        delta: String,
    },
    ToolStarted {
        conversation_id: String,
        run_id: String,
        call_id: String,
        name: String,
        /// Short human-readable description of what the tool is doing.
        summary: String,
    },
    ToolFinished {
        conversation_id: String,
        run_id: String,
        call_id: String,
        name: String,
        ok: bool,
        summary: String,
    },
    /// A long-running tool reporting how far it has read.
    ToolProgress {
        conversation_id: String,
        run_id: String,
        call_id: String,
        summary: String,
    },
    /// A message was persisted (completed assistant turn or tool-result turn).
    Message {
        conversation_id: String,
        run_id: String,
        message: StoredMessage,
    },
    Approval {
        conversation_id: String,
        run_id: String,
        approval: Approval,
    },
    Artifact {
        conversation_id: String,
        run_id: String,
        artifact: Artifact,
    },
    /// A conversation was created or changed (title, unread, project, deleted).
    Conversation { conversation: Conversation },
    Done {
        conversation_id: String,
        run_id: String,
        status: RunEnd,
        error: Option<String>,
    },
    /// A scheduled task started or finished a run.
    TaskRun { task: Task, run: TaskRun },
}
