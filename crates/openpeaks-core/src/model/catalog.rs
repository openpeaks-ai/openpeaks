//! The models each provider offers the signed-in account.

use std::time::Duration;

use serde::Deserialize;

use super::{ModelProvider, OAuthManager, anthropic, codex};
use crate::error::{CoreError, ModelFailure};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogModel {
    pub id: String,
    pub label: String,
}

/// The provider's current list, in provider order, limited to models this app
/// can use. Never empty: a response without a usable model is an error.
pub(super) async fn fetch(
    oauth: &OAuthManager,
    provider: ModelProvider,
) -> Result<Vec<CatalogModel>, CoreError> {
    let endpoints = oauth.endpoints();
    let (endpoint, url) = match provider {
        ModelProvider::Anthropic => ("anthropic-models", &endpoints.anthropic_models),
        ModelProvider::OpenAiCodex => ("codex-models", &endpoints.codex_models),
    };
    endpoints.check_origin(url)?;

    let mut access = oauth.access(provider).await?;
    let mut recovered = false;
    let response = loop {
        let request = oauth
            .http()
            .get(url.clone())
            .timeout(TIMEOUT)
            .header("Accept", "application/json");
        let request = match provider {
            ModelProvider::Anthropic => anthropic::identify(request, &access),
            ModelProvider::OpenAiCodex => codex::identify(request, &access),
        };
        let response = request
            .send()
            .await
            .map_err(|err| CoreError::transport(endpoint, &err))?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            break response;
        }
        if status == 401 && !recovered {
            recovered = true;
            access = oauth.recover_unauthorized(provider, &access).await?;
            continue;
        }
        if status == 429 {
            return Err(CoreError::Model {
                provider,
                reason: ModelFailure::RateLimited {
                    retry_after_seconds: codex::retry_after(&response),
                },
            });
        }
        return Err(CoreError::Request {
            endpoint: endpoint.to_owned(),
            status,
        });
    };
    let bytes = response
        .bytes()
        .await
        .map_err(|err| CoreError::transport(endpoint, &err))?;
    let models = match provider {
        ModelProvider::Anthropic => parse_anthropic(&bytes),
        ModelProvider::OpenAiCodex => parse_codex(&bytes),
    }
    .map_err(|_| CoreError::schema(endpoint, "model list has an unexpected shape"))?;
    if models.is_empty() {
        return Err(CoreError::schema(endpoint, "no usable models listed"));
    }
    Ok(models)
}

fn catalog_model(id: String, label: Option<String>) -> CatalogModel {
    let label = label
        .map(|label| label.trim().to_owned())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| id.clone());
    CatalogModel { id, label }
}

fn parse_anthropic(bytes: &[u8]) -> Result<Vec<CatalogModel>, serde_json::Error> {
    #[derive(Deserialize)]
    struct Page {
        data: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        display_name: Option<String>,
        max_tokens: Option<u64>,
    }
    let page: Page = serde_json::from_slice(bytes)?;
    Ok(page
        .data
        .into_iter()
        // A smaller output limit makes the workout request itself invalid.
        .filter(|entry| {
            entry
                .max_tokens
                .is_none_or(|limit| limit >= anthropic::DRAFT_MAX_TOKENS)
        })
        .map(|entry| catalog_model(entry.id, entry.display_name))
        .collect())
}

fn parse_codex(bytes: &[u8]) -> Result<Vec<CatalogModel>, serde_json::Error> {
    #[derive(Deserialize)]
    struct Page {
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        slug: String,
        display_name: Option<String>,
        visibility: String,
        #[serde(default)]
        priority: i64,
    }
    let mut page: Page = serde_json::from_slice(bytes)?;
    page.models.retain(|entry| entry.visibility == "list");
    page.models.sort_by_key(|entry| entry.priority);
    Ok(page
        .models
        .into_iter()
        .map(|entry| catalog_model(entry.slug, entry.display_name))
        .collect())
}
