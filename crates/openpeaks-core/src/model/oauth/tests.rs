use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::*;
use crate::error::{CoreError, OAuthFailure};
use crate::model::CallbackPorts;
use crate::secret::{InMemorySecretStore, SecretAccounts, SecretStore, SecretString};

const ANTHROPIC_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const ANTHROPIC_LOGIN_SCOPE: &str = "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
const ANTHROPIC_REFRESH_SCOPE: &str = "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload user:plugins";
const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const CODEX_SCOPE: &str =
    "openid profile email offline_access api.connectors.read api.connectors.invoke";

// ---------------------------------------------------------------------------
// Hand-rolled loopback HTTP mock
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl RecordedRequest {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }

    fn query(&self) -> HashMap<String, String> {
        let query = self.target.split_once('?').map(|(_, q)| q).unwrap_or("");
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("JSON request body")
    }

    fn form(&self) -> HashMap<String, String> {
        url::form_urlencoded::parse(self.body.as_bytes())
            .into_owned()
            .collect()
    }
}

struct MockResponse {
    status: u16,
    content_type: &'static str,
    body: String,
}

impl MockResponse {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: body.to_string(),
        }
    }

    fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain",
            body: body.into(),
        }
    }
}

type MockHandler = dyn Fn(RecordedRequest) -> MockResponse + Send + Sync + 'static;

struct MockServer {
    origin: Url,
    requests: Arc<StdMutex<Vec<RecordedRequest>>>,
    shutdown: CancellationToken,
}

impl MockServer {
    async fn start<F>(handler: F) -> Self
    where
        F: Fn(RecordedRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock server address");
        let origin = Url::parse(&format!("http://{addr}")).expect("mock origin");
        let requests = Arc::new(StdMutex::new(Vec::new()));
        let shutdown = CancellationToken::new();
        let handler: Arc<MockHandler> = Arc::new(handler);
        let requests_task = requests.clone();
        let shutdown_task = shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_task.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let handler = handler.clone();
                        let requests = requests_task.clone();
                        tokio::spawn(async move {
                            serve_mock_connection(stream, handler, requests).await;
                        });
                    }
                }
            }
        });
        Self {
            origin,
            requests,
            shutdown,
        }
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

fn mock_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    for index in 0..buf.len() {
        if buf[index..].starts_with(b"\r\n\r\n") {
            return Some((index, index + 4));
        }
        if buf[index..].starts_with(b"\n\n") {
            return Some((index, index + 2));
        }
    }
    None
}

async fn serve_mock_connection(
    mut stream: TcpStream,
    handler: Arc<MockHandler>,
    requests: Arc<StdMutex<Vec<RecordedRequest>>>,
) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let (header_end, body_start) = loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        if let Some(found) = mock_header_end(&buf) {
            break found;
        }
        if buf.len() > 128 * 1024 {
            return;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_owned();
            let value = value.trim().to_owned();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = value.parse().unwrap_or(0);
            }
            headers.push((key, value));
        }
    }
    while buf.len() < body_start + content_length {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body_end = (body_start + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).to_string();
    let request = RecordedRequest {
        method,
        target,
        headers,
        body,
    };
    requests
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(request.clone());
    let response = handler(request);
    let response_head = format!(
        "HTTP/1.1 {} OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        response.content_type,
        response.body.len()
    );
    let _ = stream.write_all(response_head.as_bytes()).await;
    let _ = stream.write_all(response.body.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn build_manager(
    server: &MockServer,
    store: Arc<dyn SecretStore>,
    ports: CallbackPorts,
) -> OAuthManager {
    let endpoints = ModelEndpoints::mock(&server.origin, ports);
    OAuthManager::new(endpoints, store, SecretAccounts::release())
        .with_login_timeout(Duration::from_secs(5))
}

fn ephemeral_ports() -> CallbackPorts {
    CallbackPorts {
        anthropic: 0,
        codex_primary: 0,
        codex_fallback: 0,
    }
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn jwt(claims: Value) -> String {
    let header = b64url(br#"{"alg":"none","typ":"JWT"}"#);
    let payload = b64url(claims.to_string().as_bytes());
    let signature = b64url(b"signature");
    format!("{header}.{payload}.{signature}")
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
}

fn query_map(url: &Url) -> HashMap<String, String> {
    url.query_pairs().into_owned().collect()
}

fn redirect_uri_from_authorize(authorize: &Url) -> Url {
    Url::parse(&query_param(authorize, "redirect_uri").expect("redirect_uri parameter"))
        .expect("valid redirect URI")
}

fn account_name(provider: ModelProvider) -> &'static str {
    match provider {
        ModelProvider::Anthropic => "anthropic-oauth",
        ModelProvider::OpenAiCodex => "openai-codex-oauth",
    }
}

fn seed(store: &InMemorySecretStore, account: &str, record: &OAuthRecord) {
    let json = serde_json::to_string(record).expect("serialize record");
    store
        .set(account, &SecretString::new(json))
        .expect("seed record");
}

fn stored(store: &InMemorySecretStore, account: &str) -> Option<OAuthRecord> {
    store
        .get(account)
        .expect("read record")
        .map(|secret| serde_json::from_str(secret.expose()).expect("parse record"))
}

fn sample_record(
    provider: ModelProvider,
    access: &str,
    refresh: &str,
    expires_at: i64,
) -> OAuthRecord {
    let now = now_unix();
    match provider {
        ModelProvider::Anthropic => OAuthRecord {
            access_token: SecretString::new(access),
            refresh_token: SecretString::new(refresh),
            expires_at,
            authorized_at: now - 1000,
            refresh_expires_at: Some(now + 30_000),
            account_id: Some("acct-1".into()),
            email: Some("coach@example.com".into()),
            org_id: Some("org-1".into()),
            org_name: Some("Team".into()),
            scopes: vec!["user:profile".into(), "user:inference".into()],
        },
        ModelProvider::OpenAiCodex => OAuthRecord {
            access_token: SecretString::new(access),
            refresh_token: SecretString::new(refresh),
            expires_at,
            authorized_at: now - 1000,
            refresh_expires_at: None,
            account_id: Some("acct-codex".into()),
            email: Some("coach@example.com".into()),
            org_id: Some("acct-codex".into()),
            org_name: Some("plus".into()),
            scopes: vec!["openid".into()],
        },
    }
}

async fn send_callback(port: u16, path: &str, query: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect callback");
    let request = format!(
        "GET {path}?{query} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write callback request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("read callback response");
    response
}

fn free_tcp_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("reserve port");
    listener.local_addr().expect("reserved address").port()
}

fn raw_token_body() -> Value {
    json!({
        "access_token": "new-access",
        "refresh_token": "new-refresh",
        "expires_in": 3600,
        "refresh_token_expires_in": 7200,
    })
}

// ---------------------------------------------------------------------------
// Anthropic sign-in
// ---------------------------------------------------------------------------

#[tokio::test]
async fn anthropic_sign_in_authorize_exchange_and_store() {
    let server = MockServer::start(|req| match req.path() {
        "/anthropic/v1/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": "anthropic-access",
                "refresh_token": "anthropic-refresh",
                "expires_in": 3600,
                "refresh_token_expires_in": 86400,
                "account": {"uuid": "acct-1", "email_address": "coach@example.com"},
                "organization": {"uuid": "org-1", "name": "Org One"},
                "scope": "user:profile user:inference"
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let seen = Arc::new(StdMutex::new(None::<Url>));
    let seen_for_opener = seen.clone();
    let wrong_state_response = Arc::new(StdMutex::new(String::new()));
    let wrong_state_for_opener = wrong_state_response.clone();

    let status = manager
        .sign_in(ModelProvider::Anthropic, move |authorize| {
            *seen_for_opener
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(authorize.clone());
            let redirect = redirect_uri_from_authorize(authorize);
            let port = redirect.port().expect("ephemeral callback port");
            // The listener must already be bound when the browser opener runs.
            std::net::TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_millis(500),
            )
            .expect("callback listener bound before browser opener");
            let authorize = authorize.clone();
            let wrong_state_response = wrong_state_for_opener.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                let port = redirect.port().expect("port");
                let path = redirect.path().to_owned();

                let not_found = send_callback(port, "/other", "state=x").await;
                assert!(
                    not_found.starts_with("HTTP/1.1 404"),
                    "unexpected path is 404"
                );
                assert!(not_found.contains("Return to OpenPeaks Coach"));

                let ignored = send_callback(
                    port,
                    &path,
                    "state=wrong-state&error=access_denied&code=bad",
                )
                .await;
                assert!(ignored.starts_with("HTTP/1.1 200"));
                *wrong_state_response
                    .lock()
                    .unwrap_or_else(|err| err.into_inner()) = ignored;

                let ok = send_callback(port, &path, &format!("code=test-code&state={state}")).await;
                assert!(ok.starts_with("HTTP/1.1 200"));
                assert!(ok.contains("Return to OpenPeaks Coach"));
            });
            Ok(())
        })
        .await
        .expect("anthropic sign in");

    let authorize = seen
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .expect("authorize url recorded");
    let params = query_map(&authorize);
    assert_eq!(authorize.path(), "/anthropic/oauth/authorize");
    assert_eq!(params.len(), 8, "exact anthropic authorize params");
    assert_eq!(params.get("code").map(String::as_str), Some("true"));
    assert_eq!(
        params.get("client_id").map(String::as_str),
        Some(ANTHROPIC_CLIENT_ID)
    );
    assert_eq!(
        params.get("response_type").map(String::as_str),
        Some("code")
    );
    assert_eq!(
        params.get("scope").map(String::as_str),
        Some(ANTHROPIC_LOGIN_SCOPE)
    );
    assert_eq!(
        params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state = params.get("state").expect("state param").clone();
    let challenge = params
        .get("code_challenge")
        .expect("challenge param")
        .clone();
    assert_eq!(state.len(), 43, "32 bytes base64url no padding");
    assert_eq!(challenge.len(), 43, "sha256 base64url no padding");
    assert!(!state.contains('='));
    assert!(!challenge.contains('='));
    let redirect = redirect_uri_from_authorize(&authorize);
    assert_eq!(redirect.scheme(), "http");
    assert_eq!(redirect.host_str(), Some("localhost"));
    assert_eq!(redirect.path(), "/callback");
    assert_ne!(redirect.port(), Some(0));
    assert!(redirect.port().is_some());

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let exchange = &requests[0];
    assert_eq!(exchange.method, "POST");
    assert_eq!(exchange.path(), "/anthropic/v1/oauth/token");
    assert!(
        exchange
            .header("content-type")
            .is_some_and(|value| value.starts_with("application/json"))
    );
    let body = exchange.json();
    let body_map = body.as_object().expect("json object");
    assert_eq!(body_map.len(), 6);
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["client_id"], ANTHROPIC_CLIENT_ID);
    assert_eq!(body["code"], "test-code");
    assert_eq!(body["redirect_uri"], redirect.as_str());
    assert_eq!(body["state"].as_str(), Some(state.as_str()));
    let verifier = body["code_verifier"].as_str().expect("code_verifier");
    assert_eq!(verifier.len(), 86, "64 bytes base64url no padding");
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    assert_eq!(URL_SAFE_NO_PAD.encode(hasher.finalize()), challenge);

    assert!(status.signed_in);
    assert_eq!(status.provider, ModelProvider::Anthropic);
    assert_eq!(status.email.as_deref(), Some("coach@example.com"));
    assert_eq!(status.organization.as_deref(), Some("Org One"));
    assert_eq!(status.model_id, "claude-opus-5-5");

    let record = stored(&store, account_name(ModelProvider::Anthropic)).expect("stored record");
    assert_eq!(record.access_token.expose(), "anthropic-access");
    assert_eq!(record.refresh_token.expose(), "anthropic-refresh");
    let now = now_unix();
    assert!(record.expires_at > now + 3500 && record.expires_at <= now + 3600);
    assert!(record.authorized_at > now - 60);
    assert!(record.refresh_expires_at.expect("refresh expiry") > now + 86_000);
    assert_eq!(record.account_id.as_deref(), Some("acct-1"));
    assert_eq!(record.email.as_deref(), Some("coach@example.com"));
    assert_eq!(record.org_id.as_deref(), Some("org-1"));
    assert_eq!(record.org_name.as_deref(), Some("Org One"));
    assert_eq!(record.scopes, vec!["user:profile", "user:inference"]);
    assert!(
        store
            .get("openai-codex-oauth")
            .expect("read codex")
            .is_none()
    );
}

#[tokio::test]
async fn anthropic_denied_and_error_callbacks_preserve_record() {
    let previous = sample_record(
        ModelProvider::Anthropic,
        "previous-access",
        "previous-refresh",
        9_999_999_999,
    );
    let server = MockServer::start(|req| MockResponse::text(500, req.path().to_owned())).await;

    for (query, expected) in [
        ("error=access_denied", OAuthFailure::Denied),
        (
            "error=server_error",
            OAuthFailure::TokenEndpoint {
                status: 0,
                error: Some("server_error".into()),
            },
        ),
    ] {
        let store = Arc::new(InMemorySecretStore::new());
        seed(&store, account_name(ModelProvider::Anthropic), &previous);
        let manager = build_manager(&server, store.clone(), ephemeral_ports());
        let query = query.to_owned();
        let result = manager
            .sign_in(ModelProvider::Anthropic, move |authorize| {
                let authorize = authorize.clone();
                let query = query.clone();
                tokio::spawn(async move {
                    let redirect = redirect_uri_from_authorize(&authorize);
                    let state = query_param(&authorize, "state").expect("state");
                    send_callback(
                        redirect.port().expect("port"),
                        redirect.path(),
                        &format!("state={state}&{query}"),
                    )
                    .await;
                });
                Ok(())
            })
            .await;
        let error = result.expect_err("callback must fail sign-in");
        assert_eq!(
            error,
            CoreError::OAuth {
                provider: ModelProvider::Anthropic,
                reason: expected,
            }
        );
        let record = stored(&store, account_name(ModelProvider::Anthropic)).expect("record kept");
        assert_eq!(record.access_token.expose(), "previous-access");
        assert_eq!(record.refresh_token.expose(), "previous-refresh");
        let requests = server.requests();
        assert!(requests.is_empty(), "no token exchange on failed callback");
    }
}

#[tokio::test]
async fn anthropic_bootstrap_identity_and_bootstrap_failure() {
    let server = MockServer::start(|req| match req.path() {
        "/anthropic/v1/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": "bootstrap-access",
                "refresh_token": "bootstrap-refresh",
                "expires_in": 3600
            }),
        ),
        "/anthropic/api/claude_cli/bootstrap" => MockResponse::json(
            200,
            json!({
                "oauth_account": {
                    "account_uuid": "acct-boot",
                    "account_email": "boot@example.com",
                    "organization_uuid": "org-boot",
                    "organization_name": "Boot Org"
                }
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    manager
        .sign_in(ModelProvider::Anthropic, move |authorize| {
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=boot-code&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await
        .expect("sign in with bootstrap identity");

    let record = stored(&store, account_name(ModelProvider::Anthropic)).expect("stored");
    assert_eq!(record.account_id.as_deref(), Some("acct-boot"));
    assert_eq!(record.email.as_deref(), Some("boot@example.com"));
    assert_eq!(record.org_id.as_deref(), Some("org-boot"));
    assert_eq!(record.org_name.as_deref(), Some("Boot Org"));

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let bootstrap = &requests[1];
    assert_eq!(bootstrap.method, "GET");
    assert_eq!(bootstrap.path(), "/anthropic/api/claude_cli/bootstrap");
    let query = bootstrap.query();
    assert_eq!(query.get("entrypoint").map(String::as_str), Some("cli"));
    assert_eq!(
        query.get("model").map(String::as_str),
        Some("claude-opus-4-8")
    );
    assert_eq!(
        bootstrap.header("authorization"),
        Some("Bearer bootstrap-access")
    );
    assert_eq!(bootstrap.header("user-agent"), Some("claude-code/2.1.336"));
    assert_eq!(bootstrap.header("anthropic-beta"), Some("oauth-2025-04-20"));

    // A failing bootstrap does not invalidate an otherwise valid token.
    let failing = MockServer::start(|req| match req.path() {
        "/anthropic/v1/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": "no-identity-access",
                "refresh_token": "no-identity-refresh",
                "expires_in": 3600
            }),
        ),
        _ => MockResponse::text(500, "bootstrap unavailable"),
    })
    .await;
    let store2 = Arc::new(InMemorySecretStore::new());
    let manager2 = build_manager(&failing, store2.clone(), ephemeral_ports());
    let status = manager2
        .sign_in(ModelProvider::Anthropic, move |authorize| {
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=c&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await
        .expect("bootstrap failure ignored");
    assert!(status.signed_in);
    assert_eq!(status.email, None);
    assert_eq!(status.organization, None);
}

// ---------------------------------------------------------------------------
// Codex sign-in
// ---------------------------------------------------------------------------

#[tokio::test]
async fn codex_sign_in_authorize_form_exchange_and_jwt_identity() {
    let access_token = jwt(json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "chatgpt-acct",
            "chatgpt_plan_type": "plus"
        },
        "https://api.openai.com/profile": {"email": "coach@example.com"}
    }));
    let id_token = jwt(json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "id-acct-ignored",
            "chatgpt_plan_type": "pro"
        },
        "https://api.openai.com/profile": {"email": "ignored@example.com"}
    }));
    let access_for_handler = access_token.clone();
    let id_for_handler = id_token.clone();
    let server = MockServer::start(move |req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": access_for_handler,
                "refresh_token": "codex-refresh",
                "id_token": id_for_handler,
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let seen = Arc::new(StdMutex::new(None::<Url>));
    let seen_for_opener = seen.clone();

    let status = manager
        .sign_in(ModelProvider::OpenAiCodex, move |authorize| {
            *seen_for_opener
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(authorize.clone());
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=codex-code&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await
        .expect("codex sign in");

    let authorize = seen
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .expect("authorize url");
    let params = query_map(&authorize);
    assert_eq!(authorize.path(), "/codex/oauth/authorize");
    assert_eq!(params.len(), 10, "exact codex authorize params");
    assert_eq!(
        params.get("response_type").map(String::as_str),
        Some("code")
    );
    assert_eq!(
        params.get("client_id").map(String::as_str),
        Some(CODEX_CLIENT_ID)
    );
    assert_eq!(params.get("scope").map(String::as_str), Some(CODEX_SCOPE));
    assert_eq!(
        params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert_eq!(
        params.get("id_token_add_organizations").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        params.get("codex_cli_simplified_flow").map(String::as_str),
        Some("true")
    );
    assert_eq!(params.get("originator").map(String::as_str), Some("omp"));
    let state = params.get("state").expect("state").clone();
    let challenge = params.get("code_challenge").expect("challenge").clone();
    let redirect = redirect_uri_from_authorize(&authorize);
    assert_eq!(redirect.path(), "/auth/callback");
    assert_eq!(redirect.host_str(), Some("localhost"));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let exchange = &requests[0];
    assert_eq!(exchange.method, "POST");
    assert_eq!(exchange.path(), "/codex/oauth/token");
    assert_eq!(
        exchange.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    let form = exchange.form();
    assert_eq!(form.len(), 5, "exact codex exchange form fields");
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        form.get("client_id").map(String::as_str),
        Some(CODEX_CLIENT_ID)
    );
    assert_eq!(form.get("code").map(String::as_str), Some("codex-code"));
    assert_eq!(
        form.get("redirect_uri").map(String::as_str),
        Some(redirect.as_str())
    );
    let verifier = form.get("code_verifier").expect("code_verifier");
    assert_eq!(verifier.len(), 86);
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    assert_eq!(URL_SAFE_NO_PAD.encode(hasher.finalize()), challenge);
    assert_eq!(state.len(), 43);

    assert!(status.signed_in);
    assert_eq!(status.provider, ModelProvider::OpenAiCodex);
    assert_eq!(status.organization.as_deref(), Some("plus"));
    assert_eq!(status.email.as_deref(), Some("coach@example.com"));
    assert_eq!(status.model_id, "gpt-6.2-sol");

    let record = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("stored");
    assert_eq!(record.access_token.expose(), access_token);
    assert_eq!(record.refresh_token.expose(), "codex-refresh");
    assert_eq!(record.account_id.as_deref(), Some("chatgpt-acct"));
    assert_eq!(record.org_id.as_deref(), Some("chatgpt-acct"));
    assert_eq!(record.org_name.as_deref(), Some("plus"));
    assert_eq!(record.email.as_deref(), Some("coach@example.com"));
    assert_eq!(record.refresh_expires_at, None);
    let raw = store
        .get(account_name(ModelProvider::OpenAiCodex))
        .expect("read")
        .expect("present");
    assert!(!raw.expose().contains("id_token"));
    assert!(!raw.expose().contains(&id_token));
    assert!(!raw.expose().contains("id-acct-ignored"));
}

#[tokio::test]
async fn codex_missing_identity_is_token_schema_and_top_level_email_works() {
    let previous = sample_record(
        ModelProvider::OpenAiCodex,
        "prev-access",
        "prev-refresh",
        9_999_999_999,
    );
    let server = MockServer::start(|req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": "not-a-jwt",
                "refresh_token": "refresh",
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    seed(&store, account_name(ModelProvider::OpenAiCodex), &previous);
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let result = manager
        .sign_in(ModelProvider::OpenAiCodex, move |authorize| {
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=c&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await;
    assert!(matches!(
        result,
        Err(CoreError::OAuth {
            provider: ModelProvider::OpenAiCodex,
            reason: OAuthFailure::TokenSchema(_)
        })
    ));
    let kept = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("record kept");
    assert_eq!(kept.access_token.expose(), "prev-access");

    let top_level_email = jwt(json!({"email": "toplevel@example.com"}));
    let access_for_handler = top_level_email.clone();
    let server2 = MockServer::start(move |req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": access_for_handler,
                "refresh_token": "refresh",
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store2 = Arc::new(InMemorySecretStore::new());
    let manager2 = build_manager(&server2, store2.clone(), ephemeral_ports());
    let status = manager2
        .sign_in(ModelProvider::OpenAiCodex, move |authorize| {
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=c&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await
        .expect("top-level email identity");
    assert_eq!(status.email.as_deref(), Some("toplevel@example.com"));
    let record = stored(&store2, account_name(ModelProvider::OpenAiCodex)).expect("stored");
    assert_eq!(record.email.as_deref(), Some("toplevel@example.com"));
    assert_eq!(record.account_id, None);
    assert_eq!(record.org_id, None);
    assert_eq!(record.org_name, None);
}

// ---------------------------------------------------------------------------
// Refreshing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn anthropic_refresh_window_and_rotation() {
    let server = MockServer::start(|req| match req.path() {
        "/anthropic-platform/v1/oauth/token" => MockResponse::json(200, raw_token_body()),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());

    // 305 seconds remaining is outside the 300-second window: no refresh.
    let fresh = sample_record(
        ModelProvider::Anthropic,
        "old-access",
        "old-refresh",
        now_unix() + 305,
    );
    let authorized_at = fresh.authorized_at;
    seed(&store, account_name(ModelProvider::Anthropic), &fresh);
    let access = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect("fresh access");
    assert_eq!(access.access_token.expose(), "old-access");
    assert_eq!(access.account_id.as_deref(), Some("acct-1"));
    assert!(server.requests().is_empty());

    // 250 seconds remaining is inside the window: refresh once and persist rotation.
    let expiring = sample_record(
        ModelProvider::Anthropic,
        "old-access",
        "old-refresh",
        now_unix() + 250,
    );
    seed(&store, account_name(ModelProvider::Anthropic), &expiring);
    let access = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect("refreshed access");
    assert_eq!(access.access_token.expose(), "new-access");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path(), "/anthropic-platform/v1/oauth/token");
    assert_eq!(
        request.header("accept"),
        Some("application/json, text/plain, */*")
    );
    assert_eq!(request.header("user-agent"), Some("axios/1.15.2"));
    assert!(
        request
            .header("content-type")
            .is_some_and(|value| value.starts_with("application/json"))
    );
    let body = request.json();
    let body_map = body.as_object().expect("object");
    assert_eq!(body_map.len(), 4);
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(body["client_id"], ANTHROPIC_CLIENT_ID);
    assert_eq!(body["refresh_token"], "old-refresh");
    assert_eq!(body["scope"], ANTHROPIC_REFRESH_SCOPE);

    let updated = stored(&store, account_name(ModelProvider::Anthropic)).expect("updated record");
    assert_eq!(updated.access_token.expose(), "new-access");
    assert_eq!(updated.refresh_token.expose(), "new-refresh");
    let now = now_unix();
    assert!(updated.expires_at > now + 3500 && updated.expires_at <= now + 3600);
    assert!(updated.refresh_expires_at.expect("refresh expiry") > now + 7000);
    assert_eq!(updated.authorized_at, authorized_at);
    assert_eq!(updated.account_id.as_deref(), Some("acct-1"));
    assert_eq!(updated.email.as_deref(), Some("coach@example.com"));
    assert_eq!(updated.org_id.as_deref(), Some("org-1"));
    assert_eq!(updated.org_name.as_deref(), Some("Team"));
    assert_eq!(updated.scopes, expiring.scopes);
}

#[tokio::test]
async fn anthropic_invalid_scope_retries_once_without_scope() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_for_handler = calls.clone();
    let server = MockServer::start(move |req| {
        let call = calls_for_handler.fetch_add(1, Ordering::SeqCst);
        match req.path() {
            "/anthropic-platform/v1/oauth/token" if call == 0 => {
                MockResponse::json(400, json!({"error": "invalid_scope"}))
            }
            "/anthropic-platform/v1/oauth/token" => MockResponse::json(
                200,
                json!({
                    "access_token": "scoped-access",
                    "refresh_token": "scoped-refresh",
                    "expires_in": 3600
                }),
            ),
            path => MockResponse::text(404, format!("unexpected {path}")),
        }
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    seed(
        &store,
        account_name(ModelProvider::Anthropic),
        &sample_record(
            ModelProvider::Anthropic,
            "old-access",
            "scope-refresh",
            now_unix() - 5,
        ),
    );
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let access = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect("scope retry succeeds");
    assert_eq!(access.access_token.expose(), "scoped-access");

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let first = requests[0].json();
    assert_eq!(first["scope"], ANTHROPIC_REFRESH_SCOPE);
    assert_eq!(first["refresh_token"], "scope-refresh");
    let second = requests[1].json();
    assert!(
        !second.as_object().expect("object").contains_key("scope"),
        "second refresh omits scope"
    );
    assert_eq!(second["grant_type"], "refresh_token");
    assert_eq!(second["client_id"], ANTHROPIC_CLIENT_ID);
    assert_eq!(second["refresh_token"], "scope-refresh");
    let updated = stored(&store, account_name(ModelProvider::Anthropic)).expect("stored");
    assert_eq!(updated.refresh_token.expose(), "scoped-refresh");
}

#[tokio::test]
async fn anthropic_refresh_dead_grant_on_hold_and_exact_description() {
    let server = MockServer::start(|req| {
        let body = req.json();
        let token = body["refresh_token"].as_str().unwrap_or_default();
        match token {
            "dead-refresh" => MockResponse::json(400, json!({"error": "invalid_grant"})),
            "hold-refresh" => MockResponse::json(
                400,
                json!({"error": "invalid_grant", "error_description": "account_on_hold"}),
            ),
            "near-refresh" => MockResponse::json(
                400,
                json!({"error": "invalid_grant", "error_description": "account_on_hold_extra"}),
            ),
            _ => MockResponse::json(500, json!({"error": "unexpected"})),
        }
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());

    // Plain invalid_grant: compare-and-swap delete.
    seed(
        &store,
        account_name(ModelProvider::Anthropic),
        &sample_record(
            ModelProvider::Anthropic,
            "old-access",
            "dead-refresh",
            now_unix() - 5,
        ),
    );
    let error = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect_err("dead grant");
    assert_eq!(
        error,
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::InvalidGrant,
        }
    );
    assert!(stored(&store, account_name(ModelProvider::Anthropic)).is_none());
    assert!(
        !manager
            .status(ModelProvider::Anthropic)
            .expect("status")
            .signed_in
    );

    // account_on_hold: keep the credential untouched.
    let held = sample_record(
        ModelProvider::Anthropic,
        "held-access",
        "hold-refresh",
        now_unix() - 5,
    );
    seed(&store, account_name(ModelProvider::Anthropic), &held);
    let error = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect_err("account on hold");
    assert_eq!(
        error,
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::AccountOnHold,
        }
    );
    let retained = stored(&store, account_name(ModelProvider::Anthropic)).expect("retained");
    assert_eq!(retained.access_token.expose(), "held-access");
    assert_eq!(retained.refresh_token.expose(), "hold-refresh");

    // Only the exact description account_on_hold is exempt from deletion.
    seed(
        &store,
        account_name(ModelProvider::Anthropic),
        &sample_record(
            ModelProvider::Anthropic,
            "near-access",
            "near-refresh",
            now_unix() - 5,
        ),
    );
    let error = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect_err("non-exact description is dead");
    assert!(matches!(
        error,
        CoreError::OAuth {
            reason: OAuthFailure::InvalidGrant,
            ..
        }
    ));
    assert!(stored(&store, account_name(ModelProvider::Anthropic)).is_none());
}

#[tokio::test]
async fn anthropic_dead_grant_adopts_record_rotated_by_another_instance() {
    let store = Arc::new(InMemorySecretStore::new());
    let store_for_handler = store.clone();
    let server = MockServer::start(move |_req| {
        let mut rotated = sample_record(
            ModelProvider::Anthropic,
            "rotated-access",
            "rotated-refresh",
            now_unix() + 3600,
        );
        rotated.authorized_at = 12_345;
        seed(
            &store_for_handler,
            account_name(ModelProvider::Anthropic),
            &rotated,
        );
        MockResponse::json(400, json!({"error": "invalid_grant"}))
    })
    .await;
    seed(
        &store,
        account_name(ModelProvider::Anthropic),
        &sample_record(
            ModelProvider::Anthropic,
            "old-access",
            "old-refresh",
            now_unix() - 5,
        ),
    );
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let access = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect("adopts rotated record");
    assert_eq!(access.access_token.expose(), "rotated-access");
    assert_eq!(access.account_id.as_deref(), Some("acct-1"));
    let current = stored(&store, account_name(ModelProvider::Anthropic)).expect("not deleted");
    assert_eq!(current.access_token.expose(), "rotated-access");
    assert_eq!(current.refresh_token.expose(), "rotated-refresh");
    assert_eq!(current.authorized_at, 12_345);
}

#[tokio::test]
async fn codex_refresh_window_and_reread_across_instances() {
    let token = jwt(json!({
        "https://api.openai.com/auth": {"chatgpt_account_id": "acct-codex", "chatgpt_plan_type": "plus"},
        "https://api.openai.com/profile": {"email": "coach@example.com"}
    }));
    let token_for_handler = token.clone();
    let server = MockServer::start(move |req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": token_for_handler,
                "refresh_token": "new-codex-refresh",
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager_a = Arc::new(build_manager(&server, store.clone(), ephemeral_ports()));
    let manager_b = Arc::new(build_manager(&server, store.clone(), ephemeral_ports()));

    let fresh = sample_record(
        ModelProvider::OpenAiCodex,
        "old-access",
        "old-refresh",
        now_unix() + 65,
    );
    seed(&store, account_name(ModelProvider::OpenAiCodex), &fresh);
    let access = manager_a
        .access(ModelProvider::OpenAiCodex)
        .await
        .expect("fresh codex token");
    assert_eq!(access.access_token.expose(), "old-access");
    assert!(server.requests().is_empty());

    let expiring = sample_record(
        ModelProvider::OpenAiCodex,
        "old-access",
        "old-refresh",
        now_unix() + 30,
    );
    let authorized_at = expiring.authorized_at;
    seed(&store, account_name(ModelProvider::OpenAiCodex), &expiring);

    // Two concurrent accesses on one instance produce a single refresh request.
    let (first, second) = tokio::join!(
        manager_a.access(ModelProvider::OpenAiCodex),
        manager_a.access(ModelProvider::OpenAiCodex)
    );
    let first = first.expect("first access");
    let second = second.expect("second access");
    assert_eq!(first.access_token.expose(), token);
    assert_eq!(second.access_token.expose(), token);
    let requests = server.requests();
    assert_eq!(requests.len(), 1, "single-flight refresh");
    let form = requests[0].form();
    assert_eq!(form.len(), 4);
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("refresh_token")
    );
    assert_eq!(
        form.get("client_id").map(String::as_str),
        Some(CODEX_CLIENT_ID)
    );
    assert_eq!(
        form.get("refresh_token").map(String::as_str),
        Some("old-refresh")
    );
    assert_eq!(
        form.get("refresh_reason").map(String::as_str),
        Some("proactive_expiry")
    );

    let updated = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("updated");
    assert_eq!(updated.access_token.expose(), token);
    assert_eq!(updated.refresh_token.expose(), "new-codex-refresh");
    assert_eq!(updated.authorized_at, authorized_at);
    assert_eq!(updated.account_id.as_deref(), Some("acct-codex"));
    assert_eq!(updated.email.as_deref(), Some("coach@example.com"));
    assert_eq!(updated.org_id.as_deref(), Some("acct-codex"));
    assert_eq!(updated.org_name.as_deref(), Some("plus"));

    // A second instance re-reads the freshly stored record without refreshing.
    let expiring_again = sample_record(
        ModelProvider::OpenAiCodex,
        "old-access-2",
        "old-refresh-2",
        now_unix() - 5,
    );
    seed(
        &store,
        account_name(ModelProvider::OpenAiCodex),
        &expiring_again,
    );
    manager_a
        .access(ModelProvider::OpenAiCodex)
        .await
        .expect("refresh by a");
    let after_a = server.requests().len();
    assert_eq!(after_a, 2);
    let access_b = manager_b
        .access(ModelProvider::OpenAiCodex)
        .await
        .expect("b re-reads fresh record");
    assert_eq!(access_b.access_token.expose(), token);
    assert_eq!(server.requests().len(), 2, "b does not refresh again");
}

#[tokio::test]
async fn codex_recover_unauthorized_and_stale_adoption() {
    let server = MockServer::start(|req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": "recovered-access",
                "refresh_token": "recovered-refresh",
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let original = sample_record(
        ModelProvider::OpenAiCodex,
        "old-access",
        "old-refresh",
        now_unix() + 3600,
    );
    seed(&store, account_name(ModelProvider::OpenAiCodex), &original);
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let rejected = ProviderAccess {
        access_token: SecretString::new("old-access"),
        account_id: Some("acct-codex".into()),
    };
    let access = manager
        .recover_unauthorized(ModelProvider::OpenAiCodex, &rejected)
        .await
        .expect("forced refresh");
    assert_eq!(access.access_token.expose(), "recovered-access");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let form = requests[0].form();
    assert_eq!(
        form.get("refresh_reason").map(String::as_str),
        Some("unauthorized_recovery")
    );
    assert_eq!(
        form.get("refresh_token").map(String::as_str),
        Some("old-refresh")
    );
    let updated = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("updated");
    assert_eq!(updated.refresh_token.expose(), "recovered-refresh");
    assert_eq!(updated.account_id.as_deref(), Some("acct-codex"));
    assert_eq!(updated.email.as_deref(), Some("coach@example.com"));
    assert_eq!(updated.org_id.as_deref(), Some("acct-codex"));
    assert_eq!(updated.org_name.as_deref(), Some("plus"));

    // A different stored access token means another instance already recovered.
    let stale = ProviderAccess {
        access_token: SecretString::new("stale-access"),
        account_id: Some("acct-codex".into()),
    };
    let access = manager
        .recover_unauthorized(ModelProvider::OpenAiCodex, &stale)
        .await
        .expect("adopt stored token");
    assert_eq!(access.access_token.expose(), "recovered-access");
    assert_eq!(
        server.requests().len(),
        1,
        "no extra refresh for stale token"
    );
}

#[tokio::test]
async fn codex_refresh_dead_codes_and_retained_errors() {
    let server = MockServer::start(|req| {
        let form = req.form();
        let token = form
            .get("refresh_token")
            .map(String::as_str)
            .unwrap_or_default();
        match token {
            "invalid-token-refresh" => MockResponse::json(400, json!({"error": "invalid_token"})),
            "unauthorized-refresh" => MockResponse::json(401, json!({"error": "invalid_grant"})),
            "other-401-refresh" => MockResponse::json(401, json!({"error": "invalid_client"})),
            "retained-refresh" => MockResponse::json(503, json!({"error": "server_error"})),
            _ => MockResponse::json(500, json!({})),
        }
    })
    .await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());

    for token in ["invalid-token-refresh", "unauthorized-refresh"] {
        seed(
            &store,
            account_name(ModelProvider::OpenAiCodex),
            &sample_record(
                ModelProvider::OpenAiCodex,
                "old-access",
                token,
                now_unix() - 5,
            ),
        );
        let error = manager
            .access(ModelProvider::OpenAiCodex)
            .await
            .expect_err("dead codex grant");
        assert_eq!(
            error,
            CoreError::OAuth {
                provider: ModelProvider::OpenAiCodex,
                reason: OAuthFailure::InvalidGrant,
            }
        );
        assert!(stored(&store, account_name(ModelProvider::OpenAiCodex)).is_none());
    }

    let retained = sample_record(
        ModelProvider::OpenAiCodex,
        "retained-access",
        "retained-refresh",
        now_unix() - 5,
    );
    seed(&store, account_name(ModelProvider::OpenAiCodex), &retained);
    let error = manager
        .access(ModelProvider::OpenAiCodex)
        .await
        .expect_err("non-dead codex error");
    assert_eq!(
        error,
        CoreError::OAuth {
            provider: ModelProvider::OpenAiCodex,
            reason: OAuthFailure::TokenEndpoint {
                status: 503,
                error: Some("server_error".into()),
            },
        }
    );
    let current = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("retained");
    assert_eq!(current.refresh_token.expose(), "retained-refresh");

    // A 401 without an invalid-grant/token code is not a dead grant: keep the record.
    seed(
        &store,
        account_name(ModelProvider::OpenAiCodex),
        &sample_record(
            ModelProvider::OpenAiCodex,
            "other-access",
            "other-401-refresh",
            now_unix() - 5,
        ),
    );
    manager
        .access(ModelProvider::OpenAiCodex)
        .await
        .expect_err("non-dead 401");
    let current = stored(&store, account_name(ModelProvider::OpenAiCodex)).expect("retained");
    assert_eq!(current.refresh_token.expose(), "other-401-refresh");
}

#[tokio::test]
async fn transport_failure_retains_record() {
    let port = free_tcp_port();
    let origin = Url::parse(&format!("http://127.0.0.1:{port}")).expect("origin");
    let endpoints = ModelEndpoints::mock(&origin, ephemeral_ports());
    let store = Arc::new(InMemorySecretStore::new());
    let original = sample_record(
        ModelProvider::Anthropic,
        "transport-access",
        "transport-refresh",
        now_unix() - 5,
    );
    seed(&store, account_name(ModelProvider::Anthropic), &original);
    let manager = OAuthManager::new(endpoints, store.clone(), SecretAccounts::release());
    let error = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect_err("transport failure");
    assert!(
        matches!(error, CoreError::Transport { .. }),
        "got {error:?}"
    );
    let current = stored(&store, account_name(ModelProvider::Anthropic)).expect("retained");
    assert_eq!(current.access_token.expose(), "transport-access");
    assert_eq!(current.refresh_token.expose(), "transport-refresh");
}

// ---------------------------------------------------------------------------
// Callback ports, cancellation, timeout
// ---------------------------------------------------------------------------

#[tokio::test]
async fn port_conflicts_and_codex_fallback() {
    let server = MockServer::start(|req| match req.path() {
        "/codex/oauth/token" => MockResponse::json(
            200,
            json!({
                "access_token": jwt(json!({"email": "fallback@example.com"})),
                "refresh_token": "fallback-refresh",
                "expires_in": 3600
            }),
        ),
        path => MockResponse::text(404, format!("unexpected {path}")),
    })
    .await;

    // Anthropic: occupied 127.0.0.1 port fails before the browser opens.
    let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("occupy");
    let occupied_port = occupied.local_addr().expect("addr").port();
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(
        &server,
        store.clone(),
        CallbackPorts {
            anthropic: occupied_port,
            codex_primary: 0,
            codex_fallback: 0,
        },
    );
    let opener_called = Arc::new(AtomicBool::new(false));
    let opener_flag = opener_called.clone();
    let error = manager
        .sign_in(ModelProvider::Anthropic, move |_| {
            opener_flag.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await
        .expect_err("occupied anthropic port");
    assert_eq!(
        error,
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::PortInUse {
                port: occupied_port
            },
        }
    );
    assert!(!opener_called.load(Ordering::SeqCst));
    drop(occupied);

    // Dual-stack: occupying only ::1 on the port is still a conflict.
    let port = free_tcp_port();
    if let Ok(v6_occupied) = std::net::TcpListener::bind(("::1", port)) {
        let manager = build_manager(
            &server,
            store.clone(),
            CallbackPorts {
                anthropic: port,
                codex_primary: 0,
                codex_fallback: 0,
            },
        );
        let error = manager
            .sign_in(ModelProvider::Anthropic, |_| Ok(()))
            .await
            .expect_err("occupied ipv6 loopback");
        assert_eq!(
            error,
            CoreError::OAuth {
                provider: ModelProvider::Anthropic,
                reason: OAuthFailure::PortInUse { port },
            }
        );
        drop(v6_occupied);
    }

    // Codex: primary occupied falls back to codex_fallback in the redirect URI.
    let primary = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("occupy primary");
    let primary_port = primary.local_addr().expect("addr").port();
    let fallback_port = free_tcp_port();
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(
        &server,
        store.clone(),
        CallbackPorts {
            anthropic: 0,
            codex_primary: primary_port,
            codex_fallback: fallback_port,
        },
    );
    let seen = Arc::new(StdMutex::new(None::<Url>));
    let seen_for_opener = seen.clone();
    let status = manager
        .sign_in(ModelProvider::OpenAiCodex, move |authorize| {
            *seen_for_opener
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(authorize.clone());
            let authorize = authorize.clone();
            tokio::spawn(async move {
                let redirect = redirect_uri_from_authorize(&authorize);
                let state = query_param(&authorize, "state").expect("state");
                send_callback(
                    redirect.port().expect("port"),
                    redirect.path(),
                    &format!("code=c&state={state}"),
                )
                .await;
            });
            Ok(())
        })
        .await
        .expect("codex fallback sign in");
    assert!(status.signed_in);
    let authorize = seen
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .expect("authorize url");
    assert_eq!(
        query_param(&authorize, "redirect_uri").as_deref(),
        Some(format!("http://localhost:{fallback_port}/auth/callback").as_str())
    );

    // Codex: both ports occupied fails with PortInUse.
    let fallback_occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("occupy fallback");
    let occupied_fallback_port = fallback_occupied.local_addr().expect("addr").port();
    let manager = build_manager(
        &server,
        store,
        CallbackPorts {
            anthropic: 0,
            codex_primary: primary_port,
            codex_fallback: occupied_fallback_port,
        },
    );
    let error = manager
        .sign_in(ModelProvider::OpenAiCodex, |_| Ok(()))
        .await
        .expect_err("both codex ports occupied");
    assert_eq!(
        error,
        CoreError::OAuth {
            provider: ModelProvider::OpenAiCodex,
            reason: OAuthFailure::PortInUse {
                port: occupied_fallback_port
            },
        }
    );
    drop(primary);
    drop(fallback_occupied);
}

#[tokio::test]
async fn cancellation_already_pending_timeout_and_browser_error() {
    let server = MockServer::start(|req| MockResponse::text(500, req.path().to_owned())).await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = Arc::new(build_manager(&server, store.clone(), ephemeral_ports()));
    let (tx, rx) = oneshot::channel::<Url>();
    let manager_for_task = manager.clone();
    let task = tokio::spawn(async move {
        manager_for_task
            .sign_in(ModelProvider::Anthropic, move |authorize| {
                let _ = tx.send(authorize.clone());
                Ok(())
            })
            .await
    });
    let authorize = rx.await.expect("browser opened");
    let redirect = redirect_uri_from_authorize(&authorize);
    let port = redirect.port().expect("port");

    // A second concurrent sign-in is refused without disturbing the pending one.
    let second = manager
        .sign_in(ModelProvider::OpenAiCodex, |_| Ok(()))
        .await
        .expect_err("already pending");
    assert_eq!(
        second,
        CoreError::OAuth {
            provider: ModelProvider::OpenAiCodex,
            reason: OAuthFailure::AlreadyPending,
        }
    );

    manager.cancel_sign_in();
    let result = task.await.expect("join");
    assert_eq!(
        result.expect_err("cancelled"),
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::Cancelled,
        }
    );
    let rebound = TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("callback listener dropped after cancel");
    drop(rebound);

    // Timeout with an injectable deadline.
    let seen = Arc::new(StdMutex::new(None::<Url>));
    let seen_for_opener = seen.clone();
    let timed = OAuthManager::new(
        ModelEndpoints::mock(&server.origin, ephemeral_ports()),
        store.clone() as Arc<dyn SecretStore>,
        SecretAccounts::release(),
    )
    .with_login_timeout(Duration::from_millis(80));
    let result = timed
        .sign_in(ModelProvider::Anthropic, move |authorize| {
            *seen_for_opener
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(authorize.clone());
            Ok(())
        })
        .await;
    assert_eq!(
        result.expect_err("timeout"),
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::Timeout,
        }
    );
    let authorize = seen
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .expect("authorize url");
    let timed_port = redirect_uri_from_authorize(&authorize)
        .port()
        .expect("port");
    let rebound = TcpListener::bind(("127.0.0.1", timed_port))
        .await
        .expect("callback listener dropped after timeout");
    drop(rebound);

    // Browser opener failure is typed and drops the listener.
    let seen = Arc::new(StdMutex::new(None::<Url>));
    let seen_for_opener = seen.clone();
    let failed = OAuthManager::new(
        ModelEndpoints::mock(&server.origin, ephemeral_ports()),
        store.clone() as Arc<dyn SecretStore>,
        SecretAccounts::release(),
    )
    .with_login_timeout(Duration::from_millis(80));
    let result = failed
        .sign_in(ModelProvider::Anthropic, move |authorize| {
            *seen_for_opener
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Some(authorize.clone());
            Err("no browser".into())
        })
        .await;
    assert_eq!(
        result.expect_err("browser failure"),
        CoreError::OAuth {
            provider: ModelProvider::Anthropic,
            reason: OAuthFailure::BrowserOpen("no browser".into()),
        }
    );
    let authorize = seen
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .expect("authorize url");
    let failed_port = redirect_uri_from_authorize(&authorize)
        .port()
        .expect("port");
    let rebound = TcpListener::bind(("127.0.0.1", failed_port))
        .await
        .expect("callback listener dropped after browser error");
    drop(rebound);
}

// ---------------------------------------------------------------------------
// Status, sign-out, record shape, JWT decode
// ---------------------------------------------------------------------------

#[tokio::test]
async fn status_and_sign_out_are_per_provider_and_offline() {
    let server = MockServer::start(|req| MockResponse::text(500, req.path().to_owned())).await;
    let store = Arc::new(InMemorySecretStore::new());
    let manager = build_manager(&server, store.clone(), ephemeral_ports());
    let empty = manager.status(ModelProvider::Anthropic).expect("status");
    assert!(!empty.signed_in);
    assert_eq!(empty.model_id, "claude-opus-5-5");
    assert_eq!(empty.email, None);
    assert_eq!(empty.organization, None);
    let error = manager
        .access(ModelProvider::Anthropic)
        .await
        .expect_err("signed out");
    assert_eq!(
        error,
        CoreError::ModelSignedOut {
            provider: ModelProvider::Anthropic
        }
    );

    seed(
        &store,
        account_name(ModelProvider::Anthropic),
        &sample_record(ModelProvider::Anthropic, "a", "r", 9_999_999_999),
    );
    seed(
        &store,
        account_name(ModelProvider::OpenAiCodex),
        &sample_record(ModelProvider::OpenAiCodex, "b", "s", 9_999_999_999),
    );
    let status = manager.status(ModelProvider::Anthropic).expect("status");
    assert!(status.signed_in);
    assert_eq!(status.organization.as_deref(), Some("Team"));
    let codex_status = manager.status(ModelProvider::OpenAiCodex).expect("status");
    assert_eq!(codex_status.organization.as_deref(), Some("plus"));
    assert_eq!(codex_status.model_id, "gpt-6.2-sol");

    manager
        .sign_out(ModelProvider::Anthropic)
        .await
        .expect("sign out anthropic");
    assert!(stored(&store, account_name(ModelProvider::Anthropic)).is_none());
    assert!(stored(&store, account_name(ModelProvider::OpenAiCodex)).is_some());
    manager
        .sign_out(ModelProvider::OpenAiCodex)
        .await
        .expect("sign out codex");
    assert!(stored(&store, account_name(ModelProvider::OpenAiCodex)).is_none());
    manager
        .sign_out(ModelProvider::OpenAiCodex)
        .await
        .expect("idempotent sign out");
    assert!(
        server.requests().is_empty(),
        "status/sign-out never hit network"
    );
}

#[test]
fn oauth_record_debug_redacts_and_serde_roundtrips() {
    let record = sample_record(
        ModelProvider::Anthropic,
        "super-secret-access",
        "super-secret-refresh",
        1_700_000_000,
    );
    let debug = format!("{record:?}");
    assert!(!debug.contains("super-secret-access"));
    assert!(!debug.contains("super-secret-refresh"));
    assert!(debug.contains("[redacted]"));

    let value = serde_json::to_value(&record).expect("serialize");
    assert_eq!(value["access_token"], "super-secret-access");
    assert_eq!(value["refresh_token"], "super-secret-refresh");
    assert_eq!(value["expires_at"], 1_700_000_000);
    assert_eq!(value["org_name"], "Team");
    assert_eq!(value["scopes"], json!(["user:profile", "user:inference"]));
    let back: OAuthRecord = serde_json::from_value(value.clone()).expect("deserialize");
    assert_eq!(serde_json::to_value(&back).expect("reserialize"), value);
}

#[test]
fn jwt_payload_decodes_padded_and_unpadded_segments() {
    let claims = json!({"sub": "abc", "nested": {"x": 1}});
    let payload_unpadded = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
    let token = format!("aGVhZGVy.{payload_unpadded}.c2ln");
    assert_eq!(jwt_payload(&token), Some(claims.clone()));

    // Padded base64url segment and an empty/omitted signature segment still decode.
    let padded = URL_SAFE.encode(claims.to_string().as_bytes());
    if padded.contains('=') {
        let token = format!("aGVhZGVy.{padded}.c2ln");
        assert_eq!(jwt_payload(&token), Some(claims));
    }

    assert_eq!(jwt_payload("not-a-jwt"), None);
    assert_eq!(jwt_payload("a.b"), None);
    assert_eq!(jwt_payload("a.b.c.d"), None);
    assert_eq!(jwt_payload("a.!!!.c"), None);
    let array_payload = URL_SAFE_NO_PAD.encode(b"[1,2,3]");
    assert_eq!(jwt_payload(&format!("a.{array_payload}.c")), None);
    let bad_json = URL_SAFE_NO_PAD.encode(b"{not json");
    assert_eq!(jwt_payload(&format!("a.{bad_json}.c")), None);
}
