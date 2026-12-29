use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, Utc};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use openpeaks_core::error::CoreError;
use openpeaks_core::secret::{InMemorySecretStore, SecretStore, SecretString};
use openpeaks_core::trainingpeaks::{
    Athlete, Discipline, TpOrigin, TrainingPeaksClient, create_body, parse_loopback_origin,
};
use openpeaks_core::workout::{
    Block, IntensityClass, IntensityMetric, LengthMetric, LengthUnit, PaceZoneDefaults, Sport,
    Step, TargetRange, WorkoutDraft, to_trainingpeaks_structure,
};

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

enum MockReply {
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    },
    Close,
}

impl MockReply {
    fn json(status: u16, value: Value) -> Self {
        MockReply::Response {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: value.to_string(),
        }
    }

    fn status(status: u16) -> Self {
        MockReply::json(status, json!({"message": "error"}))
    }
}

struct MockServer {
    origin: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl MockServer {
    async fn start<F>(handler: F) -> MockServer
    where
        F: Fn(&Recorded, usize) -> MockReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let recorded = recorded.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let Some(req) = read_request(&mut socket).await else {
                        return;
                    };
                    let index = {
                        let mut guard = recorded.lock().unwrap();
                        guard.push(req.clone());
                        guard.len() - 1
                    };
                    match handler(&req, index) {
                        MockReply::Response {
                            status,
                            headers,
                            body,
                        } => {
                            let reason = match status {
                                200 => "OK",
                                401 => "Unauthorized",
                                403 => "Forbidden",
                                404 => "Not Found",
                                429 => "Too Many Requests",
                                _ => "Status",
                            };
                            let mut head = format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                body.len()
                            );
                            for (key, value) in headers {
                                head.push_str(&format!("{key}: {value}\r\n"));
                            }
                            head.push_str("\r\n");
                            let _ = socket.write_all(head.as_bytes()).await;
                            let _ = socket.write_all(body.as_bytes()).await;
                            let _ = socket.shutdown().await;
                        }
                        MockReply::Close => {
                            drop(socket);
                        }
                    }
                });
            }
        });
        MockServer {
            origin: format!("http://127.0.0.1:{}", addr.port()),
            requests,
        }
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    fn count(&self, method: &str, path: &str) -> usize {
        self.requests()
            .iter()
            .filter(|req| req.method == method && req.path == path)
            .count()
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn read_request(socket: &mut TcpStream) -> Option<Recorded> {
    let mut buf = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        let n = socket.read(&mut temp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&temp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(key, _)| key == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        let n = socket.read(&mut temp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&temp[..n]);
    }
    let body_end = (body_start + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).to_string();
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn token_reply(token: &str, expires_in: i64) -> MockReply {
    MockReply::json(
        200,
        json!({
            "success": true,
            "token": {
                "access_token": token,
                "token_type": "Bearer",
                "expires_in": expires_in,
                "refresh_token": "refresh",
                "scope": "scope"
            }
        }),
    )
}

fn roster_reply() -> MockReply {
    MockReply::json(
        200,
        json!({
            "user": {
                "userId": 5,
                "personId": 6,
                "athletes": [
                    {"athleteId": 1, "firstName": "Ana", "lastName": "Silva", "coachedBy": 6},
                    {"athleteId": 2}
                ]
            }
        }),
    )
}

fn make_client(
    server: &MockServer,
    cookie: &str,
) -> (TrainingPeaksClient, Arc<InMemorySecretStore>) {
    let store = Arc::new(InMemorySecretStore::new());
    let origin = TpOrigin::Mock(parse_loopback_origin(&server.origin).unwrap());
    let client = TrainingPeaksClient::new(origin, store.clone(), "tp-cookie".into()).unwrap();
    client.store_cookie(&SecretString::new(cookie)).unwrap();
    (client, store)
}

fn ranged(min: f64, max: f64) -> Option<TargetRange> {
    Some(TargetRange { min, max })
}

fn step(
    name: &str,
    class: IntensityClass,
    unit: LengthUnit,
    value: u32,
    target: Option<TargetRange>,
) -> Step {
    Step {
        name: name.to_owned(),
        intensity_class: class,
        length_unit: unit,
        length_value: value,
        open_duration: false,
        target,
        cadence: None,
        estimated_duration: None,
        send_off_seconds: None,
        eco_zone: None,
        recovery_kind: None,
        is_default_recovery: false,
    }
}

fn duration_draft() -> WorkoutDraft {
    WorkoutDraft {
        title: "  Test Ride  ".to_owned(),
        sport: Some(Sport::Bike),
        description: None,
        primary_length: LengthMetric::Duration,
        primary_intensity: Some(IntensityMetric::PercentOfFtp),
        blocks: vec![Block::Step(step(
            "Warm",
            IntensityClass::WarmUp,
            LengthUnit::Second,
            1200,
            ranged(45.0, 65.0),
        ))],
    }
}

fn distance_draft() -> WorkoutDraft {
    WorkoutDraft {
        title: "Swim Set".to_owned(),
        sport: Some(Sport::Swim),
        description: Some("pull".to_owned()),
        primary_length: LengthMetric::Distance,
        primary_intensity: Some(IntensityMetric::PercentOfFtp),
        blocks: vec![
            Block::Step(step(
                "Warm",
                IntensityClass::WarmUp,
                LengthUnit::Meter,
                400,
                ranged(45.0, 65.0),
            )),
            Block::Repeat {
                repetitions: 3,
                steps: vec![
                    step(
                        "Work",
                        IntensityClass::Active,
                        LengthUnit::Meter,
                        100,
                        ranged(76.0, 90.0),
                    ),
                    step(
                        "Rest",
                        IntensityClass::Rest,
                        LengthUnit::Meter,
                        50,
                        ranged(45.0, 65.0),
                    ),
                ],
            },
        ],
    }
}

#[tokio::test]
async fn token_exchange_sends_only_cookie_and_reuses_bearer() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
        ("GET", "/users/v3/user") => roster_reply(),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");

    let roster = client.roster().await.unwrap();
    assert_eq!(
        roster,
        vec![
            Athlete {
                id: 1,
                display_name: "Ana Silva".into()
            },
            Athlete {
                id: 2,
                display_name: "Unknown athlete".into()
            }
        ]
    );
    let roster_again = client.roster().await.unwrap();
    assert_eq!(roster, roster_again);

    let requests = server.requests();
    let token_requests: Vec<&Recorded> = requests
        .iter()
        .filter(|req| req.path == "/users/v3/token")
        .collect();
    assert_eq!(token_requests.len(), 1);
    assert_eq!(
        token_requests[0].header("cookie"),
        Some("Production_tpAuth=cookie-value")
    );
    assert_eq!(token_requests[0].header("authorization"), None);
    assert_eq!(token_requests[0].header("accept"), Some("application/json"));

    let user_requests: Vec<&Recorded> = requests
        .iter()
        .filter(|req| req.path == "/users/v3/user")
        .collect();
    assert_eq!(user_requests.len(), 2);
    for req in user_requests {
        assert_eq!(req.header("authorization"), Some("Bearer tok-1"));
        assert_eq!(req.header("cookie"), None);
    }
}

#[tokio::test]
async fn bearer_is_refreshed_when_less_than_sixty_seconds_remain() {
    let token_count = Arc::new(AtomicUsize::new(0));
    let counter = token_count.clone();
    let server = MockServer::start(
        move |req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => {
                let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                token_reply(&format!("tok-{n}"), 30)
            }
            ("GET", "/users/v3/user") => roster_reply(),
            _ => MockReply::status(404),
        },
    )
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    client.roster().await.unwrap();
    client.roster().await.unwrap();

    let requests = server.requests();
    assert_eq!(server.count("GET", "/users/v3/token"), 2);
    let auths: Vec<Option<&str>> = requests
        .iter()
        .filter(|req| req.path == "/users/v3/user")
        .map(|req| req.header("authorization"))
        .collect();
    assert_eq!(auths, vec![Some("Bearer tok-1"), Some("Bearer tok-2")]);
}

#[tokio::test]
async fn one_401_re_exchanges_then_succeeds() {
    let token_count = Arc::new(AtomicUsize::new(0));
    let user_count = Arc::new(AtomicUsize::new(0));
    let token_counter = token_count.clone();
    let user_counter = user_count.clone();
    let server = MockServer::start(
        move |req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => {
                let n = token_counter.fetch_add(1, Ordering::SeqCst) + 1;
                token_reply(&format!("tok-{n}"), 3600)
            }
            ("GET", "/users/v3/user") => {
                let n = user_counter.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    MockReply::status(401)
                } else {
                    roster_reply()
                }
            }
            _ => MockReply::status(404),
        },
    )
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let roster = client.roster().await.unwrap();
    assert_eq!(roster.len(), 2);

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.path == "/users/v3/token")
            .count(),
        2
    );
    let users: Vec<&Recorded> = requests
        .iter()
        .filter(|r| r.path == "/users/v3/user")
        .collect();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].header("authorization"), Some("Bearer tok-1"));
    assert_eq!(users[1].header("authorization"), Some("Bearer tok-2"));
}

#[tokio::test]
async fn double_401_is_credential_expired() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => MockReply::status(401),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert!(matches!(
        client.roster().await,
        Err(CoreError::CredentialExpired)
    ));
    assert_eq!(server.count("GET", "/users/v3/token"), 2);
    assert_eq!(server.count("GET", "/users/v3/user"), 2);
}

#[tokio::test]
async fn token_exchange_success_false_expires_and_status_deletes_cookie() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => MockReply::json(200, json!({"success": false})),
        _ => MockReply::status(404),
    })
    .await;
    let (client, store) = make_client(&server, "cookie-value");
    assert_eq!(client.status().await.unwrap(), None);
    assert_eq!(store.get("tp-cookie").unwrap(), None);

    // The cookie is gone, so a later roster call is signed out without network.
    assert!(matches!(
        client.roster().await,
        Err(CoreError::TrainingPeaksSignedOut)
    ));
}

#[tokio::test]
async fn token_exchange_401_expires_and_status_deletes_cookie() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => MockReply::status(401),
        _ => MockReply::status(404),
    })
    .await;
    let (client, store) = make_client(&server, "cookie-value");
    assert_eq!(client.status().await.unwrap(), None);
    assert_eq!(store.get("tp-cookie").unwrap(), None);
}

#[tokio::test]
async fn status_returns_roster_when_stored_cookie_works() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => roster_reply(),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let roster = client.status().await.unwrap().unwrap();
    assert_eq!(roster.len(), 2);
}

#[tokio::test]
async fn forbidden_is_not_expiry() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => MockReply::status(403),
        _ => MockReply::status(404),
    })
    .await;
    let (client, store) = make_client(&server, "cookie-value");
    match client.roster().await {
        Err(CoreError::Request { endpoint, status }) => {
            assert_eq!(endpoint, "user");
            assert_eq!(status, 403);
        }
        other => panic!("unexpected {other:?}"),
    }
    match client.status().await {
        Err(CoreError::Request { status, .. }) => assert_eq!(status, 403),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        store.get("tp-cookie").unwrap().unwrap().expose(),
        "cookie-value"
    );
}

#[tokio::test]
async fn rate_limited_surfaces_retry_after() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => MockReply::Response {
            status: 429,
            headers: vec![("Retry-After".into(), "7".into())],
            body: "{}".into(),
        },
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert!(matches!(
        client.roster().await,
        Err(CoreError::RateLimited {
            retry_after_seconds: Some(7)
        })
    ));
    assert_eq!(server.count("GET", "/users/v3/user"), 1);
}

#[tokio::test]
async fn calendar_sessions_requests_the_range_and_types_the_rows() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/fitness/v7/athletes/1000/workouts/2026-01-05/2026-01-11") => MockReply::json(
            200,
            serde_json::from_str(include_str!(
                "fixtures/trainingpeaks-calendar-week-synthetic.json"
            ))
            .unwrap(),
        ),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let sessions = client
        .calendar_sessions(
            1000,
            NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
            NaiveDate::from_ymd_opt(2026, 1, 11).unwrap(),
            &[],
        )
        .await
        .unwrap();
    let ids: Vec<u64> = sessions.iter().map(|s| s.workout_id).collect();
    assert_eq!(ids, [5001, 5002, 5003, 5004, 5005, 5006, 5007, 5008]);
}

#[tokio::test]
async fn completed_session_eco_tolerates_withheld_details_only() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/fitness/v6/athletes/1000/workouts/5002/details") => {
            let details: Value = serde_json::from_str(include_str!(
                "fixtures/trainingpeaks-workout-details-synthetic.json"
            ))
            .unwrap();
            MockReply::json(200, details["5002"].clone())
        }
        ("GET", "/fitness/v6/athletes/1000/workouts/403/details") => MockReply::status(403),
        ("GET", "/fitness/v6/athletes/1000/workouts/429/details") => MockReply::status(429),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let eco = |id| client.completed_session_eco(1000, id, Discipline::Bike);
    assert!((eco(5002).await.unwrap().unwrap() - 99.0).abs() < 1e-9);
    assert_eq!(eco(403).await.unwrap(), None);
    assert_eq!(eco(404).await.unwrap(), None);
    assert!(matches!(eco(429).await, Err(CoreError::RateLimited { .. })));
}

#[tokio::test]
async fn rate_limited_without_retry_after_is_none() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => MockReply::status(429),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert!(matches!(
        client.roster().await,
        Err(CoreError::RateLimited {
            retry_after_seconds: None
        })
    ));
}

#[tokio::test]
async fn roster_and_settings_mapping() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => roster_reply(),
        ("GET", "/fitness/v1/athletes/42/settings") => MockReply::json(
            200,
            json!({
                "athleteId": 42,
                "timeZone": "Europe/Madrid",
                "firstName": "Ana",
                "powerZones": [{
                    "workoutTypeId": 2,
                    "threshold": 250,
                    "zones": [{"label": "Zone 2: Endurance", "minimum": 125, "maximum": 187.5}]
                }]
            }),
        ),
        ("GET", "/fitness/v1/athletes/43/settings") => {
            MockReply::json(200, json!({"athleteId": 43, "timeZone": "Mars/Olympus"}))
        }
        ("GET", "/fitness/v1/athletes/44/settings") => {
            MockReply::json(200, json!({"athleteId": 44}))
        }
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let roster = client.roster().await.unwrap();
    assert_eq!(roster[0].display_name, "Ana Silva");
    assert_eq!(roster[1].display_name, "Unknown athlete");

    let context = client.athlete_context(42).await.unwrap();
    let tz: chrono_tz::Tz = "Europe/Madrid".parse().unwrap();
    let expected_date = Utc::now().with_timezone(&tz).date_naive();
    assert_eq!(context.athlete_id, 42);
    assert_eq!(context.time_zone, "Europe/Madrid");
    assert_eq!(context.default_date, expected_date);
    assert_eq!(context.ftp_watts, Some(250.0));
    assert_eq!(context.zones.len(), 1);
    let set = &context.zones[0];
    assert_eq!(set.sport, Some(openpeaks_core::workout::Sport::Bike));
    assert_eq!(set.zones[0].id, "2");
    assert_eq!(set.zones[0].label, "Zone 2: Endurance");
    assert_eq!(set.zones[0].target.min, 50.0);
    assert_eq!(set.zones[0].target.max, 75.0);

    assert!(matches!(
        client.athlete_context(43).await,
        Err(CoreError::Schema { endpoint, .. }) if endpoint == "athlete-settings"
    ));
    assert!(matches!(
        client.athlete_context(44).await,
        Err(CoreError::Schema { endpoint, .. }) if endpoint == "athlete-settings"
    ));
}

#[tokio::test]
async fn athlete_context_parses_bike_then_default_power_threshold() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/fitness/v1/athletes/51/settings") => MockReply::json(
            200,
            json!({
                "timeZone": "Europe/Madrid",
                "powerZones": [
                    {"workoutTypeId": 0, "threshold": 200},
                    {"workoutTypeId": 2, "threshold": 250}
                ]
            }),
        ),
        ("GET", "/fitness/v1/athletes/52/settings") => MockReply::json(
            200,
            json!({
                "timeZone": "Europe/Madrid",
                "powerZones": [
                    {"workoutTypeId": 1, "threshold": 180},
                    {"workoutTypeId": 0, "threshold": 210}
                ]
            }),
        ),
        ("GET", "/fitness/v1/athletes/53/settings") => {
            MockReply::json(200, json!({"timeZone": "Europe/Madrid", "powerZones": []}))
        }
        ("GET", "/fitness/v1/athletes/54/settings") => MockReply::json(
            200,
            json!({
                "timeZone": "Europe/Madrid",
                "powerZones": [{"workoutTypeId": 2, "threshold": 0}]
            }),
        ),
        ("GET", "/fitness/v1/athletes/55/settings") => {
            MockReply::json(200, json!({"timeZone": "Europe/Madrid"}))
        }
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert_eq!(
        client.athlete_context(51).await.unwrap().ftp_watts,
        Some(250.0)
    );
    assert_eq!(
        client.athlete_context(52).await.unwrap().ftp_watts,
        Some(210.0)
    );
    assert_eq!(client.athlete_context(53).await.unwrap().ftp_watts, None);
    assert_eq!(client.athlete_context(54).await.unwrap().ftp_watts, None);
    assert_eq!(client.athlete_context(55).await.unwrap().ftp_watts, None);
}

#[test]
fn create_body_exact_shape_and_nulls() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let body = create_body(
        42,
        day,
        Some("07:30"),
        &draft,
        None,
        PaceZoneDefaults::default(),
    )
    .unwrap();
    let object = body.as_object().unwrap();
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "athleteId",
            "description",
            "distancePlanned",
            "ifPlanned",
            "isHidden",
            "startTimePlanned",
            "structure",
            "title",
            "totalTimePlanned",
            "tssPlanned",
            "workoutDay",
            "workoutId",
            "workoutTypeFamilyId",
            "workoutTypeValueId"
        ]
    );
    assert_eq!(body["athleteId"], json!(42));
    assert_eq!(body["workoutDay"], json!("2026-12-14"));
    assert_eq!(body["workoutId"], json!(0));
    assert_eq!(body["title"], json!("Test Ride"));
    assert_eq!(body["workoutTypeFamilyId"], json!(2));
    assert_eq!(body["workoutTypeValueId"], json!(2));
    assert_eq!(body["isHidden"], json!(false));
    assert_eq!(body["startTimePlanned"], json!("2026-12-14T07:30:00"));
    let total_time = body["totalTimePlanned"].as_f64().unwrap();
    assert!((total_time - 1200.0 / 3600.0).abs() < 1e-9);
    assert!(body["distancePlanned"].is_null());
    assert!(body["tssPlanned"].is_null());
    assert!(body["ifPlanned"].is_null());
    assert_eq!(body["description"], json!("Suggested by OpenPeaks"));
    let structure_raw = body["structure"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(structure_raw).unwrap();
    assert_eq!(
        parsed,
        to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap()
    );
    assert!(!body.to_string().contains("idempotency"));

    let no_start = create_body(42, day, None, &draft, None, PaceZoneDefaults::default()).unwrap();
    assert!(no_start["startTimePlanned"].is_null());
    for bad in ["7:30", "24:00", "12:60", "12:30:00", ""] {
        assert!(matches!(
            create_body(
                42,
                day,
                Some(bad),
                &draft,
                None,
                PaceZoneDefaults::default()
            ),
            Err(CoreError::Config(_))
        ));
    }

    let mut with_description = draft.clone();
    with_description.description = Some("easy spin".into());
    let body = create_body(
        42,
        day,
        None,
        &with_description,
        None,
        PaceZoneDefaults::default(),
    )
    .unwrap();
    assert_eq!(
        body["description"],
        json!("easy spin\n\nSuggested by OpenPeaks")
    );
}

#[test]
fn create_body_distance_uses_meters_and_no_hours() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = distance_draft();
    let body = create_body(9, day, None, &draft, None, PaceZoneDefaults::default()).unwrap();
    assert_eq!(body["distancePlanned"], json!(850));
    assert!(body["totalTimePlanned"].is_null());
    assert_eq!(body["workoutTypeFamilyId"], json!(1));
    assert_eq!(body["workoutTypeValueId"], json!(1));
    let parsed: Value = serde_json::from_str(body["structure"].as_str().unwrap()).unwrap();
    assert_eq!(
        parsed,
        to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap()
    );
}

#[test]
fn create_body_rejects_invalid_draft_before_mapping() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let mut draft = duration_draft();
    draft.title = "   ".into();
    match create_body(42, day, None, &draft, None, PaceZoneDefaults::default()) {
        Err(CoreError::Validation(issues)) => assert!(!issues.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
    let mut draft = duration_draft();
    draft.sport = None;
    assert!(matches!(
        create_body(42, day, None, &draft, None, PaceZoneDefaults::default()),
        Err(CoreError::Validation(_))
    ));
}

fn readback_body(draft: &WorkoutDraft, structure: Value, title: &str, start_time: &str) -> Value {
    let sport_value = draft.sport.unwrap().trainingpeaks_type().1;
    json!({
        "workoutId": 77,
        "athleteId": 42,
        "workoutDay": "2026-12-14T00:00:00",
        "title": title,
        "workoutTypeValueId": sport_value,
        "startTimePlanned": start_time,
        "structure": structure
    })
}

#[tokio::test]
async fn upload_verifies_readback_with_structure_as_string_and_object() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let expected_structure =
        to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
    let expected_string = serde_json::to_string(&expected_structure).unwrap();

    for as_string in [true, false] {
        let structure_for_server = if as_string {
            Value::String(expected_string.clone())
        } else {
            expected_structure.clone()
        };
        let server =
            MockServer::start(
                move |req, _| match (req.method.as_str(), req.path.as_str()) {
                    ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
                    ("POST", "/fitness/v6/athletes/42/workouts") => {
                        MockReply::json(200, json!({"workoutId": 77}))
                    }
                    ("GET", "/fitness/v6/athletes/42/workouts/77") => MockReply::json(
                        200,
                        readback_body(
                            &duration_draft(),
                            structure_for_server.clone(),
                            "Test Ride",
                            "2026-12-14T07:30:00",
                        ),
                    ),
                    _ => MockReply::status(404),
                },
            )
            .await;
        let (client, _) = make_client(&server, "cookie-value");
        let receipt = client
            .upload_workout(42, day, Some("07:30".into()), &draft)
            .await
            .unwrap();
        assert_eq!(receipt.workout_id, 77);
        assert_eq!(receipt.athlete_id, 42);
        assert_eq!(receipt.day, day);
        assert_eq!(receipt.start_time.as_deref(), Some("07:30"));
        assert_eq!(receipt.title, "Test Ride");
        assert_eq!(receipt.expanded_step_count, 1);

        let requests = server.requests();
        let posts: Vec<&Recorded> = requests.iter().filter(|req| req.method == "POST").collect();
        assert_eq!(posts.len(), 1);
        let create = posts[0].json();
        assert_eq!(
            create["structure"].as_str().unwrap(),
            expected_string,
            "structure must be a JSON string"
        );
        assert!(create["tssPlanned"].is_null());
        assert!(create["ifPlanned"].is_null());
        assert_eq!(create["description"], json!("Suggested by OpenPeaks"));
        assert!(create["distancePlanned"].is_null());
        assert_eq!(create["athleteId"], json!(42));
        assert_eq!(create["workoutDay"], json!("2026-12-14"));
        assert_eq!(create["title"], json!("Test Ride"));
        assert_eq!(create["startTimePlanned"], json!("2026-12-14T07:30:00"));
        assert_eq!(posts[0].header("authorization"), Some("Bearer tok-1"));

        let read = requests
            .iter()
            .find(|req| req.path == "/fitness/v6/athletes/42/workouts/77")
            .unwrap();
        assert_eq!(read.method, "GET");
        assert_eq!(read.header("authorization"), Some("Bearer tok-1"));
        assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
    }
}

#[tokio::test]
async fn upload_readback_mismatch_reports_id_and_differences() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let expected_structure =
        to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
    let server = MockServer::start(
        move |req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
            ("POST", "/fitness/v6/athletes/42/workouts") => {
                MockReply::json(200, json!({"workoutId": 77}))
            }
            ("GET", "/fitness/v6/athletes/42/workouts/77") => MockReply::json(
                200,
                readback_body(
                    &duration_draft(),
                    expected_structure.clone(),
                    "Different Title",
                    "2026-12-14T07:30:00",
                ),
            ),
            _ => MockReply::status(404),
        },
    )
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    match client
        .upload_workout(42, day, Some("07:30".into()), &draft)
        .await
    {
        Err(CoreError::ReadbackMismatch {
            workout_id,
            differences,
        }) => {
            assert_eq!(workout_id, 77);
            assert!(
                differences.iter().any(|d| d.contains("title")),
                "{differences:?}"
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
}

#[tokio::test]
async fn upload_post_connection_close_is_transport_error_with_one_post() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
        ("POST", "/fitness/v6/athletes/42/workouts") => MockReply::Close,
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    match client
        .upload_workout(42, day, Some("07:30".into()), &draft)
        .await
    {
        Err(CoreError::Transport { endpoint, .. }) => assert_eq!(endpoint, "create-workout"),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
    let requests = server.requests();
    assert!(
        requests
            .iter()
            .all(|req| !req.path.starts_with("/fitness/v6/athletes/42/workouts/"))
    );
}

#[tokio::test]
async fn upload_post_401_re_exchanges_once_then_is_credential_expired() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
        ("POST", "/fitness/v6/athletes/42/workouts") => MockReply::status(401),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert!(matches!(
        client
            .upload_workout(42, day, Some("07:30".into()), &draft)
            .await,
        Err(CoreError::CredentialExpired)
    ));
    // A 401 proves nothing was created: one re-exchange + resend, never more.
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 2);
    assert_eq!(server.count("GET", "/users/v3/token"), 2);
}

#[tokio::test]
async fn upload_readback_failure_keeps_created_workout_id() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
        ("POST", "/fitness/v6/athletes/42/workouts") => {
            MockReply::json(200, json!({"workoutId": 77}))
        }
        // Replication lag: the new workout is not readable yet.
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    match client
        .upload_workout(42, day, Some("07:30".into()), &draft)
        .await
    {
        Err(CoreError::CreatedUnverified { workout_id, reason }) => {
            assert_eq!(workout_id, Some(77));
            assert!(reason.contains("404"), "{reason}");
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
}

#[tokio::test]
async fn upload_created_without_id_is_created_unverified() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = duration_draft();
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
        ("POST", "/fitness/v6/athletes/42/workouts") => MockReply::json(200, json!({"ok": true})),
        _ => MockReply::status(404),
    })
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    assert!(matches!(
        client.upload_workout(42, day, None, &draft).await,
        Err(CoreError::CreatedUnverified {
            workout_id: None,
            ..
        })
    ));
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
}

#[tokio::test]
async fn upload_refuses_recovery_free_repeat_before_network() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let server = MockServer::start(|_, _| MockReply::status(404)).await;
    let (client, _) = make_client(&server, "cookie-value");
    match client
        .upload_workout(42, day, None, &captured_ftp_draft())
        .await
    {
        Err(CoreError::Validation(issues)) => assert!(
            issues
                .iter()
                .any(|i| i.message == "repeated work intervals require recovery between efforts")
        ),
        other => panic!("{other:?}"),
    }
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn upload_invalid_draft_refuses_before_network() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let server = MockServer::start(|_, _| MockReply::status(404)).await;
    let (client, _) = make_client(&server, "cookie-value");
    let mut draft = duration_draft();
    draft.blocks.clear();
    assert!(matches!(
        client.upload_workout(42, day, None, &draft).await,
        Err(CoreError::Validation(_))
    ));
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn sign_out_deletes_cookie_and_drops_bearer() {
    let server = MockServer::start(|req, _| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/users/v3/token") => token_reply("tok", 3600),
        ("GET", "/users/v3/user") => roster_reply(),
        _ => MockReply::status(404),
    })
    .await;
    let (client, store) = make_client(&server, "cookie-value");
    client.roster().await.unwrap();
    client.sign_out().await.unwrap();
    assert_eq!(store.get("tp-cookie").unwrap(), None);
    assert_eq!(client.status().await.unwrap(), None);
    assert_eq!(server.count("GET", "/users/v3/user"), 1);
}

fn watt_intervals_draft() -> WorkoutDraft {
    let mut draft = WorkoutDraft {
        title: "3 x 30 min 250-300 W".to_owned(),
        sport: Some(Sport::Bike),
        description: None,
        primary_length: LengthMetric::Duration,
        primary_intensity: Some(IntensityMetric::Watt),
        blocks: vec![Block::Repeat {
            repetitions: 3,
            steps: vec![step(
                "30 min a 250-300 W",
                IntensityClass::Active,
                LengthUnit::Second,
                1800,
                ranged(250.0, 300.0),
            )],
        }],
    };
    draft.apply_default_recovery();
    draft
}

#[tokio::test]
async fn upload_watt_workout_converts_once_and_verifies_original_watts() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = watt_intervals_draft();
    assert_eq!(draft.expand().unwrap().len(), 5);
    let stored: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let stored_for_post = stored.clone();
    let stored_for_get = stored.clone();
    let server = MockServer::start(
        move |req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
            ("GET", "/fitness/v1/athletes/42/settings") => MockReply::json(
                200,
                json!({
                    "athleteId": 42,
                    "timeZone": "Europe/Madrid",
                    "powerZones": [{"workoutTypeId": 2, "threshold": 250}]
                }),
            ),
            ("POST", "/fitness/v6/athletes/42/workouts") => {
                *stored_for_post.lock().unwrap() = Some(req.json());
                MockReply::json(200, json!({"workoutId": 77}))
            }
            ("GET", "/fitness/v6/athletes/42/workouts/77") => {
                let created = stored_for_get
                    .lock()
                    .unwrap()
                    .clone()
                    .expect("create POST body recorded");
                let structure: Value =
                    serde_json::from_str(created["structure"].as_str().unwrap()).unwrap();
                MockReply::json(
                    200,
                    readback_body(
                        &watt_intervals_draft(),
                        structure,
                        "3 x 30 min 250-300 W",
                        "2026-12-14T07:30:00",
                    ),
                )
            }
            _ => MockReply::status(404),
        },
    )
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    let receipt = client
        .upload_workout(42, day, Some("07:30".into()), &draft)
        .await
        .expect("watt upload succeeds with Bike Power threshold");
    assert_eq!(receipt.workout_id, 77);
    assert_eq!(receipt.expanded_step_count, 5);

    // One settings fetch, one create POST, one readback GET.
    assert_eq!(server.count("GET", "/fitness/v1/athletes/42/settings"), 1);
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);

    let create = stored.lock().unwrap().clone().unwrap();
    let structure_text = create["structure"].as_str().unwrap();
    assert!(!structure_text.contains("\"watt\""), "{structure_text}");
    let structure: Value = serde_json::from_str(structure_text).unwrap();
    assert_eq!(structure["primaryIntensityMetric"], json!("percentOfFtp"));
    let blocks = structure["structure"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["type"], json!("repetition"));
    assert_eq!(blocks[0]["length"]["value"], json!(2));
    let repeat_steps = blocks[0]["steps"].as_array().unwrap();
    assert_eq!(repeat_steps.len(), 2);
    assert_eq!(repeat_steps[0]["intensityClass"], json!("active"));
    assert_eq!(
        repeat_steps[0]["targets"][0],
        json!({"minValue": 100, "maxValue": 120})
    );
    assert_eq!(repeat_steps[1]["intensityClass"], json!("rest"));
    assert_eq!(
        repeat_steps[1]["targets"],
        json!([{"minValue": 40, "maxValue": 50}])
    );
    assert_eq!(blocks[1]["type"], json!("step"));
    assert_eq!(
        blocks[1]["steps"][0]["targets"][0],
        json!({"minValue": 100, "maxValue": 120})
    );
    assert_eq!(structure["polyline"].as_array().unwrap().len(), 20);

    // The draft still displays absolute watts.
    let Block::Step(final_work) = &draft.blocks[1] else {
        panic!("expected final work step");
    };
    assert_eq!(final_work.target, ranged(250.0, 300.0));
    assert_eq!(draft.primary_intensity, Some(IntensityMetric::Watt));
}

#[tokio::test]
async fn upload_watt_workout_fails_before_post_without_bike_power_threshold() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let draft = watt_intervals_draft();
    for settings in [
        json!({"athleteId": 42, "timeZone": "Europe/Madrid"}),
        json!({
            "athleteId": 42,
            "timeZone": "Europe/Madrid",
            "powerZones": [{"workoutTypeId": 2, "threshold": 0}]
        }),
    ] {
        let server =
            MockServer::start(
                move |req, _| match (req.method.as_str(), req.path.as_str()) {
                    ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
                    ("GET", "/fitness/v1/athletes/42/settings") => {
                        MockReply::json(200, settings.clone())
                    }
                    _ => MockReply::status(404),
                },
            )
            .await;
        let (client, _) = make_client(&server, "cookie-value");
        match client.upload_workout(42, day, None, &draft).await {
            Err(CoreError::Validation(issues)) => {
                assert_eq!(issues.len(), 1, "{issues:?}");
                assert_eq!(issues[0].path, "primary_intensity");
                assert_eq!(
                    issues[0].message,
                    "set the athlete's Bike Power threshold in TrainingPeaks to upload absolute-watt targets"
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 0);
        assert_eq!(server.count("GET", "/fitness/v1/athletes/42/settings"), 1);
    }
}

#[tokio::test]
async fn upload_watt_workout_rejects_non_bike_sport_before_any_request() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let server = MockServer::start(|_, _| MockReply::status(404)).await;
    let (client, _) = make_client(&server, "cookie-value");
    let mut draft = watt_intervals_draft();
    draft.sport = Some(Sport::Run);
    match client.upload_workout(42, day, None, &draft).await {
        Err(CoreError::Validation(issues)) => {
            assert!(
                issues.iter().any(|issue| issue.path == "primary_intensity"
                    && issue.message == "absolute watts require bike or mtb sport"),
                "{issues:?}"
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(server.requests().is_empty());
}

// ---- Real TrainingPeaks Structured Workout Builder capture (redacted) ----

const CAPTURED_FTP_WORKOUT: &str = include_str!("fixtures/trainingpeaks-structured-workout.json");

/// The draft a coach would build for the captured builder workout:
/// 10 min warm-up 50–60% FTP, 2 × 20 min 90–99% FTP, 10 min cool-down 40–50% FTP.
fn captured_ftp_draft() -> WorkoutDraft {
    WorkoutDraft {
        title: "Threshold Intervals".to_owned(),
        sport: Some(Sport::Bike),
        description: None,
        primary_length: LengthMetric::Duration,
        primary_intensity: Some(IntensityMetric::PercentOfFtp),
        blocks: vec![
            Block::Step(step(
                "Warm up",
                IntensityClass::WarmUp,
                LengthUnit::Second,
                600,
                ranged(50.0, 60.0),
            )),
            Block::Repeat {
                repetitions: 2,
                steps: vec![step(
                    "Active",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    1200,
                    ranged(90.0, 99.0),
                )],
            },
            Block::Step(step(
                "Cool down",
                IntensityClass::CoolDown,
                LengthUnit::Second,
                600,
                ranged(40.0, 50.0),
            )),
        ],
    }
}

fn captured_structure() -> Value {
    let capture: Value = serde_json::from_str(CAPTURED_FTP_WORKOUT).unwrap();
    match capture.get("structure").unwrap() {
        Value::String(text) => serde_json::from_str(text).unwrap(),
        other => other.clone(),
    }
}

#[test]
fn mapper_matches_real_percent_ftp_capture() {
    let captured = captured_structure();
    let ours = to_trainingpeaks_structure(&captured_ftp_draft(), None, PaceZoneDefaults::default())
        .unwrap();

    for key in [
        "primaryLengthMetric",
        "primaryIntensityMetric",
        "primaryIntensityTargetOrRange",
    ] {
        assert_eq!(ours[key], captured[key], "{key}");
    }
    let top_keys = |v: &Value| {
        let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(top_keys(&ours), top_keys(&captured));

    let ours_blocks = ours["structure"].as_array().unwrap();
    let captured_blocks = captured["structure"].as_array().unwrap();
    assert_eq!(ours_blocks.len(), captured_blocks.len());
    for (mine, theirs) in ours_blocks.iter().zip(captured_blocks) {
        for key in ["type", "length", "begin", "end"] {
            assert_eq!(mine[key], theirs[key], "block {key}");
        }
        let (mine_steps, their_steps) = (
            mine["steps"].as_array().unwrap(),
            theirs["steps"].as_array().unwrap(),
        );
        assert_eq!(mine_steps.len(), their_steps.len());
        for (a, b) in mine_steps.iter().zip(their_steps) {
            for key in ["length", "targets", "intensityClass", "openDuration"] {
                assert_eq!(a[key], b[key], "step {key}");
            }
        }
    }
    // The semantic readback comparison accepts the server's own encoding.
    assert!(
        openpeaks_core::workout::structure_differences(&captured_ftp_draft(), &captured, None)
            .is_empty()
    );

    // A draft that differs from what the server holds is reported.
    let mut other = captured_ftp_draft();
    if let Block::Repeat { steps, .. } = &mut other.blocks[1] {
        steps[0].target = ranged(90.0, 105.0);
    }
    assert!(!openpeaks_core::workout::structure_differences(&other, &captured, None).is_empty());
}

fn run_pace_draft(explicit_recovery: bool) -> WorkoutDraft {
    let recovery = |seconds: u32| {
        step(
            "Recovery",
            IntensityClass::Rest,
            LengthUnit::Second,
            seconds,
            explicit_recovery.then_some(TargetRange {
                min: 60.0,
                max: 70.0,
            }),
        )
    };
    let warm_cool = |name: &str, class: IntensityClass, seconds: u32| {
        step(
            name,
            class,
            LengthUnit::Second,
            seconds,
            explicit_recovery.then_some(TargetRange {
                min: 60.0,
                max: 70.0,
            }),
        )
    };
    WorkoutDraft {
        title: "Run strides".to_owned(),
        sport: Some(Sport::Run),
        description: None,
        primary_length: LengthMetric::Duration,
        primary_intensity: Some(IntensityMetric::PercentOfThresholdPace),
        blocks: vec![
            Block::Step(warm_cool("Warm up", IntensityClass::WarmUp, 900)),
            Block::Repeat {
                repetitions: 3,
                steps: vec![
                    step(
                        "All out",
                        IntensityClass::Active,
                        LengthUnit::Second,
                        15,
                        ranged(102.25, 120.0),
                    ),
                    recovery(180),
                ],
            },
            Block::Step(recovery(300)),
            Block::Step(warm_cool("Cool down", IntensityClass::CoolDown, 600)),
        ],
    }
}

/// Uploads `draft` against a mock whose settings route answers `settings` (404 when
/// `None`). Returns the created structure and the settings GET count.
async fn upload_pace_draft(draft: &WorkoutDraft, settings: Option<Value>) -> (Value, usize) {
    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let stored: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let stored_for_post = stored.clone();
    let stored_for_get = stored.clone();
    let readback_draft = draft.clone();
    let server = MockServer::start(
        move |req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => token_reply("tok-1", 3600),
            ("GET", "/fitness/v1/athletes/42/settings") => match &settings {
                Some(body) => MockReply::json(200, body.clone()),
                None => MockReply::status(404),
            },
            ("POST", "/fitness/v6/athletes/42/workouts") => {
                *stored_for_post.lock().unwrap() = Some(req.json());
                MockReply::json(200, json!({"workoutId": 77}))
            }
            ("GET", "/fitness/v6/athletes/42/workouts/77") => {
                let created = stored_for_get
                    .lock()
                    .unwrap()
                    .clone()
                    .expect("create POST body recorded");
                let structure: Value =
                    serde_json::from_str(created["structure"].as_str().unwrap()).unwrap();
                MockReply::json(
                    200,
                    readback_body(
                        &readback_draft,
                        structure,
                        "Run strides",
                        "2026-12-14T07:30:00",
                    ),
                )
            }
            _ => MockReply::status(404),
        },
    )
    .await;
    let (client, _) = make_client(&server, "cookie-value");
    client
        .upload_workout(42, day, Some("07:30".into()), draft)
        .await
        .expect("pace upload succeeds");
    assert_eq!(server.count("POST", "/fitness/v6/athletes/42/workouts"), 1);
    let create = stored.lock().unwrap().clone().unwrap();
    let structure: Value = serde_json::from_str(create["structure"].as_str().unwrap()).unwrap();
    (
        structure,
        server.count("GET", "/fitness/v1/athletes/42/settings"),
    )
}

#[tokio::test]
async fn upload_pace_zone_defaults_use_zone_one_to_mid_zone_two_fallbacks_and_skip_unused_fetch() {
    let draft = run_pace_draft(false);
    // Targetless warm-up and cool-down; repeated and standalone recovery.
    let edge_steps = |structure: &Value| -> [Value; 2] {
        let blocks = structure["structure"].as_array().unwrap();
        [blocks[0]["steps"][0].clone(), blocks[3]["steps"][0].clone()]
    };
    let recovery_steps = |structure: &Value| -> [Value; 2] {
        let blocks = structure["structure"].as_array().unwrap();
        [blocks[1]["steps"][1].clone(), blocks[2]["steps"][0].clone()]
    };

    // Athlete Run speed zones at threshold 4 m/s: Zone 1 0-50%, Zone 2 50-75%.
    let with_zones = json!({
        "timeZone": "Europe/Madrid",
        "speedZones": [{"workoutTypeId": 3, "threshold": 4, "zones": [
            {"label": "Zone 1", "minimum": 0, "maximum": 2},
            {"label": "Zone 2", "minimum": 2, "maximum": 3}
        ]}]
    });
    let (structure, settings_gets) = upload_pace_draft(&draft, Some(with_zones)).await;
    assert_eq!(settings_gets, 1);
    for step in edge_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 0, "maxValue": 62.5}]));
    }
    for step in recovery_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 0, "maxValue": 50}]));
    }
    // The all-out step keeps its explicit target.
    assert_eq!(
        structure["structure"][1]["steps"][0]["targets"],
        json!([{"minValue": 102.25, "maxValue": 120}])
    );

    // A default-group set with named zones: Zone 1 and 2 are the two slowest bands.
    let named_zones = json!({
        "timeZone": "Europe/Madrid",
        "speedZones": [{"workoutTypeId": 0, "threshold": 4, "zones": [
            {"label": "Recovery Run", "minimum": 2, "maximum": 2.5},
            {"label": "Endurance Run", "minimum": 2.5, "maximum": 3.5},
            {"label": "Steady State Run", "minimum": 3.5, "maximum": 4}
        ]}]
    });
    let (structure, settings_gets) = upload_pace_draft(&draft, Some(named_zones)).await;
    assert_eq!(settings_gets, 1);
    for step in edge_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 50, "maxValue": 75}]));
    }
    for step in recovery_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 50, "maxValue": 62.5}]));
    }

    // Settings without configured zones use the fixed fallbacks.
    let without_zones = json!({"timeZone": "Europe/Madrid", "speedZones": []});
    let (structure, settings_gets) = upload_pace_draft(&draft, Some(without_zones)).await;
    assert_eq!(settings_gets, 1);
    for step in edge_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 0, "maxValue": 83}]));
    }
    for step in recovery_steps(&structure) {
        assert_eq!(step["targets"], json!([{"minValue": 0, "maxValue": 78}]));
    }

    // All-explicit targets never fetch settings (the mock has no settings route).
    let (structure, settings_gets) = upload_pace_draft(&run_pace_draft(true), None).await;
    assert_eq!(settings_gets, 0);
    assert_eq!(
        structure["structure"][0]["steps"][0]["targets"],
        json!([{"minValue": 60, "maxValue": 70}])
    );
}
