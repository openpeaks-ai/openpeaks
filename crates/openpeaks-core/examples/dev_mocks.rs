//! Dev-only loopback mocks for the model OAuth/API and TrainingPeaks verification flow.
//!
//! WARNING: JSONL request logs written by this example can contain prompts,
//! athlete zones/FTP and workout content. Use synthetic loopback data only and
//! never commit logs.
//!
//! Usage:
//!   cargo run -p openpeaks-core --example dev_mocks -- --model-port <P1> --tp-port <P2> --log <path.jsonl>
//!
//! Hand-rolled HTTP/1.1 on 127.0.0.1 (no extra dependencies). Never logs token or
//! cookie values; only header presence booleans.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TP_COOKIE_VALUE: &str = "mock-tp-cookie-value";
const TP_BEARER: &str = "mock-tp-bearer";
const WORKOUT_DETAILS: &str =
    include_str!("../tests/fixtures/trainingpeaks-workout-details-synthetic.json");
const WATT_PROMPT: &str = "Ciclismo: 3 por 30 minutos a 250–300 W.";
const ANALYTICS_KEYS: [&str; 4] = [
    "estimated_duration",
    "send_off_seconds",
    "eco_zone",
    "recovery_kind",
];

fn draft_value() -> Value {
    json!({
        "title": "2 x 15 min al 88-94% FTP",
        "sport": "bike",
        "description": null,
        "primary_length": "duration",
        "primary_intensity": "percentOfFtp",
        "blocks": [{
            "type": "repeat",
            "repetitions": 2,
            "steps": [{
                "name": "15 min al 88-94% FTP",
                "intensity_class": "active",
                "length_unit": "second",
                "length_value": 900,
                "open_duration": false,
                "target": {"min": 88, "max": 94},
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

/// Raw model output for the exact-watt verification prompt: the production
/// parser inserts and flags the default recoveries.
fn watt_draft_value() -> Value {
    json!({
        "title": "3 x 30 min a 250-300 W",
        "sport": "bike",
        "description": null,
        "primary_length": "duration",
        "primary_intensity": "watt",
        "blocks": [{
            "type": "repeat",
            "repetitions": 3,
            "steps": [{
                "name": "30 min a 250-300 W",
                "intensity_class": "active",
                "length_unit": "second",
                "length_value": 1800,
                "open_duration": false,
                "target": {"min": 250, "max": 300},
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

fn request_prompt(req: &Request) -> Option<String> {
    let body = req.body_json()?;
    if let Some(prompt) = body.pointer("/messages/0/content").and_then(Value::as_str) {
        return Some(prompt.to_owned());
    }
    body.pointer("/input/0/content/0/text")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn structure_metric(body: &Value) -> Option<String> {
    let structure = body.get("structure")?;
    let parsed: Value = match structure {
        Value::String(raw) => serde_json::from_str(raw).ok()?,
        other => other.clone(),
    };
    parsed
        .get("primaryIntensityMetric")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

struct State {
    log: Mutex<std::fs::File>,
    workouts: Mutex<HashMap<u64, Value>>,
    next_workout_id: AtomicU64,
}

#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    fn body_json(&self) -> Option<Value> {
        if self.body.is_empty() {
            None
        } else {
            serde_json::from_slice(&self.body).ok()
        }
    }
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    url::Url::parse(&format!("http://localhost/?{query}"))
        .ok()
        .map(|u| {
            u.query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

fn query_get(pairs: &[(String, String)], key: &str) -> Option<String> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

fn contains_analytics_keys(value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| ANALYTICS_KEYS.contains(&k.as_str()) || contains_analytics_keys(v)),
        Value::Array(items) => items.iter().any(contains_analytics_keys),
        _ => false,
    }
}

fn analytics_present(body: &Value) -> bool {
    if contains_analytics_keys(body) {
        return true;
    }
    if let Some(structure) = body.get("structure") {
        match structure {
            Value::String(s) => {
                if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                    return contains_analytics_keys(&parsed);
                }
            }
            Value::Object(_) | Value::Array(_) => return contains_analytics_keys(structure),
            _ => {}
        }
    }
    false
}

fn is_logged_body_path(path: &str) -> bool {
    path == "/anthropic/v1/messages"
        || path == "/codex/backend-api/codex/responses"
        || path.ends_with("/workouts") && path.starts_with("/fitness/v6/athletes/")
}

fn log_entry(server: &str, req: &Request, body_for_create: Option<&Value>) -> Value {
    let mut entry = Map::new();
    entry.insert("server".into(), Value::String(server.into()));
    entry.insert("method".into(), Value::String(req.method.clone()));
    entry.insert("path".into(), Value::String(req.path.clone()));
    entry.insert(
        "host_header".into(),
        Value::String(req.header("host").unwrap_or("").to_string()),
    );
    entry.insert(
        "has_authorization".into(),
        Value::Bool(req.headers.contains_key("authorization")),
    );
    entry.insert(
        "has_cookie".into(),
        Value::Bool(req.headers.contains_key("cookie")),
    );

    let is_create = server == "tp"
        && req.method == "POST"
        && req.path.starts_with("/fitness/v6/athletes/")
        && req.path.ends_with("/workouts");

    if is_create {
        let analytics = body_for_create.is_some_and(analytics_present);
        entry.insert("analytics_fields_present".into(), Value::Bool(analytics));
    }

    if req.method == "POST"
        && is_logged_body_path(&req.path)
        && let Some(body) = req.body_json()
    {
        entry.insert("body_json".into(), body);
    }
    Value::Object(entry)
}

async fn write_log(state: &State, entry: &Value) {
    let Ok(mut line) = serde_json::to_string(entry) else {
        return;
    };
    line.push('\n');
    if let Ok(mut file) = state.log.lock() {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

fn build_response(
    code: u16,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        status_reason(code),
        body.len()
    );
    for (name, value) in extra_headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn json_response(code: u16, value: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    build_response(code, "application/json", &[], &body)
}

fn plain_response(code: u16, body: &str) -> Vec<u8> {
    build_response(code, "text/plain; charset=utf-8", &[], body.as_bytes())
}

fn redirect_response(location: &str) -> Vec<u8> {
    build_response(
        302,
        "text/plain; charset=utf-8",
        &[("Location", location)],
        b"Redirecting",
    )
}

fn jwt_token() -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
    let payload_json = json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct-mock",
            "chatgpt_plan_type": "plus"
        },
        "https://api.openai.com/profile": {
            "email": "coach@example.test"
        }
    });
    let payload = URL_SAFE_NO_PAD.encode(payload_json.to_string().as_bytes());
    format!("{header}.{payload}.mock-signature")
}

fn anthropic_token_response(refresh: bool) -> Value {
    let (access, refresh_token) = if refresh {
        (
            "mock-anthropic-access-refreshed",
            "mock-anthropic-refresh-rotated",
        )
    } else {
        ("mock-anthropic-access", "mock-anthropic-refresh")
    };
    json!({
        "access_token": access,
        "refresh_token": refresh_token,
        "expires_in": 3600,
        "account": {"uuid": "acct-mock", "email_address": "coach@example.test"},
        "organization": {"uuid": "org-mock", "name": "Mock Org"},
        "scope": "user:inference"
    })
}

fn sse_frame(event: &str, data: &Value) -> String {
    let json = serde_json::to_string(data).unwrap_or_else(|_| "{}".into());
    format!("event: {event}\ndata: {json}\n\n")
}

fn codex_sse_body(draft: &Value) -> String {
    let arguments = serde_json::to_string(draft).unwrap_or_else(|_| "{}".into());
    let split_at = arguments.len() / 2;
    let mut cut = split_at;
    while cut < arguments.len() && !arguments.is_char_boundary(cut) {
        cut += 1;
    }
    let (chunk_a, chunk_b) = arguments.split_at(cut);

    let item = json!({
        "type": "function_call",
        "id": "fc_1",
        "call_id": "call_1",
        "name": "workout_draft",
        "arguments": ""
    });
    let mut frames = String::new();
    frames.push_str(&sse_frame(
        "response.created",
        &json!({
            "type": "response.created",
            "response": {"id": "resp_mock", "status": "in_progress"}
        }),
    ));
    frames.push_str(&sse_frame(
        "response.output_item.added",
        &json!({
            "type": "response.output_item.added",
            "output_index": 0,
            "item": item
        }),
    ));
    for delta in [chunk_a, chunk_b] {
        frames.push_str(&sse_frame(
            "response.function_call_arguments.delta",
            &json!({
                "type": "response.function_call_arguments.delta",
                "item_id": "fc_1",
                "call_id": "call_1",
                "output_index": 0,
                "delta": delta
            }),
        ));
    }
    frames.push_str(&sse_frame(
        "response.function_call_arguments.done",
        &json!({
            "type": "response.function_call_arguments.done",
            "item_id": "fc_1",
            "call_id": "call_1",
            "output_index": 0,
            "arguments": arguments
        }),
    ));
    frames.push_str(&sse_frame(
        "response.output_item.done",
        &json!({
            "type": "response.output_item.done",
            "output_index": 0,
            "item": {
                "type": "function_call",
                "id": "fc_1",
                "call_id": "call_1",
                "name": "workout_draft",
                "arguments": arguments
            }
        }),
    ));
    frames.push_str(&sse_frame(
        "response.completed",
        &json!({
            "type": "response.completed",
            "response": {"id": "resp_mock", "status": "completed"}
        }),
    ));
    frames
}

#[derive(Debug, Clone)]
enum ScriptedTurn {
    Text(&'static str),
    Tool { name: &'static str, args: Value },
}

#[derive(Debug, Clone, Copy)]
enum Scenario {
    Chart,
    AthleteDashboard,
    Dashboard,
    Report,
    Workout,
    Default,
}

#[derive(Default)]
struct Transcript {
    first_user_text: Option<String>,
    latest_plain_user_text: Option<String>,
    rounds: usize,
    artifact_id: Option<String>,
}

impl Transcript {
    fn record_user_text(&mut self, text: String) {
        if self.first_user_text.is_none() {
            self.first_user_text = Some(text.clone());
        }
        self.latest_plain_user_text = Some(text);
    }

    fn record_tool_result(&mut self, content: &str) {
        let Ok(value) = serde_json::from_str::<Value>(content) else {
            return;
        };
        let id = match &value {
            Value::Array(items) => items
                .first()
                .and_then(|item| item.get("id"))
                .and_then(Value::as_str),
            Value::Object(map) => map
                .get("artifact_id")
                .and_then(Value::as_str)
                .or_else(|| map.get("id").and_then(Value::as_str)),
            _ => None,
        };
        if let Some(id) = id {
            self.artifact_id = Some(id.to_owned());
        }
    }
}

fn transcript_from_anthropic(body: &Value) -> Transcript {
    let mut transcript = Transcript::default();
    let Some(messages) = body.get("messages").and_then(Value::as_array) else {
        return transcript;
    };
    for message in messages {
        if message.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let mut parts = Vec::new();
        match message.get("content") {
            Some(Value::String(text)) => parts.push(text.clone()),
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("tool_result") => {
                            transcript.rounds += 1;
                            if let Some(content) = block.get("content").and_then(Value::as_str) {
                                transcript.record_tool_result(content);
                            }
                        }
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                parts.push(text.to_owned());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if !parts.is_empty() {
            transcript.record_user_text(parts.join("\n"));
        }
    }
    transcript
}

fn transcript_from_codex(body: &Value) -> Transcript {
    let mut transcript = Transcript::default();
    let Some(items) = body.get("input").and_then(Value::as_array) else {
        return transcript;
    };
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("function_call_output") {
            transcript.rounds += 1;
            if let Some(output) = item.get("output").and_then(Value::as_str) {
                transcript.record_tool_result(output);
            }
            continue;
        }
        if item.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let mut parts = Vec::new();
        match item.get("content") {
            Some(Value::String(text)) => parts.push(text.clone()),
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    if let Some(text) = block
                        .get("text")
                        .or_else(|| block.get("content"))
                        .and_then(Value::as_str)
                    {
                        parts.push(text.to_owned());
                    }
                }
            }
            _ => {}
        }
        if !parts.is_empty() {
            transcript.record_user_text(parts.join("\n"));
        }
    }
    transcript
}

fn tss_query() -> Value {
    json!({
        "athlete_ids": [1],
        "metric": "completed_tss",
        "range": {"type": "last_weeks", "weeks": 4},
        "bucket": "week",
        "group_by": "none"
    })
}

fn classify_scenario(text: &str) -> Scenario {
    let lower = text.to_ascii_lowercase();
    if lower.contains("athlete dashboard") {
        Scenario::AthleteDashboard
    } else if lower.contains("chart") {
        Scenario::Chart
    } else if lower.contains("dashboard") {
        Scenario::Dashboard
    } else if lower.contains("weekly summary") || lower.contains("report") {
        Scenario::Report
    } else if lower.contains("workout") || lower.contains("propose") {
        Scenario::Workout
    } else if lower.contains("completed tss") && lower.contains("week") {
        Scenario::Chart
    } else {
        Scenario::Default
    }
}

fn scripted_turn(scenario: Scenario, round: usize, artifact_id: Option<&str>) -> ScriptedTurn {
    match scenario {
        Scenario::Chart => match round {
            0 => ScriptedTurn::Tool {
                name: "list_athletes",
                args: json!({}),
            },
            1 => ScriptedTurn::Tool {
                name: "query_metrics",
                args: json!({"query": tss_query()}),
            },
            2 => ScriptedTurn::Tool {
                name: "create_chart",
                args: json!({
                    "title": "Completed TSS by week",
                    "visual": {
                        "title": "Completed TSS by week",
                        "view": "bar",
                        "queries": [tss_query()]
                    }
                }),
            },
            _ => ScriptedTurn::Text("Here is completed TSS by week."),
        },
        Scenario::AthleteDashboard => match round {
            0 => ScriptedTurn::Tool {
                name: "list_artifacts",
                args: json!({}),
            },
            1 => ScriptedTurn::Tool {
                name: "create_dashboard",
                args: json!({
                    "title": "Athlete dashboard",
                    "artifact_ids": artifact_id.into_iter().collect::<Vec<_>>(),
                    "athlete_id": 2
                }),
            },
            _ => ScriptedTurn::Text(
                "I created an athlete dashboard you can switch between athletes.",
            ),
        },
        Scenario::Dashboard => match round {
            0 => ScriptedTurn::Tool {
                name: "create_dashboard",
                args: json!({
                    "title": "Training load",
                    "visuals": [
                        {
                            "title": "Fitness",
                            "view": "line",
                            "queries": [{
                                "athlete_ids": [1],
                                "metric": "fitness",
                                "range": {"type": "last_weeks", "weeks": 6},
                                "bucket": "day",
                                "group_by": "none"
                            }]
                        },
                        {
                            "title": "Completed TSS by week",
                            "view": "bar",
                            "queries": [tss_query()]
                        }
                    ]
                }),
            },
            _ => ScriptedTurn::Text("I created a training load dashboard."),
        },
        Scenario::Report => match round {
            0 => ScriptedTurn::Tool {
                name: "query_metrics",
                args: json!({"query": tss_query()}),
            },
            1 => ScriptedTurn::Tool {
                name: "create_report",
                args: json!({
                    "title": "Weekly report",
                    "markdown": "# Weekly report\n\nCompleted load by week:\n\n{{visual:0}}\n",
                    "visuals": [{
                        "title": "Completed TSS by week",
                        "view": "bar",
                        "queries": [tss_query()]
                    }]
                }),
            },
            _ => ScriptedTurn::Text("The weekly report is ready."),
        },
        Scenario::Workout => match round {
            0 => ScriptedTurn::Tool {
                name: "propose_workout",
                args: json!({
                    "athlete_id": 1,
                    "day": "2026-12-30",
                    "start_time": null,
                    "prompt": WATT_PROMPT
                }),
            },
            _ => ScriptedTurn::Text(
                "I prepared a workout proposal. Review the card and click Approve upload to send it to TrainingPeaks.",
            ),
        },
        Scenario::Default => ScriptedTurn::Text(
            "I can help with athlete data, charts, dashboards, reports, scheduled tasks and workouts.",
        ),
    }
}

fn scripted_turn_for(body: &Value, anthropic: bool) -> ScriptedTurn {
    let transcript = if anthropic {
        transcript_from_anthropic(body)
    } else {
        transcript_from_codex(body)
    };
    let first = transcript.first_user_text.as_deref().unwrap_or("");
    let latest = transcript.latest_plain_user_text.as_deref().unwrap_or("");
    let is_follow_up_thanks = transcript.latest_plain_user_text.is_some()
        && transcript.first_user_text.as_deref() != transcript.latest_plain_user_text.as_deref()
        && latest.to_ascii_lowercase().contains("thanks");
    let scenario = if is_follow_up_thanks {
        Scenario::Default
    } else {
        classify_scenario(first)
    };
    scripted_turn(
        scenario,
        transcript.rounds,
        transcript.artifact_id.as_deref(),
    )
}

fn json_chunks(text: &str) -> Vec<String> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    let parts = if len >= 12 { 3 } else { 2 };
    let mut chunks = Vec::new();
    let mut start = 0usize;
    for index in 1..parts {
        let mut cut = len * index / parts;
        while cut < len && !text.is_char_boundary(cut) {
            cut += 1;
        }
        if cut <= start || cut >= len {
            continue;
        }
        chunks.push(text[start..cut].to_owned());
        start = cut;
    }
    if start < len {
        chunks.push(text[start..].to_owned());
    }
    chunks
}

fn anthropic_chat_sse(turn: &ScriptedTurn) -> String {
    let mut frames = String::new();
    frames.push_str(&sse_frame(
        "message_start",
        &json!({
            "type": "message_start",
            "message": {
                "id": "msg_mock",
                "type": "message",
                "role": "assistant",
                "model": "claude-opus-5-5",
                "content": [],
                "stop_reason": null,
                "stop_sequence": null,
                "usage": {"input_tokens": 10, "output_tokens": 1}
            }
        }),
    ));
    match turn {
        ScriptedTurn::Text(text) => {
            frames.push_str(&sse_frame(
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "text", "text": ""}
                }),
            ));
            frames.push_str(&sse_frame(
                "content_block_delta",
                &json!({
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": {"type": "text_delta", "text": text}
                }),
            ));
            frames.push_str(&sse_frame(
                "content_block_stop",
                &json!({"type": "content_block_stop", "index": 0}),
            ));
            frames.push_str(&sse_frame(
                "message_delta",
                &json!({
                    "type": "message_delta",
                    "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                    "usage": {"output_tokens": 20}
                }),
            ));
        }
        ScriptedTurn::Tool { name, args } => {
            let id = "toolu_mock_1";
            frames.push_str(&sse_frame(
                "content_block_start",
                &json!({
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": {}
                    }
                }),
            ));
            let arguments = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
            for chunk in json_chunks(&arguments) {
                frames.push_str(&sse_frame(
                    "content_block_delta",
                    &json!({
                        "type": "content_block_delta",
                        "index": 0,
                        "delta": {"type": "input_json_delta", "partial_json": chunk}
                    }),
                ));
            }
            frames.push_str(&sse_frame(
                "content_block_stop",
                &json!({"type": "content_block_stop", "index": 0}),
            ));
            frames.push_str(&sse_frame(
                "message_delta",
                &json!({
                    "type": "message_delta",
                    "delta": {"stop_reason": "tool_use", "stop_sequence": null},
                    "usage": {"output_tokens": 20}
                }),
            ));
        }
    }
    frames.push_str(&sse_frame("message_stop", &json!({"type": "message_stop"})));
    frames
}

fn codex_chat_sse(turn: &ScriptedTurn) -> String {
    let mut frames = String::new();
    frames.push_str(&sse_frame(
        "response.created",
        &json!({
            "type": "response.created",
            "response": {"id": "resp_mock", "status": "in_progress"}
        }),
    ));
    let output_item = match turn {
        ScriptedTurn::Text(text) => {
            let item_id = "msg_mock_1";
            frames.push_str(&sse_frame(
                "response.output_item.added",
                &json!({
                    "type": "response.output_item.added",
                    "output_index": 0,
                    "item": {
                        "type": "message",
                        "id": item_id,
                        "role": "assistant",
                        "content": []
                    }
                }),
            ));
            frames.push_str(&sse_frame(
                "response.output_text.delta",
                &json!({
                    "type": "response.output_text.delta",
                    "item_id": item_id,
                    "output_index": 0,
                    "content_index": 0,
                    "delta": text
                }),
            ));
            let item = json!({
                "type": "message",
                "id": item_id,
                "role": "assistant",
                "content": [{"type": "output_text", "text": text}]
            });
            frames.push_str(&sse_frame(
                "response.output_item.done",
                &json!({
                    "type": "response.output_item.done",
                    "output_index": 0,
                    "item": item
                }),
            ));
            item
        }
        ScriptedTurn::Tool { name, args } => {
            let item_id = "fc_mock_1";
            let call_id = "call_mock_1";
            frames.push_str(&sse_frame(
                "response.output_item.added",
                &json!({
                    "type": "response.output_item.added",
                    "output_index": 0,
                    "item": {
                        "type": "function_call",
                        "id": item_id,
                        "call_id": call_id,
                        "name": name,
                        "arguments": ""
                    }
                }),
            ));
            let arguments = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
            for chunk in json_chunks(&arguments) {
                frames.push_str(&sse_frame(
                    "response.function_call_arguments.delta",
                    &json!({
                        "type": "response.function_call_arguments.delta",
                        "item_id": item_id,
                        "call_id": call_id,
                        "output_index": 0,
                        "delta": chunk
                    }),
                ));
            }
            frames.push_str(&sse_frame(
                "response.function_call_arguments.done",
                &json!({
                    "type": "response.function_call_arguments.done",
                    "item_id": item_id,
                    "call_id": call_id,
                    "output_index": 0,
                    "arguments": arguments
                }),
            ));
            let item = json!({
                "type": "function_call",
                "id": item_id,
                "call_id": call_id,
                "name": name,
                "arguments": arguments
            });
            frames.push_str(&sse_frame(
                "response.output_item.done",
                &json!({
                    "type": "response.output_item.done",
                    "output_index": 0,
                    "item": item
                }),
            ));
            item
        }
    };
    frames.push_str(&sse_frame(
        "response.completed",
        &json!({
            "type": "response.completed",
            "response": {
                "id": "resp_mock",
                "status": "completed",
                "output": [output_item]
            }
        }),
    ));
    frames
}

fn codex_has_workout_draft(body: &Value) -> bool {
    body.get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| {
            tools
                .iter()
                .any(|tool| tool.get("name").and_then(Value::as_str) == Some("workout_draft"))
        })
}

async fn handle_model(req: Request) -> Vec<u8> {
    let draft = if request_prompt(&req).as_deref() == Some(WATT_PROMPT) {
        watt_draft_value()
    } else {
        draft_value()
    };
    if req.method == "GET" {
        if req.path == "/anthropic/oauth/authorize" || req.path == "/codex/oauth/authorize" {
            let pairs = parse_query(&req.query);
            let code = if req.path.starts_with("/anthropic/") {
                "mock-anthropic-code"
            } else {
                "mock-codex-code"
            };
            let (Some(redirect_uri), Some(state_param)) = (
                query_get(&pairs, "redirect_uri"),
                query_get(&pairs, "state"),
            ) else {
                return plain_response(400, "missing redirect_uri or state");
            };
            let Ok(mut url) = url::Url::parse(&redirect_uri) else {
                return plain_response(400, "invalid redirect_uri");
            };
            url.query_pairs_mut()
                .append_pair("code", code)
                .append_pair("state", &state_param);
            return redirect_response(url.as_str());
        }
        if req.path == "/anthropic/api/claude_cli/bootstrap" {
            return json_response(200, &json!({}));
        }
        if req.path == "/anthropic/v1/models" {
            return json_response(
                200,
                &json!({
                    "data": [
                        {
                            "type": "model",
                            "id": "claude-opus-5-5",
                            "display_name": "Claude Opus 5.5",
                            "max_tokens": 64000
                        },
                        {
                            "type": "model",
                            "id": "claude-sonnet-5-5",
                            "display_name": "Claude Sonnet 5.5",
                            "max_tokens": 64000
                        }
                    ],
                    "has_more": false
                }),
            );
        }
        if req.path == "/codex/backend-api/codex/models" {
            return json_response(
                200,
                &json!({
                    "models": [
                        {
                            "slug": "gpt-6.2-sol",
                            "display_name": "GPT-6.2 Sol",
                            "visibility": "list",
                            "priority": 1,
                            "supported_in_api": true
                        },
                        {
                            "slug": "gpt-6.2-mini",
                            "display_name": "GPT-6.2 Mini",
                            "visibility": "list",
                            "priority": 2,
                            "supported_in_api": true
                        },
                        {
                            "slug": "gpt-internal",
                            "display_name": "GPT Internal",
                            "visibility": "hide",
                            "priority": 0,
                            "supported_in_api": true
                        }
                    ]
                }),
            );
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    if req.method == "POST" {
        match req.path.as_str() {
            "/anthropic/v1/oauth/token" => {
                return json_response(200, &anthropic_token_response(false));
            }
            "/anthropic-platform/v1/oauth/token" => {
                return json_response(200, &anthropic_token_response(true));
            }
            "/codex/oauth/token" => {
                let jwt = jwt_token();
                return json_response(
                    200,
                    &json!({
                        "access_token": jwt,
                        "refresh_token": "mock-codex-refresh",
                        "expires_in": 3600,
                        "id_token": jwt
                    }),
                );
            }
            "/anthropic/v1/messages" => {
                let parsed = req.body_json();
                let is_stream = parsed
                    .as_ref()
                    .and_then(|body| body.get("stream"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if is_stream {
                    let body = parsed.unwrap_or(Value::Null);
                    let turn = scripted_turn_for(&body, true);
                    let frames = anthropic_chat_sse(&turn);
                    return build_response(
                        200,
                        "text/event-stream",
                        &[("Cache-Control", "no-cache")],
                        frames.as_bytes(),
                    );
                }
                return json_response(
                    200,
                    &json!({
                        "id": "msg_mock",
                        "type": "message",
                        "role": "assistant",
                        "model": "claude-opus-5-5",
                        "stop_reason": "tool_use",
                        "content": [{
                            "type": "tool_use",
                            "id": "toolu_mock",
                            "name": "workout_draft",
                            "input": draft
                        }]
                    }),
                );
            }
            "/codex/backend-api/codex/responses" => {
                if let Some(body) = req.body_json()
                    && !codex_has_workout_draft(&body)
                {
                    let turn = scripted_turn_for(&body, false);
                    let frames = codex_chat_sse(&turn);
                    return build_response(
                        200,
                        "text/event-stream",
                        &[("Cache-Control", "no-cache")],
                        frames.as_bytes(),
                    );
                }
                let body = codex_sse_body(&draft);
                return build_response(
                    200,
                    "text/event-stream",
                    &[("Cache-Control", "no-cache")],
                    body.as_bytes(),
                );
            }
            _ => {}
        }
    }
    json_response(404, &json!({"error": "not_found"}))
}

/// Deterministic synthetic sessions inside `start..=end`, followed by the
/// workouts created during this run.
fn calendar_rows(state: &State, athlete_id: u64, start: NaiveDate, end: NaiveDate) -> Vec<Value> {
    let row_day = |row: &Value| {
        row.get("workoutDay")
            .and_then(Value::as_str)
            .and_then(|day| day.get(..10))
            .and_then(|day| day.parse::<NaiveDate>().ok())
    };
    let mut rows = Vec::new();
    for day in start.iter_days().take_while(|day| *day <= end) {
        let (
            type_id,
            title,
            planned_hours,
            tss_planned,
            distance_planned,
            actual_hours,
            tss_actual,
            distance,
            start_hour,
        ) = match day.weekday() {
            chrono::Weekday::Mon => (
                2,
                "Bike endurance",
                1.0,
                80.0,
                30_000.0,
                1.0,
                85.0,
                31_000.0,
                7,
            ),
            chrono::Weekday::Wed => (
                3,
                "Steady run",
                40.0 / 60.0,
                45.0,
                7_000.0,
                40.0 / 60.0,
                50.0,
                7_500.0,
                6,
            ),
            chrono::Weekday::Sat => (
                2,
                "Long ride",
                2.0,
                110.0,
                60_000.0,
                2.0,
                100.0,
                65_000.0,
                8,
            ),
            _ => continue,
        };
        let workout_id = day.num_days_from_ce().unsigned_abs() as u64 * 10 + 1;
        rows.push(json!({
            "athleteId": athlete_id,
            "workoutId": workout_id,
            "workoutDay": format!("{day}T00:00:00"),
            "workoutTypeValueId": type_id,
            "title": title,
            "completed": true,
            "orderOnDay": 1,
            "startTime": format!("{day}T{start_hour:02}:00:00"),
            "startTimePlanned": Value::Null,
            "totalTime": actual_hours,
            "totalTimePlanned": planned_hours,
            "distance": distance,
            "distancePlanned": distance_planned,
            "tssActual": tss_actual,
            "tssPlanned": tss_planned,
            "structure": Value::Null
        }));
    }
    if let Ok(workouts) = state.workouts.lock() {
        rows.extend(
            workouts
                .values()
                .filter(|row| {
                    row.get("athleteId").and_then(Value::as_u64) == Some(athlete_id)
                        && row_day(row).is_some_and(|day| (start..=end).contains(&day))
                })
                .cloned(),
        );
    }
    rows
}

const PEAK_INTERVALS: [u64; 13] = [1, 2, 5, 10, 20, 30, 60, 120, 300, 600, 1200, 1800, 3600];

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Synthetic `/detaildata` for one workout: peaks, zones, laps and 120 samples.
fn synthetic_detaildata(workout_id: u64) -> Value {
    let peak_series = |value: &dyn Fn(f64) -> f64| -> Vec<Value> {
        PEAK_INTERVALS
            .iter()
            .map(|&interval| {
                let seconds = interval as f64;
                json!({
                    "begin": 0,
                    "end": interval,
                    "interval": interval,
                    "value": value(seconds)
                })
            })
            .collect()
    };
    let peak_powers = peak_series(&|seconds| (250.0 + 20000.0 / seconds).round());
    let peak_heart_rates = peak_series(&|seconds| (188.0 - 9.0 * (seconds + 1.0).ln()).round());
    let peak_speeds = peak_series(&|seconds| round2((6.5 - 0.6 * (seconds + 1.0).ln()).max(0.0)));
    let peak_cadences = peak_series(&|seconds| (88.0 + 12.0 / seconds.sqrt()).min(100.0).round());

    let stats = |name: &str, begin: u64, end: u64, index: u64| -> Value {
        let duration = end.saturating_sub(begin);
        let index_f = index as f64;
        let mut map = Map::new();
        map.insert("name".into(), json!(name));
        map.insert("rangeLabel".into(), json!(format!("{begin} - {end}")));
        map.insert("begin".into(), json!(begin));
        map.insert("end".into(), json!(end));
        map.insert("elapsedTime".into(), json!(duration));
        map.insert("stoppedTime".into(), json!(0));
        map.insert("distance".into(), json!(round2(duration as f64 * 6.5)));
        map.insert("averagePower".into(), json!(260.0 - index_f * 10.0));
        map.insert("maximumPower".into(), json!(520.0));
        map.insert("minimumPower".into(), json!(0.0));
        map.insert(
            "normalizedPowerActual".into(),
            json!(270.0 - index_f * 10.0),
        );
        map.insert("averageHeartRate".into(), json!(148.0));
        map.insert("maximumHeartRate".into(), json!(172.0));
        map.insert("minimumHeartRate".into(), json!(120.0));
        map.insert("averageCadence".into(), json!(90.0));
        map.insert("maximumCadence".into(), json!(105.0));
        map.insert("minimumCadence".into(), json!(60.0));
        map.insert("averageSpeed".into(), json!(6.5));
        map.insert("maximumSpeed".into(), json!(8.2));
        map.insert("minimumSpeed".into(), json!(4.0));
        map.insert("elevationGain".into(), json!(45.0));
        map.insert("elevationLoss".into(), json!(45.0));
        map.insert("calories".into(), json!(210.0));
        map.insert("energy".into(), json!(750.0));
        map.insert("grade".into(), json!(0.5));
        map.insert("trainingStressScoreActual".into(), json!(25.0));
        map.insert("vi".into(), json!(1.03));
        map.insert("efficiencyFactor".into(), json!(0.95));
        map.insert("intensityFactorActual".into(), json!(0.92));
        map.insert("wattsPerKg".into(), json!(3.4));
        map.insert("powerBalanceLeft".into(), json!(50.0));
        map.insert("powerBalanceRight".into(), json!(50.0));
        map.insert("averageTorque".into(), json!(90.0));
        map.insert("maximumTorque".into(), json!(140.0));
        map.insert("averagePedalSmoothness".into(), json!(22.0));
        map.insert("averageLeftPedalSmoothness".into(), json!(22.0));
        map.insert("averageRightPedalSmoothness".into(), json!(22.0));
        map.insert("averageVerticalOscillation".into(), json!(8.5));
        map.insert("averageVerticalRatio".into(), json!(7.2));
        map.insert("averageGroundContactTime".into(), json!(220.0));
        map.insert("averageStrideLength".into(), json!(1.25));
        map.insert("averageLegSpringStiffness".into(), json!(9.1));
        Value::Object(map)
    };
    let laps = vec![
        stats("Lap 1", 0, 600, 0),
        stats("Lap 2", 600, 1200, 1),
        stats("Lap 3", 1200, 1800, 2),
    ];
    let total_stats = stats("Total", 0, 1800, 0);

    // Live `/detaildata` sends the channel names as plain strings.
    let channel_set: Vec<Value> = [
        "heartRate",
        "speed",
        "cadence",
        "power",
        "elevation",
        "distance",
    ]
    .into_iter()
    .map(|channel| json!(channel))
    .collect();
    let samples: Vec<Value> = (0..120u64)
        .map(|index| {
            let index_f = index as f64;
            let seconds = index_f * 5.0;
            let heart_rate = (140.0 + 15.0 * (seconds / 60.0).sin()).round();
            let speed = round2(7.0 + 0.5 * (seconds / 45.0).sin());
            let cadence = (86.0 + 5.0 * (seconds / 40.0).sin()).round();
            let power = (250.0 + 20000.0 / (index_f * 5.0 + 1.0)).round();
            let elevation = (100.0 + 10.0 * (seconds / 90.0).sin()).round();
            let distance = round2(seconds * 6.5);
            json!({
                "evt": "",
                "ms": index * 5000,
                "values": [heart_rate, speed, cadence, power, elevation, distance]
            })
        })
        .collect();

    json!({
        "workoutId": workout_id,
        "boundingBox": Value::Null,
        "fivePointSignature": Value::Null,
        "lapsStats": laps,
        "peakPowers": peak_powers,
        "peakHeartRates": peak_heart_rates,
        "peakSpeeds": peak_speeds,
        "peakCadences": peak_cadences,
        "totalStats": total_stats,
        "sampleRate": 5,
        "workoutSampleList": {
            "channelSet": channel_set,
            "isEventBased": false,
            "samples": samples
        }
    })
}

fn is_mock_calendar_workout(state: &State, workout_id: u64) -> bool {
    // Synthetic calendar rows use `day.num_days_from_ce() * 10 + 1`; uploaded
    // workouts during this run live in `state.workouts`.
    workout_id % 10 == 1
        || state
            .workouts
            .lock()
            .is_ok_and(|workouts| workouts.contains_key(&workout_id))
}

async fn handle_tp(state: Arc<State>, req: Request) -> Vec<u8> {
    if req.method == "GET" && req.path == "/login" {
        let html = "<!doctype html><html><head><title>Mock TrainingPeaks login</title></head><body><h1>Mock TrainingPeaks login</h1><p>Mock TrainingPeaks login &mdash; signed in</p><a href=\"/login\">Continue</a></body></html>";
        return build_response(
            200,
            "text/html; charset=utf-8",
            &[(
                "Set-Cookie",
                &format!("Production_tpAuth={TP_COOKIE_VALUE}; Path=/; HttpOnly"),
            )],
            html.as_bytes(),
        );
    }

    if req.method == "GET" && req.path == "/users/v3/token" {
        let cookie_ok = req
            .header("cookie")
            .is_some_and(|c| c.contains(&format!("Production_tpAuth={TP_COOKIE_VALUE}")));
        let no_auth = !req.headers.contains_key("authorization");
        if !cookie_ok || !no_auth {
            return json_response(401, &json!({"error": "unauthorized"}));
        }
        return json_response(
            200,
            &json!({
                "success": true,
                "token": {
                    "access_token": TP_BEARER,
                    "token_type": "bearer",
                    "expires_in": 3600
                }
            }),
        );
    }

    let bearer_ok = req.header("authorization") == Some(&format!("Bearer {TP_BEARER}"));
    if !bearer_ok {
        return json_response(401, &json!({"error": "unauthorized"}));
    }

    if req.method == "GET" && req.path == "/users/v3/user" {
        return json_response(
            200,
            &json!({
                "user": {
                    "userId": 1,
                    "personId": 1,
                    "athletes": [
                        {"athleteId": 1, "firstName": "Synthetic", "lastName": "Athlete"},
                        {"athleteId": 2, "firstName": "Second", "lastName": "Athlete"}
                    ]
                }
            }),
        );
    }

    let segments: Vec<&str> = req.path.trim_matches('/').split('/').collect();

    if req.method == "GET"
        && segments.len() == 5
        && segments[0] == "fitness"
        && segments[1] == "v1"
        && segments[2] == "athletes"
        && segments[4] == "settings"
    {
        if let Ok(athlete_id) = segments[3].parse::<u64>() {
            return json_response(
                200,
                &json!({
                    "athleteId": athlete_id,
                    "timeZone": "America/New_York",
                    "powerZones": [{
                        "workoutTypeId": 2,
                        "threshold": 250,
                        "zones": [
                            {"label": "Zone 1: Recovery", "minimum": 0, "maximum": 125},
                            {"label": "Zone 2: Endurance", "minimum": 125, "maximum": 187.5},
                            {"label": "Zone 3: Tempo", "minimum": 187.5, "maximum": 225},
                            {"label": "Zone 4: Threshold", "minimum": 225, "maximum": 262.5},
                            {"label": "Zone 5: VO2max", "minimum": 262.5, "maximum": 300},
                            {"label": "Zone 6: Anaerobic", "minimum": 300, "maximum": 375},
                            {"label": "Zone 7: Neuromuscular", "minimum": 375, "maximum": 500}
                        ]
                    }]
                }),
            );
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    if req.method == "GET"
        && let [
            "fitness",
            "v7",
            "athletes",
            athlete_id,
            "workouts",
            start,
            end,
        ] = segments.as_slice()
    {
        if let (Ok(athlete_id), Ok(start), Ok(end)) =
            (athlete_id.parse(), start.parse(), end.parse())
        {
            let rows = calendar_rows(&state, athlete_id, start, end);
            return json_response(200, &Value::Array(rows));
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    if req.method == "GET"
        && let [
            "fitness",
            "v6",
            "athletes",
            _,
            "workouts",
            workout_id,
            "details",
        ] = segments.as_slice()
    {
        let details: Value = serde_json::from_str(WORKOUT_DETAILS).unwrap_or_default();
        if let Some(found) = workout_id
            .parse::<u64>()
            .ok()
            .and_then(|id| id.checked_sub(5001))
            .and_then(|offset| details.get((5001 + offset % 100).to_string()))
        {
            return json_response(200, found);
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    if req.method == "GET"
        && let [
            "fitness",
            "v6",
            "athletes",
            _,
            "workouts",
            workout_id,
            "detaildata",
        ] = segments.as_slice()
    {
        if let Ok(workout_id) = workout_id.parse::<u64>()
            && is_mock_calendar_workout(&state, workout_id)
        {
            return json_response(200, &synthetic_detaildata(workout_id));
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    if req.method == "POST"
        && segments.len() == 5
        && segments[0] == "fitness"
        && segments[1] == "v6"
        && segments[2] == "athletes"
        && segments[4] == "workouts"
    {
        if segments[3].parse::<u64>().is_err() {
            return json_response(404, &json!({"error": "not_found"}));
        }
        let Some(Value::Object(mut map)) = req.body_json() else {
            return plain_response(400, "invalid JSON body");
        };
        if structure_metric(&Value::Object(map.clone())).as_deref() == Some("watt") {
            return json_response(400, &json!({"message": "Workout structure is invalid"}));
        }
        let workout_id = state.next_workout_id.fetch_add(1, Ordering::SeqCst);
        map.insert("workoutId".into(), json!(workout_id));
        let created = Value::Object(map);
        if let Ok(mut workouts) = state.workouts.lock() {
            workouts.insert(workout_id, created.clone());
        }
        return json_response(200, &created);
    }

    if req.method == "GET"
        && segments.len() == 6
        && segments[0] == "fitness"
        && segments[1] == "v6"
        && segments[2] == "athletes"
        && segments[4] == "workouts"
    {
        if let Ok(workout_id) = segments[5].parse::<u64>()
            && let Ok(workouts) = state.workouts.lock()
            && let Some(stored) = workouts.get(&workout_id)
        {
            return json_response(200, stored);
        }
        return json_response(404, &json!({"error": "not_found"}));
    }

    json_response(404, &json!({"error": "not_found"}))
}

async fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 1024 * 1024 {
            return Ok(None);
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Ok(None);
    };
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return Ok(None);
    };
    let Some(target) = parts.next() else {
        return Ok(None);
    };
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let mut body = buf[(header_end + 4)..].to_vec();

    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));

    if is_chunked {
        // Read until the terminating zero-size chunk, then decode.
        loop {
            if decode_chunked(&body).is_some() {
                break;
            }
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body = decode_chunked(&body).unwrap_or_default();
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.trim().parse::<usize>().ok())
    {
        while body.len() < len {
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(len);
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    Ok(Some(Request {
        method: method.to_string(),
        path,
        query,
        headers,
        body,
    }))
}

fn decode_chunked(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut idx = 0usize;
    loop {
        let line_end = data[idx..].windows(2).position(|w| w == b"\r\n")? + idx;
        let line = std::str::from_utf8(&data[idx..line_end]).ok()?;
        let size_hex = line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        idx = line_end + 2;
        if size == 0 {
            return Some(out);
        }
        if data.len() < idx + size + 2 {
            return None;
        }
        out.extend_from_slice(&data[idx..idx + size]);
        idx += size + 2;
    }
}

async fn serve_connection(mut stream: TcpStream, state: Arc<State>, server: &'static str) {
    let req = match read_request(&mut stream).await {
        Ok(Some(req)) => req,
        _ => return,
    };

    let create_body_for_log = if server == "tp"
        && req.method == "POST"
        && req.path.starts_with("/fitness/v6/athletes/")
        && req.path.ends_with("/workouts")
    {
        req.body_json()
    } else {
        None
    };
    let entry = log_entry(server, &req, create_body_for_log.as_ref());
    write_log(&state, &entry).await;

    let response = match server {
        "model" => handle_model(req).await,
        _ => handle_tp(state, req).await,
    };
    let _ = stream.write_all(&response).await;
    let _ = stream.flush().await;
}

fn parse_args() -> Result<(u16, u16, PathBuf), String> {
    let mut model_port: Option<u16> = None;
    let mut tp_port: Option<u16> = None;
    let mut log_path: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model-port" => {
                let value = args.next().ok_or("missing --model-port value")?;
                model_port = Some(value.parse().map_err(|_| "invalid --model-port")?);
            }
            "--tp-port" => {
                let value = args.next().ok_or("missing --tp-port value")?;
                tp_port = Some(value.parse().map_err(|_| "invalid --tp-port")?);
            }
            "--log" => {
                let value = args.next().ok_or("missing --log value")?;
                log_path = Some(PathBuf::from(value));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let model_port = model_port.ok_or("missing --model-port")?;
    let tp_port = tp_port.ok_or("missing --tp-port")?;
    let log_path = log_path.ok_or("missing --log")?;
    Ok((model_port, tp_port, log_path))
}

#[tokio::main]
async fn main() {
    // Validate the canned draft against the real core type at startup.
    for draft in [draft_value(), watt_draft_value()] {
        serde_json::from_value::<openpeaks_core::workout::WorkoutDraft>(draft)
            .expect("mock draft must deserialize as WorkoutDraft");
    }

    let (model_port, tp_port, log_path) = match parse_args() {
        Ok(v) => v,
        Err(err) => {
            eprintln!(
                "dev_mocks: {err}\nusage: dev_mocks --model-port <P1> --tp-port <P2> --log <path.jsonl>"
            );
            std::process::exit(2);
        }
    };

    let log_file = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(err) => {
            eprintln!("dev_mocks: cannot open log {}: {err}", log_path.display());
            std::process::exit(1);
        }
    };

    let state = Arc::new(State {
        log: Mutex::new(log_file),
        workouts: Mutex::new(HashMap::new()),
        next_workout_id: AtomicU64::new(900001),
    });

    let model_listener = match TcpListener::bind(("127.0.0.1", model_port)).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("dev_mocks: cannot bind model port {model_port}: {err}");
            std::process::exit(1);
        }
    };
    let tp_listener = match TcpListener::bind(("127.0.0.1", tp_port)).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("dev_mocks: cannot bind tp port {tp_port}: {err}");
            std::process::exit(1);
        }
    };

    println!("dev_mocks ready model={model_port} tp={tp_port}");
    let _ = std::io::stdout().flush();

    let model_state = Arc::clone(&state);
    let model_task = tokio::spawn(async move {
        while let Ok((stream, _)) = model_listener.accept().await {
            let state = Arc::clone(&model_state);
            tokio::spawn(serve_connection(stream, state, "model"));
        }
    });

    let tp_state = Arc::clone(&state);
    let tp_task = tokio::spawn(async move {
        while let Ok((stream, _)) = tp_listener.accept().await {
            let state = Arc::clone(&tp_state);
            tokio::spawn(serve_connection(stream, state, "tp"));
        }
    });

    // Ctrl-C uses the process default SIGINT termination; keep serving until then.
    let _ = tokio::join!(model_task, tp_task);
}
