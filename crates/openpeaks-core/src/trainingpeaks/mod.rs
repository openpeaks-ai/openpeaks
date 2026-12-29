//! Cookie-derived TrainingPeaks HTTP access and native v6 structure upload.
//!
//! The client never follows redirects, enforces a single configured origin on
//! every request, spaces calls per client and caches the cookie-derived Bearer
//! only in memory. Errors never carry cookie values, tokens, URLs or bodies.

pub mod calendar;
pub mod client;
pub mod login;
pub mod workout_data;

use std::net::{Ipv4Addr, Ipv6Addr};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::error::CoreError;
use crate::workout::{AthleteZoneSet, LengthMetric, PaceZoneDefaults, WorkoutDraft};

pub use calendar::{
    CalendarSession, CalendarSummary, Discipline, DisciplineTotals, LoadTotals, SessionMeasures,
    SideTotals, summarize,
};
pub use client::TrainingPeaksClient;
pub use login::{
    CookieCandidate, CookieRule, Harvest, LoginRefusal, NavigationPolicy, RefusalReason,
};

pub const PRODUCTION_LOGIN_URL: &str = "https://home.trainingpeaks.com/login";
pub const PRODUCTION_API_BASE: &str = "https://tpapi.trainingpeaks.com";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Athlete {
    pub id: u64,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AthleteContext {
    pub athlete_id: u64,
    pub time_zone: String,
    pub default_date: NaiveDate,
    pub ftp_watts: Option<f64>,
    pub zones: Vec<AthleteZoneSet>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadReceipt {
    pub workout_id: u64,
    pub athlete_id: u64,
    pub day: NaiveDate,
    pub start_time: Option<String>,
    pub title: String,
    pub expanded_step_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TpOrigin {
    Production,
    Mock(Url),
}

impl TpOrigin {
    /// Debug-only override parsing. `None` is production; `Some` must be a
    /// validated loopback origin or the call fails with `Config`.
    pub fn from_debug_env(value: Option<&str>) -> Result<TpOrigin, CoreError> {
        match value {
            None => Ok(TpOrigin::Production),
            Some(raw) => Ok(TpOrigin::Mock(parse_loopback_origin(raw)?)),
        }
    }

    pub fn login_url(&self) -> Url {
        match self {
            TpOrigin::Production => Url::parse(PRODUCTION_LOGIN_URL).expect("static login url"),
            TpOrigin::Mock(origin) => origin.join("/login").expect("loopback origin joins login"),
        }
    }

    pub fn api_base(&self) -> Url {
        match self {
            TpOrigin::Production => Url::parse(PRODUCTION_API_BASE).expect("static api url"),
            TpOrigin::Mock(origin) => origin.clone(),
        }
    }

    pub fn navigation_policy(&self) -> NavigationPolicy {
        match self {
            TpOrigin::Production => NavigationPolicy::production(),
            TpOrigin::Mock(origin) => {
                let scheme = origin.scheme().to_ascii_lowercase();
                let host = origin.host_str().unwrap_or("").to_ascii_lowercase();
                let port = origin.port_or_known_default().unwrap_or(0);
                NavigationPolicy::mock(&scheme, &host, port)
            }
        }
    }

    pub fn cookie_rule(&self) -> CookieRule {
        match self {
            TpOrigin::Production => CookieRule::TrainingPeaks,
            TpOrigin::Mock(origin) => {
                let host = origin.host_str().unwrap_or("").to_ascii_lowercase();
                // WebKit reports the loopback IPv6 cookie domain without brackets.
                let bare = host
                    .strip_prefix('[')
                    .and_then(|h| h.strip_suffix(']'))
                    .unwrap_or(&host);
                CookieRule::Exact(bare.to_owned())
            }
        }
    }
}

/// Parses a debug mock origin: `http://127.0.0.1:P`, `http://localhost:P` or
/// `http://[::1]:P`, with an explicit port and no userinfo, path (other than
/// `/`), query or fragment. Returns the normalized origin URL.
pub fn parse_loopback_origin(value: &str) -> Result<Url, CoreError> {
    let url = Url::parse(value).map_err(|_| CoreError::Config("invalid loopback origin".into()))?;
    if url.scheme() != "http" {
        return Err(CoreError::Config("loopback origin must use http".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CoreError::Config(
            "loopback origin must not carry userinfo".into(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(CoreError::Config(
            "loopback origin must not carry a query or fragment".into(),
        ));
    }
    if url.path() != "/" {
        return Err(CoreError::Config(
            "loopback origin must not carry a path".into(),
        ));
    }
    // `Url` normalizes an absent path to `/`; reject any explicit path other
    // than a single trailing slash.
    let authority_start = value.find("://").map(|i| i + 3).unwrap_or(0);
    let after_scheme = &value[authority_start..];
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let remainder = &after_scheme[authority.len()..];
    if !remainder.is_empty() && remainder != "/" {
        return Err(CoreError::Config(
            "loopback origin must not carry a path".into(),
        ));
    }

    let canonical_host = match url.host() {
        Some(Host::Domain(domain)) if domain.eq_ignore_ascii_case("localhost") => "localhost",
        Some(Host::Ipv4(ip)) if ip == Ipv4Addr::new(127, 0, 0, 1) => "127.0.0.1",
        Some(Host::Ipv6(ip)) if ip == Ipv6Addr::LOCALHOST => "[::1]",
        _ => {
            return Err(CoreError::Config(
                "loopback origin host is not allowed".into(),
            ));
        }
    };

    let explicit_port = explicit_port(authority)
        .ok_or_else(|| CoreError::Config("loopback origin requires an explicit port".into()))?;
    if explicit_port == 0 {
        return Err(CoreError::Config(
            "loopback origin port must be nonzero".into(),
        ));
    }
    if url.port() != Some(explicit_port) && !(explicit_port == 80 && url.port().is_none()) {
        return Err(CoreError::Config("loopback origin port is invalid".into()));
    }

    let normalized = format!("http://{canonical_host}:{explicit_port}/");
    Url::parse(&normalized).map_err(|_| CoreError::Config("invalid loopback origin".into()))
}

fn explicit_port(authority: &str) -> Option<u16> {
    let port_part = if authority.starts_with('[') {
        let close = authority.find(']')?;
        authority[close + 1..].strip_prefix(':')?
    } else {
        let colon = authority.rfind(':')?;
        &authority[colon + 1..]
    };
    if port_part.is_empty() || !port_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    port_part.parse::<u16>().ok()
}

fn validate_start_time(value: &str) -> Result<(), CoreError> {
    let bytes = value.as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return Err(CoreError::Config("start time must be HH:MM".into()));
    }
    let hour = (bytes[0] - b'0') * 10 + (bytes[1] - b'0');
    let minute = (bytes[3] - b'0') * 10 + (bytes[4] - b'0');
    if hour > 23 || minute > 59 {
        return Err(CoreError::Config("start time must be HH:MM".into()));
    }
    Ok(())
}

/// Closes the athlete-visible notes of everything uploaded to TrainingPeaks.
/// Mirrored by `UPLOAD_WATERMARK` in `apps/coach-mac/ui/app.js`, which shows it
/// to the coach before an upload.
const UPLOAD_WATERMARK: &str = "Suggested by OpenPeaks";

/// The notes with the watermark as their own last line, added at most once.
fn watermarked(notes: Option<&str>) -> String {
    let notes = notes.unwrap_or_default().trim_end();
    if notes.is_empty() {
        return UPLOAD_WATERMARK.to_owned();
    }
    if notes.lines().next_back().map(str::trim) == Some(UPLOAD_WATERMARK) {
        return notes.to_owned();
    }
    format!("{notes}\n\n{UPLOAD_WATERMARK}")
}

/// Builds the native v6 create body. Validates the draft first; `structure` is
/// the JSON-encoded string of `to_trainingpeaks_structure`, and `description`
/// always carries the OpenPeaks watermark.
pub fn create_body(
    athlete_id: u64,
    day: NaiveDate,
    start_time: Option<&str>,
    draft: &WorkoutDraft,
    ftp_watts: Option<f64>,
    pace_zones: PaceZoneDefaults,
) -> Result<serde_json::Value, CoreError> {
    let issues = draft.validate();
    if !issues.is_empty() {
        return Err(CoreError::Validation(issues));
    }
    if let Some(start) = start_time {
        validate_start_time(start)?;
    }
    let sport = draft
        .sport
        .ok_or_else(|| CoreError::schema("create-workout", "draft has no sport"))?;
    let (family_id, value_id) = sport.trainingpeaks_type();
    let structure = crate::workout::to_trainingpeaks_structure(draft, ftp_watts, pace_zones)?;
    let structure_string = serde_json::to_string(&structure)
        .map_err(|_| CoreError::schema("create-workout", "structure"))?;
    let total_length = draft
        .total_length()
        .ok_or_else(|| CoreError::schema("create-workout", "workout length unavailable"))?;

    let (total_time_planned, distance_planned) = match draft.primary_length {
        LengthMetric::Duration => (Some(total_length as f64 / 3600.0), None),
        LengthMetric::Distance => (None, Some(total_length)),
    };
    let start_time_planned =
        start_time.map(|start| format!("{}T{start}:00", day.format("%Y-%m-%d")));

    Ok(serde_json::json!({
        "athleteId": athlete_id,
        "workoutDay": day.format("%Y-%m-%d").to_string(),
        "workoutId": 0,
        "title": draft.title.trim(),
        "workoutTypeFamilyId": family_id,
        "workoutTypeValueId": value_id,
        "isHidden": false,
        "startTimePlanned": start_time_planned,
        "totalTimePlanned": total_time_planned,
        "distancePlanned": distance_planned,
        "tssPlanned": serde_json::Value::Null,
        "ifPlanned": serde_json::Value::Null,
        "description": watermarked(draft.description.as_deref()),
        "structure": structure_string,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_loopback_origin_accepts_three_forms() {
        for (input, expected) in [
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("http://localhost:1234", "http://localhost:1234/"),
            ("http://[::1]:1455", "http://[::1]:1455/"),
            ("http://127.0.0.1:8080/", "http://127.0.0.1:8080/"),
        ] {
            let parsed = parse_loopback_origin(input).unwrap();
            assert_eq!(parsed.as_str(), expected, "{input}");
        }
    }

    #[test]
    fn parse_loopback_origin_rejects_invalid_forms() {
        for input in [
            "https://127.0.0.1:8080",
            "http://127.0.0.2:8080",
            "http://example.com:8080",
            "http://0.0.0.0:8080",
            "http://127.0.0.1",
            "http://localhost",
            "http://user@127.0.0.1:8080",
            "http://user:pass@127.0.0.1:8080",
            "http://127.0.0.1:8080/path",
            "http://127.0.0.1:8080/?q=1",
            "http://127.0.0.1:8080?q=1",
            "http://127.0.0.1:8080#frag",
            "http://127.0.0.1:0",
            "",
        ] {
            assert!(parse_loopback_origin(input).is_err(), "{input}");
        }
    }

    #[test]
    fn watermark_closes_the_notes_exactly_once() {
        for (notes, expected) in [
            (None, "Suggested by OpenPeaks"),
            (Some(""), "Suggested by OpenPeaks"),
            (Some(" \n\t\n"), "Suggested by OpenPeaks"),
            (
                Some("cada 4 minutos\n"),
                "cada 4 minutos\n\nSuggested by OpenPeaks",
            ),
            (
                Some("Easy.\n\nSuggested by OpenPeaks\n"),
                "Easy.\n\nSuggested by OpenPeaks",
            ),
            (Some("Suggested by OpenPeaks"), "Suggested by OpenPeaks"),
            // A mention inside the coach's own sentence is not the watermark.
            (
                Some("Not Suggested by OpenPeaks"),
                "Not Suggested by OpenPeaks\n\nSuggested by OpenPeaks",
            ),
        ] {
            assert_eq!(watermarked(notes), expected, "{notes:?}");
        }
    }

    #[test]
    fn from_debug_env_none_is_production_and_some_is_mock() {
        assert_eq!(
            TpOrigin::from_debug_env(None).unwrap(),
            TpOrigin::Production
        );
        let mock = TpOrigin::from_debug_env(Some("http://localhost:9000")).unwrap();
        assert!(matches!(mock, TpOrigin::Mock(_)));
        assert!(TpOrigin::from_debug_env(Some("https://localhost:9000")).is_err());
    }

    #[test]
    fn production_urls_and_rules() {
        let origin = TpOrigin::Production;
        assert_eq!(
            origin.login_url().as_str(),
            "https://home.trainingpeaks.com/login"
        );
        assert_eq!(
            origin.api_base().as_str(),
            "https://tpapi.trainingpeaks.com/"
        );
        assert_eq!(origin.cookie_rule(), CookieRule::TrainingPeaks);
        assert!(
            origin
                .navigation_policy()
                .decide_page_load(&origin.login_url())
                .is_ok()
        );
    }

    #[test]
    fn mock_urls_and_rules_use_the_configured_origin() {
        let origin = TpOrigin::Mock(parse_loopback_origin("http://[::1]:4100").unwrap());
        assert_eq!(origin.login_url().as_str(), "http://[::1]:4100/login");
        assert_eq!(origin.api_base().as_str(), "http://[::1]:4100/");
        assert_eq!(origin.cookie_rule(), CookieRule::Exact("::1".to_owned()));
        assert!(
            origin
                .navigation_policy()
                .decide_page_load(&origin.login_url())
                .is_ok()
        );
        assert!(
            origin
                .navigation_policy()
                .decide_navigation(&Url::parse("http://[::1]:4101/").unwrap())
                .is_err()
        );
    }
}
