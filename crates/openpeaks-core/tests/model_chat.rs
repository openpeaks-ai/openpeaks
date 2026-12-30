use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openpeaks_core::error::{CoreError, ModelFailure};
use openpeaks_core::model::{
    AnthropicClient, CallbackPorts, ChatMessage, ChatModel, ChatRequest, ChatRole, ChatTurn,
    CodexClient, ContentBlock, ModelEndpoints, ModelProvider, ModelService, OAuthManager,
    StopReason, ToolSpec, WorkoutModel,
};
use openpeaks_core::secret::{InMemorySecretStore, SecretAccounts, SecretStore, SecretString};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const ANTHROPIC_ACCOUNT: &str = "anthropic-test-oauth";
const CODEX_ACCOUNT: &str = "codex-test-oauth";
const ANTHROPIC_IDENTITY: &str = "You are Claude Code, Anthropic's official CLI for Claude.";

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
}

impl MockResponse {
    fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(body).expect("encode mock response"),
        }
    }

    fn sse(body: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: body.as_bytes().to_vec(),
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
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
                let length = response.body.len();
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

fn anthropic_oauth(origin: &Url) -> Arc<OAuthManager> {
    build_oauth(origin, |store| {
        seed_record(store, ANTHROPIC_ACCOUNT, "anth-token", "anth-refresh", None);
    })
}

fn codex_oauth(origin: &Url, token: &str) -> Arc<OAuthManager> {
    build_oauth(origin, |store| {
        seed_record(store, CODEX_ACCOUNT, token, "codex-refresh", Some("acct-1"));
    })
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

fn model_reason(err: CoreError) -> ModelFailure {
    match err {
        CoreError::Model { reason, .. } => reason,
        other => panic!("expected model error, got {other:?}"),
    }
}

fn messages_for<'a>(requests: &'a [Recorded], path: &str) -> Vec<&'a Recorded> {
    requests.iter().filter(|r| r.path == path).collect()
}

fn sse_event(data: &Value) -> String {
    format!("data: {data}\n\n")
}

fn named_events(events: &[Value]) -> MockResponse {
    let mut body = String::new();
    for event in events {
        let kind = event["type"].as_str().unwrap_or("");
        body.push_str(&format!("event: {kind}\ndata: {event}\n\n"));
    }
    MockResponse::sse(&body)
}

fn plain_events(events: &[Value]) -> MockResponse {
    let mut body = String::new();
    for event in events {
        body.push_str(&sse_event(event));
    }
    MockResponse::sse(&body)
}

const ANTHROPIC_MODEL: &str = "claude-opus-5-5";
const CODEX_MODEL: &str = "gpt-6.2-sol";

fn plain_request(system: &str, text: &str) -> ChatRequest {
    ChatRequest {
        model: ANTHROPIC_MODEL.into(),
        system: system.to_owned(),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            blocks: vec![ContentBlock::Text {
                text: text.to_owned(),
            }],
        }],
        tools: Vec::new(),
    }
}

fn lookup_tool() -> ToolSpec {
    ToolSpec {
        name: "lookup".into(),
        description: "Look up an athlete".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"q": {"type": "string"}},
            "required": ["q"],
        }),
    }
}

fn opaque_reasoning() -> Value {
    json!({
        "id": "rs_1",
        "type": "reasoning",
        "summary": [],
        "encrypted_content": "abc123",
    })
}

fn transcript_request() -> ChatRequest {
    ChatRequest {
        model: CODEX_MODEL.into(),
        system: "SYS".into(),
        messages: vec![
            ChatMessage {
                role: ChatRole::User,
                blocks: vec![ContentBlock::Text {
                    text: "find".into(),
                }],
            },
            ChatMessage {
                role: ChatRole::Assistant,
                blocks: vec![
                    ContentBlock::Text {
                        text: "Checking".into(),
                    },
                    ContentBlock::ToolCall {
                        id: "call_1".into(),
                        name: "lookup".into(),
                        input: json!({"q": "x"}),
                    },
                    ContentBlock::Opaque {
                        provider: ModelProvider::OpenAiCodex,
                        model: CODEX_MODEL.into(),
                        value: opaque_reasoning(),
                    },
                    ContentBlock::Opaque {
                        provider: ModelProvider::Anthropic,
                        model: ANTHROPIC_MODEL.into(),
                        value: json!({"type": "draft_only", "value": 1}),
                    },
                ],
            },
            ChatMessage {
                role: ChatRole::User,
                blocks: vec![ContentBlock::ToolResult {
                    call_id: "call_1".into(),
                    content: "found".into(),
                    is_error: false,
                }],
            },
        ],
        tools: vec![lookup_tool()],
    }
}

fn anthropic_text_turn(chunks: &[&str], stop_reason: &str) -> MockResponse {
    let mut events = vec![
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": []}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    ];
    for chunk in chunks {
        events.push(json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": {"type": "text_delta", "text": chunk},
        }));
    }
    events.push(json!({"type": "content_block_stop", "index": 0}));
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": stop_reason}}));
    events.push(json!({"type": "message_stop"}));
    named_events(&events)
}

fn anthropic_tool_events(calls: &[(&str, &str, &str, &[&str])], stop_reason: &str) -> MockResponse {
    let mut events = vec![
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": []}}),
    ];
    for (index, (id, name, _full, fragments)) in calls.iter().enumerate() {
        events.push(json!({
            "type": "content_block_start",
            "index": index,
            "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}},
        }));
        for fragment in fragments.iter() {
            events.push(json!({
                "type": "content_block_delta",
                "index": index,
                "delta": {"type": "input_json_delta", "partial_json": fragment},
            }));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
    }
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": stop_reason}}));
    events.push(json!({"type": "message_stop"}));
    named_events(&events)
}

fn codex_text_turn(chunks: &[&str], final_text: &str) -> MockResponse {
    let mut events: Vec<Value> = chunks
        .iter()
        .map(|chunk| {
            json!({
                "type": "response.output_text.delta",
                "item_id": "msg_1",
                "output_index": 0,
                "content_index": 0,
                "delta": chunk,
            })
        })
        .collect();
    events.push(json!({
        "type": "response.completed",
        "response": {
            "id": "resp_1",
            "output": [{
                "id": "msg_1",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": final_text}],
            }],
        },
    }));
    plain_events(&events)
}

fn codex_completed(output: Value) -> Value {
    json!({
        "type": "response.completed",
        "response": {"id": "resp_1", "output": output},
    })
}

fn codex_function_call(item_id: &str, call_id: &str, name: &str, arguments: &str) -> Value {
    json!({
        "id": item_id,
        "type": "function_call",
        "call_id": call_id,
        "name": name,
        "arguments": arguments,
    })
}

fn codex_message(text: &str) -> Value {
    json!({
        "id": "msg_1",
        "type": "message",
        "role": "assistant",
        "content": [{"type": "output_text", "text": text}],
    })
}

#[tokio::test]
async fn anthropic_plain_text_stream_emits_increments_and_end_turn() {
    let (origin, requests) =
        spawn_server(|_, _| anthropic_text_turn(&["Hola ", "mundo"], "end_turn")).await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let request = plain_request("SYS", "hello");
    let pieces = Mutex::new(Vec::<String>::new());
    let turn = client
        .stream_chat(&request, &|piece| {
            pieces.lock().unwrap().push(piece.to_owned());
        })
        .await
        .expect("anthropic text stream");
    assert_eq!(
        *pieces.lock().unwrap(),
        vec!["Hola ".to_owned(), "mundo".to_owned()]
    );
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![ContentBlock::Text {
                text: "Hola mundo".into()
            }],
            stop_reason: StopReason::EndTurn,
        }
    );

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let request = &recorded[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/anthropic/v1/messages");
    assert_eq!(request.header("authorization"), Some("Bearer anth-token"));
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("x-app"), Some("cli"));
    let body = request.body_json();
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["max_tokens"], 8192);
    assert_eq!(body["stream"], true);
    assert_eq!(body["system"][0]["type"], "text");
    assert_eq!(body["system"][0]["text"], ANTHROPIC_IDENTITY);
    assert_eq!(body["system"][1]["type"], "text");
    assert_eq!(body["system"][1]["text"], "SYS");
    assert_eq!(
        body["messages"],
        json!([{
            "role": "user",
            "content": [{"type": "text", "text": "hello"}],
        }])
    );
    assert!(body.get("tools").is_none());
    assert!(body.get("tool_choice").is_none());
}

#[tokio::test]
async fn codex_plain_text_stream_emits_increments_and_end_turn() {
    let (origin, requests) =
        spawn_server(|_, _| codex_text_turn(&["Hola ", "mundo"], "Hola mundo")).await;
    let token = codex_jwt();
    let client = CodexClient::new(codex_oauth(&origin, &token));
    let request = ChatRequest {
        model: CODEX_MODEL.into(),
        ..plain_request("SYS", "hello")
    };
    let pieces = Mutex::new(Vec::<String>::new());
    let turn = client
        .stream_chat(&request, &|piece| {
            pieces.lock().unwrap().push(piece.to_owned());
        })
        .await
        .expect("codex text stream");
    assert_eq!(
        *pieces.lock().unwrap(),
        vec!["Hola ".to_owned(), "mundo".to_owned()]
    );
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![ContentBlock::Text {
                text: "Hola mundo".into()
            }],
            stop_reason: StopReason::EndTurn,
        }
    );

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    let request = &recorded[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/codex/backend-api/codex/responses");
    assert_eq!(
        request.header("authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    assert_eq!(request.header("accept"), Some("text/event-stream"));
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("originator"), Some("omp"));
    assert_eq!(
        request.header("x-codex-routing-hint"),
        Some("model=gpt-6.2-sol")
    );
    assert_eq!(request.header("chatgpt-account-id"), Some("acct-1"));
    assert_eq!(
        request.header("x-openai-internal-codex-residency"),
        Some("us")
    );
    let session_id = request.header("session-id").expect("session id");
    assert_eq!(request.header("x-client-request-id"), Some(session_id));
    assert!(uuid::Uuid::parse_str(session_id).is_ok());

    let body = request.body_json();
    assert_eq!(body["model"], "gpt-6.2-sol");
    assert_eq!(body["instructions"], "SYS");
    assert_eq!(
        body["input"],
        json!([{
            "role": "user",
            "content": [{"type": "input_text", "text": "hello"}],
        }])
    );
    assert_eq!(body["parallel_tool_calls"], false);
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert!(body.get("tools").is_none());
    assert!(body.get("tool_choice").is_none());
}

#[tokio::test]
async fn anthropic_single_tool_call_with_streamed_arguments() {
    let (origin, _requests) = spawn_server(|_, _| {
        anthropic_tool_events(
            &[("toolu_1", "lookup", "", &["{\"q\":\"ath", "lete\"}"])],
            "tool_use",
        )
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let turn = client
        .stream_chat(&transcript_request(), &|_| {})
        .await
        .expect("anthropic tool stream");
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![ContentBlock::ToolCall {
                id: "toolu_1".into(),
                name: "lookup".into(),
                input: json!({"q": "athlete"}),
            }],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn codex_single_tool_call_with_streamed_arguments() {
    let (origin, _requests) = spawn_server(|_, _| {
        let events = vec![
            json!({
                "type": "response.output_item.added",
                "output_index": 0,
                "item": {
                    "id": "fc_1",
                    "type": "function_call",
                    "call_id": "call_1",
                    "name": "lookup",
                },
            }),
            json!({
                "type": "response.function_call_arguments.delta",
                "item_id": "fc_1",
                "delta": "{\"q\":\"ath",
            }),
            json!({
                "type": "response.function_call_arguments.delta",
                "item_id": "fc_1",
                "delta": "lete\"}",
            }),
            codex_completed(json!([codex_function_call(
                "fc_1",
                "call_1",
                "lookup",
                "{\"q\":\"athlete\"}"
            ),])),
        ];
        plain_events(&events)
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let turn = client
        .stream_chat(&transcript_request(), &|_| {})
        .await
        .expect("codex tool stream");
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![ContentBlock::ToolCall {
                id: "call_1".into(),
                name: "lookup".into(),
                input: json!({"q": "athlete"}),
            }],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn codex_falls_back_to_streamed_text_and_calls_when_output_missing() {
    let (origin, _requests) = spawn_server(|_, _| {
        let events = vec![
            json!({
                "type": "response.output_text.delta",
                "item_id": "msg_1",
                "output_index": 0,
                "delta": "Hola ",
            }),
            json!({
                "type": "response.output_text.delta",
                "item_id": "msg_1",
                "output_index": 0,
                "delta": "mundo",
            }),
            json!({
                "type": "response.output_item.added",
                "output_index": 1,
                "item": {
                    "id": "fc_1",
                    "type": "function_call",
                    "call_id": "call_1",
                    "name": "lookup",
                },
            }),
            json!({
                "type": "response.function_call_arguments.delta",
                "item_id": "fc_1",
                "delta": "{\"q\":\"athlete\"}",
            }),
            json!({"type": "response.completed", "response": {}}),
        ];
        plain_events(&events)
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let pieces = Mutex::new(Vec::<String>::new());
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|piece| {
            pieces.lock().unwrap().push(piece.to_owned());
        })
        .await
        .expect("codex fallback stream");
    assert_eq!(
        *pieces.lock().unwrap(),
        vec!["Hola ".to_owned(), "mundo".to_owned()]
    );
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![
                ContentBlock::Text {
                    text: "Hola mundo".into()
                },
                ContentBlock::ToolCall {
                    id: "call_1".into(),
                    name: "lookup".into(),
                    input: json!({"q": "athlete"}),
                },
            ],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn anthropic_text_and_tool_call_preserve_order() {
    let (origin, _requests) = spawn_server(|_, _| {
        let events = vec![
            json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": []}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": {"type": "text_delta", "text": "Reviso."},
            }),
            json!({"type": "content_block_stop", "index": 0}),
            json!({
                "type": "content_block_start",
                "index": 1,
                "content_block": {"type": "tool_use", "id": "toolu_2", "name": "lookup", "input": {}},
            }),
            json!({
                "type": "content_block_delta",
                "index": 1,
                "delta": {"type": "input_json_delta", "partial_json": "{\"q\":\"x\"}"},
            }),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ];
        named_events(&events)
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("anthropic mixed stream");
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![
                ContentBlock::Text {
                    text: "Reviso.".into()
                },
                ContentBlock::ToolCall {
                    id: "toolu_2".into(),
                    name: "lookup".into(),
                    input: json!({"q": "x"}),
                },
            ],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn codex_text_and_tool_call_preserve_order() {
    let (origin, _requests) = spawn_server(|_, _| {
        let events = vec![
            json!({
                "type": "response.output_text.delta",
                "item_id": "msg_1",
                "output_index": 0,
                "delta": "Reviso.",
            }),
            codex_completed(json!([
                codex_message("Reviso."),
                codex_function_call("fc_2", "call_2", "lookup", "{\"q\":\"x\"}"),
            ])),
        ];
        plain_events(&events)
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("codex mixed stream");
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![
                ContentBlock::Text {
                    text: "Reviso.".into()
                },
                ContentBlock::ToolCall {
                    id: "call_2".into(),
                    name: "lookup".into(),
                    input: json!({"q": "x"}),
                },
            ],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn anthropic_multiple_tool_calls_preserve_order() {
    let (origin, _requests) = spawn_server(|_, _| {
        anthropic_tool_events(
            &[
                ("toolu_1", "lookup", "", &["{\"q\":\"a\"}"]),
                ("toolu_2", "other", "", &["{\"q\":\"b\"}"]),
            ],
            "tool_use",
        )
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("anthropic multiple tools");
    assert_eq!(
        turn.blocks,
        vec![
            ContentBlock::ToolCall {
                id: "toolu_1".into(),
                name: "lookup".into(),
                input: json!({"q": "a"}),
            },
            ContentBlock::ToolCall {
                id: "toolu_2".into(),
                name: "other".into(),
                input: json!({"q": "b"}),
            },
        ]
    );
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
}

#[tokio::test]
async fn codex_multiple_tool_calls_preserve_order() {
    let (origin, _requests) = spawn_server(|_, _| {
        plain_events(&[codex_completed(json!([
            codex_function_call("fc_1", "call_1", "lookup", "{\"q\":\"a\"}"),
            codex_function_call("fc_2", "call_2", "other", "{\"q\":\"b\"}"),
        ]))])
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("codex multiple tools");
    assert_eq!(
        turn.blocks,
        vec![
            ContentBlock::ToolCall {
                id: "call_1".into(),
                name: "lookup".into(),
                input: json!({"q": "a"}),
            },
            ContentBlock::ToolCall {
                id: "call_2".into(),
                name: "other".into(),
                input: json!({"q": "b"}),
            },
        ]
    );
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
}

#[tokio::test]
async fn anthropic_request_body_maps_transcript_tools_and_drops_opaque() {
    let (origin, requests) = spawn_server(|_, _| anthropic_text_turn(&["ok"], "end_turn")).await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let request = transcript_request();
    client
        .stream_chat(&request, &|_| {})
        .await
        .expect("anthropic transcript");

    let recorded = requests.lock().unwrap();
    let body = recorded[0].body_json();
    assert_eq!(
        body["system"],
        json!([
            {"type": "text", "text": ANTHROPIC_IDENTITY},
            {"type": "text", "text": "SYS"},
        ])
    );
    assert_eq!(
        body["messages"],
        json!([
            {
                "role": "user",
                "content": [{"type": "text", "text": "find"}],
            },
            {
                "role": "assistant",
                "content": [
                    {"type": "text", "text": "Checking"},
                    {
                        "type": "tool_use",
                        "id": "call_1",
                        "name": "lookup",
                        "input": {"q": "x"},
                    },
                ],
            },
            {
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "call_1",
                    "content": "found",
                    "is_error": false,
                }],
            },
        ])
    );
    assert_eq!(
        body["tools"],
        json!([{
            "name": "lookup",
            "description": "Look up an athlete",
            "input_schema": lookup_tool().input_schema,
        }])
    );
    assert_eq!(body["tool_choice"], json!({"type": "auto"}));
}

#[tokio::test]
async fn codex_request_body_maps_transcript_tools_and_filters_opaque() {
    let (origin, requests) = spawn_server(|_, _| codex_text_turn(&["ok"], "ok")).await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let request = transcript_request();
    client
        .stream_chat(&request, &|_| {})
        .await
        .expect("codex transcript");

    let recorded = requests.lock().unwrap();
    let body = recorded[0].body_json();
    assert_eq!(body["instructions"], "SYS");
    assert_eq!(
        body["input"],
        json!([
            {
                "role": "user",
                "content": [{"type": "input_text", "text": "find"}],
            },
            {
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Checking"}],
            },
            {
                "type": "function_call",
                "call_id": "call_1",
                "name": "lookup",
                "arguments": "{\"q\":\"x\"}",
            },
            opaque_reasoning(),
            {
                "type": "function_call_output",
                "call_id": "call_1",
                "output": "found",
            },
        ])
    );
    assert_eq!(
        body["tools"],
        json!([{
            "type": "function",
            "name": "lookup",
            "description": "Look up an athlete",
            "parameters": lookup_tool().input_schema,
        }])
    );
    assert_eq!(body["tool_choice"], "auto");
}

#[tokio::test]
async fn codex_reasoning_item_round_trips_as_opaque_in_next_request() {
    let (origin, requests) = spawn_server(|_, index| {
        if index == 0 {
            plain_events(&[codex_completed(json!([
                opaque_reasoning(),
                codex_message("Listo"),
            ]))])
        } else {
            plain_events(&[codex_completed(json!([codex_message("Fin")]))])
        }
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let first_request = ChatRequest {
        model: CODEX_MODEL.into(),
        ..plain_request("SYS", "first")
    };
    let first_turn = client
        .stream_chat(&first_request, &|_| {})
        .await
        .expect("first codex turn");
    assert_eq!(
        first_turn,
        ChatTurn {
            blocks: vec![
                ContentBlock::Opaque {
                    provider: ModelProvider::OpenAiCodex,
                    model: CODEX_MODEL.into(),
                    value: opaque_reasoning(),
                },
                ContentBlock::Text {
                    text: "Listo".into()
                },
            ],
            stop_reason: StopReason::EndTurn,
        }
    );

    let second_request = ChatRequest {
        model: CODEX_MODEL.into(),
        system: "SYS".into(),
        messages: vec![
            ChatMessage {
                role: ChatRole::User,
                blocks: vec![ContentBlock::Text {
                    text: "first".into(),
                }],
            },
            ChatMessage {
                role: ChatRole::Assistant,
                blocks: first_turn.blocks,
            },
            ChatMessage {
                role: ChatRole::User,
                blocks: vec![ContentBlock::Text {
                    text: "second".into(),
                }],
            },
        ],
        tools: Vec::new(),
    };
    client
        .stream_chat(&second_request, &|_| {})
        .await
        .expect("second codex turn");

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    let body = recorded[1].body_json();
    assert_eq!(
        body["input"],
        json!([
            {
                "role": "user",
                "content": [{"type": "input_text", "text": "first"}],
            },
            opaque_reasoning(),
            {
                "role": "assistant",
                "content": [{"type": "output_text", "text": "Listo"}],
            },
            {
                "role": "user",
                "content": [{"type": "input_text", "text": "second"}],
            },
        ])
    );
}

#[tokio::test]
async fn anthropic_stream_chat_refreshes_once_on_401() {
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
            if request.header("authorization") == Some("Bearer anth-token") {
                MockResponse::empty(401)
            } else {
                anthropic_text_turn(&["recovered"], "end_turn")
            }
        }
        _ => MockResponse::empty(404),
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("anthropic recovered stream");
    assert_eq!(
        turn.blocks,
        vec![ContentBlock::Text {
            text: "recovered".into()
        }]
    );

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
    assert_eq!(body["refresh_token"], "anth-refresh");
}

#[tokio::test]
async fn codex_stream_chat_refreshes_once_on_401() {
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
                codex_text_turn(&["recovered"], "recovered")
            }
        }
        _ => MockResponse::empty(404),
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, "old-access-token"));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("codex recovered stream");
    assert_eq!(
        turn.blocks,
        vec![ContentBlock::Text {
            text: "recovered".into()
        }]
    );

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
    assert!(body.contains("refresh_token=codex-refresh"), "body: {body}");
}

#[tokio::test]
async fn anthropic_stream_chat_rate_limit_surfaces_retry_after() {
    let (origin, requests) = spawn_server(|_, _| {
        let mut response = MockResponse::empty(429);
        response.headers.push(("Retry-After".into(), "42".into()));
        response
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let err = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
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

#[tokio::test]
async fn codex_stream_chat_rate_limit_surfaces_retry_after() {
    let (origin, requests) = spawn_server(|_, _| {
        let mut response = MockResponse::empty(429);
        response.headers.push(("Retry-After".into(), "17".into()));
        response
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let err = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::Model {
            provider: ModelProvider::OpenAiCodex,
            reason: ModelFailure::RateLimited {
                retry_after_seconds: Some(17)
            }
        }
    );
    assert_eq!(
        messages_for(
            &requests.lock().unwrap(),
            "/codex/backend-api/codex/responses"
        )
        .len(),
        1
    );
}

#[tokio::test]
async fn anthropic_stream_error_and_missing_message_stop_are_stream_failed() {
    let (origin, _requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        match prompt.as_str() {
            "error" => named_events(&[json!({
                "type": "error",
                "error": {"type": "overloaded_error", "message": "boom"},
            })]),
            "no-stop" => named_events(&[
                json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": []}}),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                json!({
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": {"type": "text_delta", "text": "partial"},
                }),
                json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
            ]),
            _ => MockResponse::empty(500),
        }
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    for prompt in ["error", "no-stop"] {
        let err = client
            .stream_chat(&plain_request("SYS", prompt), &|_| {})
            .await
            .unwrap_err();
        match model_reason(err) {
            ModelFailure::StreamFailed(_) => {}
            other => panic!("expected StreamFailed for {prompt}, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn codex_stream_error_failed_incomplete_and_eof_are_stream_failed() {
    let (origin, _requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["input"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        match prompt.as_str() {
            "error" => plain_events(&[json!({
                "type": "error",
                "error": {"message": "boom"},
            })]),
            "failed" => plain_events(&[json!({"type": "response.failed"})]),
            "incomplete" => plain_events(&[json!({"type": "response.incomplete"})]),
            "eof" => plain_events(&[json!({
                "type": "response.output_text.delta",
                "item_id": "msg_1",
                "output_index": 0,
                "delta": "partial",
            })]),
            _ => MockResponse::empty(500),
        }
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let cases = [
        ("error", "error"),
        ("failed", "response.failed"),
        ("incomplete", "response.incomplete"),
        ("eof", "eof"),
    ];
    for (prompt, expected) in cases {
        let err = client
            .stream_chat(&plain_request("SYS", prompt), &|_| {})
            .await
            .unwrap_err();
        assert_eq!(
            model_reason(err),
            ModelFailure::StreamFailed(expected.into()),
            "prompt {prompt}"
        );
    }
}

#[tokio::test]
async fn anthropic_refusal_and_max_tokens_stop_reasons() {
    let (origin, _requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        match prompt.as_str() {
            "refusal" => anthropic_text_turn(&["Lo siento"], "refusal"),
            "max-tokens" => anthropic_text_turn(&["parcial"], "max_tokens"),
            "empty" => anthropic_text_turn(&[], "end_turn"),
            _ => MockResponse::empty(500),
        }
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let refusal = client
        .stream_chat(&plain_request("SYS", "refusal"), &|_| {})
        .await
        .expect("refusal turn");
    assert_eq!(
        refusal,
        ChatTurn {
            blocks: vec![ContentBlock::Text {
                text: "Lo siento".into()
            }],
            stop_reason: StopReason::Refusal,
        }
    );
    let max_tokens = client
        .stream_chat(&plain_request("SYS", "max-tokens"), &|_| {})
        .await
        .expect("max tokens turn");
    assert_eq!(
        max_tokens,
        ChatTurn {
            blocks: vec![ContentBlock::Text {
                text: "parcial".into()
            }],
            stop_reason: StopReason::MaxTokens,
        }
    );
    let empty = client
        .stream_chat(&plain_request("SYS", "empty"), &|_| {})
        .await
        .expect("empty turn");
    assert_eq!(
        empty,
        ChatTurn {
            blocks: Vec::new(),
            stop_reason: StopReason::EndTurn,
        }
    );
}

#[tokio::test]
async fn anthropic_unexpected_stop_reason_and_malformed_tool_arguments() {
    let (origin, _requests) = spawn_server(|request, _| {
        let prompt = request.body_json()["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        match prompt.as_str() {
            "unexpected" => anthropic_text_turn(&["ok"], "pause_turn"),
            "bad-json" => {
                anthropic_tool_events(&[("toolu_1", "lookup", "", &["{\"q\":"])], "tool_use")
            }
            "empty-args" => anthropic_tool_events(&[("toolu_1", "lookup", "", &[])], "tool_use"),
            _ => MockResponse::empty(500),
        }
    })
    .await;
    let client = AnthropicClient::new(anthropic_oauth(&origin));
    let err = client
        .stream_chat(&plain_request("SYS", "unexpected"), &|_| {})
        .await
        .unwrap_err();
    assert_eq!(
        model_reason(err),
        ModelFailure::UnexpectedStopReason("pause_turn".into())
    );
    let err = client
        .stream_chat(&plain_request("SYS", "bad-json"), &|_| {})
        .await
        .unwrap_err();
    match model_reason(err) {
        ModelFailure::Malformed(_) => {}
        other => panic!("expected Malformed, got {other:?}"),
    }
    let empty = client
        .stream_chat(&plain_request("SYS", "empty-args"), &|_| {})
        .await
        .expect("empty args turn");
    assert_eq!(
        empty,
        ChatTurn {
            blocks: vec![ContentBlock::ToolCall {
                id: "toolu_1".into(),
                name: "lookup".into(),
                input: json!({}),
            }],
            stop_reason: StopReason::ToolUse,
        }
    );
}

#[tokio::test]
async fn codex_refusal_sets_refusal_stop_reason() {
    let (origin, _requests) = spawn_server(|_, _| {
        plain_events(&[codex_completed(json!([{
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "refusal", "refusal": "No puedo"}],
        }]))])
    })
    .await;
    let client = CodexClient::new(codex_oauth(&origin, &codex_jwt()));
    let turn = client
        .stream_chat(&plain_request("SYS", "hello"), &|_| {})
        .await
        .expect("codex refusal");
    assert_eq!(
        turn,
        ChatTurn {
            blocks: vec![ContentBlock::Text {
                text: "No puedo".into()
            }],
            stop_reason: StopReason::Refusal,
        }
    );
}

#[tokio::test]
async fn model_service_dispatches_chat_by_provider_and_coerces_to_both_traits() {
    let token = codex_jwt();
    let (origin, requests) = spawn_server(move |request, _| match request.path.as_str() {
        "/anthropic/v1/messages" => anthropic_text_turn(&["from anthropic"], "end_turn"),
        "/codex/backend-api/codex/responses" => codex_text_turn(&["from codex"], "from codex"),
        _ => MockResponse::empty(404),
    })
    .await;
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
    let service = Arc::new(ModelService::new(oauth));
    let chat: Arc<dyn ChatModel> = service.clone();
    let workouts: Arc<dyn WorkoutModel> = service.clone();
    assert_eq!(Arc::strong_count(&service), 3);
    drop(workouts);

    let request = plain_request("SYS", "hello");
    let anthropic = chat
        .stream_chat(ModelProvider::Anthropic, &request, &|_| {})
        .await
        .expect("anthropic dispatch");
    assert_eq!(
        anthropic.blocks,
        vec![ContentBlock::Text {
            text: "from anthropic".into()
        }]
    );
    let codex = chat
        .stream_chat(ModelProvider::OpenAiCodex, &request, &|_| {})
        .await
        .expect("codex dispatch");
    assert_eq!(
        codex.blocks,
        vec![ContentBlock::Text {
            text: "from codex".into()
        }]
    );
    let recorded = requests.lock().unwrap();
    assert_eq!(messages_for(&recorded, "/anthropic/v1/messages").len(), 1);
    assert_eq!(
        messages_for(&recorded, "/codex/backend-api/codex/responses").len(),
        1
    );
}
