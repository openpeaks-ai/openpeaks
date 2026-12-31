use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openpeaks_core::error::{CoreError, ModelFailure};
use openpeaks_core::model::{
    AnthropicClient, CallbackPorts, CodexClient, ModelEndpoints, ModelProvider, ModelService,
    OAuthManager, WorkoutModel, generation_rules,
};
use openpeaks_core::secret::{InMemorySecretStore, SecretAccounts, SecretStore, SecretString};
use openpeaks_core::workout::workout_draft_schema;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const ANTHROPIC_ACCOUNT: &str = "anthropic-test-oauth";
const CODEX_ACCOUNT: &str = "codex-test-oauth";

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn body_json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON request body")
    }

    fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[derive(Clone)]
struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    declared_length: Option<usize>,
}

impl MockResponse {
    fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(body).expect("encode mock response"),
            declared_length: None,
        }
    }

    fn sse(body: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: body.as_bytes().to_vec(),
            declared_length: None,
        }
    }

    fn broken_sse(body: &str, declared_length: usize) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: body.as_bytes().to_vec(),
            declared_length: Some(declared_length),
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            declared_length: None,
        }
    }
}

type Handler = dyn Fn(&Recorded, usize) -> MockResponse + Send + Sync;

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn spawn_server<F>(handler: F) -> (Url, Arc<Mutex<Vec<Recorded>>>)
where
    F: Fn(&Recorded, usize) -> MockResponse + Send + Sync + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let requests_for_server = requests.clone();
    let handler: Arc<Handler> = Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let requests = requests_for_server.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buffer: Vec<u8> = Vec::new();
                let mut temp = [0u8; 4096];
                let header_end;
                loop {
                    match socket.read(&mut temp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buffer.extend_from_slice(&temp[..n]),
                    }
                    if let Some(pos) = find_header_end(&buffer) {
                        header_end = pos;
                        break;
                    }
                    if buffer.len() > 1024 * 1024 {
                        return;
                    }
                }
                let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
                let mut lines = head.split("\r\n");
                let request_line = lines.next().unwrap_or("");
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_owned();
                let target = parts.next().unwrap_or("").to_owned();
                let path = target.split('?').next().unwrap_or("").to_owned();
                let mut headers = Vec::new();
                let mut content_length = 0usize;
                for line in lines {
                    if let Some((key, value)) = line.split_once(':') {
                        let key = key.trim().to_ascii_lowercase();
                        let value = value.trim().to_owned();
                        if key == "content-length" {
                            content_length = value.parse().unwrap_or(0);
                        }
                        headers.push((key, value));
                    }
                }
                let body_start = header_end + 4;
                while buffer.len() < body_start + content_length {
                    match socket.read(&mut temp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buffer.extend_from_slice(&temp[..n]),
                    }
                }
                let end = (body_start + content_length).min(buffer.len());
                let body = buffer[body_start..end].to_vec();
                let recorded = Recorded {
                    method,
                    path,
                    headers,
                    body,
                };
                let index = {
                    let mut guard = requests.lock().expect("requests lock");
                    let index = guard.len();
                    guard.push(recorded.clone());
                    index
                };
                let response = handler(&recorded, index);
                let reason = match response.status {
                    200 => "OK",
                    401 => "Unauthorized",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let length = response.declared_length.unwrap_or(response.body.len());
                let mut out = format!(
                    "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    response.status, reason, length
                )
                .into_bytes();
                for (key, value) in &response.headers {
                    out.extend_from_slice(format!("{key}: {value}\r\n").as_bytes());
                }
                out.extend_from_slice(b"\r\n");
                out.extend_from_slice(&response.body);
                let _ = socket.write_all(&out).await;
                let _ = socket.flush().await;
                let _ = socket.shutdown().await;
            });
        }
    });
    let url = Url::parse(&format!("http://{addr}")).expect("mock URL");
    (url, requests)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64
}

fn seed_record(
    store: &InMemorySecretStore,
    account: &str,
    access_token: &str,
    refresh_token: &str,
    account_id: Option<&str>,
) {
    let record = json!({
        "access_token": access_token,
        "refresh_token": refresh_token,
        "expires_at": now_secs() + 86_400,
        "authorized_at": now_secs(),
        "refresh_expires_at": null,
        "account_id": account_id,
        "email": "coach@example.test",
        "org_id": null,
        "org_name": null,
        "scopes": ["user:profile", "user:inference"],
    });
    store
        .set(account, &SecretString::new(record.to_string()))
        .expect("seed secret");
}

fn build_oauth(origin: &Url, setup: impl FnOnce(&InMemorySecretStore)) -> Arc<OAuthManager> {
    let backing = Arc::new(InMemorySecretStore::new());
    setup(&backing);
    let store: Arc<dyn SecretStore> = backing;
    let accounts = SecretAccounts {
        trainingpeaks_cookie: "trainingpeaks-test-cookie".into(),
        anthropic_oauth: ANTHROPIC_ACCOUNT.into(),
        codex_oauth: CODEX_ACCOUNT.into(),
    };
    let endpoints = ModelEndpoints::mock(
        origin,
        CallbackPorts {
            anthropic: 0,
            codex_primary: 0,
            codex_fallback: 0,
        },
    );
    Arc::new(OAuthManager::new(endpoints, store, accounts))
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn jwt(payload: &Value) -> String {
    format!(
        "{}.{}.sig",
        b64url(br#"{"alg":"none","typ":"JWT"}"#),
        b64url(payload.to_string().as_bytes())
    )
}

fn sample_draft() -> Value {
    json!({
        "title": "2 x 15 minutos a 300 W",
        "sport": "bike",
        "description": null,
        "primary_length": "duration",
        "primary_intensity": "watt",
        "blocks": [{
            "type": "repeat",
            "repetitions": 2,
            "steps": [{
                "name": "Trabajo 300 W",
                "intensity_class": "active",
                "length_unit": "second",
                "length_value": 900,
                "open_duration": false,
                "target": {"min": 300, "max": 300},
                "cadence": null,
                "estimated_duration": null,
                "send_off_seconds": null,
                "eco_zone": null,
                "recovery_kind": null,
                "is_default_recovery": false
            }]
        }]
    })
}

fn anthropic_message(stop_reason: &str, content: Vec<Value>) -> Value {
    json!({
        "id": "msg_1",
        "type": "message",
        "role": "assistant",
        "stop_reason": stop_reason,
        "content": content,
    })
}

fn anthropic_tool_use(name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": "toolu_1", "name": name, "input": input})
}

fn tool_response() -> MockResponse {
    MockResponse::json(
        200,
        &anthropic_message(
            "tool_use",
            vec![anthropic_tool_use("workout_draft", sample_draft())],
        ),
    )
}

fn sse_event(data: &Value) -> String {
    format!("data: {data}\n\n")
}

fn codex_success_stream(args: &str) -> String {
    let split = args.len() / 2;
    let (first, second) = args.split_at(split);
    let mut out = String::new();
    out.push_str(": keep-alive\n\n");
    out.push_str(&sse_event(&json!({
        "type": "response.output_item.added",
        "output_index": 0,
        "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
    })));
    out.push_str(&sse_event(&json!({
        "type": "response.function_call_arguments.delta",
        "item_id": "fc_1",
        "delta": first,
    })));
    out.push_str(&sse_event(&json!({
        "type": "response.function_call_arguments.delta",
        "item_id": "fc_1",
        "delta": second,
    })));
    out.push_str(&sse_event(
        &json!({"type": "response.completed", "response": {}}),
    ));
    out
}

fn codex_output_item_done_stream(args: &str) -> String {
    let mut out = String::new();
    out.push_str(&sse_event(&json!({
        "type": "response.output_item.added",
        "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
    })));
    out.push_str(&sse_event(&json!({
        "type": "response.function_call_arguments.delta",
        "item_id": "fc_1",
        "delta": "{\"broken\":",
    })));
    out.push_str(&sse_event(&json!({
        "type": "response.output_item.done",
        "item": {
            "id": "fc_1",
            "type": "function_call",
            "name": "workout_draft",
            "call_id": "call_1",
            "arguments": args,
        },
    })));
    out.push_str(&sse_event(&json!({"type": "response.done"})));
    out
}

fn codex_args_done_stream(args: &str) -> String {
    let mut out = String::new();
    out.push_str(&sse_event(&json!({
        "type": "response.output_item.added",
        "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
    })));
    out.push_str(&sse_event(&json!({
        "type": "response.function_call_arguments.done",
        "item_id": "fc_1",
        "arguments": args,
    })));
    out.push_str(&sse_event(&json!({"type": "response.completed"})));
    out
}

fn model_reason(err: CoreError) -> ModelFailure {
    match err {
        CoreError::Model { reason, .. } => reason,
        other => panic!("expected model error, got {other:?}"),
    }
}

fn messages_for<'a>(requests: &'a [Recorded], path: &str) -> Vec<&'a Recorded> {
    requests.iter().filter(|r| r.path == path).collect()
}

#[tokio::test]
async fn anthropic_request_shape_and_single_tool_success() {
    let (origin, requests) = spawn_server(|_, _| tool_response()).await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    let client = AnthropicClient::new(oauth);
    let prompt = "Ciclismo: 2 por 15 minutos a 300 vatios.";
    let result = client
        .complete("claude-opus-5-5", prompt)
        .await
        .expect("anthropic success");
    assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");
    assert_eq!(result.analysis.total_length, Some(2100));
    assert_eq!(result.analysis.expanded_step_count, Some(3));
    assert_eq!(result.analysis.warnings.len(), 1);
    assert_eq!(result.analysis.warnings[0].path, "blocks[0].steps[1]");
    let openpeaks_core::workout::Block::Repeat { repetitions, steps } = &result.draft.blocks[0]
    else {
        panic!("expected repeat first");
    };
    assert_eq!(*repetitions, 1);
    assert_eq!(steps.len(), 2);
    assert!(steps[1].is_default_recovery);
    assert_eq!(steps[1].length_value, 300);

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let request = &recorded[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/anthropic/v1/messages");
    assert_eq!(request.header("authorization"), Some("Bearer anth-token"));
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("accept"), Some("application/json"));
    assert_eq!(
        request.header("user-agent"),
        Some("claude-cli/2.1.336 (external, cli)")
    );
    assert_eq!(request.header("x-app"), Some("cli"));
    assert_eq!(
        request.header("anthropic-dangerous-direct-browser-access"),
        Some("true")
    );
    assert_eq!(
        request.header("anthropic-beta"),
        Some("claude-code-20250219,oauth-2025-04-20")
    );

    let body = request.body_json();
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["max_tokens"], 16000);
    assert_eq!(body["tool_choice"], json!({"type": "auto"}));
    let system = body["system"].as_array().expect("system array");
    assert_eq!(system.len(), 2);
    assert_eq!(system[0]["type"], "text");
    assert_eq!(
        system[0]["text"],
        "You are Claude Code, Anthropic's official CLI for Claude."
    );
    assert_eq!(system[1]["text"], generation_rules());
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"], prompt);
    assert_eq!(body["tools"][0]["name"], "workout_draft");
    assert_eq!(body["tools"][0]["input_schema"], workout_draft_schema());
}

#[tokio::test]
async fn anthropic_typed_tool_failures() {
    let (origin, _requests) = spawn_server(|request, _| {
        let body = request.body_json();
        let prompt = body["messages"][0]["content"].as_str().unwrap_or("");
        match prompt {
            "no-tool" => MockResponse::json(
                200,
                &anthropic_message("end_turn", vec![json!({"type": "text", "text": "sorry"})]),
            ),
            "two-tools" => MockResponse::json(
                200,
                &anthropic_message(
                    "tool_use",
                    vec![
                        anthropic_tool_use("workout_draft", sample_draft()),
                        anthropic_tool_use("workout_draft", sample_draft()),
                    ],
                ),
            ),
            "refusal" => MockResponse::json(
                200,
                &anthropic_message("refusal", vec![json!({"type": "text", "text": "no"})]),
            ),
            "max-tokens" => MockResponse::json(200, &anthropic_message("max_tokens", vec![])),
            "unexpected" => MockResponse::json(200, &anthropic_message("pause_turn", vec![])),
            "wrong-name" => MockResponse::json(
                200,
                &anthropic_message(
                    "tool_use",
                    vec![anthropic_tool_use("other", sample_draft())],
                ),
            ),
            "schema-invalid" => MockResponse::json(
                200,
                &anthropic_message(
                    "tool_use",
                    vec![anthropic_tool_use("workout_draft", json!({"title": "x"}))],
                ),
            ),
            _ => tool_response(),
        }
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    let client = AnthropicClient::new(oauth);

    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "no-tool")
                .await
                .unwrap_err(),
        ),
        ModelFailure::NoToolCall
    );
    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "two-tools")
                .await
                .unwrap_err(),
        ),
        ModelFailure::MultipleToolCalls
    );
    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "refusal")
                .await
                .unwrap_err(),
        ),
        ModelFailure::Refusal
    );
    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "max-tokens")
                .await
                .unwrap_err(),
        ),
        ModelFailure::MaxTokens
    );
    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "unexpected")
                .await
                .unwrap_err(),
        ),
        ModelFailure::UnexpectedStopReason("pause_turn".into())
    );
    assert_eq!(
        model_reason(
            client
                .complete("claude-opus-5-5", "wrong-name")
                .await
                .unwrap_err(),
        ),
        ModelFailure::WrongToolName("other".into())
    );
    match model_reason(
        client
            .complete("claude-opus-5-5", "schema-invalid")
            .await
            .unwrap_err(),
    ) {
        ModelFailure::SchemaInvalid(errors) => {
            assert!(!errors.is_empty());
            assert!(errors.iter().all(|entry| entry.contains(':')));
        }
        other => panic!("expected SchemaInvalid, got {other:?}"),
    }
}

#[tokio::test]
async fn anthropic_401_refreshes_once_and_resends() {
    let (origin, requests) = spawn_server(|request, _| match request.path.as_str() {
        "/anthropic-platform/v1/oauth/token" => MockResponse::json(
            200,
            &json!({
                "access_token": "anth-token-new",
                "refresh_token": "anth-refresh-new",
                "expires_in": 3600,
                "token_type": "Bearer",
                "scope": "user:profile user:inference",
            }),
        ),
        "/anthropic/v1/messages" => {
            if request.header("authorization") == Some("Bearer anth-token") {
                MockResponse::empty(401)
            } else {
                tool_response()
            }
        }
        _ => MockResponse::empty(404),
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(
            store,
            ANTHROPIC_ACCOUNT,
            "anth-token",
            "anth-refresh-old",
            None,
        );
    });
    let client = AnthropicClient::new(oauth);
    let result = client
        .complete("claude-opus-5-5", "prompt")
        .await
        .expect("recovered success");
    assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");

    let recorded = requests.lock().unwrap();
    let messages = messages_for(&recorded, "/anthropic/v1/messages");
    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[0].header("authorization"),
        Some("Bearer anth-token")
    );
    assert_eq!(
        messages[1].header("authorization"),
        Some("Bearer anth-token-new")
    );
    let refresh = messages_for(&recorded, "/anthropic-platform/v1/oauth/token");
    assert_eq!(refresh.len(), 1);
    let body = refresh[0].body_json();
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(body["refresh_token"], "anth-refresh-old");
}

#[tokio::test]
async fn anthropic_second_401_and_500_do_not_loop() {
    let (origin, requests) = spawn_server(|request, _| match request.path.as_str() {
        "/anthropic-platform/v1/oauth/token" => MockResponse::json(
            200,
            &json!({
                "access_token": "anth-token-new",
                "refresh_token": "anth-refresh-new",
                "expires_in": 3600,
                "token_type": "Bearer",
            }),
        ),
        "/anthropic/v1/messages" => {
            let prompt = request.body_json()["messages"][0]["content"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            if prompt == "always-401" {
                MockResponse::empty(401)
            } else {
                MockResponse::empty(500)
            }
        }
        _ => MockResponse::empty(404),
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    let client = AnthropicClient::new(oauth);

    let err = client
        .complete("claude-opus-5-5", "server-error")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::Request {
            endpoint: "anthropic-messages".into(),
            status: 500
        }
    );
    let err = client
        .complete("claude-opus-5-5", "always-401")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::Request {
            endpoint: "anthropic-messages".into(),
            status: 401
        }
    );
    let recorded = requests.lock().unwrap();
    let messages = messages_for(&recorded, "/anthropic/v1/messages");
    assert_eq!(messages.len(), 3);
    let refresh = messages_for(&recorded, "/anthropic-platform/v1/oauth/token");
    assert_eq!(refresh.len(), 1);
}

#[tokio::test]
async fn anthropic_rate_limit_surfaces_retry_after() {
    let (origin, requests) = spawn_server(|_, _| {
        let mut response = MockResponse::empty(429);
        response.headers.push(("Retry-After".into(), "42".into()));
        response
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    let client = AnthropicClient::new(oauth);
    let err = client
        .complete("claude-opus-5-5", "prompt")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::Model {
            provider: ModelProvider::Anthropic,
            reason: ModelFailure::RateLimited {
                retry_after_seconds: Some(42)
            }
        }
    );
    assert_eq!(
        messages_for(&requests.lock().unwrap(), "/anthropic/v1/messages").len(),
        1
    );
}

fn codex_jwt() -> String {
    jwt(&json!({
        "email": "coach@example.test",
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct-1",
            "chatgpt_plan_type": "plus",
            "chatgpt_data_residency": "us",
            "chatgpt_compute_residency": "eu",
        }
    }))
}

fn codex_success_response() -> MockResponse {
    MockResponse::sse(&codex_success_stream(&sample_draft().to_string()))
}

#[tokio::test]
async fn codex_request_shape_and_delta_stream_success() {
    let (origin, requests) = spawn_server(|_, _| codex_success_response()).await;
    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(
            store,
            CODEX_ACCOUNT,
            &token,
            "codex-refresh",
            Some("acct-1"),
        );
    });
    let client = CodexClient::new(oauth);
    let prompt = "Ciclismo: 2 por 15 minutos a 300 vatios.";
    let result = client
        .complete("gpt-6.2-sol", prompt)
        .await
        .expect("codex success");
    assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");
    assert_eq!(result.analysis.total_length, Some(2100));
    assert_eq!(result.analysis.expanded_step_count, Some(3));
    assert_eq!(result.analysis.warnings.len(), 1);

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let request = &recorded[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/codex/backend-api/codex/responses");
    assert_eq!(
        request.header("authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    assert_eq!(request.header("originator"), Some("omp"));
    assert_eq!(request.header("version"), Some("0.172.0"));
    assert_eq!(
        request.header("x-codex-routing-hint"),
        Some("model=gpt-6.2-sol")
    );
    assert_eq!(request.header("chatgpt-account-id"), Some("acct-1"));
    assert_eq!(
        request.header("x-openai-internal-codex-residency"),
        Some("us")
    );
    assert_eq!(request.header("accept"), Some("text/event-stream"));
    assert_eq!(request.header("content-type"), Some("application/json"));
    let session_id = request.header("session-id").expect("session id");
    assert_eq!(request.header("x-client-request-id"), Some(session_id));
    assert!(uuid::Uuid::parse_str(session_id).is_ok());

    let body = request.body_json();
    assert_eq!(body["model"], "gpt-6.2-sol");
    assert_eq!(body["instructions"], generation_rules());
    assert_eq!(body["input"][0]["role"], "user");
    assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(body["input"][0]["content"][0]["text"], prompt);
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["name"], "workout_draft");
    assert_eq!(body["tools"][0]["parameters"], workout_draft_schema());
    assert_eq!(body["tool_choice"], "required");
    assert_eq!(body["parallel_tool_calls"], false);
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert!(body.get("text").is_none());
    assert!(body.get("response_format").is_none());
    assert!(body.get("reasoning").is_none());
}

#[tokio::test]
async fn codex_residency_header_rules() {
    let (origin, requests) = spawn_server(|_, _| codex_success_response()).await;
    let cases: Vec<(Value, Option<&str>)> = vec![
        (
            json!({"https://api.openai.com/auth": {"chatgpt_data_residency": "eu", "chatgpt_compute_residency": "us"}}),
            Some("eu"),
        ),
        (
            json!({"https://api.openai.com/auth": {"chatgpt_data_residency": "no_constraint", "chatgpt_compute_residency": "us"}}),
            None,
        ),
        (
            json!({"https://api.openai.com/auth": {"chatgpt_compute_residency": "ap-south"}}),
            Some("ap-south"),
        ),
        (json!({"chatgpt_data_residency": "jp"}), Some("jp")),
        (
            json!({"https://api.openai.com/auth": {"chatgpt_data_residency": "no_constraint"}}),
            None,
        ),
    ];
    for (payload, expected) in cases {
        let token = jwt(&payload);
        let oauth = build_oauth(&origin, |store| {
            seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
        });
        let client = CodexClient::new(oauth);
        client
            .complete("gpt-6.2-sol", "prompt")
            .await
            .expect("codex success");
        let recorded = requests.lock().unwrap();
        let request = recorded.last().expect("request recorded");
        assert_eq!(
            request.header("x-openai-internal-codex-residency"),
            expected,
            "payload {payload}"
        );
    }
}

#[tokio::test]
async fn codex_arguments_done_variants() {
    let (origin, requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["input"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let args = sample_draft().to_string();
        match prompt.as_str() {
            "item-done" => MockResponse::sse(&codex_output_item_done_stream(&args)),
            "args-done" => MockResponse::sse(&codex_args_done_stream(&args)),
            _ => MockResponse::empty(404),
        }
    })
    .await;
    let token = codex_jwt();
    for prompt in ["item-done", "args-done"] {
        let oauth = build_oauth(&origin, |store| {
            seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
        });
        let client = CodexClient::new(oauth);
        let result = client
            .complete("gpt-6.2-sol", prompt)
            .await
            .unwrap_or_else(|err| panic!("{prompt} failed: {err:?}"));
        assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");
    }
    assert_eq!(
        messages_for(
            &requests.lock().unwrap(),
            "/codex/backend-api/codex/responses"
        )
        .len(),
        2
    );
}

#[tokio::test]
async fn codex_stream_failures_and_tool_count_errors() {
    let (origin, _requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["input"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let args = sample_draft().to_string();
        match prompt.as_str() {
            "error" => MockResponse::sse(&sse_event(&json!({
                "type": "error",
                "error": {"message": "boom"},
            }))),
            "failed" => MockResponse::sse(&sse_event(&json!({"type": "response.failed"}))),
            "incomplete" => MockResponse::sse(&sse_event(&json!({"type": "response.incomplete"}))),
            "eof" => MockResponse::sse(&sse_event(&json!({
                "type": "response.output_item.added",
                "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
            }))),
            "missing" => {
                let mut stream = String::new();
                stream.push_str(&sse_event(&json!({
                    "type": "response.output_item.added",
                    "item": {"id": "msg_1", "type": "message"},
                })));
                stream.push_str(&sse_event(&json!({"type": "response.completed"})));
                MockResponse::sse(&stream)
            }
            "two" => {
                let mut stream = String::new();
                for id in ["fc_1", "fc_2"] {
                    stream.push_str(&sse_event(&json!({
                        "type": "response.output_item.added",
                        "item": {"id": id, "type": "function_call", "name": "workout_draft", "call_id": id},
                    })));
                    stream.push_str(&sse_event(&json!({
                        "type": "response.function_call_arguments.delta",
                        "item_id": id,
                        "delta": args,
                    })));
                }
                stream.push_str(&sse_event(&json!({"type": "response.completed"})));
                MockResponse::sse(&stream)
            }
            "wrong-name" => {
                let mut stream = String::new();
                stream.push_str(&sse_event(&json!({
                    "type": "response.output_item.added",
                    "item": {"id": "fc_1", "type": "function_call", "name": "other_tool", "call_id": "call_1"},
                })));
                stream.push_str(&sse_event(&json!({
                    "type": "response.function_call_arguments.delta",
                    "item_id": "fc_1",
                    "delta": args,
                })));
                stream.push_str(&sse_event(&json!({"type": "response.completed"})));
                MockResponse::sse(&stream)
            }
            "schema-invalid" => {
                let mut stream = String::new();
                stream.push_str(&sse_event(&json!({
                    "type": "response.output_item.added",
                    "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
                })));
                stream.push_str(&sse_event(&json!({
                    "type": "response.function_call_arguments.done",
                    "item_id": "fc_1",
                    "arguments": "{\"title\":\"x\"}",
                })));
                stream.push_str(&sse_event(&json!({"type": "response.completed"})));
                MockResponse::sse(&stream)
            }
            _ => MockResponse::empty(500),
        }
    })
    .await;
    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
    });
    let client = CodexClient::new(oauth);

    assert_eq!(
        model_reason(client.complete("gpt-6.2-sol", "error").await.unwrap_err(),),
        ModelFailure::StreamFailed("error".into())
    );
    assert_eq!(
        model_reason(client.complete("gpt-6.2-sol", "failed").await.unwrap_err(),),
        ModelFailure::StreamFailed("response.failed".into())
    );
    assert_eq!(
        model_reason(
            client
                .complete("gpt-6.2-sol", "incomplete")
                .await
                .unwrap_err(),
        ),
        ModelFailure::StreamFailed("response.incomplete".into())
    );
    assert_eq!(
        model_reason(client.complete("gpt-6.2-sol", "eof").await.unwrap_err(),),
        ModelFailure::StreamFailed("eof".into())
    );
    assert_eq!(
        model_reason(client.complete("gpt-6.2-sol", "missing").await.unwrap_err(),),
        ModelFailure::NoToolCall
    );
    assert_eq!(
        model_reason(client.complete("gpt-6.2-sol", "two").await.unwrap_err(),),
        ModelFailure::MultipleToolCalls
    );
    assert_eq!(
        model_reason(
            client
                .complete("gpt-6.2-sol", "wrong-name")
                .await
                .unwrap_err(),
        ),
        ModelFailure::WrongToolName("other_tool".into())
    );
    match model_reason(
        client
            .complete("gpt-6.2-sol", "schema-invalid")
            .await
            .unwrap_err(),
    ) {
        ModelFailure::SchemaInvalid(errors) => assert!(!errors.is_empty()),
        other => panic!("expected SchemaInvalid, got {other:?}"),
    }
}

#[tokio::test]
async fn codex_401_refreshes_once_and_resends() {
    let new_token = jwt(&json!({
        "email": "new@example.test",
        "https://api.openai.com/auth": {"chatgpt_account_id": "acct-1"},
    }));
    let new_token_for_handler = new_token.clone();
    let (origin, requests) = spawn_server(move |request, _| match request.path.as_str() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            &json!({
                "access_token": new_token_for_handler,
                "refresh_token": "codex-refresh-new",
                "expires_in": 3600,
                "token_type": "Bearer",
            }),
        ),
        "/codex/backend-api/codex/responses" => {
            if request.header("authorization") == Some("Bearer old-access-token") {
                MockResponse::empty(401)
            } else {
                codex_success_response()
            }
        }
        _ => MockResponse::empty(404),
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(
            store,
            CODEX_ACCOUNT,
            "old-access-token",
            "codex-refresh-old",
            Some("acct-1"),
        );
    });
    let client = CodexClient::new(oauth);
    let result = client
        .complete("gpt-6.2-sol", "prompt")
        .await
        .expect("recovered success");
    assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");

    let recorded = requests.lock().unwrap();
    let responses = messages_for(&recorded, "/codex/backend-api/codex/responses");
    assert_eq!(responses.len(), 2);
    assert_eq!(
        responses[0].header("authorization"),
        Some("Bearer old-access-token")
    );
    assert_eq!(
        responses[1].header("authorization"),
        Some(format!("Bearer {new_token}").as_str())
    );
    let refresh = messages_for(&recorded, "/codex/oauth/token");
    assert_eq!(refresh.len(), 1);
    let body = refresh[0].body_text();
    assert!(body.contains("grant_type=refresh_token"), "body: {body}");
    assert!(
        body.contains("refresh_reason=unauthorized_recovery"),
        "body: {body}"
    );
    assert!(
        body.contains("refresh_token=codex-refresh-old"),
        "body: {body}"
    );
}

#[tokio::test]
async fn codex_broken_stream_after_2xx_does_not_resend() {
    let partial = sse_event(&json!({
        "type": "response.output_item.added",
        "item": {"id": "fc_1", "type": "function_call", "name": "workout_draft", "call_id": "call_1"},
    }));
    let partial_for_handler = partial.clone();
    let (origin, requests) = spawn_server(move |_, _| {
        MockResponse::broken_sse(&partial_for_handler, partial_for_handler.len() + 5000)
    })
    .await;
    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
    });
    let client = CodexClient::new(oauth);
    let err = client.complete("gpt-6.2-sol", "prompt").await.unwrap_err();
    match model_reason(err) {
        ModelFailure::StreamFailed(_) => {}
        other => panic!("expected StreamFailed, got {other:?}"),
    }
    let recorded = requests.lock().unwrap();
    assert_eq!(
        messages_for(&recorded, "/codex/backend-api/codex/responses").len(),
        1
    );
}

#[tokio::test]
async fn model_service_dispatches_by_provider() {
    let (origin, _requests) = spawn_server(|_, _| codex_success_response()).await;
    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
    });
    let service = ModelService::new(oauth);
    assert!(service.oauth().endpoints().mock_origin.is_some());
    let result = service
        .complete_workout(ModelProvider::OpenAiCodex, "gpt-6.2-sol", "prompt")
        .await
        .expect("codex dispatch");
    assert_eq!(result.draft.title, "2 x 15 minutos a 300 W");
    let err = service
        .complete_workout(ModelProvider::Anthropic, "claude-opus-5-5", "prompt")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::ModelSignedOut {
            provider: ModelProvider::Anthropic
        }
    );
}

#[tokio::test]
async fn model_lists_come_from_each_provider_with_its_own_filters() {
    let (origin, requests) = spawn_server(|request, _| match request.path.as_str() {
        "/anthropic/v1/models" => MockResponse::json(
            200,
            &json!({
                "data": [
                    {"id": "claude-opus-5-6", "display_name": "Claude Opus 5.6", "max_tokens": 64000},
                    {"id": "claude-tiny", "display_name": "Claude Tiny", "max_tokens": 4096},
                    {"id": "claude-plain", "max_tokens": 16000},
                    {"id": "claude-named-empty", "display_name": "  "}
                ]
            }),
        ),
        "/codex/backend-api/codex/models" => MockResponse::json(
            200,
            &json!({
                "models": [
                    {"slug": "gpt-hidden", "visibility": "hide", "priority": 0},
                    {"slug": "gpt-b", "display_name": "GPT B", "visibility": "list", "priority": 20},
                    {"slug": "gpt-a", "display_name": "GPT A", "visibility": "list", "priority": 10},
                    {"slug": "gpt-none", "visibility": "list", "priority": 30}
                ]
            }),
        ),
        _ => MockResponse::empty(404),
    })
    .await;
    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
        seed_record(
            store,
            CODEX_ACCOUNT,
            &token,
            "codex-refresh",
            Some("acct-1"),
        );
    });
    let service = ModelService::new(oauth);

    let anthropic = service
        .list_models(ModelProvider::Anthropic)
        .await
        .expect("anthropic list");
    assert_eq!(
        anthropic
            .iter()
            .map(|model| (model.id.as_str(), model.label.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("claude-opus-5-6", "Claude Opus 5.6"),
            ("claude-plain", "claude-plain"),
            ("claude-named-empty", "claude-named-empty"),
        ]
    );
    let codex = service
        .list_models(ModelProvider::OpenAiCodex)
        .await
        .expect("codex list");
    assert_eq!(
        codex
            .iter()
            .map(|model| (model.id.as_str(), model.label.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("gpt-a", "GPT A"),
            ("gpt-b", "GPT B"),
            ("gpt-none", "gpt-none"),
        ]
    );

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    let anthropic_request = &recorded[0];
    assert_eq!(anthropic_request.method, "GET");
    assert_eq!(
        anthropic_request.header("authorization"),
        Some("Bearer anth-token")
    );
    assert_eq!(
        anthropic_request.header("anthropic-beta"),
        Some("claude-code-20250219,oauth-2025-04-20")
    );
    let codex_request = &recorded[1];
    assert_eq!(codex_request.method, "GET");
    assert_eq!(
        codex_request.header("authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    assert_eq!(codex_request.header("chatgpt-account-id"), Some("acct-1"));
    assert_eq!(codex_request.header("version"), Some("0.172.0"));
}

#[tokio::test]
async fn model_list_refreshes_once_on_401() {
    let (origin, requests) = spawn_server(|request, index| match request.path.as_str() {
        "/anthropic-platform/v1/oauth/token" => MockResponse::json(
            200,
            &json!({
                "access_token": "anth-token-new",
                "refresh_token": "anth-refresh-new",
                "expires_in": 3600
            }),
        ),
        "/anthropic/v1/models" if index == 0 => MockResponse::empty(401),
        "/anthropic/v1/models" => MockResponse::json(
            200,
            &json!({"data": [{"id": "claude-opus-5-6", "display_name": "Claude Opus 5.6"}]}),
        ),
        _ => MockResponse::empty(404),
    })
    .await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    let service = ModelService::new(oauth);
    let models = service
        .list_models(ModelProvider::Anthropic)
        .await
        .expect("list after refresh");
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "claude-opus-5-6");
    let recorded = requests.lock().unwrap();
    assert_eq!(
        messages_for(&recorded, "/anthropic-platform/v1/oauth/token").len(),
        1
    );
    let list_requests = messages_for(&recorded, "/anthropic/v1/models");
    assert_eq!(list_requests.len(), 2);
    assert_eq!(
        list_requests[1].header("authorization"),
        Some("Bearer anth-token-new")
    );
}

#[tokio::test]
async fn model_list_reports_signed_out_empty_malformed_and_rate_limited() {
    let (origin, requests) = spawn_server(|request, _| match request.path.as_str() {
        "/anthropic/v1/models" => MockResponse::json(200, &json!({"data": []})),
        "/codex/backend-api/codex/models" => MockResponse::json(200, &json!({"unexpected": 1})),
        _ => MockResponse::empty(404),
    })
    .await;
    let signed_out = ModelService::new(build_oauth(&origin, |_| {}));
    assert_eq!(
        signed_out
            .list_models(ModelProvider::Anthropic)
            .await
            .unwrap_err(),
        CoreError::ModelSignedOut {
            provider: ModelProvider::Anthropic
        }
    );
    assert!(
        messages_for(&requests.lock().unwrap(), "/anthropic/v1/models").is_empty(),
        "signed-out listing makes no request"
    );

    let token = codex_jwt();
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
        seed_record(store, CODEX_ACCOUNT, &token, "codex-refresh", None);
    });
    let service = ModelService::new(oauth);
    match service
        .list_models(ModelProvider::Anthropic)
        .await
        .unwrap_err()
    {
        CoreError::Schema { endpoint, .. } => assert_eq!(endpoint, "anthropic-models"),
        other => panic!("expected schema error, got {other:?}"),
    }
    match service
        .list_models(ModelProvider::OpenAiCodex)
        .await
        .unwrap_err()
    {
        CoreError::Schema { endpoint, .. } => assert_eq!(endpoint, "codex-models"),
        other => panic!("expected schema error, got {other:?}"),
    }

    let (origin, _) = spawn_server(|_, _| MockResponse::empty(503)).await;
    let oauth = build_oauth(&origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    });
    assert_eq!(
        ModelService::new(oauth)
            .list_models(ModelProvider::Anthropic)
            .await
            .unwrap_err(),
        CoreError::Request {
            endpoint: "anthropic-models".into(),
            status: 503
        }
    );
}
