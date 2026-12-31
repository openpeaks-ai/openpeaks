//! The one error type every core operation returns.
//!
//! Messages never carry secrets, cookie values, tokens, callback queries,
//! response bodies or URL paths/queries. `Serialize` lets the app hand the
//! typed failure to the UI unchanged as `{kind, detail}`.

use serde::Serialize;

use crate::model::ModelProvider;
use crate::workout::Issue;

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum CoreError {
    /// The draft failed domain validation; upload refused.
    #[error("the draft has {} validation issue(s)", .0.len())]
    Validation(Vec<Issue>),

    /// Configuration is invalid (e.g. a non-loopback mock origin). Fails startup.
    #[error("invalid configuration: {0}")]
    Config(String),

    /// The coach's input is not valid for what they asked (a one-off task in the
    /// past, a visual that can't follow another athlete). Shown to the coach
    /// as-is; never an app setup problem.
    #[error("{0}")]
    Input(String),

    /// The stored TrainingPeaks cookie no longer exchanges for a Bearer.
    #[error("TrainingPeaks sign-in expired")]
    CredentialExpired,

    /// No TrainingPeaks credential is stored.
    #[error("not signed in to TrainingPeaks")]
    TrainingPeaksSignedOut,

    /// The TrainingPeaks login window refused a navigation or ended without a cookie.
    #[error("TrainingPeaks login refused {scheme}://{host}: {reason}")]
    LoginRefused {
        scheme: String,
        host: String,
        reason: String,
    },

    /// The TrainingPeaks login window was closed before a session cookie arrived.
    #[error("TrainingPeaks login cancelled")]
    LoginCancelled,

    /// TrainingPeaks HTTP 429. Never replayed automatically. Model-provider 429s are
    /// `Model { reason: ModelFailure::RateLimited }`.
    #[error("rate limited")]
    RateLimited { retry_after_seconds: Option<u64> },

    /// A non-success HTTP status from a named endpoint. No body echo.
    #[error("{endpoint} returned HTTP {status}")]
    Request { endpoint: String, status: u16 },

    /// A response did not match the expected JSON shape.
    #[error("unexpected response from {endpoint}: {reason}")]
    Schema { endpoint: String, reason: String },

    /// Network failure (connect, timeout, TLS). Outcome of a write is unknown.
    #[error("network failure calling {endpoint}: {reason}")]
    Transport { endpoint: String, reason: String },

    /// A request would have left the configured origin.
    #[error("refused request to an unconfigured origin {origin}")]
    OriginRefused { origin: String },

    /// The workout was created but the server readback differs from the draft.
    #[error("workout {workout_id} was created but its readback differs from the draft")]
    ReadbackMismatch {
        workout_id: u64,
        differences: Vec<String>,
    },

    /// The create POST succeeded but the workout could not be read back
    /// (or the response carried no ID). It exists on TrainingPeaks; do not resubmit blindly.
    #[error("workout was created but could not be verified: {reason}")]
    CreatedUnverified {
        workout_id: Option<u64>,
        reason: String,
    },

    /// Keychain or other secret-store failure.
    #[error("secret store failure: {0}")]
    Secret(String),

    /// Local database failure. Never carries user data.
    #[error("local storage failure: {0}")]
    Storage(String),

    /// A record with this id does not exist.
    #[error("{0} not found")]
    NotFound(String),

    /// The record's current state does not allow this action.
    #[error("not allowed in the current state: {0}")]
    Conflict(String),

    /// The provider has no usable OpenPeaks OAuth record.
    #[error("not signed in to {provider:?}")]
    ModelSignedOut { provider: ModelProvider },

    /// OAuth browser flow or token endpoint failure.
    #[error("{provider:?} sign-in failed: {reason:?}")]
    OAuth {
        provider: ModelProvider,
        reason: OAuthFailure,
    },

    /// The provider answered but not with exactly one valid `workout_draft` call.
    #[error("{provider:?} did not return a usable workout draft: {reason:?}")]
    Model {
        provider: ModelProvider,
        reason: ModelFailure,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "detail", rename_all = "snake_case")]
pub enum OAuthFailure {
    /// A callback port is occupied (Anthropic, or Codex on both 1455 and 1457).
    PortInUse {
        port: u16,
    },
    Cancelled,
    Timeout,
    /// The provider sent a state-matching `access_denied`.
    Denied,
    /// Another sign-in is already pending.
    AlreadyPending,
    /// The browser opener failed.
    BrowserOpen(String),
    /// Token endpoint answered non-2xx; `error` is the OAuth error code only.
    TokenEndpoint {
        status: u16,
        error: Option<String>,
    },
    /// Token response missing required fields or identity.
    TokenSchema(String),
    /// Refresh refused the grant; the credential was removed.
    InvalidGrant,
    /// Anthropic `account_on_hold`: credential retained.
    AccountOnHold,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "detail", rename_all = "snake_case")]
pub enum ModelFailure {
    Refusal,
    MaxTokens,
    NoToolCall,
    MultipleToolCalls,
    WrongToolName(String),
    UnexpectedStopReason(String),
    /// Arguments failed the JSON Schema; entries are instance paths + messages.
    SchemaInvalid(Vec<String>),
    /// Arguments passed the schema but did not deserialize.
    Malformed(String),
    /// Stream ended with `error`, `response.failed`, `response.incomplete` or a broken stream.
    StreamFailed(String),
    /// The overall deadline elapsed.
    Timeout,
    /// HTTP 429 from the provider. Never replayed automatically.
    RateLimited {
        retry_after_seconds: Option<u64>,
    },
}

impl CoreError {
    pub fn schema(endpoint: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Schema {
            endpoint: endpoint.into(),
            reason: reason.into(),
        }
    }

    pub fn transport(endpoint: impl Into<String>, err: &reqwest::Error) -> Self {
        // reqwest's Display can include the full URL; keep only the failure class.
        let reason = if err.is_timeout() {
            "timeout"
        } else if err.is_connect() {
            "connect"
        } else if err.is_body() || err.is_decode() {
            "body"
        } else if err.is_redirect() {
            "redirect"
        } else {
            "request"
        };
        Self::Transport {
            endpoint: endpoint.into(),
            reason: reason.to_owned(),
        }
    }
}
