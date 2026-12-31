//! Provider OAuth for Claude (Anthropic) and ChatGPT (OpenAI Codex) and direct
//! workout-draft generation.
//!
//! OpenPeaks owns every credential here in its own Keychain accounts: it never
//! imports provider CLI credentials, accepts API keys or reads provider
//! environment variables.

mod anthropic;
mod catalog;
pub mod chat;
mod codex;
mod oauth;
mod rules;
mod service;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::CoreError;
use crate::workout::{DraftAnalysis, WorkoutDraft};

pub use anthropic::AnthropicClient;
pub use catalog::CatalogModel;
pub use chat::{
    ChatMessage, ChatModel, ChatRequest, ChatRole, ChatTurn, ContentBlock, StopReason, ToolSpec,
};
pub use codex::CodexClient;
pub use oauth::{OAuthManager, OAuthRecord, ProviderAccess};
pub use rules::{generation_rules, prompt_with_athlete_data};
pub use service::ModelService;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelProvider {
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "openai-codex")]
    OpenAiCodex,
}

impl ModelProvider {
    pub const ALL: [ModelProvider; 2] = [ModelProvider::Anthropic, ModelProvider::OpenAiCodex];

    pub fn as_str(self) -> &'static str {
        match self {
            ModelProvider::Anthropic => "anthropic",
            ModelProvider::OpenAiCodex => "openai-codex",
        }
    }
}

/// Stored OAuth state and token identity claims only; never plan eligibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAccountStatus {
    pub provider: ModelProvider,
    pub signed_in: bool,
    pub email: Option<String>,
    pub organization: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftResult {
    pub draft: WorkoutDraft,
    pub analysis: DraftAnalysis,
}

/// Generates one workout draft from a natural-language prompt.
#[async_trait::async_trait]
pub trait WorkoutModel: Send + Sync {
    async fn complete_workout(
        &self,
        provider: ModelProvider,
        model: &str,
        prompt: &str,
    ) -> Result<DraftResult, CoreError>;
}

/// Loopback callback ports. Production: 54545 (Anthropic), 1455 then 1457 (Codex).
/// Port 0 (tests only) binds an ephemeral port and uses it in the redirect URI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallbackPorts {
    pub anthropic: u16,
    pub codex_primary: u16,
    pub codex_fallback: u16,
}

impl CallbackPorts {
    pub const PRODUCTION: CallbackPorts = CallbackPorts {
        anthropic: 54545,
        codex_primary: 1455,
        codex_fallback: 1457,
    };
}

/// Every provider URL in one place so tests and debug mock runs can redirect them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEndpoints {
    pub anthropic_authorize: Url,
    /// Authorization-code exchange.
    pub anthropic_token: Url,
    /// Refresh (a different host in production).
    pub anthropic_refresh: Url,
    pub anthropic_bootstrap: Url,
    pub anthropic_messages: Url,
    pub anthropic_models: Url,
    pub codex_authorize: Url,
    /// Both code exchange and refresh.
    pub codex_token: Url,
    pub codex_responses: Url,
    pub codex_models: Url,
    pub callback_ports: CallbackPorts,
    /// When set, every request must target exactly this origin.
    pub mock_origin: Option<Url>,
}

fn url(s: &str) -> Url {
    Url::parse(s).expect("static URL")
}

impl ModelEndpoints {
    pub fn production() -> Self {
        Self {
            anthropic_authorize: url("https://claude.ai/oauth/authorize"),
            anthropic_token: url("https://api.anthropic.com/v1/oauth/token"),
            anthropic_refresh: url("https://platform.claude.com/v1/oauth/token"),
            anthropic_bootstrap: url("https://api.anthropic.com/api/claude_cli/bootstrap"),
            anthropic_messages: url("https://api.anthropic.com/v1/messages"),
            anthropic_models: url("https://api.anthropic.com/v1/models?limit=1000"),
            codex_authorize: url("https://auth.openai.com/oauth/authorize"),
            codex_token: url("https://auth.openai.com/oauth/token"),
            codex_responses: url("https://chatgpt.com/backend-api/codex/responses"),
            codex_models: url(&format!(
                "https://chatgpt.com/backend-api/codex/models?client_version={}",
                codex::CLIENT_VERSION
            )),
            callback_ports: CallbackPorts::PRODUCTION,
            mock_origin: None,
        }
    }

    /// All provider URLs on one loopback origin (debug mock runs and tests).
    /// `origin` must already be validated as loopback with an explicit port.
    pub fn mock(origin: &Url, callback_ports: CallbackPorts) -> Self {
        let at = |path: &str| origin.join(path).expect("mock path");
        Self {
            anthropic_authorize: at("/anthropic/oauth/authorize"),
            anthropic_token: at("/anthropic/v1/oauth/token"),
            anthropic_refresh: at("/anthropic-platform/v1/oauth/token"),
            anthropic_bootstrap: at("/anthropic/api/claude_cli/bootstrap"),
            anthropic_messages: at("/anthropic/v1/messages"),
            anthropic_models: at("/anthropic/v1/models?limit=1000"),
            codex_authorize: at("/codex/oauth/authorize"),
            codex_token: at("/codex/oauth/token"),
            codex_responses: at("/codex/backend-api/codex/responses"),
            codex_models: at(&format!(
                "/codex/backend-api/codex/models?client_version={}",
                codex::CLIENT_VERSION
            )),
            callback_ports,
            mock_origin: Some(origin.clone()),
        }
    }

    /// Refuses a request whose origin differs from the mock origin (mock mode only).
    pub fn check_origin(&self, target: &Url) -> Result<(), CoreError> {
        match &self.mock_origin {
            Some(origin) if origin.origin() != target.origin() => Err(CoreError::OriginRefused {
                origin: target.origin().ascii_serialization(),
            }),
            _ => Ok(()),
        }
    }
}
