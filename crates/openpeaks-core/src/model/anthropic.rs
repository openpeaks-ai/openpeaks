//! Direct non-streaming Anthropic Messages call with the shared draft tool.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};

use super::chat::{ChatRequest, ChatRole, ChatTurn, ContentBlock, StopReason};
use super::codex::{event_data, next_event, trailing_event};
use super::service::parse_tool_arguments;
use super::{DraftResult, ModelProvider, OAuthManager, ProviderAccess};
use crate::error::{CoreError, ModelFailure};

const ENDPOINT: &str = "anthropic-messages";
const SYSTEM_IDENTITY: &str = "You are Claude Code, Anthropic's official CLI for Claude.";
const TOOL_NAME: &str = "workout_draft";
const TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const DRAFT_MAX_TOKENS: u64 = 16_000;

pub struct AnthropicClient {
    oauth: Arc<OAuthManager>,
}

impl AnthropicClient {
    pub fn new(oauth: Arc<OAuthManager>) -> Self {
        Self { oauth }
    }

    pub async fn complete(&self, model: &str, prompt: &str) -> Result<DraftResult, CoreError> {
        let endpoints = self.oauth.endpoints();
        endpoints.check_origin(&endpoints.anthropic_messages)?;
        let body = request_body(model, prompt);
        let body_bytes = serde_json::to_vec(&body).expect("JSON value encodes");
        let url = endpoints.anthropic_messages.clone();

        let mut access = self.oauth.access(ModelProvider::Anthropic).await?;
        let mut recovered = false;
        loop {
            let response = send_request(self.oauth.http(), &url, &body_bytes, &access).await?;
            let status = response.status();
            if status.is_success() {
                let bytes = response.bytes().await.map_err(body_error)?;
                return parse_response(&bytes);
            }
            if status.as_u16() == 401 && !recovered {
                recovered = true;
                access = self
                    .oauth
                    .recover_unauthorized(ModelProvider::Anthropic, &access)
                    .await?;
                continue;
            }
            if status.as_u16() == 429 {
                return Err(CoreError::Model {
                    provider: ModelProvider::Anthropic,
                    reason: ModelFailure::RateLimited {
                        retry_after_seconds: retry_after(&response),
                    },
                });
            }
            return Err(CoreError::Request {
                endpoint: ENDPOINT.to_owned(),
                status: status.as_u16(),
            });
        }
    }

    pub async fn stream_chat(
        &self,
        request: &ChatRequest,
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<ChatTurn, CoreError> {
        let endpoints = self.oauth.endpoints();
        endpoints.check_origin(&endpoints.anthropic_messages)?;
        let body = chat_request_body(request);
        let body_bytes = serde_json::to_vec(&body)
            .map_err(|err| CoreError::schema(ENDPOINT, err.to_string()))?;
        let url = endpoints.anthropic_messages.clone();

        let mut access = self.oauth.access(ModelProvider::Anthropic).await?;
        let mut recovered = false;
        loop {
            let response = send_request(self.oauth.http(), &url, &body_bytes, &access).await?;
            let status = response.status();
            if status.is_success() {
                return consume_chat_stream(response, on_text).await;
            }
            if status.as_u16() == 401 && !recovered {
                recovered = true;
                access = self
                    .oauth
                    .recover_unauthorized(ModelProvider::Anthropic, &access)
                    .await?;
                continue;
            }
            if status.as_u16() == 429 {
                return Err(CoreError::Model {
                    provider: ModelProvider::Anthropic,
                    reason: ModelFailure::RateLimited {
                        retry_after_seconds: retry_after(&response),
                    },
                });
            }
            return Err(CoreError::Request {
                endpoint: ENDPOINT.to_owned(),
                status: status.as_u16(),
            });
        }
    }
}

fn request_body(model: &str, prompt: &str) -> Value {
    let schema = crate::workout::workout_draft_schema();
    json!({
        "model": model,
        "max_tokens": DRAFT_MAX_TOKENS,
        "system": [
            { "type": "text", "text": SYSTEM_IDENTITY },
            { "type": "text", "text": super::generation_rules() },
        ],
        "messages": [
            { "role": "user", "content": prompt },
        ],
        "tools": [{
            "name": TOOL_NAME,
            "description": "Return the edited workout draft",
            "input_schema": schema,
        }],
        "tool_choice": { "type": "auto" },
    })
}

fn chat_request_body(request: &ChatRequest) -> Value {
    let mut messages = Vec::with_capacity(request.messages.len());
    for message in &request.messages {
        let role = match message.role {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
        };
        let mut content = Vec::new();
        for block in &message.blocks {
            match (message.role, block) {
                (_, ContentBlock::Text { text }) => content.push(json!({
                    "type": "text",
                    "text": text,
                })),
                (ChatRole::Assistant, ContentBlock::ToolCall { id, name, input }) => {
                    content.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": input,
                    }));
                }
                (
                    ChatRole::User,
                    ContentBlock::ToolResult {
                        call_id,
                        content: result,
                        is_error,
                    },
                ) => {
                    content.push(json!({
                        "type": "tool_result",
                        "tool_use_id": call_id,
                        "content": result,
                        "is_error": is_error,
                    }));
                }
                _ => {}
            }
        }
        if !content.is_empty() {
            messages.push(json!({ "role": role, "content": content }));
        }
    }
    let mut body = json!({
        "model": &request.model,
        "max_tokens": 8192,
        "stream": true,
        "system": [
            { "type": "text", "text": SYSTEM_IDENTITY },
            { "type": "text", "text": &request.system },
        ],
        "messages": messages,
    });
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": &tool.name,
                    "description": &tool.description,
                    "input_schema": &tool.input_schema,
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
        body["tool_choice"] = json!({ "type": "auto" });
    }
    body
}

async fn send_request(
    client: &reqwest::Client,
    url: &url::Url,
    body: &[u8],
    access: &ProviderAccess,
) -> Result<reqwest::Response, CoreError> {
    let request = client
        .post(url.clone())
        .timeout(TIMEOUT)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(body.to_vec());
    identify(request, access)
        .send()
        .await
        .map_err(request_error)
}

/// Adds the credential and client headers every Anthropic request carries.
pub(super) fn identify(
    request: reqwest::RequestBuilder,
    access: &ProviderAccess,
) -> reqwest::RequestBuilder {
    request
        .header(
            "Authorization",
            format!("Bearer {}", access.access_token.expose()),
        )
        .header("anthropic-version", "2023-06-01")
        .header("User-Agent", "claude-cli/2.1.336 (external, cli)")
        .header("x-app", "cli")
        .header("anthropic-dangerous-direct-browser-access", "true")
        .header("anthropic-beta", "claude-code-20250219,oauth-2025-04-20")
}

fn request_error(err: reqwest::Error) -> CoreError {
    if err.is_timeout() {
        model_failure(ModelFailure::Timeout)
    } else {
        CoreError::transport(ENDPOINT, &err)
    }
}

fn body_error(err: reqwest::Error) -> CoreError {
    if err.is_timeout() {
        model_failure(ModelFailure::Timeout)
    } else {
        CoreError::transport(ENDPOINT, &err)
    }
}

fn retry_after(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

fn model_failure(reason: ModelFailure) -> CoreError {
    CoreError::Model {
        provider: ModelProvider::Anthropic,
        reason,
    }
}

fn parse_response(bytes: &[u8]) -> Result<DraftResult, CoreError> {
    let body: Value = serde_json::from_slice(bytes)
        .map_err(|_| CoreError::schema(ENDPOINT, "response is not valid JSON"))?;
    let stop_reason = body
        .get("stop_reason")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::schema(ENDPOINT, "missing stop_reason"))?;
    let content = body
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| CoreError::schema(ENDPOINT, "missing content array"))?;
    let tool_uses: Vec<&Value> = content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
        .collect();
    match stop_reason {
        "refusal" => Err(model_failure(ModelFailure::Refusal)),
        "max_tokens" => Err(model_failure(ModelFailure::MaxTokens)),
        "tool_use" => decode_tool_uses(tool_uses),
        "end_turn" if tool_uses.is_empty() => Err(model_failure(ModelFailure::NoToolCall)),
        other => Err(model_failure(ModelFailure::UnexpectedStopReason(
            other.to_owned(),
        ))),
    }
}

fn decode_tool_uses(tool_uses: Vec<&Value>) -> Result<DraftResult, CoreError> {
    match tool_uses.as_slice() {
        [] => Err(model_failure(ModelFailure::NoToolCall)),
        [block] => {
            let name = block
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| CoreError::schema(ENDPOINT, "tool_use block missing name"))?;
            if name != TOOL_NAME {
                return Err(model_failure(ModelFailure::WrongToolName(name.to_owned())));
            }
            let input = block
                .get("input")
                .ok_or_else(|| CoreError::schema(ENDPOINT, "tool_use block missing input"))?;
            if !input.is_object() {
                return Err(model_failure(ModelFailure::Malformed(
                    "tool input is not an object".to_owned(),
                )));
            }
            parse_tool_arguments(ModelProvider::Anthropic, input.clone())
        }
        _ => Err(model_failure(ModelFailure::MultipleToolCalls)),
    }
}

enum AnthropicStreamBlock {
    Text {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        arguments: String,
    },
    Ignored,
}

#[derive(Default)]
struct AnthropicChatStream {
    blocks: Vec<AnthropicStreamBlock>,
    indices: HashMap<u64, usize>,
    stop_reason: Option<String>,
    completed: bool,
}

impl AnthropicChatStream {
    fn process_event(
        &mut self,
        raw: &str,
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<bool, CoreError> {
        let Some(data) = event_data(raw) else {
            return Ok(false);
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(false);
        }
        let event: Value = serde_json::from_str(data)
            .map_err(|_| model_failure(ModelFailure::StreamFailed("malformed".to_owned())))?;
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| model_failure(ModelFailure::StreamFailed("malformed".to_owned())))?;
        match event_type {
            "content_block_start" => {
                let index = event
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(self.indices.len() as u64);
                let content_block = event.get("content_block").cloned().unwrap_or(Value::Null);
                let block = match content_block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = content_block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if !text.is_empty() {
                            on_text(text);
                        }
                        AnthropicStreamBlock::Text {
                            text: text.to_owned(),
                        }
                    }
                    Some("tool_use") => AnthropicStreamBlock::Tool {
                        id: content_block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        name: content_block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        arguments: String::new(),
                    },
                    _ => AnthropicStreamBlock::Ignored,
                };
                let position = self.blocks.len();
                self.blocks.push(block);
                self.indices.insert(index, position);
            }
            "content_block_delta" => {
                let index = event
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(u64::MAX);
                let Some(position) = self.indices.get(&index).copied() else {
                    return Ok(false);
                };
                let Some(delta) = event.get("delta") else {
                    return Ok(false);
                };
                match (
                    delta.get("type").and_then(Value::as_str),
                    &mut self.blocks[position],
                ) {
                    (Some("text_delta"), AnthropicStreamBlock::Text { text }) => {
                        if let Some(piece) = delta.get("text").and_then(Value::as_str) {
                            text.push_str(piece);
                            on_text(piece);
                        }
                    }
                    (Some("input_json_delta"), AnthropicStreamBlock::Tool { arguments, .. }) => {
                        if let Some(piece) = delta.get("partial_json").and_then(Value::as_str) {
                            arguments.push_str(piece);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {}
            "message_delta" => {
                if let Some(reason) = event
                    .get("delta")
                    .and_then(|delta| delta.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.stop_reason = Some(reason.to_owned());
                }
            }
            "message_stop" => {
                self.completed = true;
                return Ok(true);
            }
            "error" => {
                return Err(model_failure(ModelFailure::StreamFailed(
                    "error".to_owned(),
                )));
            }
            _ => {}
        }
        Ok(false)
    }

    fn finish(self) -> Result<ChatTurn, CoreError> {
        if !self.completed {
            return Err(model_failure(ModelFailure::StreamFailed("eof".to_owned())));
        }
        let raw_reason = self.stop_reason.ok_or_else(|| {
            model_failure(ModelFailure::StreamFailed("missing_stop_reason".to_owned()))
        })?;
        let stop_reason = match raw_reason.as_str() {
            "end_turn" => StopReason::EndTurn,
            "tool_use" => StopReason::ToolUse,
            "max_tokens" => StopReason::MaxTokens,
            "refusal" => StopReason::Refusal,
            other => {
                return Err(model_failure(ModelFailure::UnexpectedStopReason(
                    other.to_owned(),
                )));
            }
        };
        let mut blocks = Vec::new();
        for block in self.blocks {
            match block {
                AnthropicStreamBlock::Text { text } => {
                    if !text.is_empty() {
                        blocks.push(ContentBlock::Text { text });
                    }
                }
                AnthropicStreamBlock::Tool {
                    id,
                    name,
                    arguments,
                } => {
                    let input = if arguments.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&arguments).map_err(|err| {
                            model_failure(ModelFailure::Malformed(err.to_string()))
                        })?
                    };
                    blocks.push(ContentBlock::ToolCall { id, name, input });
                }
                AnthropicStreamBlock::Ignored => {}
            }
        }
        Ok(ChatTurn {
            blocks,
            stop_reason,
        })
    }
}

async fn consume_chat_stream(
    response: reqwest::Response,
    on_text: &(dyn Fn(&str) + Send + Sync),
) -> Result<ChatTurn, CoreError> {
    let mut stream = response.bytes_stream();
    let mut state = AnthropicChatStream::default();
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        match stream.next().await {
            None => {
                if let Some(raw) = trailing_event(&buffer) {
                    let _ = state.process_event(&raw, on_text)?;
                }
                return state.finish();
            }
            Some(Err(err)) => {
                if err.is_timeout() {
                    return Err(model_failure(ModelFailure::Timeout));
                }
                return Err(model_failure(ModelFailure::StreamFailed(
                    "stream".to_owned(),
                )));
            }
            Some(Ok(chunk)) => {
                buffer.extend_from_slice(&chunk);
                while let Some(raw) = next_event(&mut buffer) {
                    if state.process_event(&raw, on_text)? {
                        return state.finish();
                    }
                }
            }
        }
    }
}
