//! Provider-neutral streaming chat with tool calls.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ModelProvider;
use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        call_id: String,
        content: String,
        is_error: bool,
    },
    /// A provider item (for example encrypted reasoning) that must be returned
    /// unchanged to the model that wrote it and is dropped for any other.
    Opaque {
        provider: ModelProvider,
        #[serde(default = "untagged_opaque_model")]
        model: String,
        value: Value,
    },
}

/// Items saved before models were selectable all came from this one.
fn untagged_opaque_model() -> String {
    "gpt-6.2-sol".to_owned()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub blocks: Vec<ContentBlock>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatRequest {
    /// Provider's model id.
    pub model: String,
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
}

/// One complete assistant turn, blocks in provider order.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatTurn {
    pub blocks: Vec<ContentBlock>,
    pub stop_reason: StopReason,
}

/// Streams one assistant turn. Dropping the future cancels the request.
#[async_trait::async_trait]
pub trait ChatModel: Send + Sync {
    /// `on_text` receives visible text increments in order.
    async fn stream_chat(
        &self,
        provider: ModelProvider,
        request: &ChatRequest,
        on_text: &(dyn for<'a> Fn(&'a str) + Send + Sync),
    ) -> Result<ChatTurn, CoreError>;
}
