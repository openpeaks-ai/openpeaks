//! Provider dispatch and strict `workout_draft` tool-argument decoding.

use std::sync::{Arc, LazyLock};

use super::catalog::{self, CatalogModel};
use super::chat::{ChatModel, ChatRequest, ChatTurn};
use super::{AnthropicClient, CodexClient, DraftResult, ModelProvider, OAuthManager, WorkoutModel};
use crate::error::{CoreError, ModelFailure};
use crate::workout::WorkoutDraft;

pub struct ModelService {
    oauth: Arc<OAuthManager>,
    anthropic: AnthropicClient,
    codex: CodexClient,
}

impl ModelService {
    pub fn new(oauth: Arc<OAuthManager>) -> Self {
        Self {
            anthropic: AnthropicClient::new(oauth.clone()),
            codex: CodexClient::new(oauth.clone()),
            oauth,
        }
    }

    pub fn oauth(&self) -> &Arc<OAuthManager> {
        &self.oauth
    }

    /// The models `provider` currently offers the signed-in account.
    pub async fn list_models(
        &self,
        provider: ModelProvider,
    ) -> Result<Vec<CatalogModel>, CoreError> {
        catalog::fetch(&self.oauth, provider).await
    }
}

#[async_trait::async_trait]
impl ChatModel for ModelService {
    async fn stream_chat(
        &self,
        provider: ModelProvider,
        request: &ChatRequest,
        on_text: &(dyn for<'a> Fn(&'a str) + Send + Sync),
    ) -> Result<ChatTurn, CoreError> {
        match provider {
            ModelProvider::Anthropic => self.anthropic.stream_chat(request, on_text).await,
            ModelProvider::OpenAiCodex => self.codex.stream_chat(request, on_text).await,
        }
    }
}

#[async_trait::async_trait]
impl WorkoutModel for ModelService {
    async fn complete_workout(
        &self,
        provider: ModelProvider,
        model: &str,
        prompt: &str,
    ) -> Result<DraftResult, CoreError> {
        match provider {
            ModelProvider::Anthropic => self.anthropic.complete(model, prompt).await,
            ModelProvider::OpenAiCodex => self.codex.complete(model, prompt).await,
        }
    }
}

static DRAFT_VALIDATOR: LazyLock<Result<jsonschema::Validator, String>> = LazyLock::new(|| {
    let schema = crate::workout::workout_draft_schema();
    jsonschema::validator_for(&schema).map_err(|err| err.to_string())
});

/// Validate tool arguments against the shared strict draft schema, deserialize,
/// and return the draft with its first analysis.
pub(crate) fn parse_tool_arguments(
    provider: ModelProvider,
    args: serde_json::Value,
) -> Result<DraftResult, CoreError> {
    let validator = DRAFT_VALIDATOR
        .as_ref()
        .map_err(|reason| CoreError::schema("workout-draft-schema", reason.clone()))?;
    let errors: Vec<String> = validator
        .iter_errors(&args)
        .map(|err| format!("{}: {err}", err.instance_path()))
        .collect();
    if !errors.is_empty() {
        return Err(CoreError::Model {
            provider,
            reason: ModelFailure::SchemaInvalid(errors),
        });
    }
    let mut draft: WorkoutDraft = serde_json::from_value(args).map_err(|err| CoreError::Model {
        provider,
        reason: ModelFailure::Malformed(err.to_string()),
    })?;
    draft.apply_default_recovery();
    let analysis = draft.analyze();
    Ok(DraftResult { draft, analysis })
}
