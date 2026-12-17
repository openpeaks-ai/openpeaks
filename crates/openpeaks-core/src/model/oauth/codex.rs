//! OpenAI Codex (ChatGPT Plus/Pro) OAuth: authorization URL, form-encoded
//! code exchange with JWT claim identity, and refresh semantics (omp v19.6.1).

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::{
    OAuthRecord, RefreshReason, RefreshResult, jwt_payload, non_empty, oauth_error,
    parse_error_fields, schema_failure,
};
use crate::error::{CoreError, OAuthFailure};
use crate::model::{ModelEndpoints, ModelProvider};
use crate::secret::SecretString;

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const SCOPE: &str = "openid profile email offline_access api.connectors.read api.connectors.invoke";
const AUTH_CLAIM: &str = "https://api.openai.com/auth";
const PROFILE_CLAIM: &str = "https://api.openai.com/profile";
const TOKEN_ENDPOINT: &str = "codex-oauth-token";
const TOKEN_TIMEOUT: Duration = Duration::from_secs(15);
const DEAD_GRANT_CODES: [&str; 5] = [
    "invalid_grant",
    "invalid_token",
    "refresh_token_expired",
    "refresh_token_reused",
    "refresh_token_invalidated",
];

pub(super) fn authorize_url(
    endpoints: &ModelEndpoints,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> Url {
    let mut url = endpoints.codex_authorize.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("id_token_add_organizations", "true")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("originator", "omp");
    url
}

#[derive(Deserialize)]
struct CodexTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<f64>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

struct CodexIdentity {
    account_id: Option<String>,
    email: Option<String>,
    plan_type: Option<String>,
}

fn string_field(object: Option<&Value>, key: &str) -> Option<String> {
    object
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .and_then(|value| non_empty(Some(value.to_owned())))
}

fn codex_identity(access_token: &str, id_token: Option<&str>) -> CodexIdentity {
    let access_payload = jwt_payload(access_token);
    let id_payload = id_token.and_then(jwt_payload);
    let access_auth = access_payload.as_ref().and_then(|p| p.get(AUTH_CLAIM));
    let id_auth = id_payload.as_ref().and_then(|p| p.get(AUTH_CLAIM));

    let account_id = string_field(access_auth, "chatgpt_account_id")
        .or_else(|| string_field(id_auth, "chatgpt_account_id"));
    let plan_type = string_field(access_auth, "chatgpt_plan_type")
        .or_else(|| string_field(id_auth, "chatgpt_plan_type"));

    let access_profile = access_payload.as_ref().and_then(|p| p.get(PROFILE_CLAIM));
    let id_profile = id_payload.as_ref().and_then(|p| p.get(PROFILE_CLAIM));
    let email = string_field(access_profile, "email")
        .or_else(|| string_field(id_profile, "email"))
        .or_else(|| string_field(access_payload.as_ref(), "email"))
        .or_else(|| string_field(id_payload.as_ref(), "email"));

    CodexIdentity {
        account_id,
        email,
        plan_type,
    }
}

fn encode_form(fields: &[(&str, &str)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in fields {
        serializer.append_pair(key, value);
    }
    serializer.finish()
}

async fn post_form(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    fields: &[(&str, &str)],
) -> Result<(u16, String), CoreError> {
    endpoints.check_origin(&endpoints.codex_token)?;
    let body = encode_form(fields);
    let response = http
        .post(endpoints.codex_token.clone())
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .timeout(TOKEN_TIMEOUT)
        .body(body)
        .send()
        .await
        .map_err(|err| CoreError::transport(TOKEN_ENDPOINT, &err))?;
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .map_err(|err| CoreError::transport(TOKEN_ENDPOINT, &err))?;
    Ok((status, text))
}

pub(super) async fn exchange(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<OAuthRecord, CoreError> {
    let provider = ModelProvider::OpenAiCodex;
    let (status, text) = post_form(
        http,
        endpoints,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
        ],
    )
    .await?;
    if !(200..300).contains(&status) {
        let (error, _) = parse_error_fields(&text);
        return Err(oauth_error(
            provider,
            OAuthFailure::TokenEndpoint { status, error },
        ));
    }

    let token: CodexTokenResponse = serde_json::from_str(&text)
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

    let mut identity = codex_identity(&access, token.id_token.as_deref());
    if identity.email.is_none() {
        identity.email = non_empty(token.email);
    }
    if identity.account_id.is_none() && identity.email.is_none() {
        return Err(schema_failure(
            provider,
            "token response missing account identity",
        ));
    }

    Ok(OAuthRecord {
        access_token: SecretString::new(access),
        refresh_token: SecretString::new(refresh),
        expires_at: now + expires_in as i64,
        authorized_at: now,
        refresh_expires_at: None,
        org_id: identity.account_id.clone(),
        org_name: identity.plan_type,
        account_id: identity.account_id,
        email: identity.email,
        scopes: token
            .scope
            .map(|scope| scope.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    })
}

pub(super) async fn refresh(
    http: &reqwest::Client,
    endpoints: &ModelEndpoints,
    record: &OAuthRecord,
    reason: RefreshReason,
) -> Result<RefreshResult, CoreError> {
    let provider = ModelProvider::OpenAiCodex;
    if record.refresh_token.expose().is_empty() {
        return Err(schema_failure(provider, "missing refresh token"));
    }
    let refresh_reason = match reason {
        RefreshReason::Proactive => "proactive_expiry",
        RefreshReason::Unauthorized => "unauthorized_recovery",
    };
    let (status, text) = post_form(
        http,
        endpoints,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", record.refresh_token.expose()),
            ("refresh_reason", refresh_reason),
        ],
    )
    .await?;

    if !(200..300).contains(&status) {
        let (error, _description) = parse_error_fields(&text);
        let dead_code = error
            .as_deref()
            .is_some_and(|code| DEAD_GRANT_CODES.contains(&code));
        let dead_grant = (status == 400 || status == 401) && dead_code;
        if dead_grant {
            return Ok(RefreshResult::InvalidGrant {
                account_on_hold: false,
            });
        }
        return Err(oauth_error(
            provider,
            OAuthFailure::TokenEndpoint { status, error },
        ));
    }

    let token: CodexTokenResponse = serde_json::from_str(&text)
        .map_err(|_| schema_failure(provider, "refresh response is not valid JSON"))?;
    let now = super::now_unix();
    let access = non_empty(token.access_token)
        .ok_or_else(|| schema_failure(provider, "refresh response missing access_token"))?;
    let expires_in = token
        .expires_in
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| schema_failure(provider, "refresh response missing positive expires_in"))?;

    let identity = codex_identity(&access, token.id_token.as_deref());
    let mut updated = record.clone();
    updated.access_token = SecretString::new(access);
    if let Some(refresh) = non_empty(token.refresh_token) {
        updated.refresh_token = SecretString::new(refresh);
    }
    updated.expires_at = now + expires_in as i64;
    if let Some(account_id) = identity.account_id {
        updated.account_id = Some(account_id);
    }
    if let Some(email) = identity.email.or_else(|| non_empty(token.email)) {
        updated.email = Some(email);
    }
    Ok(RefreshResult::Updated(Box::new(updated)))
}
