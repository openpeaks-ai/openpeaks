//! Opt-in anonymous usage counts.
//!
//! Nothing here identifies a person or device: the wire body carries only a
//! UTC day, the app and OS major versions and counts of a closed event set.
//! Consent is a JSON state file; its presence and parseability mean enabled.
//! Missing, unreadable or corrupt state means off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::CoreError;

/// Wire schema version.
pub const SCHEMA_VERSION: u8 = 1;
/// Highest count stored or sent per event and UTC day.
pub const MAX_COUNT: u64 = 100_000;

const RETENTION_DAYS: i64 = 7;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The closed set of events the app may count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageEvent {
    AppOpened,
    CalendarViewed,
    WorkoutBuilt,
    WorkoutBuildFailed,
    DictationUsed,
    DictationFailed,
    WorkoutUploaded,
    WorkoutUploadFailed,
}

impl UsageEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppOpened => "app_opened",
            Self::CalendarViewed => "calendar_viewed",
            Self::WorkoutBuilt => "workout_built",
            Self::WorkoutBuildFailed => "workout_build_failed",
            Self::DictationUsed => "dictation_used",
            Self::DictationFailed => "dictation_failed",
            Self::WorkoutUploaded => "workout_uploaded",
            Self::WorkoutUploadFailed => "workout_upload_failed",
        }
    }

    /// The event for a stored key; unknown keys are dropped, never sent.
    fn from_key(key: &str) -> Option<Self> {
        [
            Self::AppOpened,
            Self::CalendarViewed,
            Self::WorkoutBuilt,
            Self::WorkoutBuildFailed,
            Self::DictationUsed,
            Self::DictationFailed,
            Self::WorkoutUploaded,
            Self::WorkoutUploadFailed,
        ]
        .into_iter()
        .find(|event| event.as_str() == key)
    }
}

/// One completed UTC day's counts, exactly the POST body shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DailyReport {
    pub schema: u8,
    pub day: NaiveDate,
    pub app_version: String,
    pub os_major: u32,
    pub counts: BTreeMap<UsageEvent, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TelemetryStatus {
    pub available: bool,
    pub enabled: bool,
}

/// On-disk shape. Keys load leniently so an unknown event is dropped rather
/// than disabling consent or reaching the wire.
#[derive(Deserialize)]
struct StateFile {
    days: BTreeMap<NaiveDate, BTreeMap<String, u64>>,
}

type Pending = BTreeMap<NaiveDate, BTreeMap<UsageEvent, u64>>;

#[derive(Serialize)]
struct StateFileRef<'a> {
    days: &'a Pending,
}

struct Inner {
    enabled: bool,
    /// Incremented on every consent change so an in-flight send never undoes
    /// a later opt-out or opt-out-and-back-in.
    generation: u64,
    pending: Pending,
}

pub struct Telemetry {
    endpoint: Option<Url>,
    client: Option<reqwest::Client>,
    state_path: PathBuf,
    app_version: String,
    os_major: u32,
    inner: Mutex<Inner>,
    flush_lock: tokio::sync::Mutex<()>,
}

impl Telemetry {
    /// Build telemetry for one install. `endpoint` is already validated by the
    /// caller; `None` makes the build unavailable.
    pub fn new(
        endpoint: Option<Url>,
        state_path: PathBuf,
        app_version: String,
        os_major: u32,
    ) -> Self {
        let (endpoint, client) = match endpoint {
            Some(url) => match reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .build()
            {
                Ok(client) => (Some(url), Some(client)),
                Err(_) => (None, None),
            },
            None => (None, None),
        };
        let available = endpoint.is_some();
        let (enabled, pending) = if available {
            match load_state(&state_path) {
                Some(days) => (true, days),
                None => (false, BTreeMap::new()),
            }
        } else {
            (false, BTreeMap::new())
        };
        Self {
            endpoint,
            client,
            state_path,
            app_version,
            os_major,
            inner: Mutex::new(Inner {
                enabled,
                generation: 0,
                pending,
            }),
            flush_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn status(&self) -> TelemetryStatus {
        let inner = self.lock();
        TelemetryStatus {
            available: self.endpoint.is_some(),
            enabled: self.endpoint.is_some() && inner.enabled,
        }
    }

    /// Enable by writing an empty state file, or disable by clearing memory
    /// first and then deleting the state file.
    pub fn set_enabled(&self, enabled: bool) -> Result<TelemetryStatus, CoreError> {
        let mut inner = self.lock();
        if self.endpoint.is_none() {
            return Ok(TelemetryStatus {
                available: false,
                enabled: false,
            });
        }
        if enabled {
            if !inner.enabled {
                let empty = BTreeMap::new();
                save_state(&self.state_path, &empty)?;
                inner.pending = empty;
                inner.enabled = true;
                inner.generation = inner.generation.wrapping_add(1);
            }
        } else {
            inner.enabled = false;
            inner.pending.clear();
            inner.generation = inner.generation.wrapping_add(1);
            match std::fs::remove_file(&self.state_path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    return Err(CoreError::Config(
                        "could not delete telemetry state".to_owned(),
                    ));
                }
            }
        }
        Ok(TelemetryStatus {
            available: true,
            enabled: inner.enabled,
        })
    }

    /// Count one event for `today`. A no-op when unavailable or off; disk
    /// failures never reach the caller.
    pub fn record(&self, event: UsageEvent, today: NaiveDate) {
        let mut inner = self.lock();
        if self.endpoint.is_none() || !inner.enabled {
            return;
        }
        let counts = inner.pending.entry(today).or_default();
        let count = counts.entry(event).or_insert(0);
        *count = count.saturating_add(1).min(MAX_COUNT);
        let _ = save_state(&self.state_path, &inner.pending);
    }

    /// Send completed days strictly before `today`. Prunes days older than the
    /// retention window, keeps days on transport/3xx/5xx and drops them on
    /// 2xx/4xx. Re-checks consent before every request.
    pub async fn flush(&self, today: NaiveDate) {
        let _flush_guard = self.flush_lock.lock().await;

        let days: Vec<NaiveDate> = {
            let mut inner = self.lock();
            if self.endpoint.is_none() || !inner.enabled {
                return;
            }
            let cutoff = today - chrono::Duration::days(RETENTION_DAYS);
            let before = inner.pending.len();
            inner.pending.retain(|day, _| *day >= cutoff);
            if inner.pending.len() != before {
                let _ = save_state(&self.state_path, &inner.pending);
            }
            inner
                .pending
                .keys()
                .copied()
                .filter(|day| *day < today)
                .collect()
        };

        let Some(endpoint) = self.endpoint.clone() else {
            return;
        };
        let Some(client) = self.client.as_ref() else {
            return;
        };

        for day in days {
            let (generation, counts) = {
                let inner = self.lock();
                if self.endpoint.is_none() || !inner.enabled {
                    return;
                }
                let counts: BTreeMap<UsageEvent, u64> = inner
                    .pending
                    .get(&day)
                    .map(|counts| {
                        counts
                            .iter()
                            .filter(|(_, count)| **count > 0)
                            .map(|(event, count)| (*event, (*count).min(MAX_COUNT)))
                            .collect()
                    })
                    .unwrap_or_default();
                if counts.is_empty() {
                    continue;
                }
                (inner.generation, counts)
            };

            let report = DailyReport {
                schema: SCHEMA_VERSION,
                day,
                app_version: self.app_version.clone(),
                os_major: self.os_major,
                counts,
            };
            let accepted = match client.post(endpoint.clone()).json(&report).send().await {
                Ok(response) => {
                    let status = response.status().as_u16();
                    if (200..300).contains(&status) || (400..500).contains(&status) {
                        true
                    } else {
                        // 3xx or 5xx: keep the day and stop this flush.
                        return;
                    }
                }
                // Transport error: keep the day and stop this flush.
                Err(_) => return,
            };
            if !accepted {
                return;
            }

            let mut inner = self.lock();
            if inner.generation != generation || !inner.enabled {
                // Consent changed while the request was in flight; leave the
                // new (possibly deleted or freshly enabled) state alone.
                return;
            }
            if inner.pending.remove(&day).is_some() {
                let _ = save_state(&self.state_path, &inner.pending);
            }
        }
    }
}

fn load_state(path: &Path) -> Option<Pending> {
    let bytes = std::fs::read(path).ok()?;
    let state: StateFile = serde_json::from_slice(&bytes).ok()?;
    let mut pending = Pending::new();
    for (day, counts) in state.days {
        let known: BTreeMap<UsageEvent, u64> = counts
            .into_iter()
            .filter_map(|(key, count)| UsageEvent::from_key(&key).map(|event| (event, count)))
            .filter(|(_, count)| *count > 0)
            .map(|(event, count)| (event, count.min(MAX_COUNT)))
            .collect();
        if !known.is_empty() {
            pending.insert(day, known);
        }
    }
    Some(pending)
}

fn save_state(path: &Path, pending: &Pending) -> Result<(), CoreError> {
    let bytes = serde_json::to_vec(&StateFileRef { days: pending })
        .map_err(|_| CoreError::Config("could not encode telemetry state".to_owned()))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|_| {
            CoreError::Config("could not prepare telemetry state directory".to_owned())
        })?;
    }
    let tmp = temp_path(path);
    std::fs::write(&tmp, &bytes)
        .map_err(|_| CoreError::Config("could not write telemetry state".to_owned()))?;
    std::fs::rename(&tmp, path)
        .map_err(|_| CoreError::Config("could not replace telemetry state".to_owned()))
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    match path.parent() {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::Mutex as AsyncMutex;

    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let id = NEXT.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "openpeaks-telemetry-test-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    struct CapturedRequest {
        headers: String,
        body: String,
    }

    async fn read_http_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.unwrap();
            if n == 0 {
                panic!("connection closed before request headers");
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_length {
            let n = stream.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let body =
            String::from_utf8_lossy(&buf[header_end..header_end + content_length]).into_owned();
        CapturedRequest { headers, body }
    }

    async fn spawn_server(statuses: Vec<u16>) -> (Url, Arc<AsyncMutex<Vec<CapturedRequest>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AsyncMutex::new(Vec::new()));
        let sink = requests.clone();
        tokio::spawn(async move {
            for status in statuses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = read_http_request(&mut stream).await;
                sink.lock().await.push(request);
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (
            Url::parse(&format!("http://{addr}/report")).unwrap(),
            requests,
        )
    }

    fn saved_days(path: &Path) -> Pending {
        load_state(path).expect("state file must parse")
    }

    fn make_telemetry(endpoint: Option<Url>, path: &Path) -> Telemetry {
        Telemetry::new(endpoint, path.to_path_buf(), "0.1.0".to_owned(), 27)
    }

    #[tokio::test]
    async fn default_is_off_and_unavailable_has_no_endpoint() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let (url, _) = spawn_server(vec![]).await;
        let telemetry = make_telemetry(Some(url), &path);
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: false
            }
        );
        assert!(!path.exists());

        let unavailable = make_telemetry(None, &path);
        assert_eq!(
            unavailable.status(),
            TelemetryStatus {
                available: false,
                enabled: false
            }
        );
        assert_eq!(
            unavailable.set_enabled(true).unwrap(),
            TelemetryStatus {
                available: false,
                enabled: false
            }
        );
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn corrupt_file_is_off() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        std::fs::write(&path, b"{not json").unwrap();
        let (url, requests) = spawn_server(vec![]).await;
        let telemetry = make_telemetry(Some(url), &path);
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: false
            }
        );
        telemetry.record(UsageEvent::AppOpened, day(2026, 12, 22));
        telemetry.flush(day(2026, 12, 23)).await;
        assert!(requests.lock().await.is_empty());

        let enabled = telemetry.set_enabled(true).unwrap();
        assert_eq!(
            enabled,
            TelemetryStatus {
                available: true,
                enabled: true
            }
        );
        assert!(saved_days(&path).is_empty());
    }

    #[tokio::test]
    async fn off_records_nothing_and_makes_no_request() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = Url::parse(&format!("http://{addr}/report")).unwrap();
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.record(UsageEvent::AppOpened, day(2026, 12, 22));
        telemetry.flush(day(2026, 12, 23)).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
        assert!(!path.exists());

        telemetry.set_enabled(true).unwrap();
        assert!(saved_days(&path).is_empty());
        telemetry.flush(day(2026, 12, 23)).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn opt_out_deletes_pending_counts() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let (url, _) = spawn_server(vec![]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::WorkoutBuilt, day(2026, 12, 22));
        assert!(saved_days(&path).contains_key(&day(2026, 12, 22)));

        let status = telemetry.set_enabled(false).unwrap();
        assert_eq!(
            status,
            TelemetryStatus {
                available: true,
                enabled: false
            }
        );
        assert!(!path.exists());

        telemetry.record(UsageEvent::WorkoutBuilt, day(2026, 12, 22));
        assert!(!path.exists());
        telemetry.set_enabled(true).unwrap();
        assert!(saved_days(&path).is_empty());
    }

    #[tokio::test]
    async fn today_is_not_sent_yesterday_is() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let (url, requests) = spawn_server(vec![204]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::AppOpened, today);
        telemetry.record(UsageEvent::WorkoutBuilt, yesterday);
        telemetry.flush(today).await;

        let requests_guard = requests.lock().await;
        assert_eq!(requests_guard.len(), 1);
        let body: serde_json::Value = serde_json::from_str(&requests_guard[0].body).unwrap();
        assert_eq!(body["day"], serde_json::json!("2026-12-22"));
        assert_eq!(body["counts"], serde_json::json!({"workout_built": 1}));
        drop(requests_guard);

        let remaining = saved_days(&path);
        assert!(remaining.contains_key(&today));
        assert!(!remaining.contains_key(&yesterday));
    }

    #[tokio::test]
    async fn exact_json_keys_on_the_wire() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let (url, requests) = spawn_server(vec![204]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::AppOpened, yesterday);
        telemetry.record(UsageEvent::AppOpened, yesterday);
        telemetry.record(UsageEvent::WorkoutBuilt, yesterday);
        telemetry.flush(today).await;

        let requests_guard = requests.lock().await;
        assert_eq!(requests_guard.len(), 1);
        let request = &requests_guard[0];
        let headers_lower = request.headers.to_ascii_lowercase();
        assert!(headers_lower.contains("content-type: application/json"));
        assert!(!headers_lower.contains("\r\nuser-agent:"));
        assert!(!headers_lower.contains("\r\ncookie:"));
        assert!(!headers_lower.contains("\r\ncookie2:"));

        let body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
        let object = body.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["app_version", "counts", "day", "os_major", "schema"]);
        assert_eq!(body["schema"], serde_json::json!(1));
        assert_eq!(body["day"], serde_json::json!("2026-12-22"));
        assert_eq!(body["app_version"], serde_json::json!("0.1.0"));
        assert_eq!(body["os_major"], serde_json::json!(27));
        assert_eq!(
            body["counts"],
            serde_json::json!({"app_opened": 2, "workout_built": 1})
        );
    }

    #[tokio::test]
    async fn server_error_keeps_day_and_stops_flush() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let (url, requests) = spawn_server(vec![500, 204]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::DictationUsed, yesterday);
        telemetry.flush(today).await;
        assert_eq!(requests.lock().await.len(), 1);
        assert!(saved_days(&path).contains_key(&yesterday));

        telemetry.flush(today).await;
        assert_eq!(requests.lock().await.len(), 2);
        assert!(!saved_days(&path).contains_key(&yesterday));
    }

    #[tokio::test]
    async fn client_error_drops_day() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let (url, requests) = spawn_server(vec![400]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::DictationFailed, yesterday);
        telemetry.flush(today).await;
        assert_eq!(requests.lock().await.len(), 1);
        assert!(saved_days(&path).is_empty());
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: true
            }
        );
    }

    #[tokio::test]
    async fn days_older_than_seven_are_dropped() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let old = day(2026, 12, 14);
        let recent = day(2026, 12, 22);
        let (url, requests) = spawn_server(vec![204]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::AppOpened, old);
        telemetry.record(UsageEvent::WorkoutUploaded, recent);
        telemetry.flush(today).await;

        let requests_guard = requests.lock().await;
        assert_eq!(requests_guard.len(), 1);
        let body: serde_json::Value = serde_json::from_str(&requests_guard[0].body).unwrap();
        assert_eq!(body["day"], serde_json::json!("2026-12-22"));
        drop(requests_guard);

        let remaining = saved_days(&path);
        assert!(!remaining.contains_key(&old));
        assert!(!remaining.contains_key(&recent));
    }

    #[tokio::test]
    async fn opt_out_during_in_flight_send_does_not_recreate_file() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = read_http_request(&mut stream).await;
            arrived_tx.send(()).unwrap();
            release_rx.await.unwrap();
            let response =
                "HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
        let endpoint = Url::parse(&format!("http://{addr}/report")).unwrap();
        let telemetry = Arc::new(make_telemetry(Some(endpoint), &path));
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::WorkoutBuilt, yesterday);
        assert!(path.exists());

        let flush_telemetry = telemetry.clone();
        let flush_task = tokio::spawn(async move { flush_telemetry.flush(today).await });
        arrived_rx.await.unwrap();
        telemetry.set_enabled(false).unwrap();
        assert!(!path.exists());
        release_tx.send(()).unwrap();
        flush_task.await.unwrap();

        assert!(!path.exists());
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: false
            }
        );
    }

    #[tokio::test]
    async fn opt_out_and_back_in_during_send_does_not_restore_day() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = read_http_request(&mut stream).await;
            arrived_tx.send(()).unwrap();
            release_rx.await.unwrap();
            let response =
                "HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
        let endpoint = Url::parse(&format!("http://{addr}/report")).unwrap();
        let telemetry = Arc::new(make_telemetry(Some(endpoint), &path));
        telemetry.set_enabled(true).unwrap();
        telemetry.record(UsageEvent::WorkoutBuilt, yesterday);

        let flush_telemetry = telemetry.clone();
        let flush_task = tokio::spawn(async move { flush_telemetry.flush(today).await });
        arrived_rx.await.unwrap();
        telemetry.set_enabled(false).unwrap();
        telemetry.set_enabled(true).unwrap();
        release_tx.send(()).unwrap();
        flush_task.await.unwrap();

        assert!(path.exists());
        assert!(saved_days(&path).is_empty());
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: true
            }
        );
    }

    #[tokio::test]
    async fn counts_saturate_on_record() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);
        let seeded = Pending::from([(
            yesterday,
            BTreeMap::from([(UsageEvent::AppOpened, MAX_COUNT)]),
        )]);
        save_state(&path, &seeded).unwrap();
        let (url, requests) = spawn_server(vec![204]).await;
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.record(UsageEvent::AppOpened, yesterday);
        telemetry.flush(today).await;
        let requests_guard = requests.lock().await;
        let body: serde_json::Value = serde_json::from_str(&requests_guard[0].body).unwrap();
        assert_eq!(body["counts"], serde_json::json!({"app_opened": MAX_COUNT}));
    }

    #[tokio::test]
    async fn unknown_stored_keys_never_reach_the_wire() {
        let dir = TempDir::new();
        let path = dir.path().join("telemetry.json");
        let today = day(2026, 12, 23);
        let yesterday = day(2026, 12, 22);

        // Only an unknown key: consent holds, nothing is sent.
        let (url, requests) = spawn_server(vec![]).await;
        std::fs::write(
            &path,
            format!(r#"{{"days":{{"{yesterday}":{{"personal_note":3}}}}}}"#),
        )
        .unwrap();
        let telemetry = make_telemetry(Some(url), &path);
        assert_eq!(
            telemetry.status(),
            TelemetryStatus {
                available: true,
                enabled: true
            }
        );
        telemetry.flush(today).await;
        assert!(requests.lock().await.is_empty());

        // Known and unknown: only the known event is sent.
        let (url, requests) = spawn_server(vec![204]).await;
        std::fs::write(
            &path,
            format!(
                r#"{{"days":{{"{yesterday}":{{"app_opened":2,"personal_note":3,"email_key":1}}}}}}"#
            ),
        )
        .unwrap();
        let telemetry = make_telemetry(Some(url), &path);
        telemetry.flush(today).await;
        let requests_guard = requests.lock().await;
        assert_eq!(requests_guard.len(), 1);
        let body: serde_json::Value = serde_json::from_str(&requests_guard[0].body).unwrap();
        assert_eq!(body["counts"], serde_json::json!({"app_opened": 2}));
        assert!(!requests_guard[0].body.contains("personal_note"));
        assert!(!requests_guard[0].body.contains("email"));
    }
}
