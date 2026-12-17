//! Native provider OAuth for Claude (Anthropic) and ChatGPT (OpenAI Codex).
//!
//! Every credential lives in OpenPeaks' own `SecretStore` account; nothing here
//! spawns omp, reads `~/.omp`, imports provider CLI credentials or reads
//! provider environment variables. Tokens, codes, callback queries and
//! response bodies are never logged or embedded in errors.

mod anthropic;
mod callback;
mod codex;
mod record;

#[cfg(test)]
mod tests;

pub use record::OAuthRecord;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use reqwest::redirect::Policy;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use url::Url;

use self::callback::{BindError, CallbackOutcome, WaitFailure};
use super::{ModelAccountStatus, ModelEndpoints, ModelProvider};
use crate::error::{CoreError, OAuthFailure};
use crate::secret::{SecretAccounts, SecretStore, SecretString};

const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const ANTHROPIC_REFRESH_WINDOW_SECONDS: i64 = 300;
const CODEX_REFRESH_WINDOW_SECONDS: i64 = 60;
const ANTHROPIC_CALLBACK_PATH: &str = "/callback";
const CODEX_CALLBACK_PATH: &str = "/auth/callback";

#[derive(Debug, Clone)]
pub struct ProviderAccess {
    pub access_token: SecretString,
    pub account_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RefreshReason {
    Proactive,
    Unauthorized,
}

pub(super) enum RefreshResult {
    Updated(Box<OAuthRecord>),
    InvalidGrant { account_on_hold: bool },
}

struct PendingLogin {
    id: u64,
    token: CancellationToken,
}

pub struct OAuthManager {
    endpoints: ModelEndpoints,
    http: reqwest::Client,
    store: Arc<dyn SecretStore>,
    accounts: SecretAccounts,
    anthropic_refresh_lock: AsyncMutex<()>,
    codex_refresh_lock: AsyncMutex<()>,
    pending: StdMutex<Option<PendingLogin>>,
    next_pending_id: AtomicU64,
    login_timeout: Duration,
}

impl OAuthManager {
    pub fn new(
        endpoints: ModelEndpoints,
        store: Arc<dyn SecretStore>,
        accounts: SecretAccounts,
    ) -> Self {
        let http = reqwest::Client::builder()
            .redirect(Policy::none())
            .build()
            .expect("reqwest client");
        Self {
            endpoints,
            http,
            store,
            accounts,
            anthropic_refresh_lock: AsyncMutex::new(()),
            codex_refresh_lock: AsyncMutex::new(()),
            pending: StdMutex::new(None),
            next_pending_id: AtomicU64::new(1),
            login_timeout: LOGIN_TIMEOUT,
        }
    }

    /// Test hook: shorten the five-minute browser-callback deadline.
    #[doc(hidden)]
    pub fn with_login_timeout(mut self, timeout: Duration) -> Self {
        self.login_timeout = timeout;
        self
    }

    pub async fn sign_in<F>(
        &self,
        provider: ModelProvider,
        open_browser: F,
    ) -> Result<ModelAccountStatus, CoreError>
    where
        F: FnOnce(&Url) -> Result<(), String> + Send,
    {
        let token = CancellationToken::new();
        let id = self.next_pending_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = self.pending.lock().unwrap_or_else(|err| err.into_inner());
            if pending.is_some() {
                return Err(oauth_error(provider, OAuthFailure::AlreadyPending));
            }
            *pending = Some(PendingLogin {
                id,
                token: token.clone(),
            });
        }
        let _pending_guard = PendingGuard { manager: self, id };
        self.run_sign_in(provider, token, open_browser).await
    }

    pub fn cancel_sign_in(&self) {
        let pending = self.pending.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(pending) = pending.as_ref() {
            pending.token.cancel();
        }
    }

    pub async fn sign_out(&self, provider: ModelProvider) -> Result<(), CoreError> {
        self.store.delete(self.account_name(provider))
    }

    pub fn status(&self, provider: ModelProvider) -> Result<ModelAccountStatus, CoreError> {
        let record = self.load_record(provider)?;
        Ok(match record {
            Some(record) => ModelAccountStatus {
                provider,
                signed_in: true,
                email: record.email,
                organization: record.org_name.or(record.org_id),
                model_id: provider.model_id().to_owned(),
            },
            None => ModelAccountStatus {
                provider,
                signed_in: false,
                email: None,
                organization: None,
                model_id: provider.model_id().to_owned(),
            },
        })
    }

    pub async fn access(&self, provider: ModelProvider) -> Result<ProviderAccess, CoreError> {
        let _guard = self.refresh_lock(provider).lock().await;
        let record = self
            .load_record(provider)?
            .ok_or(CoreError::ModelSignedOut { provider })?;
        let window = match provider {
            ModelProvider::Anthropic => ANTHROPIC_REFRESH_WINDOW_SECONDS,
            ModelProvider::OpenAiCodex => CODEX_REFRESH_WINDOW_SECONDS,
        };
        if record.expires_at > now_unix() + window {
            return Ok(ProviderAccess {
                access_token: record.access_token,
                account_id: record.account_id,
            });
        }
        self.refresh_locked(provider, &record, RefreshReason::Proactive)
            .await
    }

    pub async fn recover_unauthorized(
        &self,
        provider: ModelProvider,
        rejected: &ProviderAccess,
    ) -> Result<ProviderAccess, CoreError> {
        let _guard = self.refresh_lock(provider).lock().await;
        let record = self
            .load_record(provider)?
            .ok_or(CoreError::ModelSignedOut { provider })?;
        if record.access_token.expose() != rejected.access_token.expose() {
            return Ok(ProviderAccess {
                access_token: record.access_token,
                account_id: record.account_id,
            });
        }
        self.refresh_locked(provider, &record, RefreshReason::Unauthorized)
            .await
    }

    pub fn endpoints(&self) -> &ModelEndpoints {
        &self.endpoints
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    async fn run_sign_in<F>(
        &self,
        provider: ModelProvider,
        token: CancellationToken,
        open_browser: F,
    ) -> Result<ModelAccountStatus, CoreError>
    where
        F: FnOnce(&Url) -> Result<(), String> + Send,
    {
        let state = random_token(32, provider)?;
        let verifier = random_token(64, provider)?;
        let mut hasher = Sha256::new();
        hasher.update(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(hasher.finalize());

        let ports = self.endpoints.callback_ports;
        let (bound, path) = match provider {
            ModelProvider::Anthropic => {
                let bound = bind_within_policy(provider, ports.anthropic).await?;
                (bound, ANTHROPIC_CALLBACK_PATH)
            }
            ModelProvider::OpenAiCodex => {
                let bound = match callback::bind(ports.codex_primary).await {
                    Ok(bound) => bound,
                    Err(BindError::InUse) => match callback::bind(ports.codex_fallback).await {
                        Ok(bound) => bound,
                        Err(BindError::InUse) => {
                            return Err(oauth_error(
                                provider,
                                OAuthFailure::PortInUse {
                                    port: ports.codex_fallback,
                                },
                            ));
                        }
                        Err(BindError::Unavailable) => {
                            return Err(oauth_error(
                                provider,
                                OAuthFailure::TokenSchema("callback listener unavailable".into()),
                            ));
                        }
                    },
                    Err(BindError::Unavailable) => {
                        return Err(oauth_error(
                            provider,
                            OAuthFailure::TokenSchema("callback listener unavailable".into()),
                        ));
                    }
                };
                (bound, CODEX_CALLBACK_PATH)
            }
        };
        let redirect_uri = format!("http://localhost:{}{path}", bound.port);

        let authorize_url = match provider {
            ModelProvider::Anthropic => {
                anthropic::authorize_url(&self.endpoints, &redirect_uri, &state, &challenge)
            }
            ModelProvider::OpenAiCodex => {
                codex::authorize_url(&self.endpoints, &redirect_uri, &state, &challenge)
            }
        };
        self.endpoints.check_origin(&authorize_url)?;

        if token.is_cancelled() {
            return Err(oauth_error(provider, OAuthFailure::Cancelled));
        }
        open_browser(&authorize_url)
            .map_err(|message| oauth_error(provider, OAuthFailure::BrowserOpen(message)))?;

        let outcome = bound
            .wait(path, &state, &token, self.login_timeout)
            .await
            .map_err(|failure| match failure {
                WaitFailure::Cancelled => oauth_error(provider, OAuthFailure::Cancelled),
                WaitFailure::Timeout => oauth_error(provider, OAuthFailure::Timeout),
                WaitFailure::Io => oauth_error(
                    provider,
                    OAuthFailure::TokenSchema("callback listener failed".into()),
                ),
            })?;
        drop(bound);

        let code = match outcome {
            CallbackOutcome::Code(code) => code,
            CallbackOutcome::Denied => {
                return Err(oauth_error(provider, OAuthFailure::Denied));
            }
            CallbackOutcome::Error(code) => {
                return Err(oauth_error(
                    provider,
                    OAuthFailure::TokenEndpoint {
                        status: 0,
                        error: Some(code),
                    },
                ));
            }
        };

        let record = match provider {
            ModelProvider::Anthropic => {
                anthropic::exchange(
                    &self.http,
                    &self.endpoints,
                    &code,
                    &verifier,
                    &redirect_uri,
                    &state,
                )
                .await?
            }
            ModelProvider::OpenAiCodex => {
                codex::exchange(&self.http, &self.endpoints, &code, &verifier, &redirect_uri)
                    .await?
            }
        };
        self.save_record(provider, &record)?;
        self.status(provider)
    }

    async fn refresh_locked(
        &self,
        provider: ModelProvider,
        record: &OAuthRecord,
        reason: RefreshReason,
    ) -> Result<ProviderAccess, CoreError> {
        let result = match provider {
            ModelProvider::Anthropic => {
                anthropic::refresh(&self.http, &self.endpoints, record, reason).await?
            }
            ModelProvider::OpenAiCodex => {
                codex::refresh(&self.http, &self.endpoints, record, reason).await?
            }
        };
        match result {
            RefreshResult::Updated(updated) => {
                self.save_record(provider, &updated)?;
                Ok(ProviderAccess {
                    access_token: updated.access_token.clone(),
                    account_id: updated.account_id.clone(),
                })
            }
            RefreshResult::InvalidGrant { account_on_hold } => {
                if account_on_hold {
                    return Err(oauth_error(provider, OAuthFailure::AccountOnHold));
                }
                let current = self.load_record(provider)?;
                match current {
                    Some(current)
                        if current.refresh_token.expose() != record.refresh_token.expose() =>
                    {
                        // Another instance rotated the grant while our request was in
                        // flight; adopt its fresh record instead of deleting it.
                        Ok(ProviderAccess {
                            access_token: current.access_token,
                            account_id: current.account_id,
                        })
                    }
                    Some(_) => {
                        self.store.delete(self.account_name(provider))?;
                        Err(oauth_error(provider, OAuthFailure::InvalidGrant))
                    }
                    None => Err(oauth_error(provider, OAuthFailure::InvalidGrant)),
                }
            }
        }
    }

    fn refresh_lock(&self, provider: ModelProvider) -> &AsyncMutex<()> {
        match provider {
            ModelProvider::Anthropic => &self.anthropic_refresh_lock,
            ModelProvider::OpenAiCodex => &self.codex_refresh_lock,
        }
    }

    fn account_name(&self, provider: ModelProvider) -> &str {
        match provider {
            ModelProvider::Anthropic => &self.accounts.anthropic_oauth,
            ModelProvider::OpenAiCodex => &self.accounts.codex_oauth,
        }
    }

    fn load_record(&self, provider: ModelProvider) -> Result<Option<OAuthRecord>, CoreError> {
        let Some(raw) = self.store.get(self.account_name(provider))? else {
            return Ok(None);
        };
        let record: OAuthRecord = serde_json::from_str(raw.expose())
            .map_err(|_| CoreError::Secret("stored OAuth record is malformed".into()))?;
        Ok(Some(record))
    }

    fn save_record(&self, provider: ModelProvider, record: &OAuthRecord) -> Result<(), CoreError> {
        let json = serde_json::to_string(record)
            .map_err(|_| CoreError::Secret("failed to serialize OAuth record".into()))?;
        let secret = SecretString::new(json);
        self.store.set(self.account_name(provider), &secret)
    }
}

struct PendingGuard<'a> {
    manager: &'a OAuthManager,
    id: u64,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        let mut pending = self
            .manager
            .pending
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if pending.as_ref().is_some_and(|login| login.id == self.id) {
            *pending = None;
        }
    }
}

async fn bind_within_policy(
    provider: ModelProvider,
    port: u16,
) -> Result<callback::BoundCallback, CoreError> {
    match callback::bind(port).await {
        Ok(bound) => Ok(bound),
        Err(BindError::InUse) => Err(oauth_error(provider, OAuthFailure::PortInUse { port })),
        Err(BindError::Unavailable) => Err(oauth_error(
            provider,
            OAuthFailure::TokenSchema("callback listener unavailable".into()),
        )),
    }
}

fn random_token(bytes_len: usize, provider: ModelProvider) -> Result<String, CoreError> {
    let mut buf = vec![0u8; bytes_len];
    getrandom::fill(&mut buf).map_err(|_| schema_failure(provider, "random source unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

pub(super) fn oauth_error(provider: ModelProvider, reason: OAuthFailure) -> CoreError {
    CoreError::OAuth { provider, reason }
}

pub(super) fn schema_failure(provider: ModelProvider, reason: impl Into<String>) -> CoreError {
    oauth_error(provider, OAuthFailure::TokenSchema(reason.into()))
}

pub(super) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

pub(super) fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

fn value_to_code(value: &Value) -> Option<String> {
    match value {
        Value::String(code) => non_empty(Some(code.clone())),
        Value::Object(map) => map
            .get("code")
            .or_else(|| map.get("type"))
            .and_then(Value::as_str)
            .and_then(|code| non_empty(Some(code.to_owned()))),
        _ => None,
    }
}

/// Extracts only the OAuth `error` code and `error_description` fields from a
/// token-endpoint error body. Nothing else from the body is retained.
pub(super) fn parse_error_fields(text: &str) -> (Option<String>, Option<String>) {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else {
        return (None, None);
    };
    let error = map.get("error").and_then(value_to_code);
    let description = map
        .get("error_description")
        .and_then(Value::as_str)
        .map(str::to_owned);
    (error, description)
}

/// Decodes the payload (middle) segment of a JWT without verifying it.
/// Tolerates padded or unpadded base64url. Returns `None` unless the payload is
/// a JSON object.
pub(crate) fn jwt_payload(token: &str) -> Option<Value> {
    let mut segments = token.split('.');
    let _header = segments.next()?;
    let payload = segments.next()?;
    let _signature = segments.next()?;
    if segments.next().is_some() || payload.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .or_else(|_| URL_SAFE.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.is_object().then_some(value)
}
