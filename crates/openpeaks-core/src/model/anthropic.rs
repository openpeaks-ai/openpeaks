//! Direct non-streaming Anthropic Messages call with the shared draft tool.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::service::parse_tool_arguments;
use super::{DraftResult, ModelProvider, OAuthManager, ProviderAccess};
use crate::error::{CoreError, ModelFailure};

const ENDPOINT: &str = "anthropic-messages";
const SYSTEM_IDENTITY: &str = "You are Claude Code, Anthropic's official CLI for Claude.";
const TOOL_NAME: &str = "workout_draft";
const TIMEOUT: Duration = Duration::from_secs(120);

pub struct AnthropicClient {
    oauth: Arc<OAuthManager>,
}

impl AnthropicClient {
    pub fn new(oauth: Arc<OAuthManager>) -> Self {
        Self { oauth }
    }

    pub async fn complete(&self, prompt: &str) -> Result<DraftResult, CoreError> {
        let endpoints = self.oauth.endpoints();
        endpoints.check_origin(&endpoints.anthropic_messages)?;
        let body = request_body(prompt);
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
}

fn request_body(prompt: &str) -> Value {
    let schema = crate::workout::workout_draft_schema();
    json!({
        "model": super::ANTHROPIC_MODEL_ID,
        "max_tokens": 16000,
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

async fn send_request(
    client: &reqwest::Client,
    url: &url::Url,
    body: &[u8],
    access: &ProviderAccess,
) -> Result<reqwest::Response, CoreError> {
    let request = client
        .post(url.clone())
        .timeout(TIMEOUT)
        .header(
            "Authorization",
            format!("Bearer {}", access.access_token.expose()),
        )
        .header("anthropic-version", "2023-06-01")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("User-Agent", "claude-cli/2.1.336 (external, cli)")
        .header("x-app", "cli")
        .header("anthropic-dangerous-direct-browser-access", "true")
        .header("anthropic-beta", "claude-code-20250219,oauth-2025-04-20")
        .body(body.to_vec());
    request.send().await.map_err(request_error)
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
