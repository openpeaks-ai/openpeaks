//! Cookie-derived TrainingPeaks HTTP client.
//!
//! Every request URL is built from the configured origin and checked against
//! it. Requests are serialized per client with at least 150 ms between them.
//! The cookie exchange sends only the session cookie; data endpoints send only
//! the in-memory Bearer. Upload POST is never replayed automatically.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use reqwest::Method;
use serde_json::Value;
use url::Url;

use crate::error::CoreError;
use crate::secret::{SecretStore, SecretString};
use crate::workout::{
    AthleteZone, AthleteZoneSet, IntensityMetric, PaceZoneDefaults, Sport, TargetRange,
    WorkoutDraft, ZoneFamily, needs_pace_zone_defaults, normalize_zone_id, pace_zone_defaults,
};

use super::calendar::{self, CalendarSession, Discipline};
use super::login::SESSION_COOKIE_NAME;
use super::{Athlete, AthleteContext, TpOrigin, UploadReceipt, create_body};

const REQUEST_TIMEOUT_SECS: u64 = 30;
const MIN_REQUEST_SPACING: Duration = Duration::from_millis(150);
const BEARER_REFRESH_MARGIN: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Bearer {
    token: SecretString,
    expires_at: Instant,
}

impl Bearer {
    fn is_fresh(&self) -> bool {
        self.expires_at.saturating_duration_since(Instant::now()) > BEARER_REFRESH_MARGIN
    }
}

#[derive(Default)]
struct Inner {
    bearer: Option<Bearer>,
    detaildata: HashMap<(u64, u64), (Option<String>, Value)>,
}

pub struct TrainingPeaksClient {
    origin: TpOrigin,
    http: reqwest::Client,
    store: Arc<dyn SecretStore>,
    cookie_account: String,
    inner: Mutex<Inner>,
    token_lock: tokio::sync::Mutex<()>,
    send_lock: tokio::sync::Mutex<Option<Instant>>,
}

impl TrainingPeaksClient {
    pub fn new(
        origin: TpOrigin,
        store: Arc<dyn SecretStore>,
        cookie_account: String,
    ) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .build()
            .map_err(|_| CoreError::Config("failed to initialize HTTP client".into()))?;
        Ok(Self {
            origin,
            http,
            store,
            cookie_account,
            inner: Mutex::new(Inner::default()),
            token_lock: tokio::sync::Mutex::new(()),
            send_lock: tokio::sync::Mutex::new(None),
        })
    }

    pub fn store_cookie(&self, cookie: &SecretString) -> Result<(), CoreError> {
        self.store.set(&self.cookie_account, cookie)?;
        self.inner.lock().expect("client state").bearer = None;
        Ok(())
    }

    pub async fn sign_out(&self) -> Result<(), CoreError> {
        self.inner.lock().expect("client state").bearer = None;
        self.store.delete(&self.cookie_account)
    }

    pub async fn status(&self) -> Result<Option<Vec<Athlete>>, CoreError> {
        if self.store.get(&self.cookie_account)?.is_none() {
            return Ok(None);
        }
        match self.roster().await {
            Ok(roster) => Ok(Some(roster)),
            Err(CoreError::CredentialExpired) => {
                self.inner.lock().expect("client state").bearer = None;
                self.store.delete(&self.cookie_account)?;
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    pub async fn roster(&self) -> Result<Vec<Athlete>, CoreError> {
        let url = self.endpoint_url("/users/v3/user")?;
        let value = self
            .authorized_json("user", Method::GET, url, None, true)
            .await?;
        parse_roster(&value)
    }

    pub async fn athlete_context(&self, athlete_id: u64) -> Result<AthleteContext, CoreError> {
        self.athlete_context_at(athlete_id, Utc::now()).await
    }

    async fn athlete_context_at(
        &self,
        athlete_id: u64,
        now: DateTime<Utc>,
    ) -> Result<AthleteContext, CoreError> {
        let url = self.endpoint_url(&format!("/fitness/v1/athletes/{athlete_id}/settings"))?;
        let value = self
            .authorized_json("athlete-settings", Method::GET, url, None, true)
            .await?;
        let time_zone = value
            .get("timeZone")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::schema("athlete-settings", "missing timeZone"))?;
        let tz: chrono_tz::Tz = time_zone
            .parse()
            .map_err(|_| CoreError::schema("athlete-settings", "invalid timeZone"))?;
        let default_date = now.with_timezone(&tz).date_naive();
        Ok(AthleteContext {
            athlete_id,
            time_zone: time_zone.to_owned(),
            default_date,
            ftp_watts: parse_ftp_watts(&value),
            zones: parse_athlete_zones(&value),
        })
    }

    pub async fn upload_workout(
        &self,
        athlete_id: u64,
        day: NaiveDate,
        start_time: Option<String>,
        draft: &WorkoutDraft,
    ) -> Result<UploadReceipt, CoreError> {
        let issues = draft.validate();
        if !issues.is_empty() {
            return Err(CoreError::Validation(issues));
        }
        let ftp_watts = if draft.primary_intensity == Some(crate::workout::IntensityMetric::Watt) {
            self.athlete_context(athlete_id).await?.ftp_watts
        } else {
            None
        };
        // A settings failure aborts before the create POST; a settings response without
        // matching pace zones uses the fixed fallbacks.
        let pace_zones = if needs_pace_zone_defaults(draft) {
            let context = self.athlete_context(athlete_id).await?;
            pace_zone_defaults(&context.zones, draft.sport)
        } else {
            PaceZoneDefaults::default()
        };
        let body = create_body(
            athlete_id,
            day,
            start_time.as_deref(),
            draft,
            ftp_watts,
            pace_zones,
        )?;

        let create_url =
            self.endpoint_url(&format!("/fitness/v6/athletes/{athlete_id}/workouts"))?;
        // A 401 means nothing was created, so one re-exchange + resend is safe.
        // Transport failures and 429 are never replayed: the outcome is unknown.
        let created = match self
            .authorized_json("create-workout", Method::POST, create_url, Some(body), true)
            .await
        {
            Ok(value) => value,
            // `Schema` only follows a 2xx: the workout exists but the body was unreadable.
            Err(CoreError::Schema { .. }) => {
                return Err(CoreError::CreatedUnverified {
                    workout_id: None,
                    reason: "create response was not valid JSON".into(),
                });
            }
            Err(err) => return Err(err),
        };
        let workout_id = created
            .get("workoutId")
            .and_then(Value::as_u64)
            .filter(|id| *id > 0)
            .ok_or_else(|| CoreError::CreatedUnverified {
                workout_id: None,
                reason: "create response carried no workoutId".into(),
            })?;

        let readback = self
            .fetch_workout(athlete_id, workout_id)
            .await
            .map_err(|err| CoreError::CreatedUnverified {
                workout_id: Some(workout_id),
                reason: readback_failure_class(&err),
            })?;
        let differences = readback_differences(
            athlete_id,
            day,
            start_time.as_deref(),
            draft,
            ftp_watts,
            &readback,
        );
        if !differences.is_empty() {
            return Err(CoreError::ReadbackMismatch {
                workout_id,
                differences,
            });
        }

        let expanded_step_count = draft
            .expand()
            .map(|steps| steps.len())
            .map_err(|issue| CoreError::Validation(vec![issue]))?;
        Ok(UploadReceipt {
            workout_id,
            athlete_id,
            day,
            start_time,
            title: draft.title.trim().to_owned(),
            expanded_step_count,
        })
    }

    /// Raw calendar rows for an athlete-local day range (inclusive).
    pub async fn calendar(
        &self,
        athlete_id: u64,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Value, CoreError> {
        let url = self.endpoint_url(&format!(
            "/fitness/v7/athletes/{athlete_id}/workouts/{start}/{end}"
        ))?;
        self.authorized_json("calendar", Method::GET, url, None, true)
            .await
    }

    /// The typed sessions of an athlete-local day range (inclusive). `zones`
    /// are the athlete's, for planned ECO.
    pub async fn calendar_sessions(
        &self,
        athlete_id: u64,
        start: NaiveDate,
        end: NaiveDate,
        zones: &[AthleteZoneSet],
    ) -> Result<Vec<CalendarSession>, CoreError> {
        let rows = self.calendar(athlete_id, start, end).await?;
        calendar::parse_sessions(&rows, start, end, zones)
    }

    /// Estimated ECO of one completed session. `None` also when TrainingPeaks
    /// withholds the workout details (403 or 404), as it does for some accounts.
    pub async fn completed_session_eco(
        &self,
        athlete_id: u64,
        workout_id: u64,
        discipline: Discipline,
    ) -> Result<Option<f64>, CoreError> {
        match self.workout_details(athlete_id, workout_id).await {
            Ok(details) => Ok(calendar::completed_eco(&details, discipline)),
            Err(CoreError::Request {
                status: 403 | 404, ..
            }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Raw extended detail of one workout, including its time in zones.
    pub async fn workout_details(
        &self,
        athlete_id: u64,
        workout_id: u64,
    ) -> Result<Value, CoreError> {
        let url = self.endpoint_url(&format!(
            "/fitness/v6/athletes/{athlete_id}/workouts/{workout_id}/details"
        ))?;
        self.authorized_json("workout-details", Method::GET, url, None, true)
            .await
    }

    /// Raw sample detail of one workout. Cached in memory per workout and
    /// modified stamp; never persisted to disk.
    pub async fn workout_detaildata(
        &self,
        athlete_id: u64,
        workout_id: u64,
        modified: Option<&str>,
    ) -> Result<Value, CoreError> {
        let key = (athlete_id, workout_id);
        {
            let inner = self.inner.lock().expect("client state");
            if let Some((stamp, value)) = inner.detaildata.get(&key)
                && stamp.as_deref() == modified
            {
                return Ok(value.clone());
            }
        }
        let url = self.endpoint_url(&format!(
            "/fitness/v6/athletes/{athlete_id}/workouts/{workout_id}/detaildata"
        ))?;
        let value = self
            .authorized_json("workout-detaildata", Method::GET, url, None, true)
            .await?;
        {
            let mut inner = self.inner.lock().expect("client state");
            let full = inner.detaildata.len() >= 256 && !inner.detaildata.contains_key(&key);
            if full {
                let evict = inner.detaildata.keys().next().copied();
                if let Some(evict) = evict {
                    inner.detaildata.remove(&evict);
                }
            }
            inner
                .detaildata
                .insert(key, (modified.map(str::to_owned), value.clone()));
        }
        Ok(value)
    }

    pub async fn read_workout(&self, athlete_id: u64, workout_id: u64) -> Result<Value, CoreError> {
        self.fetch_workout(athlete_id, workout_id).await
    }

    async fn fetch_workout(&self, athlete_id: u64, workout_id: u64) -> Result<Value, CoreError> {
        let url = self.endpoint_url(&format!(
            "/fitness/v6/athletes/{athlete_id}/workouts/{workout_id}"
        ))?;
        self.authorized_json("read-workout", Method::GET, url, None, true)
            .await
    }

    fn cookie(&self) -> Result<SecretString, CoreError> {
        self.store
            .get(&self.cookie_account)?
            .ok_or(CoreError::TrainingPeaksSignedOut)
    }

    fn endpoint_url(&self, path: &str) -> Result<Url, CoreError> {
        let base = self.origin.api_base();
        let url = base
            .join(path)
            .map_err(|_| CoreError::Config("invalid endpoint path".into()))?;
        self.check_url(&url)?;
        Ok(url)
    }

    fn check_url(&self, url: &Url) -> Result<(), CoreError> {
        let base = self.origin.api_base();
        let same_origin = url.scheme() == base.scheme()
            && url.host_str() == base.host_str()
            && url.port_or_known_default() == base.port_or_known_default()
            && url.username().is_empty()
            && url.password().is_none();
        if same_origin {
            Ok(())
        } else {
            Err(CoreError::OriginRefused {
                origin: format_origin(url),
            })
        }
    }

    async fn ensure_bearer(&self, force: bool) -> Result<SecretString, CoreError> {
        if !force {
            let inner = self.inner.lock().expect("client state");
            if let Some(bearer) = inner.bearer.as_ref()
                && bearer.is_fresh()
            {
                return Ok(bearer.token.clone());
            }
        }
        let cookie = self.cookie()?;
        let _token_guard = self.token_lock.lock().await;
        if !force {
            let inner = self.inner.lock().expect("client state");
            if let Some(bearer) = inner.bearer.as_ref()
                && bearer.is_fresh()
            {
                return Ok(bearer.token.clone());
            }
        }
        let bearer = self.exchange_cookie(&cookie).await?;
        let token = bearer.token.clone();
        self.inner.lock().expect("client state").bearer = Some(bearer);
        Ok(token)
    }

    async fn exchange_cookie(&self, cookie: &SecretString) -> Result<Bearer, CoreError> {
        let url = self.endpoint_url("/users/v3/token")?;
        let response = self
            .send_request("token-exchange", Method::GET, url, Some(cookie), None, None)
            .await?;
        let value = self.interpret_json("token-exchange", response).await?;
        let object = value
            .as_object()
            .ok_or_else(|| CoreError::schema("token-exchange", "expected object"))?;
        match object.get("success").and_then(Value::as_bool) {
            Some(false) => return Err(CoreError::CredentialExpired),
            Some(true) => {}
            None => return Err(CoreError::schema("token-exchange", "missing success")),
        }
        let token = object
            .get("token")
            .and_then(Value::as_object)
            .ok_or_else(|| CoreError::schema("token-exchange", "missing token"))?;
        let access_token = token
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| CoreError::schema("token-exchange", "invalid access_token"))?;
        token
            .get("token_type")
            .and_then(Value::as_str)
            .filter(|value| value.eq_ignore_ascii_case("bearer"))
            .ok_or_else(|| CoreError::schema("token-exchange", "invalid token_type"))?;
        let expires_in = token
            .get("expires_in")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| CoreError::schema("token-exchange", "invalid expires_in"))?;
        let duration = Duration::try_from_secs_f64(expires_in)
            .map_err(|_| CoreError::schema("token-exchange", "invalid expires_in"))?;
        let expires_at = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| CoreError::schema("token-exchange", "invalid expires_in"))?;
        Ok(Bearer {
            token: SecretString::new(access_token),
            expires_at,
        })
    }

    async fn authorized_json(
        &self,
        endpoint: &str,
        method: Method,
        url: Url,
        body: Option<Value>,
        retry_401: bool,
    ) -> Result<Value, CoreError> {
        self.check_url(&url)?;
        let mut bearer = self.ensure_bearer(false).await?;
        let mut retried = false;
        loop {
            let response = self
                .send_request(
                    endpoint,
                    method.clone(),
                    url.clone(),
                    None,
                    Some(&bearer),
                    body.as_ref(),
                )
                .await?;
            if response.status().as_u16() == 401 {
                self.inner.lock().expect("client state").bearer = None;
                if retry_401 && !retried {
                    retried = true;
                    bearer = self.ensure_bearer(true).await?;
                    continue;
                }
                return Err(CoreError::CredentialExpired);
            }
            return self.interpret_json(endpoint, response).await;
        }
    }

    async fn send_request(
        &self,
        endpoint: &str,
        method: Method,
        url: Url,
        cookie: Option<&SecretString>,
        bearer: Option<&SecretString>,
        body: Option<&Value>,
    ) -> Result<reqwest::Response, CoreError> {
        self.check_url(&url)?;
        let mut spacing = self.send_lock.lock().await;
        if let Some(last) = *spacing {
            let elapsed = last.elapsed();
            if elapsed < MIN_REQUEST_SPACING {
                tokio::time::sleep(MIN_REQUEST_SPACING - elapsed).await;
            }
        }
        let mut builder = self
            .http
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(cookie) = cookie {
            let value = format!("{SESSION_COOKIE_NAME}={}", cookie.expose());
            let header = reqwest::header::HeaderValue::from_str(&value)
                .map_err(|_| CoreError::schema(endpoint, "invalid cookie header"))?;
            builder = builder.header(reqwest::header::COOKIE, header);
        }
        if let Some(bearer) = bearer {
            let value = format!("Bearer {}", bearer.expose());
            let header = reqwest::header::HeaderValue::from_str(&value)
                .map_err(|_| CoreError::schema(endpoint, "invalid authorization header"))?;
            builder = builder.header(reqwest::header::AUTHORIZATION, header);
        }
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let result = builder
            .send()
            .await
            .map_err(|err| CoreError::transport(endpoint, &err));
        *spacing = Some(Instant::now());
        result
    }

    async fn interpret_json(
        &self,
        endpoint: &str,
        response: reqwest::Response,
    ) -> Result<Value, CoreError> {
        let status = response.status();
        let code = status.as_u16();
        if code == 401 {
            return Err(CoreError::CredentialExpired);
        }
        if code == 429 {
            let retry_after_seconds = parse_retry_after(&response);
            return Err(CoreError::RateLimited {
                retry_after_seconds,
            });
        }
        if !status.is_success() {
            return Err(CoreError::Request {
                endpoint: endpoint.to_owned(),
                status: code,
            });
        }
        let text = response
            .text()
            .await
            .map_err(|err| CoreError::transport(endpoint, &err))?;
        serde_json::from_str(&text).map_err(|_| CoreError::schema(endpoint, "invalid json"))
    }
}

/// A secret-free description of why the post-create readback failed.
fn readback_failure_class(err: &CoreError) -> String {
    match err {
        CoreError::Transport { reason, .. } => format!("readback network failure ({reason})"),
        CoreError::Request { status, .. } => format!("readback returned HTTP {status}"),
        CoreError::CredentialExpired => "TrainingPeaks sign-in expired during readback".into(),
        CoreError::RateLimited { .. } => "readback was rate limited".into(),
        CoreError::Schema { reason, .. } => format!("readback response unreadable ({reason})"),
        _ => "readback failed".into(),
    }
}

fn parse_retry_after(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

fn format_origin(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

/// Bike Power threshold from the athlete settings `powerZones`: Bike (2) first,
/// otherwise Default (0). Missing or non-positive values yield `None`.
fn parse_ftp_watts(settings: &Value) -> Option<f64> {
    let zones = settings.get("powerZones")?.as_array()?;
    let zone = zones
        .iter()
        .find(|zone| zone.get("workoutTypeId").and_then(Value::as_u64) == Some(2))
        .or_else(|| {
            zones
                .iter()
                .find(|zone| zone.get("workoutTypeId").and_then(Value::as_u64) == Some(0))
        })?;
    let threshold = zone.get("threshold").and_then(Value::as_f64)?;
    (threshold.is_finite() && threshold > 0.0).then_some(threshold)
}

/// Normalizes the settings `powerZones`, `heartrateZones`/`heartRateZones` and
/// `speedZones` groups into numeric draft targets. Malformed groups or bands
/// are skipped individually; nothing is invented. `speedZones` values are
/// meters per second and normalize to `percentOfThresholdPace` as
/// `band / threshold * 100`, so faster speeds give higher percentages.
fn parse_athlete_zones(settings: &Value) -> Vec<AthleteZoneSet> {
    let groups: [(&[&str], ZoneFamily, IntensityMetric); 3] = [
        (
            &["powerZones"],
            ZoneFamily::Power,
            IntensityMetric::PercentOfFtp,
        ),
        (
            &["heartrateZones", "heartRateZones"],
            ZoneFamily::HeartRate,
            IntensityMetric::PercentOfThresholdHr,
        ),
        (
            &["speedZones"],
            ZoneFamily::Pace,
            IntensityMetric::PercentOfThresholdPace,
        ),
    ];
    let mut sets = Vec::new();
    for (keys, family, metric) in groups {
        let Some(array) = keys
            .iter()
            .find_map(|key| settings.get(*key).and_then(Value::as_array))
        else {
            continue;
        };
        for group in array {
            let sport = match group.get("workoutTypeId").and_then(Value::as_u64) {
                Some(0) => None,
                Some(id) => match u32::try_from(id)
                    .ok()
                    .and_then(Sport::from_trainingpeaks_value)
                {
                    Some(sport) => Some(sport),
                    None => continue,
                },
                None => continue,
            };
            let Some(threshold) = group
                .get("threshold")
                .and_then(Value::as_f64)
                .filter(|t| t.is_finite() && *t > 0.0)
            else {
                continue;
            };
            let Some(bands) = group.get("zones").and_then(Value::as_array) else {
                continue;
            };
            let zones: Vec<AthleteZone> = bands
                .iter()
                .filter_map(|band| parse_zone_band(band, family, threshold))
                .collect();
            sets.push(AthleteZoneSet {
                sport,
                family,
                primary_intensity: metric,
                zones,
            });
        }
    }
    sets
}

fn parse_zone_band(band: &Value, family: ZoneFamily, threshold: f64) -> Option<AthleteZone> {
    let label = band.get("label").and_then(Value::as_str)?;
    let id = normalize_zone_id(label)?;
    let number = |key: &str| band.get(key).and_then(Value::as_f64);
    let target = if family == ZoneFamily::Pace {
        let lo = number("minimumAsDouble").or_else(|| number("minimum"))?;
        let hi = number("maximumAsDouble").or_else(|| number("maximum"))?;
        // Speed bands (m/s) are percentages of threshold speed, not of pace
        // time: keep ascending order, no reciprocal. Zone 1 may start at 0.
        if !(lo.is_finite() && hi.is_finite() && lo >= 0.0 && hi >= lo) {
            return None;
        }
        TargetRange {
            min: lo / threshold * 100.0,
            max: hi / threshold * 100.0,
        }
    } else {
        let lo = number("minimum")?;
        let hi = number("maximum")?;
        if !(lo.is_finite() && hi.is_finite() && lo >= 0.0 && hi >= lo) {
            return None;
        }
        TargetRange {
            min: lo / threshold * 100.0,
            max: hi / threshold * 100.0,
        }
    };
    Some(AthleteZone {
        id,
        label: label.to_owned(),
        target,
    })
}

fn parse_roster(value: &Value) -> Result<Vec<Athlete>, CoreError> {
    let athletes = value
        .get("user")
        .and_then(|user| user.get("athletes"))
        .and_then(Value::as_array)
        .ok_or_else(|| CoreError::schema("user", "missing user.athletes"))?;
    let mut roster = Vec::with_capacity(athletes.len());
    for entry in athletes {
        let id = entry
            .get("athleteId")
            .and_then(Value::as_u64)
            .ok_or_else(|| CoreError::schema("user", "invalid athleteId"))?;
        let first = entry
            .get("firstName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let last = entry
            .get("lastName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let display_name = match (first, last) {
            (Some(first), Some(last)) => format!("{first} {last}"),
            (Some(first), None) => first.to_owned(),
            (None, Some(last)) => last.to_owned(),
            (None, None) => "Unknown athlete".to_owned(),
        };
        roster.push(Athlete { id, display_name });
    }
    Ok(roster)
}

fn readback_differences(
    athlete_id: u64,
    day: NaiveDate,
    start_time: Option<&str>,
    draft: &WorkoutDraft,
    ftp_watts: Option<f64>,
    readback: &Value,
) -> Vec<String> {
    let mut differences = Vec::new();
    if readback.get("athleteId").and_then(Value::as_u64) != Some(athlete_id) {
        differences.push("athleteId".to_owned());
    }
    let expected_day = day.format("%Y-%m-%d").to_string();
    let server_day = readback
        .get("workoutDay")
        .and_then(Value::as_str)
        .map(|value| value.chars().take(10).collect::<String>());
    if server_day.as_deref() != Some(expected_day.as_str()) {
        differences.push("workoutDay".to_owned());
    }
    let expected_title = draft.title.trim();
    if readback.get("title").and_then(Value::as_str) != Some(expected_title) {
        differences.push("title".to_owned());
    }
    let expected_sport = draft.sport.map(|sport| sport.trainingpeaks_type().1 as u64);
    if readback.get("workoutTypeValueId").and_then(Value::as_u64) != expected_sport {
        differences.push("workoutTypeValueId".to_owned());
    }
    let expected_start = start_time.map(|start| format!("{}T{start}:00", day.format("%Y-%m-%d")));
    let server_start = match readback.get("startTimePlanned") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(value)) => Some(Some(value.as_str())),
        Some(_) => None,
    };
    if server_start != Some(expected_start.as_deref()) {
        differences.push("startTimePlanned".to_owned());
    }
    let server_structure = match readback.get("structure") {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).ok(),
        Some(value @ Value::Object(_)) | Some(value @ Value::Array(_)) => Some(value.clone()),
        _ => None,
    };
    match server_structure {
        Some(structure) => differences.extend(crate::workout::structure_differences(
            draft, &structure, ftp_watts,
        )),
        None => differences.push("structure".to_owned()),
    }
    differences
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(origin: TpOrigin) -> TrainingPeaksClient {
        TrainingPeaksClient::new(
            origin,
            Arc::new(crate::secret::InMemorySecretStore::new()),
            "cookie".into(),
        )
        .unwrap()
    }

    #[test]
    fn production_client_refuses_other_origins() {
        let client = client(TpOrigin::Production);
        assert!(
            client
                .check_url(&Url::parse("https://tpapi.trainingpeaks.com/users/v3/user").unwrap())
                .is_ok()
        );
        for bad in [
            "http://tpapi.trainingpeaks.com/users/v3/user",
            "https://tpapi.trainingpeaks.com.evil.com/users/v3/user",
            "https://home.trainingpeaks.com/users/v3/user",
            "https://tpapi.trainingpeaks.com:8443/users/v3/user",
            "https://user@tpapi.trainingpeaks.com/users/v3/user",
        ] {
            match client.check_url(&Url::parse(bad).unwrap()) {
                Err(CoreError::OriginRefused { origin }) => {
                    assert!(
                        !origin.contains("/users"),
                        "origin must not carry a path: {origin}"
                    );
                }
                other => panic!("expected OriginRefused for {bad}, got {other:?}"),
            }
        }
    }

    #[test]
    fn mock_client_refuses_other_origins() {
        let origin =
            TpOrigin::Mock(super::super::parse_loopback_origin("http://127.0.0.1:5555").unwrap());
        let client = client(origin);
        assert!(
            client
                .check_url(&Url::parse("http://127.0.0.1:5555/users/v3/user").unwrap())
                .is_ok()
        );
        assert!(matches!(
            client.check_url(&Url::parse("http://127.0.0.1:5556/users/v3/user").unwrap()),
            Err(CoreError::OriginRefused { .. })
        ));
        assert!(matches!(
            client.check_url(&Url::parse("https://tpapi.trainingpeaks.com/users/v3/user").unwrap()),
            Err(CoreError::OriginRefused { .. })
        ));
    }

    #[test]
    fn parse_roster_names_and_fallbacks() {
        let value = serde_json::json!({
            "user": {
                "athletes": [
                    {"athleteId": 1, "firstName": " Ana ", "lastName": "Silva"},
                    {"athleteId": 2, "firstName": null, "lastName": null},
                    {"athleteId": 3, "firstName": "  ", "lastName": "Only"},
                    {"athleteId": 4, "firstName": "Solo"}
                ]
            }
        });
        let roster = parse_roster(&value).unwrap();
        assert_eq!(
            roster[0],
            Athlete {
                id: 1,
                display_name: "Ana Silva".into()
            }
        );
        assert_eq!(
            roster[1],
            Athlete {
                id: 2,
                display_name: "Unknown athlete".into()
            }
        );
        assert_eq!(
            roster[2],
            Athlete {
                id: 3,
                display_name: "Only".into()
            }
        );
        assert_eq!(
            roster[3],
            Athlete {
                id: 4,
                display_name: "Solo".into()
            }
        );
        assert!(
            matches!(parse_roster(&serde_json::json!({})), Err(CoreError::Schema { endpoint, .. }) if endpoint == "user")
        );
    }

    fn find_set(
        sets: &[AthleteZoneSet],
        family: ZoneFamily,
        sport: Option<Sport>,
    ) -> &AthleteZoneSet {
        sets.iter()
            .find(|set| set.family == family && set.sport == sport)
            .unwrap_or_else(|| panic!("missing {family:?} {sport:?}"))
    }

    #[test]
    fn athlete_zones_normalize_all_families() {
        let settings = serde_json::json!({
            "powerZones": [
                {"workoutTypeId": 0, "threshold": 200, "zones": [
                    {"label": "Zone 2", "minimum": 100, "maximum": 150}
                ]},
                {"workoutTypeId": 2, "threshold": 250, "zones": [
                    {"label": "Zone 2: Aerobic", "minimum": 125, "maximum": 187.5},
                    {"label": "Zona 3", "minimum": 187.5, "maximum": 225},
                    {"label": "Zone 5A: SuperThreshold", "minimum": 250, "maximum": 275}
                ]},
                {"workoutTypeId": 9999, "threshold": 250, "zones": []}
            ],
            "heartRateZones": [
                {"workoutTypeId": 3, "threshold": 160, "zones": [
                    {"label": "Z2", "minimum": 128, "maximum": 144}
                ]}
            ],
            "speedZones": [
                {"workoutTypeId": 3, "threshold": 4, "zones": [
                    {"label": "Zone 2", "minimumAsDouble": 2.5, "maximumAsDouble": 3.2,
                     "minimum": 1, "maximum": 2},
                    {"label": "Zone 3", "minimum": 3.2, "maximum": 4}
                ]},
                {"workoutTypeId": 0, "threshold": 4, "zones": []}
            ]
        });
        let sets = parse_athlete_zones(&settings);
        assert_eq!(sets.len(), 5);

        let bike = find_set(&sets, ZoneFamily::Power, Some(Sport::Bike));
        assert_eq!(bike.primary_intensity, IntensityMetric::PercentOfFtp);
        assert_eq!(bike.zones.len(), 3);
        assert_eq!(bike.zones[0].id, "2");
        assert_eq!(bike.zones[0].label, "Zone 2: Aerobic");
        assert_eq!(
            bike.zones[0].target,
            TargetRange {
                min: 50.0,
                max: 75.0
            }
        );
        assert_eq!(bike.zones[1].id, "3");
        assert_eq!(bike.zones[2].id, "5a");

        let default_power = find_set(&sets, ZoneFamily::Power, None);
        assert_eq!(
            default_power.zones[0].target,
            TargetRange {
                min: 50.0,
                max: 75.0
            }
        );

        let hr = find_set(&sets, ZoneFamily::HeartRate, Some(Sport::Run));
        assert_eq!(hr.primary_intensity, IntensityMetric::PercentOfThresholdHr);
        assert_eq!(hr.zones[0].id, "2");
        assert_eq!(
            hr.zones[0].target,
            TargetRange {
                min: 80.0,
                max: 90.0
            }
        );

        let pace = find_set(&sets, ZoneFamily::Pace, Some(Sport::Run));
        assert_eq!(
            pace.primary_intensity,
            IntensityMetric::PercentOfThresholdPace
        );
        // minimumAsDouble/maximumAsDouble win over minimum/maximum.
        assert_eq!(
            pace.zones[0].target,
            TargetRange {
                min: 62.5,
                max: 80.0
            }
        );
        // Numeric minimum/maximum fallback; bounds stay in ascending speed order.
        assert_eq!(
            pace.zones[1].target,
            TargetRange {
                min: 80.0,
                max: 100.0
            }
        );
        assert!(find_set(&sets, ZoneFamily::Pace, None).zones.is_empty());
    }

    #[test]
    fn athlete_zones_skip_invalid_groups_and_bands() {
        let settings = serde_json::json!({
            "powerZones": [
                {"workoutTypeId": 2, "threshold": 0, "zones": [
                    {"label": "Zone 1", "minimum": 0, "maximum": 100}
                ]},
                {"workoutTypeId": 1, "threshold": 250, "zones": [
                    {"label": "Zone 1", "minimum": 0, "maximum": 100},
                    {"label": "Zone 2", "minimum": 200, "maximum": 100},
                    {"label": "Zone 3", "minimum": -5, "maximum": 100},
                    {"label": "Zone 4", "minimum": 100},
                    {"label": "", "minimum": 100, "maximum": 120},
                    {"minimum": 100, "maximum": 120},
                    {"label": "Zone", "minimum": 100, "maximum": 120}
                ]},
                {"workoutTypeId": 3, "threshold": 250},
                {"workoutTypeId": 8, "threshold": 250, "zones": [
                    {"label": "Zone 1", "minimum": 100, "maximum": 50}
                ]}
            ],
            "heartrateZones": [
                {"workoutTypeId": 0, "threshold": 150, "zones": [
                    {"label": "Zone 2, easy", "minimum": 120, "maximum": 135},
                    {"label": "Zone 2-3", "minimum": 120, "maximum": 135}
                ]}
            ],
            "speedZones": [
                {"workoutTypeId": 3, "threshold": 4, "zones": [
                    {"label": "Zone 1", "minimum": 0, "maximum": 2},
                    {"label": "Zone 2", "minimum": 3, "maximum": 2},
                    {"label": "Zone 3", "minimum": 2, "maximum": f64::INFINITY},
                    {"label": "Zone 5", "minimum": f64::NAN, "maximum": 3},
                    {"label": "Zone 4", "minimum": 2.5, "maximum": 3.2}
                ]}
            ]
        });
        let sets = parse_athlete_zones(&settings);
        let swim = find_set(&sets, ZoneFamily::Power, Some(Sport::Swim));
        assert_eq!(swim.zones.len(), 1);
        assert_eq!(swim.zones[0].id, "1");
        // A valid group whose bands all fail is kept as an empty set.
        assert!(
            find_set(&sets, ZoneFamily::Power, Some(Sport::Mtb))
                .zones
                .is_empty()
        );
        assert_eq!(
            sets.iter()
                .filter(|s| s.family == ZoneFamily::Power)
                .count(),
            2
        );
        let hr = find_set(&sets, ZoneFamily::HeartRate, None);
        assert_eq!(hr.zones.len(), 1);
        assert_eq!(hr.zones[0].id, "2");
        assert_eq!(
            hr.zones[0].target,
            TargetRange {
                min: 80.0,
                max: 90.0
            }
        );
        let pace = find_set(&sets, ZoneFamily::Pace, Some(Sport::Run));
        let ids: Vec<_> = pace.zones.iter().map(|z| z.id.as_str()).collect();
        assert_eq!(ids, ["1", "4"]);
        assert_eq!(
            pace.zones[0].target,
            TargetRange {
                min: 0.0,
                max: 50.0
            }
        );
        assert!(parse_athlete_zones(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn trainingpeaks_types_are_reachable_through_origin_rule() {
        let origin = TpOrigin::Production;
        assert_eq!(
            origin.cookie_rule(),
            crate::trainingpeaks::CookieRule::TrainingPeaks
        );
    }
}
