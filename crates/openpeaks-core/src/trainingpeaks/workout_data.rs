//! Workout data fetching and parsing for dataset visuals.

use chrono::NaiveDate;
use serde_json::Value;

use super::{Discipline, TrainingPeaksClient, validate_start_time};
use crate::dataset::{LapRecord, PeakRecord, SampleRecord, WorkoutRecord, ZoneRecord};
use crate::error::CoreError;

/// Non-negative finite number from `row[key]`; negatives and NaN are `None`.
fn non_negative(row: &Value, key: &str) -> Option<f64> {
    row.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// Finite number from `row[key]`; NaN is `None`.
fn finite(row: &Value, key: &str) -> Option<f64> {
    row.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

/// Non-empty trimmed text from `row[key]`.
fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Mirrors `calendar::Discipline::from_type_id` (that file is not ours).
fn discipline_from_type_id(id: u64) -> Discipline {
    match id {
        1 => Discipline::Swim,
        2 | 8 => Discipline::Bike,
        3 => Discipline::Run,
        4 => Discipline::Brick,
        7 => Discipline::DayOff,
        9 | 29 => Discipline::Strength,
        _ => Discipline::Other,
    }
}

/// Parses a mean-max label such as `5s`, `1m`, `5m` or `1h` into seconds.
fn parse_interval_label(label: &str) -> Option<f64> {
    let label = label.trim().to_ascii_lowercase();
    let (number, factor) = if let Some(prefix) = label.strip_suffix("sec") {
        (prefix, 1.0)
    } else if let Some(prefix) = label.strip_suffix("min") {
        (prefix, 60.0)
    } else if let Some(prefix) = label.strip_suffix("hr") {
        (prefix, 3600.0)
    } else if let Some(prefix) = label.strip_suffix('s') {
        (prefix, 1.0)
    } else if let Some(prefix) = label.strip_suffix('m') {
        (prefix, 60.0)
    } else if let Some(prefix) = label.strip_suffix('h') {
        (prefix, 3600.0)
    } else {
        (label.as_str(), 1.0)
    };
    number
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value * factor)
}

/// Parses completed calendar rows into workout records for one athlete.
pub fn parse_workouts(
    rows: &Value,
    athlete_id: u64,
    athlete: &str,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<WorkoutRecord>, CoreError> {
    let rows = rows
        .as_array()
        .ok_or_else(|| CoreError::schema("workouts", "expected row array"))?;
    let mut records = Vec::new();
    for row in rows {
        let Some(workout_id) = row.get("workoutId").and_then(Value::as_u64) else {
            continue;
        };
        let Some(day) = row
            .get("workoutDay")
            .and_then(Value::as_str)
            .and_then(|value| value.get(..10))
            .and_then(|value| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if !(start..=end).contains(&day) {
            continue;
        }
        let positive = |key: &str| non_negative(row, key).is_some_and(|value| value > 0.0);
        let completed = row.get("completed").and_then(Value::as_bool) == Some(true)
            || ["totalTime", "distance", "tssActual"]
                .into_iter()
                .any(positive);
        if !completed {
            continue;
        }
        let type_id = row
            .get("workoutTypeValueId")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let start_time = row
            .get("startTime")
            .and_then(Value::as_str)
            .and_then(|value| value.get(11..16))
            .filter(|value| validate_start_time(value).is_ok())
            .map(str::to_owned);
        records.push(WorkoutRecord {
            athlete_id,
            athlete: athlete.to_owned(),
            workout_id,
            day,
            title: text(row, "title"),
            discipline: discipline_from_type_id(type_id),
            start_time,
            duration_seconds: non_negative(row, "totalTime").map(|hours| hours * 3600.0),
            distance_m: non_negative(row, "distance"),
            tss: non_negative(row, "tssActual"),
            normalized_power_w: non_negative(row, "normalizedPowerActual"),
            average_power_w: non_negative(row, "powerAverage"),
            maximum_power_w: non_negative(row, "powerMaximum"),
            average_heart_rate: non_negative(row, "heartRateAverage"),
            maximum_heart_rate: non_negative(row, "heartRateMaximum"),
            average_cadence: non_negative(row, "cadenceAverage"),
            maximum_cadence: non_negative(row, "cadenceMaximum"),
            average_speed_mps: non_negative(row, "velocityAverage"),
            maximum_speed_mps: non_negative(row, "velocityMaximum"),
            elevation_gain_m: non_negative(row, "elevationGain"),
            elevation_loss_m: non_negative(row, "elevationLoss"),
            calories: non_negative(row, "calories"),
            intensity_factor: non_negative(row, "if"),
            work_kj: non_negative(row, "energy"),
            rpe: non_negative(row, "rpe"),
            feeling: non_negative(row, "feeling"),
            compliance_duration_pct: non_negative(row, "complianceDurationPercent"),
            compliance_tss_pct: non_negative(row, "complianceTssPercent"),
            last_modified: row
                .get("lastModifiedDate")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        });
    }
    Ok(records)
}

/// Channel of one `workoutSampleList.channelSet` entry. TrainingPeaks sends
/// plain strings (`"power"`); some payloads wrap the name in an object
/// (`{"channelSet": "power"}`). Both map to the same column.
fn channel_name(entry: &Value) -> Option<&str> {
    entry
        .as_str()
        .or_else(|| entry.get("channelSet").and_then(Value::as_str))
}

/// Whether the recorded channels of one workout could be mapped to columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SampleChannelCoverage {
    /// Entries listed in `workoutSampleList.channelSet`.
    pub declared: usize,
    /// Entries this parser maps to a sample column.
    pub mapped: usize,
    /// The workout has a recorded trace with at least one sample.
    pub has_samples: bool,
    /// The trace lists a power or heart-rate channel other than the mapped ones.
    pub lists_unmapped_reading: bool,
}

const MAPPED_CHANNELS: [&str; 8] = [
    "heartRate",
    "speed",
    "cadence",
    "power",
    "elevation",
    "distance",
    "positionLat",
    "positionLong",
];

/// Sums up how a workout's `workoutSampleList` channels map to columns, so a
/// payload we cannot read is reported instead of looking like a missing channel.
pub fn sample_channel_coverage(detaildata: Option<&Value>) -> SampleChannelCoverage {
    let Some(list) = detaildata.and_then(|detaildata| detaildata.get("workoutSampleList")) else {
        return SampleChannelCoverage::default();
    };
    let entries = list
        .get("channelSet")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let names: Vec<&str> = entries.iter().filter_map(channel_name).collect();
    let mapped = names
        .iter()
        .filter(|name| MAPPED_CHANNELS.contains(name))
        .count();
    let has_samples = list
        .get("samples")
        .and_then(Value::as_array)
        .is_some_and(|samples| samples.iter().any(|sample| finite(sample, "ms").is_some()));
    SampleChannelCoverage {
        declared: entries.len(),
        mapped,
        has_samples,
        lists_unmapped_reading: names.iter().any(|name| {
            !MAPPED_CHANNELS.contains(name)
                && matches!(
                    name.to_ascii_lowercase().as_str(),
                    "power" | "power_w" | "watts" | "heartrate" | "heart_rate" | "hr"
                )
        }),
    }
}

/// Adds a peak, keeping one record per athlete, workout, channel and exact
/// interval (same f64 bits) with the highest value.
fn push_peak(peaks: &mut Vec<PeakRecord>, peak: PeakRecord) {
    if let Some(existing) = peaks.iter_mut().find(|p| {
        p.athlete_id == peak.athlete_id
            && p.workout_id == peak.workout_id
            && p.channel == peak.channel
            && p.interval_seconds.to_bits() == peak.interval_seconds.to_bits()
    }) {
        if peak.value > existing.value {
            existing.value = peak.value;
        }
    } else {
        peaks.push(peak);
    }
}

/// Parses `/details` and `/detaildata` of one workout into peak, zone, lap and sample records.
#[allow(clippy::too_many_arguments)]
pub fn parse_workout_data(
    details: Option<&Value>,
    detaildata: Option<&Value>,
    athlete_id: u64,
    athlete: &str,
    workout_id: u64,
    day: NaiveDate,
    discipline: Discipline,
) -> (
    Vec<PeakRecord>,
    Vec<ZoneRecord>,
    Vec<LapRecord>,
    Vec<SampleRecord>,
) {
    let mut peaks = Vec::new();
    if let Some(detaildata) = detaildata {
        for (key, channel) in [
            ("peakPowers", "power"),
            ("peakHeartRates", "heart_rate"),
            ("peakSpeeds", "speed"),
            ("peakCadences", "cadence"),
        ] {
            let Some(items) = detaildata.get(key).and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let interval = item
                    .get("interval")
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite() && *value > 0.0);
                let value = item
                    .get("value")
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite() && *value > 0.0);
                if let (Some(interval), Some(value)) = (interval, value) {
                    push_peak(
                        &mut peaks,
                        PeakRecord {
                            athlete_id,
                            athlete: athlete.to_owned(),
                            workout_id,
                            day,
                            discipline,
                            channel: channel.to_owned(),
                            interval_seconds: interval,
                            value,
                        },
                    );
                }
            }
        }
    } else if let Some(details) = details {
        for (key, channel) in [
            ("meanMaxPowers", "power"),
            ("meanMaxHeartRates", "heart_rate"),
            ("meanMaxSpeeds", "speed"),
            ("meanMaxCadences", "cadence"),
        ] {
            let Some(items) = details
                .get(key)
                .and_then(|value| value.get("meanMaxes"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for item in items {
                let interval = item
                    .get("label")
                    .and_then(Value::as_str)
                    .and_then(parse_interval_label);
                let value = item
                    .get("value")
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite() && *value > 0.0);
                if let (Some(interval), Some(value)) = (interval, value) {
                    push_peak(
                        &mut peaks,
                        PeakRecord {
                            athlete_id,
                            athlete: athlete.to_owned(),
                            workout_id,
                            day,
                            discipline,
                            channel: channel.to_owned(),
                            interval_seconds: interval,
                            value,
                        },
                    );
                }
            }
        }
    }

    let mut zones = Vec::new();
    if let Some(details) = details {
        for (key, channel) in [
            ("timeInPowerZones", "power"),
            ("timeInHeartRateZones", "heart_rate"),
            ("timeInSpeedZones", "speed"),
        ] {
            let Some(items) = details
                .get(key)
                .and_then(|value| value.get("timeInZones"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for (index, item) in items.iter().enumerate() {
                let Some(zone) = item.get("label").and_then(Value::as_str) else {
                    continue;
                };
                let Some(seconds) = non_negative(item, "seconds") else {
                    continue;
                };
                zones.push(ZoneRecord {
                    athlete_id,
                    athlete: athlete.to_owned(),
                    workout_id,
                    day,
                    discipline,
                    channel: channel.to_owned(),
                    zone_index: index as u64,
                    zone: zone.to_owned(),
                    minimum: non_negative(item, "minimum"),
                    maximum: non_negative(item, "maximum"),
                    seconds,
                });
            }
        }
    }

    let mut laps = Vec::new();
    if let Some(detaildata) = detaildata
        && let Some(items) = detaildata.get("lapsStats").and_then(Value::as_array)
    {
        for (index, item) in items.iter().enumerate() {
            laps.push(LapRecord {
                athlete_id,
                athlete: athlete.to_owned(),
                workout_id,
                day,
                discipline,
                lap: index as u64,
                name: text(item, "name"),
                begin_s: non_negative(item, "begin"),
                end_s: non_negative(item, "end"),
                elapsed_s: non_negative(item, "elapsedTime"),
                distance_m: non_negative(item, "distance"),
                average_power_w: non_negative(item, "averagePower"),
                maximum_power_w: non_negative(item, "maximumPower"),
                normalized_power_w: non_negative(item, "normalizedPowerActual"),
                average_heart_rate: non_negative(item, "averageHeartRate"),
                maximum_heart_rate: non_negative(item, "maximumHeartRate"),
                average_cadence: non_negative(item, "averageCadence"),
                average_speed_mps: non_negative(item, "averageSpeed"),
                elevation_gain_m: non_negative(item, "elevationGain"),
                tss: non_negative(item, "trainingStressScoreActual"),
                variability_index: non_negative(item, "vi"),
                watts_per_kg: non_negative(item, "wattsPerKg"),
            });
        }
    }

    let mut samples = Vec::new();
    if let Some(list) = detaildata.and_then(|detaildata| detaildata.get("workoutSampleList")) {
        let channel_names: Vec<&str> = list
            .get("channelSet")
            .and_then(Value::as_array)
            .map(|sets| sets.iter().filter_map(channel_name).collect())
            .unwrap_or_default();
        let channel_index = |name: &str| channel_names.iter().position(|channel| *channel == name);
        let heart_rate = channel_index("heartRate");
        let speed = channel_index("speed");
        let cadence = channel_index("cadence");
        let power = channel_index("power");
        let elevation = channel_index("elevation");
        let distance = channel_index("distance");
        let latitude = channel_index("positionLat");
        let longitude = channel_index("positionLong");
        if let Some(items) = list.get("samples").and_then(Value::as_array) {
            for item in items {
                let Some(ms) = finite(item, "ms") else {
                    continue;
                };
                let values = item.get("values").and_then(Value::as_array);
                let value_at = |index: Option<usize>| {
                    index
                        .and_then(|index| values.and_then(|values| values.get(index)))
                        .and_then(Value::as_f64)
                        .filter(|value| value.is_finite())
                };
                samples.push(SampleRecord {
                    athlete_id,
                    athlete: athlete.to_owned(),
                    workout_id,
                    day,
                    discipline,
                    time_s: ms / 1000.0,
                    distance_m: value_at(distance),
                    power_w: value_at(power),
                    heart_rate_bpm: value_at(heart_rate),
                    cadence_rpm: value_at(cadence),
                    speed_mps: value_at(speed),
                    elevation_m: value_at(elevation),
                    lat: value_at(latitude),
                    lon: value_at(longitude),
                });
            }
        }
    }

    (peaks, zones, laps, samples)
}

/// Fetches `/detaildata` (cached by workout modified date).
pub async fn detaildata_cached(
    tp: &TrainingPeaksClient,
    athlete_id: u64,
    workout_id: u64,
    modified: Option<&str>,
) -> Result<Value, CoreError> {
    tp.workout_detaildata(athlete_id, workout_id, modified)
        .await
}
