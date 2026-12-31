use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use openpeaks_core::secret::{InMemorySecretStore, SecretString};
use openpeaks_core::trainingpeaks::workout_data::{
    detaildata_cached, parse_workout_data, parse_workouts,
};
use openpeaks_core::trainingpeaks::{
    Discipline, TpOrigin, TrainingPeaksClient, parse_loopback_origin,
};

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
}

enum MockReply {
    Response { status: u16, body: String },
}

impl MockReply {
    fn json(status: u16, value: Value) -> Self {
        MockReply::Response {
            status,
            body: value.to_string(),
        }
    }

    fn status(status: u16) -> Self {
        Self::json(status, json!({"message": "error"}))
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
                    let MockReply::Response { status, body } = handler(&req, index);
                    let reason = match status {
                        200 => "OK",
                        401 => "Unauthorized",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        _ => "Status",
                    };
                    let head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(body.as_bytes()).await;
                    let _ = socket.shutdown().await;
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
    let first = head.lines().next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    Some(Recorded { method, path })
}

fn token_reply() -> MockReply {
    MockReply::json(
        200,
        json!({
            "success": true,
            "token": {
                "access_token": "tok",
                "token_type": "Bearer",
                "expires_in": 3600
            }
        }),
    )
}

fn make_client(server: &MockServer) -> TrainingPeaksClient {
    let store = Arc::new(InMemorySecretStore::new());
    let origin = TpOrigin::Mock(parse_loopback_origin(&server.origin).unwrap());
    let client = TrainingPeaksClient::new(origin, store, "tp-cookie".into()).unwrap();
    client
        .store_cookie(&SecretString::new("cookie-value"))
        .unwrap();
    client
}

const DETAILDATA_PATH: &str = "/fitness/v6/athletes/42/workouts/77/detaildata";

#[tokio::test]
async fn workout_detaildata_calls_path_and_caches_by_modified_stamp() {
    let server = MockServer::start(
        |req, index| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/users/v3/token") => token_reply(),
            ("GET", DETAILDATA_PATH) => {
                // Token exchange is request index 0, so the first detaildata call is 1.
                MockReply::json(200, json!({"workoutId": 77, "attempt": index}))
            }
            _ => MockReply::status(404),
        },
    )
    .await;
    let client = make_client(&server);

    let first = detaildata_cached(&client, 42, 77, Some("2026-01-05T10:00:00"))
        .await
        .unwrap();
    let second = client
        .workout_detaildata(42, 77, Some("2026-01-05T10:00:00"))
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(server.count("GET", DETAILDATA_PATH), 1);

    let third = detaildata_cached(&client, 42, 77, Some("2026-01-06T10:00:00"))
        .await
        .unwrap();
    assert_eq!(server.count("GET", DETAILDATA_PATH), 2);
    assert_ne!(first, third);

    let fourth = client.workout_detaildata(42, 77, None).await.unwrap();
    assert_eq!(server.count("GET", DETAILDATA_PATH), 3);
    assert_ne!(third, fourth);
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

#[test]
fn parse_workouts_maps_probed_fields_and_skips_incomplete_or_planned_rows() {
    let rows = json!([
        {
            "workoutId": 101,
            "workoutDay": "2026-01-05T00:00:00",
            "workoutTypeValueId": 8,
            "title": "  Threshold ride  ",
            "completed": true,
            "startTime": "2026-01-05T07:30:00",
            "totalTime": 1.5,
            "distance": 42000.0,
            "tssActual": 85.5,
            "normalizedPowerActual": 240.0,
            "powerAverage": 225.0,
            "powerMaximum": 640.0,
            "heartRateAverage": 148.0,
            "heartRateMaximum": 178.0,
            "cadenceAverage": 88.0,
            "cadenceMaximum": 110.0,
            "velocityAverage": 7.8,
            "velocityMaximum": 11.2,
            "elevationGain": 310.0,
            "elevationLoss": 300.0,
            "calories": 980.0,
            "if": 0.92,
            "energy": 750.0,
            "rpe": 7.0,
            "feeling": 3.0,
            "complianceDurationPercent": 100.0,
            "complianceTssPercent": 105.0,
            "lastModifiedDate": "2026-01-05T12:00:00"
        },
        {
            "workoutId": 102,
            "workoutDay": "2026-01-06T00:00:00",
            "workoutTypeValueId": 3,
            "title": "Run",
            "completed": null,
            "totalTime": 0.75,
            "distance": null,
            "tssActual": null,
            "elevationLoss": -12.0,
            "powerAverage": null
        },
        {
            "workoutId": 103,
            "workoutDay": "2026-01-07T00:00:00",
            "workoutTypeValueId": 2,
            "title": "Planned ride",
            "completed": false,
            "totalTime": 0.0,
            "distance": 0.0,
            "tssActual": null,
            "totalTimePlanned": 1.0,
            "distancePlanned": 30000.0,
            "tssPlanned": 70.0
        },
        {
            "workoutId": 104,
            "workoutDay": "2026-01-08T00:00:00",
            "workoutTypeValueId": 2,
            "completed": true
        },
        {
            "workoutId": 105,
            "workoutDay": "2026-01-12T00:00:00",
            "workoutTypeValueId": 2,
            "completed": true
        },
        {
            "workoutDay": "2026-01-09T00:00:00",
            "workoutTypeValueId": 2,
            "completed": true
        },
        {
            "workoutId": 106,
            "workoutTypeValueId": 2,
            "completed": true
        }
    ]);

    let records = parse_workouts(&rows, 42, "Ana", day(2026, 1, 5), day(2026, 1, 11)).unwrap();
    assert_eq!(records.len(), 3);

    let first = &records[0];
    assert_eq!(first.athlete_id, 42);
    assert_eq!(first.athlete, "Ana");
    assert_eq!(first.workout_id, 101);
    assert_eq!(first.day, day(2026, 1, 5));
    assert_eq!(first.title.as_deref(), Some("Threshold ride"));
    assert_eq!(first.discipline, Discipline::Bike);
    assert_eq!(first.start_time.as_deref(), Some("07:30"));
    assert_eq!(first.duration_seconds, Some(5400.0));
    assert_eq!(first.distance_m, Some(42000.0));
    assert_eq!(first.tss, Some(85.5));
    assert_eq!(first.normalized_power_w, Some(240.0));
    assert_eq!(first.average_power_w, Some(225.0));
    assert_eq!(first.maximum_power_w, Some(640.0));
    assert_eq!(first.average_heart_rate, Some(148.0));
    assert_eq!(first.maximum_heart_rate, Some(178.0));
    assert_eq!(first.average_cadence, Some(88.0));
    assert_eq!(first.maximum_cadence, Some(110.0));
    assert_eq!(first.average_speed_mps, Some(7.8));
    assert_eq!(first.maximum_speed_mps, Some(11.2));
    assert_eq!(first.elevation_gain_m, Some(310.0));
    assert_eq!(first.elevation_loss_m, Some(300.0));
    assert_eq!(first.calories, Some(980.0));
    assert_eq!(first.intensity_factor, Some(0.92));
    assert_eq!(first.work_kj, Some(750.0));
    assert_eq!(first.rpe, Some(7.0));
    assert_eq!(first.feeling, Some(3.0));
    assert_eq!(first.compliance_duration_pct, Some(100.0));
    assert_eq!(first.compliance_tss_pct, Some(105.0));
    assert_eq!(first.last_modified.as_deref(), Some("2026-01-05T12:00:00"));

    // Included because totalTime > 0 even though `completed` is null.
    let second = &records[1];
    assert_eq!(second.workout_id, 102);
    assert_eq!(second.discipline, Discipline::Run);
    assert_eq!(second.duration_seconds, Some(2700.0));
    assert_eq!(second.distance_m, None);
    assert_eq!(second.tss, None);
    assert_eq!(second.elevation_loss_m, None);
    assert_eq!(second.average_power_w, None);
    assert_eq!(second.start_time, None);
    assert_eq!(second.title.as_deref(), Some("Run"));

    // Included because `completed` is true, even with no activity fields.
    let third = &records[2];
    assert_eq!(third.workout_id, 104);
    assert_eq!(third.day, day(2026, 1, 8));
    assert_eq!(third.duration_seconds, None);
    assert_eq!(third.title, None);
}

#[test]
fn parse_workout_data_builds_peaks_zones_laps_and_samples() {
    let details = json!({
        "workoutId": 77,
        "timeInPowerZones": {
            "timeInZones": [
                {"label": "Zone 1", "minimum": 0, "maximum": 125, "seconds": 1200},
                {"label": "Zone 2", "minimum": 125, "maximum": null, "seconds": 300}
            ]
        },
        "timeInHeartRateZones": {
            "timeInZones": [
                {"label": "Zone 1", "minimum": 100, "maximum": 140, "seconds": 600}
            ]
        },
        "timeInSpeedZones": null
    });
    let detaildata = json!({
        "peakPowers": [
            {"begin": 0, "end": 5, "interval": 5, "value": 900.0},
            {"begin": 0, "end": 60, "interval": 60, "value": 0.0},
            {"begin": 0, "end": 120, "interval": 120, "value": 350.0}
        ],
        "peakHeartRates": [
            {"begin": 0, "end": 60, "interval": 60, "value": 178.0}
        ],
        "peakSpeeds": [
            {"begin": 0, "end": 10, "interval": 10, "value": 9.5}
        ],
        "peakCadences": [
            {"begin": 0, "end": 30, "interval": 30, "value": 105.0}
        ],
        "lapsStats": [
            {
                "name": "Lap 1",
                "begin": 0,
                "end": 600,
                "elapsedTime": 600,
                "distance": 4000.0,
                "averagePower": 250.0,
                "maximumPower": 520.0,
                "normalizedPowerActual": 260.0,
                "averageHeartRate": 145.0,
                "maximumHeartRate": 170.0,
                "averageCadence": 90.0,
                "averageSpeed": 6.67,
                "elevationGain": 25.0,
                "trainingStressScoreActual": 22.5,
                "vi": 1.04,
                "wattsPerKg": 3.3
            },
            {
                "name": "  ",
                "begin": 600,
                "end": 1200,
                "elapsedTime": null,
                "averagePower": -1.0,
                "maximumPower": null
            }
        ],
        "workoutSampleList": {
            "channelSet": [
                {"channelSet": "heartRate"},
                {"channelSet": "power"},
                {"channelSet": "positionLat"},
                {"channelSet": "positionLong"}
            ],
            "isEventBased": false,
            "samples": [
                {"evt": "", "ms": 0, "values": [140.0, 250.0, 40.123, -3.456]},
                {"evt": "", "ms": 5000, "values": [null, 260.0, null, null]},
                {"evt": "", "ms": 10000, "values": [145.0]},
                {"evt": "", "values": [150.0, 300.0, 0.0, 0.0]}
            ]
        }
    });

    let (peaks, zones, laps, samples) = parse_workout_data(
        Some(&details),
        Some(&detaildata),
        42,
        "Ana",
        77,
        day(2026, 1, 5),
        Discipline::Bike,
    );

    assert_eq!(peaks.len(), 5);
    let channels: Vec<&str> = peaks.iter().map(|p| p.channel.as_str()).collect();
    assert_eq!(
        channels,
        ["power", "power", "heart_rate", "speed", "cadence"]
    );
    assert_eq!(peaks[0].interval_seconds, 5.0);
    assert_eq!(peaks[0].value, 900.0);
    assert_eq!(peaks[1].interval_seconds, 120.0);
    assert_eq!(peaks[2].value, 178.0);
    assert_eq!(peaks[3].channel, "speed");
    assert_eq!(peaks[4].channel, "cadence");
    assert!(
        peaks
            .iter()
            .all(|p| p.workout_id == 77 && p.athlete == "Ana")
    );

    assert_eq!(zones.len(), 3);
    assert_eq!(zones[0].channel, "power");
    assert_eq!(zones[0].zone_index, 0);
    assert_eq!(zones[0].zone, "Zone 1");
    assert_eq!(zones[0].minimum, Some(0.0));
    assert_eq!(zones[0].maximum, Some(125.0));
    assert_eq!(zones[0].seconds, 1200.0);
    assert_eq!(zones[1].zone_index, 1);
    assert_eq!(zones[1].maximum, None);
    assert_eq!(zones[2].channel, "heart_rate");
    assert_eq!(zones[2].zone_index, 0);

    assert_eq!(laps.len(), 2);
    assert_eq!(laps[0].lap, 0);
    assert_eq!(laps[0].name.as_deref(), Some("Lap 1"));
    assert_eq!(laps[0].begin_s, Some(0.0));
    assert_eq!(laps[0].end_s, Some(600.0));
    assert_eq!(laps[0].elapsed_s, Some(600.0));
    assert_eq!(laps[0].distance_m, Some(4000.0));
    assert_eq!(laps[0].average_power_w, Some(250.0));
    assert_eq!(laps[0].maximum_power_w, Some(520.0));
    assert_eq!(laps[0].normalized_power_w, Some(260.0));
    assert_eq!(laps[0].average_heart_rate, Some(145.0));
    assert_eq!(laps[0].maximum_heart_rate, Some(170.0));
    assert_eq!(laps[0].average_cadence, Some(90.0));
    assert_eq!(laps[0].average_speed_mps, Some(6.67));
    assert_eq!(laps[0].elevation_gain_m, Some(25.0));
    assert_eq!(laps[0].tss, Some(22.5));
    assert_eq!(laps[0].variability_index, Some(1.04));
    assert_eq!(laps[0].watts_per_kg, Some(3.3));
    assert_eq!(laps[1].lap, 1);
    assert_eq!(laps[1].name, None);
    assert_eq!(laps[1].elapsed_s, None);
    assert_eq!(laps[1].average_power_w, None);
    assert_eq!(laps[1].maximum_power_w, None);

    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].time_s, 0.0);
    assert_eq!(samples[0].heart_rate_bpm, Some(140.0));
    assert_eq!(samples[0].power_w, Some(250.0));
    assert_eq!(samples[0].lat, Some(40.123));
    assert_eq!(samples[0].lon, Some(-3.456));
    assert_eq!(samples[0].cadence_rpm, None);
    assert_eq!(samples[1].time_s, 5.0);
    assert_eq!(samples[1].heart_rate_bpm, None);
    assert_eq!(samples[1].power_w, Some(260.0));
    assert_eq!(samples[1].lat, None);
    assert_eq!(samples[2].time_s, 10.0);
    assert_eq!(samples[2].heart_rate_bpm, Some(145.0));
    assert_eq!(samples[2].power_w, None);
}

#[test]
fn parse_workout_data_keeps_one_peak_per_channel_and_interval() {
    // TrainingPeaks can list an interval twice; keep the highest value.
    let detaildata = json!({
        "peakPowers": [
            {"interval": 5, "value": 800.0},
            {"interval": 5, "value": 950.0},
            {"interval": 5, "value": 900.0},
            {"interval": 60, "value": 400.0},
            {"interval": 60, "value": 420.0}
        ],
        "peakHeartRates": [
            {"interval": 5, "value": 170.0},
            {"interval": 5, "value": 175.0},
            {"interval": 60, "value": 160.0}
        ]
    });
    let (peaks, _, _, _) = parse_workout_data(
        None,
        Some(&detaildata),
        42,
        "Ana",
        77,
        day(2026, 1, 5),
        Discipline::Bike,
    );
    let rows: Vec<(&str, f64, f64)> = peaks
        .iter()
        .map(|peak| (peak.channel.as_str(), peak.interval_seconds, peak.value))
        .collect();
    assert_eq!(
        rows,
        [
            ("power", 5.0, 950.0),
            ("power", 60.0, 420.0),
            ("heart_rate", 5.0, 175.0),
            ("heart_rate", 60.0, 160.0),
        ]
    );

    // The mean-max label fallback deduplicates repeated labels the same way.
    let details = json!({
        "meanMaxPowers": {
            "meanMaxes": [
                {"label": "5s", "value": 700.0},
                {"label": "5s", "value": 900.0},
                {"label": "1m", "value": 450.0},
                {"label": "1m", "value": 400.0}
            ]
        }
    });
    let (peaks, _, _, _) = parse_workout_data(
        Some(&details),
        None,
        42,
        "Ana",
        78,
        day(2026, 1, 6),
        Discipline::Bike,
    );
    assert_eq!(peaks.len(), 2);
    assert_eq!((peaks[0].interval_seconds, peaks[0].value), (5.0, 900.0));
    assert_eq!((peaks[1].interval_seconds, peaks[1].value), (60.0, 450.0));
}

fn parse_samples(sample_list: Value) -> Vec<openpeaks_core::dataset::SampleRecord> {
    let detaildata = json!({ "workoutSampleList": sample_list });
    parse_workout_data(
        None,
        Some(&detaildata),
        42,
        "Ana",
        77,
        day(2026, 1, 5),
        Discipline::Bike,
    )
    .3
}

/// TrainingPeaks sends the channel list as plain strings.
#[test]
fn samples_read_channels_named_by_plain_strings() {
    let samples = parse_samples(json!({
        "channelSet": [
            "heartRate", "speed", "cadence", "power",
            "elevation", "distance", "positionLat", "positionLong"
        ],
        "isEventBased": false,
        "samples": [
            {"evt": "", "ms": 0, "values": [120.0, 7.5, 85.0, 180.0, 100.0, 0.0, 40.1, -3.4]},
            {"evt": "", "ms": 1000, "values": [121.0, 7.0, 0.0, 0.0, 101.0, 7.5, 40.2, -3.5]},
            {"evt": "", "ms": 2000, "values": [null, 7.1, 86.0, null, 102.0, 14.6, null, null]}
        ]
    }));

    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0].heart_rate_bpm, Some(120.0));
    assert_eq!(samples[0].speed_mps, Some(7.5));
    assert_eq!(samples[0].cadence_rpm, Some(85.0));
    assert_eq!(samples[0].power_w, Some(180.0));
    assert_eq!(samples[0].elevation_m, Some(100.0));
    assert_eq!(samples[0].distance_m, Some(0.0));
    assert_eq!(samples[0].lat, Some(40.1));
    assert_eq!(samples[0].lon, Some(-3.4));
    // Coasting is a real zero; a dropout stays empty and is never filled in.
    assert_eq!(samples[1].power_w, Some(0.0));
    assert_eq!(samples[1].cadence_rpm, Some(0.0));
    assert_eq!(samples[2].power_w, None);
    assert_eq!(samples[2].heart_rate_bpm, None);
    assert_eq!(samples[2].speed_mps, Some(7.1));
}

#[test]
fn samples_without_a_power_meter_keep_the_other_channels_aligned() {
    let samples = parse_samples(json!({
        "channelSet": ["heartRate", "verticalOscillation", "distance"],
        "isEventBased": false,
        "samples": [{"evt": "", "ms": 0, "values": [130.0, 8.5, 12.0]}]
    }));

    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].heart_rate_bpm, Some(130.0));
    assert_eq!(samples[0].distance_m, Some(12.0));
    assert_eq!(samples[0].power_w, None);
}

#[test]
fn parse_workout_data_falls_back_to_details_mean_max_labels() {
    let details = json!({
        "meanMaxPowers": {
            "meanMaxes": [
                {"label": "5s", "value": 900.0},
                {"label": "1m", "value": 500.0},
                {"label": "5m", "value": 350.0},
                {"label": "1h", "value": 200.0},
                {"label": "10m", "value": 0.0}
            ]
        },
        "meanMaxHeartRates": {
            "meanMaxes": [
                {"label": "1m", "value": 175.0},
                {"label": "5m", "value": 168.0}
            ]
        },
        "meanMaxSpeeds": {
            "meanMaxes": [
                {"label": "5s", "value": 10.2}
            ]
        },
        "meanMaxCadences": {
            "meanMaxes": [
                {"label": "1m", "value": 104.0}
            ]
        },
        "timeInPowerZones": {
            "timeInZones": [
                {"label": "Zone 1", "minimum": 0, "maximum": 125, "seconds": 600}
            ]
        }
    });

    let (peaks, zones, laps, samples) = parse_workout_data(
        Some(&details),
        None,
        42,
        "Ana",
        78,
        day(2026, 1, 6),
        Discipline::Bike,
    );

    let power: Vec<(f64, f64)> = peaks
        .iter()
        .filter(|peak| peak.channel == "power")
        .map(|peak| (peak.interval_seconds, peak.value))
        .collect();
    assert_eq!(
        power,
        [(5.0, 900.0), (60.0, 500.0), (300.0, 350.0), (3600.0, 200.0)]
    );
    let heart_rate: Vec<f64> = peaks
        .iter()
        .filter(|peak| peak.channel == "heart_rate")
        .map(|peak| peak.interval_seconds)
        .collect();
    assert_eq!(heart_rate, [60.0, 300.0]);
    assert_eq!(
        peaks
            .iter()
            .find(|peak| peak.channel == "speed")
            .map(|peak| (peak.interval_seconds, peak.value)),
        Some((5.0, 10.2))
    );
    assert_eq!(
        peaks
            .iter()
            .find(|peak| peak.channel == "cadence")
            .map(|peak| (peak.interval_seconds, peak.value)),
        Some((60.0, 104.0))
    );

    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].channel, "power");
    assert_eq!(zones[0].seconds, 600.0);
    assert!(laps.is_empty());
    assert!(samples.is_empty());
}
