//! Anthropic (Claude Pro/Max) OAuth: login authorization URL, code exchange
//! with bootstrap identity fallback, and refresh semantics (omp v19.6.1).

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
    OAuthRecord, RefreshReason, RefreshResult, non_empty, oauth_error, parse_error_fields,
    schema_failure,
};
use crate::error::{CoreError, OAuthFailure};
use crate::model::{ModelEndpoints, ModelProvider};
use crate::secret::SecretString;

const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const LOGIN_SCOPE: &str = "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
const REFRESH_SCOPE: &str = "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload user:plugins";
const BOOTSTRAP_MODEL: &str = "claude-opus-4-8";
const CLAUDE_CODE_VERSION: &str = "claude-code/2.1.336";
const AXIOS_VERSION: &str = "axios/1.15.2";
const TOKEN_ENDPOINT: &str = "anthropic-oauth-token";
const REFRESH_ENDPOINT: &str = "anthropic-oauth-refresh";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn authorize_url(
    endpoints: &ModelEndpoints,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> Url {
    let mut url = endpoints.anthropic_authorize.clone();
    url.query_pairs_mut()
        .append_pair("code", "true")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", LOGIN_SCOPE)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url
}

#[derive(Deserialize)]
struct AnthropicTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<f64>,
    #[serde(default)]
    refresh_token_expires_in: Option<f64>,
    #[serde(default)]
    account: Option<AnthropicAccount>,
    #[serde(default)]
    organization: Option<AnthropicOrganization>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicAccount {
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    email_address: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicOrganization {
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct BootstrapResponse {
    #[serde(default)]
    oauth_account: Option<BootstrapAccount>,
}

#[derive(Deserialize)]
struct BootstrapAccount {
    #[serde(default)]
    account_uuid: Option<String>,
    #[serde(default)]
    account_email: Option<String>,
    #[serde(default)]
    organization_uuid: Option<String>,
    #[serde(default)]
    organization_name: Option<String>,
}

struct BootstrapIdentity {
    account_id: Option<String>,
    email: Option<String>,
    org_id: Option<String>,
    org_name: Option<String>,
}

pub(super) async fn exchange(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    state: &str,
) -> Result<OAuthRecord, CoreError> {
    let provider = ModelProvider::Anthropic;
    endpoints.check_origin(&endpoints.anthropic_token)?;
    let body = json!({
        "grant_type": "authorization_code",
        "client_id": CLIENT_ID,
        "code": code,
        "code_verifier": verifier,
        "redirect_uri": redirect_uri,
        "state": state,
    });
    let response = http
        .post(endpoints.anthropic_token.clone())
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(REQUEST_TIMEOUT)
        .json(&body)
        .send()
        .await
        .map_err(|err| CoreError::transport(TOKEN_ENDPOINT, &err))?;
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .map_err(|err| CoreError::transport(TOKEN_ENDPOINT, &err))?;
    if !(200..300).contains(&status) {
        let (error, _) = parse_error_fields(&text);
        return Err(oauth_error(
            provider,
            OAuthFailure::TokenEndpoint { status, error },
        ));
    }

    let token: AnthropicTokenResponse = serde_json::from_str(&text)
        .map_err(|_| schema_failure(provider, "token response is not valid JSON"))?;
    let now = super::now_unix();
    let access = non_empty(token.access_token)
        .ok_or_else(|| schema_failure(provider, "token response missing access_token"))?;
    let refresh = non_empty(token.refresh_token)
        .ok_or_else(|| schema_failure(provider, "token response missing refresh_token"))?;
    let expires_in = token
        .expires_in
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| schema_failure(provider, "token response missing positive expires_in"))?;

    let mut record = OAuthRecord {
        access_token: SecretString::new(access),
        refresh_token: SecretString::new(refresh),
        expires_at: now + expires_in as i64,
        authorized_at: now,
        refresh_expires_at: token
            .refresh_token_expires_in
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| now + value as i64),
        account_id: token
            .account
            .as_ref()
            .and_then(|account| non_empty(account.uuid.clone())),
        email: token
            .account
            .as_ref()
            .and_then(|account| non_empty(account.email_address.clone())),
        org_id: token
            .organization
            .as_ref()
            .and_then(|organization| non_empty(organization.uuid.clone())),
        org_name: token
            .organization
            .as_ref()
            .and_then(|organization| non_empty(organization.name.clone())),
        scopes: token
            .scope
            .map(|scope| scope.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    };

    if (record.account_id.is_none() || record.email.is_none() || record.org_id.is_none())
        && let Some(identity) =
            fetch_bootstrap_identity(http, endpoints, record.access_token.expose()).await?
    {
        record.account_id = record.account_id.or(identity.account_id);
        record.email = record.email.or(identity.email);
        record.org_id = record.org_id.or(identity.org_id);
        record.org_name = record.org_name.or(identity.org_name);
    }

    Ok(record)
}

async fn fetch_bootstrap_identity(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    access_token: &str,
) -> Result<Option<BootstrapIdentity>, CoreError> {
    endpoints.check_origin(&endpoints.anthropic_bootstrap)?;
    let mut url = endpoints.anthropic_bootstrap.clone();
    url.query_pairs_mut()
        .append_pair("entrypoint", "cli")
        .append_pair("model", BOOTSTRAP_MODEL);
    let response = match http
        .get(url)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {access_token}"),
        )
        .header(reqwest::header::USER_AGENT, CLAUDE_CODE_VERSION)
        .header("anthropic-beta", "oauth-2025-04-20")
        .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return Ok(None),
    };
    if !response.status().is_success() {
        return Ok(None);
    }
    let text = match response.text().await {
        Ok(text) => text,
        Err(_) => return Ok(None),
    };
    let parsed: BootstrapResponse = match serde_json::from_str(&text) {
        Ok(parsed) => parsed,
        Err(_) => return Ok(None),
    };
    let Some(account) = parsed.oauth_account else {
        return Ok(None);
    };
    let identity = BootstrapIdentity {
        account_id: non_empty(account.account_uuid),
        email: non_empty(account.account_email),
        org_id: non_empty(account.organization_uuid),
        org_name: non_empty(account.organization_name),
    };
    if identity.account_id.is_none()
        && identity.email.is_none()
        && identity.org_id.is_none()
        && identity.org_name.is_none()
    {
        return Ok(None);
    }
    Ok(Some(identity))
}

async fn request_refresh(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    refresh_token: &str,
    include_scope: bool,
) -> Result<(u16, String), CoreError> {
    endpoints.check_origin(&endpoints.anthropic_refresh)?;
    let mut body = serde_json::Map::new();
    body.insert("grant_type".into(), Value::String("refresh_token".into()));
    body.insert("client_id".into(), Value::String(CLIENT_ID.into()));
    body.insert(
        "refresh_token".into(),
        Value::String(refresh_token.to_owned()),
    );
    if include_scope {
        body.insert("scope".into(), Value::String(REFRESH_SCOPE.into()));
    }
    let response = http
        .post(endpoints.anthropic_refresh.clone())
        .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
        .header(reqwest::header::USER_AGENT, AXIOS_VERSION)
        .timeout(REQUEST_TIMEOUT)
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|err| CoreError::transport(REFRESH_ENDPOINT, &err))?;
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .map_err(|err| CoreError::transport(REFRESH_ENDPOINT, &err))?;
    Ok((status, text))
}

pub(super) async fn refresh(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    record: &OAuthRecord,
    _reason: RefreshReason,
) -> Result<RefreshResult, CoreError> {
    let provider = ModelProvider::Anthropic;
    if record.refresh_token.expose().is_empty() {
        return Err(schema_failure(provider, "missing refresh token"));
    }

    let (mut status, mut text) =
        request_refresh(http, endpoints, record.refresh_token.expose(), true).await?;

    if status == 400 {
        let (error, _) = parse_error_fields(&text);
        if error.as_deref() == Some("invalid_scope") {
            let (retry_status, retry_text) =
                request_refresh(http, endpoints, record.refresh_token.expose(), false).await?;
            status = retry_status;
            text = retry_text;
        }
    }

    if !(200..300).contains(&status) {
        let (error, description) = parse_error_fields(&text);
        if (status == 400 || status == 401) && error.as_deref() == Some("invalid_grant") {
            return Ok(RefreshResult::InvalidGrant {
                account_on_hold: description.as_deref() == Some("account_on_hold"),
            });
        }
        return Err(oauth_error(
            provider,
            OAuthFailure::TokenEndpoint { status, error },
        ));
    }

    let token: AnthropicTokenResponse = serde_json::from_str(&text)
        .map_err(|_| schema_failure(provider, "refresh response is not valid JSON"))?;
    let now = super::now_unix();
    let access = non_empty(token.access_token)
        .ok_or_else(|| schema_failure(provider, "refresh response missing access_token"))?;
    let expires_in = token
        .expires_in
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| schema_failure(provider, "refresh response missing positive expires_in"))?;

    let mut updated = record.clone();
    updated.access_token = SecretString::new(access);
    if let Some(refresh) = non_empty(token.refresh_token) {
        updated.refresh_token = SecretString::new(refresh);
    }
    updated.expires_at = now + expires_in as i64;
    if let Some(refresh_expires_in) = token
        .refresh_token_expires_in
        .filter(|value| value.is_finite() && *value >= 0.0)
    {
        updated.refresh_expires_at = Some(now + refresh_expires_in as i64);
    }
    Ok(RefreshResult::Updated(Box::new(updated)))
}
