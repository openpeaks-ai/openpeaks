//! The persisted per-provider OAuth record.
//!
//! `SecretString` deliberately has no serde impl; the wire projection lives in
//! the private `record_serde` helper module so tokens can only leave the
//! process through `SecretStore` or an HTTP header/body, never a log.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::secret::SecretString;

#[derive(Clone)]
pub struct OAuthRecord {
    pub access_token: SecretString,
    pub refresh_token: SecretString,
    pub expires_at: i64,
    pub authorized_at: i64,
    pub refresh_expires_at: Option<i64>,
    pub account_id: Option<String>,
    pub email: Option<String>,
    pub org_id: Option<String>,
    pub org_name: Option<String>,
    pub scopes: Vec<String>,
}

impl fmt::Debug for OAuthRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthRecord")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .field("authorized_at", &self.authorized_at)
            .field("refresh_expires_at", &self.refresh_expires_at)
            .field("account_id", &self.account_id)
            .field("email", &self.email)
            .field("org_id", &self.org_id)
            .field("org_name", &self.org_name)
            .field("scopes", &self.scopes)
            .finish()
    }
}

impl Serialize for OAuthRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        record_serde::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for OAuthRecord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        record_serde::deserialize(deserializer)
    }
}

mod record_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::OAuthRecord;
    use crate::secret::SecretString;

    #[derive(Serialize)]
    struct WireRef<'a> {
        access_token: &'a str,
        refresh_token: &'a str,
        expires_at: i64,
        authorized_at: i64,
        refresh_expires_at: Option<i64>,
        account_id: Option<&'a str>,
        email: Option<&'a str>,
        org_id: Option<&'a str>,
        org_name: Option<&'a str>,
        scopes: &'a [String],
    }

    #[derive(Deserialize)]
    struct Wire {
        access_token: String,
        refresh_token: String,
        expires_at: i64,
        authorized_at: i64,
        #[serde(default)]
        refresh_expires_at: Option<i64>,
        #[serde(default)]
        account_id: Option<String>,
        #[serde(default)]
        email: Option<String>,
        #[serde(default)]
        org_id: Option<String>,
        #[serde(default)]
        org_name: Option<String>,
        #[serde(default)]
        scopes: Vec<String>,
    }

    pub(super) fn serialize<S: Serializer>(
        record: &OAuthRecord,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        WireRef {
            access_token: record.access_token.expose(),
            refresh_token: record.refresh_token.expose(),
            expires_at: record.expires_at,
            authorized_at: record.authorized_at,
            refresh_expires_at: record.refresh_expires_at,
            account_id: record.account_id.as_deref(),
            email: record.email.as_deref(),
            org_id: record.org_id.as_deref(),
            org_name: record.org_name.as_deref(),
            scopes: &record.scopes,
        }
        .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OAuthRecord, D::Error> {
        let wire = Wire::deserialize(deserializer)?;
        Ok(OAuthRecord {
            access_token: SecretString::new(wire.access_token),
            refresh_token: SecretString::new(wire.refresh_token),
            expires_at: wire.expires_at,
            authorized_at: wire.authorized_at,
            refresh_expires_at: wire.refresh_expires_at,
            account_id: wire.account_id,
            email: wire.email,
            org_id: wire.org_id,
            org_name: wire.org_name,
            scopes: wire.scopes,
        })
    }
}
