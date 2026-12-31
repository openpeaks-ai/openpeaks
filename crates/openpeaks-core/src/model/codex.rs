//! Direct Codex Responses call with the shared draft tool and incremental SSE parsing.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use super::chat::{ChatRequest, ChatRole, ChatTurn, ContentBlock, StopReason};
use super::service::parse_tool_arguments;
use super::{DraftResult, ModelProvider, OAuthManager, ProviderAccess};
use crate::error::{CoreError, ModelFailure};

const ENDPOINT: &str = "codex-responses";
const TOOL_NAME: &str = "workout_draft";
const TIMEOUT: Duration = Duration::from_secs(120);
/// Codex client version sent with every request; the model list depends on it.
pub(super) const CLIENT_VERSION: &str = "0.172.0";

pub struct CodexClient {
    oauth: Arc<OAuthManager>,
}

impl CodexClient {
    pub fn new(oauth: Arc<OAuthManager>) -> Self {
        Self { oauth }
    }

    pub async fn complete(&self, model: &str, prompt: &str) -> Result<DraftResult, CoreError> {
        let endpoints = self.oauth.endpoints();
        endpoints.check_origin(&endpoints.codex_responses)?;
        let url = endpoints.codex_responses.clone();
        let body_bytes =
            serde_json::to_vec(&request_body(model, prompt)).expect("JSON value encodes");

        let mut access = self.oauth.access(ModelProvider::OpenAiCodex).await?;
        let mut recovered = false;
        // One overall deadline covers both attempts and the refresh between them.
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let response = send_request(
                self.oauth.http(),
                &url,
                model,
                &body_bytes,
                &access,
                deadline,
            )
            .await?;
            let status = response.status();
            if status.is_success() {
                return consume_stream(response, deadline).await;
            }
            if status.as_u16() == 401 && !recovered {
                recovered = true;
                access = timeout_at(
                    deadline,
                    self.oauth
                        .recover_unauthorized(ModelProvider::OpenAiCodex, &access),
                )
                .await
                .map_err(|_| CoreError::Model {
                    provider: ModelProvider::OpenAiCodex,
                    reason: ModelFailure::Timeout,
                })??;
                continue;
            }
            if status.as_u16() == 429 {
                return Err(CoreError::Model {
                    provider: ModelProvider::OpenAiCodex,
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
        endpoints.check_origin(&endpoints.codex_responses)?;
        let url = endpoints.codex_responses.clone();
        let body_bytes = serde_json::to_vec(&chat_request_body(request))
            .map_err(|err| CoreError::schema(ENDPOINT, err.to_string()))?;

        let mut access = self.oauth.access(ModelProvider::OpenAiCodex).await?;
        let mut recovered = false;
        // One overall deadline covers both attempts, the refresh and the stream.
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let response = send_request(
                self.oauth.http(),
                &url,
                &request.model,
                &body_bytes,
                &access,
                deadline,
            )
            .await?;
            let status = response.status();
            if status.is_success() {
                return consume_chat_stream(response, &request.model, deadline, on_text).await;
            }
            if status.as_u16() == 401 && !recovered {
                recovered = true;
                access = timeout_at(
                    deadline,
                    self.oauth
                        .recover_unauthorized(ModelProvider::OpenAiCodex, &access),
                )
                .await
                .map_err(|_| model_failure(ModelFailure::Timeout))??;
                continue;
            }
            if status.as_u16() == 429 {
                return Err(CoreError::Model {
                    provider: ModelProvider::OpenAiCodex,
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
        "instructions": super::generation_rules(),
        "input": [{
            "role": "user",
            "content": [{ "type": "input_text", "text": prompt }],
        }],
        "tools": [{
            "type": "function",
            "name": TOOL_NAME,
            "description": "Return the edited workout draft",
            "parameters": schema,
        }],
        "tool_choice": "required",
        "parallel_tool_calls": false,
        "store": false,
        "stream": true,
    })
}

fn chat_request_body(request: &ChatRequest) -> Value {
    let mut input = Vec::new();
    for message in &request.messages {
        for block in &message.blocks {
            match (message.role, block) {
                (ChatRole::User, ContentBlock::Text { text }) => input.push(json!({
                    "role": "user",
                    "content": [{ "type": "input_text", "text": text }],
                })),
                (ChatRole::Assistant, ContentBlock::Text { text }) => input.push(json!({
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": text }],
                })),
                (
                    ChatRole::Assistant,
                    ContentBlock::ToolCall {
                        id,
                        name,
                        input: arguments,
                    },
                ) => {
                    input.push(json!({
                        "type": "function_call",
                        "call_id": id,
                        "name": name,
                        "arguments": arguments.to_string(),
                    }));
                }
                (
                    ChatRole::User,
                    ContentBlock::ToolResult {
                        call_id, content, ..
                    },
                ) => {
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": content,
                    }));
                }
                (
                    _,
                    ContentBlock::Opaque {
                        provider: ModelProvider::OpenAiCodex,
                        model,
                        value,
                    },
                ) if *model == request.model => input.push(value.clone()),
                _ => {}
            }
        }
    }
    let mut body = json!({
        "model": &request.model,
        "instructions": &request.system,
        "input": input,
        "parallel_tool_calls": false,
        "store": false,
        "stream": true,
    });
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": &tool.name,
                    "description": &tool.description,
                    "parameters": &tool.input_schema,
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
        body["tool_choice"] = json!("auto");
    }
    body
}

async fn send_request(
    client: &reqwest::Client,
    url: &url::Url,
    model: &str,
    body: &[u8],
    access: &ProviderAccess,
    deadline: Instant,
) -> Result<reqwest::Response, CoreError> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let request = client
        .post(url.clone())
        .header("x-codex-routing-hint", format!("model={model}"))
        .header("session-id", &session_id)
        .header("x-client-request-id", &session_id)
        .header("Accept", "text/event-stream")
        .header("Content-Type", "application/json")
        .body(body.to_vec());
    match timeout_at(deadline, identify(request, access).send()).await {
        Err(_elapsed) => Err(model_failure(ModelFailure::Timeout)),
        Ok(Err(err)) => {
            if err.is_timeout() {
                Err(model_failure(ModelFailure::Timeout))
            } else {
                Err(CoreError::transport(ENDPOINT, &err))
            }
        }
        Ok(Ok(response)) => Ok(response),
    }
}

/// Adds the credential, client and account headers every Codex request carries.
pub(super) fn identify(
    request: reqwest::RequestBuilder,
    access: &ProviderAccess,
) -> reqwest::RequestBuilder {
    let token = access.access_token.expose();
    let mut request = request
        .header("Authorization", format!("Bearer {token}"))
        .header("originator", "omp")
        .header("version", CLIENT_VERSION);
    if let Some(account_id) = &access.account_id {
        request = request.header("chatgpt-account-id", account_id);
    }
    if let Some(residency) = residency_header(token) {
        request = request.header("x-openai-internal-codex-residency", residency);
    }
    request
}

fn residency_header(token: &str) -> Option<String> {
    let payload = super::oauth::jwt_payload(token)?;
    let auth = payload.get("https://api.openai.com/auth");
    let lookup = |key: &str| {
        auth.and_then(|claims| claims.get(key))
            .or_else(|| payload.get(key))
    };
    let chosen =
        lookup("chatgpt_data_residency").or_else(|| lookup("chatgpt_compute_residency"))?;
    let value = chosen.as_str()?.trim();
    if value.is_empty() || value == "no_constraint" {
        None
    } else {
        Some(value.to_owned())
    }
}

pub(super) fn retry_after(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

fn model_failure(reason: ModelFailure) -> CoreError {
    CoreError::Model {
        provider: ModelProvider::OpenAiCodex,
        reason,
    }
}

#[derive(Default)]
struct Call {
    name: String,
    call_id: String,
    deltas: String,
    final_args: Option<String>,
}

#[derive(Default)]
struct StreamState {
    calls: Vec<Call>,
    by_id: HashMap<String, usize>,
    completed: bool,
}

impl StreamState {
    fn entry(&mut self, item_id: &str) -> &mut Call {
        if let Some(index) = self.by_id.get(item_id) {
            return &mut self.calls[*index];
        }
        let index = self.calls.len();
        self.calls.push(Call::default());
        self.by_id.insert(item_id.to_owned(), index);
        &mut self.calls[index]
    }

    fn index_for(&mut self, item_id: &str) -> usize {
        if let Some(index) = self.by_id.get(item_id) {
            *index
        } else {
            let index = self.calls.len();
            self.calls.push(Call::default());
            self.by_id.insert(item_id.to_owned(), index);
            index
        }
    }

    fn process_event(&mut self, raw: &str) -> Result<bool, String> {
        let Some(data) = event_data(raw) else {
            return Ok(false);
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(false);
        }
        let event: Value = serde_json::from_str(data).map_err(|_| "malformed".to_owned())?;
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "malformed".to_owned())?;
        match event_type {
            "response.output_item.added" => {
                if let Some(item) = event.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let key = item_id(item, &event);
                    let index = self.index_for(&key);
                    let call = &mut self.calls[index];
                    if let Some(name) = item.get("name").and_then(Value::as_str) {
                        call.name = name.to_owned();
                    }
                    if let Some(call_id) = item.get("call_id").and_then(Value::as_str) {
                        call.call_id = call_id.to_owned();
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let item_id = event.get("item_id").and_then(Value::as_str).unwrap_or("");
                let delta = event.get("delta").and_then(Value::as_str).unwrap_or("");
                let call = self.entry(item_id);
                call.deltas.push_str(delta);
            }
            "response.function_call_arguments.done" => {
                let item_id = event.get("item_id").and_then(Value::as_str).unwrap_or("");
                let arguments = event.get("arguments").and_then(Value::as_str);
                let index = self.index_for(item_id);
                let call = &mut self.calls[index];
                if let Some(arguments) = arguments {
                    call.final_args = Some(arguments.to_owned());
                }
            }
            "response.output_item.done" => {
                if let Some(item) = event.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let key = item_id(item, &event);
                    let index = self.index_for(&key);
                    let call = &mut self.calls[index];
                    if let Some(name) = item.get("name").and_then(Value::as_str)
                        && !name.is_empty()
                    {
                        call.name = name.to_owned();
                    }
                    if let Some(call_id) = item.get("call_id").and_then(Value::as_str) {
                        call.call_id = call_id.to_owned();
                    }
                    if let Some(arguments) = item.get("arguments").and_then(Value::as_str) {
                        call.final_args = Some(arguments.to_owned());
                    }
                }
            }
            "response.completed" | "response.done" => {
                self.completed = true;
                return Ok(true);
            }
            "error" | "response.failed" | "response.incomplete" => {
                return Err(event_type.to_owned());
            }
            _ => {}
        }
        Ok(false)
    }

    fn finish(self) -> Result<DraftResult, CoreError> {
        if !self.completed {
            return Err(model_failure(ModelFailure::StreamFailed("eof".to_owned())));
        }
        match self.calls.as_slice() {
            [] => Err(model_failure(ModelFailure::NoToolCall)),
            [call] => {
                if call.name != TOOL_NAME {
                    return Err(model_failure(ModelFailure::WrongToolName(
                        call.name.clone(),
                    )));
                }
                let args_text = call.final_args.as_deref().unwrap_or(call.deltas.as_str());
                if args_text.is_empty() {
                    return Err(model_failure(ModelFailure::Malformed(
                        "missing function call arguments".to_owned(),
                    )));
                }
                let args: Value = serde_json::from_str(args_text)
                    .map_err(|err| model_failure(ModelFailure::Malformed(err.to_string())))?;
                parse_tool_arguments(ModelProvider::OpenAiCodex, args)
            }
            _ => Err(model_failure(ModelFailure::MultipleToolCalls)),
        }
    }
}

fn item_id(item: &Value, event: &Value) -> String {
    item.get("id")
        .and_then(Value::as_str)
        .or_else(|| item.get("item_id").and_then(Value::as_str))
        .or_else(|| event.get("item_id").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned()
}

pub(super) fn event_data(raw: &str) -> Option<String> {
    let mut data_lines: Vec<&str> = Vec::new();
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let value = rest.strip_prefix(' ').unwrap_or(rest);
            data_lines.push(value);
        }
    }
    if data_lines.is_empty() {
        None
    } else {
        Some(data_lines.join("\n"))
    }
}

/// Extract the next complete SSE event (terminated by a blank line) from `buffer`.
pub(super) fn next_event(buffer: &mut Vec<u8>) -> Option<String> {
    let bytes = buffer.as_slice();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' && index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
            let raw = String::from_utf8_lossy(&bytes[..index]).into_owned();
            buffer.drain(..index + 2);
            return Some(raw);
        }
        if bytes[index] == b'\r'
            && index + 3 < bytes.len()
            && &bytes[index..index + 4] == b"\r\n\r\n"
        {
            let raw = String::from_utf8_lossy(&bytes[..index]).into_owned();
            buffer.drain(..index + 4);
            return Some(raw);
        }
        index += 1;
    }
    None
}

async fn consume_stream(
    response: reqwest::Response,
    deadline: Instant,
) -> Result<DraftResult, CoreError> {
    let mut stream = response.bytes_stream();
    let mut state = StreamState::default();
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        match timeout_at(deadline, stream.next()).await {
            Err(_elapsed) => return Err(model_failure(ModelFailure::Timeout)),
            Ok(Some(Err(err))) => {
                if err.is_timeout() {
                    return Err(model_failure(ModelFailure::Timeout));
                }
                return Err(model_failure(ModelFailure::StreamFailed(
                    "stream".to_owned(),
                )));
            }
            Ok(Some(Ok(chunk))) => {
                buffer.extend_from_slice(&chunk);
                while let Some(raw) = next_event(&mut buffer) {
                    match state.process_event(&raw) {
                        Ok(false) => {}
                        Ok(true) => return state.finish(),
                        Err(kind) => {
                            return Err(model_failure(ModelFailure::StreamFailed(kind)));
                        }
                    }
                }
            }
            Ok(None) => {
                if let Some(raw) = trailing_event(&buffer) {
                    match state.process_event(&raw) {
                        Ok(_) => {}
                        Err(kind) => {
                            return Err(model_failure(ModelFailure::StreamFailed(kind)));
                        }
                    }
                }
                return state.finish();
            }
        }
    }
}

pub(super) fn trailing_event(buffer: &[u8]) -> Option<String> {
    if buffer.iter().all(|byte| byte.is_ascii_whitespace()) {
        return None;
    }
    Some(String::from_utf8_lossy(buffer).into_owned())
}

#[derive(Default)]
struct ChatStreamState {
    model: String,
    calls: Vec<Call>,
    by_id: HashMap<String, usize>,
    text: String,
}

impl ChatStreamState {
    fn entry(&mut self, item_id: &str) -> &mut Call {
        if let Some(index) = self.by_id.get(item_id) {
            return &mut self.calls[*index];
        }
        let index = self.calls.len();
        self.calls.push(Call::default());
        self.by_id.insert(item_id.to_owned(), index);
        &mut self.calls[index]
    }

    fn index_for(&mut self, item_id: &str) -> usize {
        if let Some(index) = self.by_id.get(item_id) {
            *index
        } else {
            let index = self.calls.len();
            self.calls.push(Call::default());
            self.by_id.insert(item_id.to_owned(), index);
            index
        }
    }

    fn process_event(
        &mut self,
        raw: &str,
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<Option<ChatTurn>, CoreError> {
        let Some(data) = event_data(raw) else {
            return Ok(None);
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(None);
        }
        let event: Value = serde_json::from_str(data)
            .map_err(|_| model_failure(ModelFailure::StreamFailed("malformed".to_owned())))?;
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| model_failure(ModelFailure::StreamFailed("malformed".to_owned())))?;
        match event_type {
            "response.output_text.delta" => {
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    self.text.push_str(delta);
                    on_text(delta);
                }
            }
            "response.output_item.added" | "response.output_item.done" => {
                if let Some(item) = event.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let key = item_id(item, &event);
                    let index = self.index_for(&key);
                    let call = &mut self.calls[index];
                    if let Some(name) = item.get("name").and_then(Value::as_str)
                        && !name.is_empty()
                    {
                        call.name = name.to_owned();
                    }
                    if let Some(call_id) = item.get("call_id").and_then(Value::as_str) {
                        call.call_id = call_id.to_owned();
                    }
                    if event_type == "response.output_item.done"
                        && let Some(arguments) = item.get("arguments").and_then(Value::as_str)
                    {
                        call.final_args = Some(arguments.to_owned());
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let item_id = event.get("item_id").and_then(Value::as_str).unwrap_or("");
                let delta = event.get("delta").and_then(Value::as_str).unwrap_or("");
                let call = self.entry(item_id);
                call.deltas.push_str(delta);
            }
            "response.function_call_arguments.done" => {
                let item_id = event.get("item_id").and_then(Value::as_str).unwrap_or("");
                if let Some(arguments) = event.get("arguments").and_then(Value::as_str) {
                    let index = self.index_for(item_id);
                    self.calls[index].final_args = Some(arguments.to_owned());
                }
            }
            "response.completed" => {
                let output = event
                    .get("response")
                    .and_then(|response| response.get("output"))
                    .and_then(Value::as_array);
                let turn = match output {
                    Some(items) if !items.is_empty() => self.finish_from_output(items)?,
                    _ => self.fallback_turn()?,
                };
                return Ok(Some(turn));
            }
            "error" | "response.failed" | "response.incomplete" => {
                return Err(model_failure(ModelFailure::StreamFailed(
                    event_type.to_owned(),
                )));
            }
            _ => {}
        }
        Ok(None)
    }

    fn finish_from_output(&self, items: &[Value]) -> Result<ChatTurn, CoreError> {
        let mut blocks = Vec::new();
        let mut refusal = false;
        let mut has_tool_call = false;
        for item in items {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    let Some(content) = item.get("content").and_then(Value::as_array) else {
                        continue;
                    };
                    for part in content {
                        match part.get("type").and_then(Value::as_str) {
                            Some("output_text") => {
                                if let Some(text) = part.get("text").and_then(Value::as_str)
                                    && !text.is_empty()
                                {
                                    blocks.push(ContentBlock::Text {
                                        text: text.to_owned(),
                                    });
                                }
                            }
                            Some("refusal") => {
                                refusal = true;
                                let text = part
                                    .get("refusal")
                                    .and_then(Value::as_str)
                                    .or_else(|| part.get("text").and_then(Value::as_str));
                                if let Some(text) = text
                                    && !text.is_empty()
                                {
                                    blocks.push(ContentBlock::Text {
                                        text: text.to_owned(),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Some("function_call") => {
                    let id = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("id").and_then(Value::as_str))
                        .unwrap_or("");
                    let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                    let arguments = item.get("arguments").and_then(Value::as_str).unwrap_or("");
                    let input = parse_function_arguments(arguments)?;
                    has_tool_call = true;
                    blocks.push(ContentBlock::ToolCall {
                        id: id.to_owned(),
                        name: name.to_owned(),
                        input,
                    });
                }
                Some("reasoning") => {
                    blocks.push(ContentBlock::Opaque {
                        provider: ModelProvider::OpenAiCodex,
                        model: self.model.clone(),
                        value: item.clone(),
                    });
                }
                _ => {}
            }
        }
        let stop_reason = if refusal {
            StopReason::Refusal
        } else if has_tool_call {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        };
        Ok(ChatTurn {
            blocks,
            stop_reason,
        })
    }

    fn fallback_turn(&self) -> Result<ChatTurn, CoreError> {
        let mut blocks = Vec::new();
        if !self.text.is_empty() {
            blocks.push(ContentBlock::Text {
                text: self.text.clone(),
            });
        }
        for call in &self.calls {
            let arguments = call.final_args.as_deref().unwrap_or(call.deltas.as_str());
            blocks.push(ContentBlock::ToolCall {
                id: call.call_id.clone(),
                name: call.name.clone(),
                input: parse_function_arguments(arguments)?,
            });
        }
        let stop_reason = if blocks
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolCall { .. }))
        {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        };
        Ok(ChatTurn {
            blocks,
            stop_reason,
        })
    }
}

fn parse_function_arguments(arguments: &str) -> Result<Value, CoreError> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|err| model_failure(ModelFailure::Malformed(err.to_string())))
}

async fn consume_chat_stream(
    response: reqwest::Response,
    model: &str,
    deadline: Instant,
    on_text: &(dyn Fn(&str) + Send + Sync),
) -> Result<ChatTurn, CoreError> {
    let mut stream = response.bytes_stream();
    let mut state = ChatStreamState {
        model: model.to_owned(),
        ..ChatStreamState::default()
    };
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        match timeout_at(deadline, stream.next()).await {
            Err(_elapsed) => return Err(model_failure(ModelFailure::Timeout)),
            Ok(Some(Err(err))) => {
                if err.is_timeout() {
                    return Err(model_failure(ModelFailure::Timeout));
                }
                return Err(model_failure(ModelFailure::StreamFailed(
                    "stream".to_owned(),
                )));
            }
            Ok(Some(Ok(chunk))) => {
                buffer.extend_from_slice(&chunk);
                while let Some(raw) = next_event(&mut buffer) {
                    if let Some(turn) = state.process_event(&raw, on_text)? {
                        return Ok(turn);
                    }
                }
            }
            Ok(None) => {
                if let Some(raw) = trailing_event(&buffer)
                    && let Some(turn) = state.process_event(&raw, on_text)?
                {
                    return Ok(turn);
                }
                return Err(model_failure(ModelFailure::StreamFailed("eof".to_owned())));
            }
        }
    }
}
