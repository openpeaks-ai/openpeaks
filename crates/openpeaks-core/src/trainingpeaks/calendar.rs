//! Typed TrainingPeaks calendar rows and their planned/completed load by
//! discipline.
//!
//! Days and start times are athlete-local wall-clock values and are never
//! converted through UTC. Time and distance are never added across
//! disciplines; only TSS and ECO are.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::validate_start_time;
use crate::error::CoreError;
use crate::workout::{
    AthleteZone, AthleteZoneSet, IntensityMetric, Sport, ZoneFamily, eco_from_zone_seconds,
    expand_server_structure, server_target_midpoint,
};

/// Declaration order is the order disciplines are listed in a summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Discipline {
    Swim,
    Bike,
    Run,
    Brick,
    Strength,
    Other,
    DayOff,
}

impl Discipline {
    fn from_type_id(id: u64) -> Self {
        match id {
            1 => Self::Swim,
            2 | 8 => Self::Bike,
            3 => Self::Run,
            4 => Self::Brick,
            7 => Self::DayOff,
            9 | 29 => Self::Strength,
            _ => Self::Other,
        }
    }

    /// The sport whose zones and ECO factor apply, for swim, bike and run.
    fn endurance_sport(self) -> Option<Sport> {
        match self {
            Self::Swim => Some(Sport::Swim),
            Self::Bike => Some(Sport::Bike),
            Self::Run => Some(Sport::Run),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMeasures {
    pub duration_seconds: Option<f64>,
    pub distance_meters: Option<f64>,
    pub tss: Option<f64>,
    /// Estimated from training-zone position.
    pub eco: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarSession {
    pub workout_id: u64,
    pub day: NaiveDate,
    pub title: Option<String>,
    pub discipline: Discipline,
    /// `HH:MM`, athlete-local.
    pub start_time: Option<String>,
    pub planned: Option<SessionMeasures>,
    pub completed: Option<SessionMeasures>,
}

/// One side (planned or completed) of one discipline. A sum is `None` when no
/// session on that side has the value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SideTotals {
    pub sessions: u32,
    pub duration_seconds: Option<f64>,
    pub distance_meters: Option<f64>,
    pub tss: Option<f64>,
    pub eco: Option<f64>,
    pub missing_tss: u32,
    pub missing_eco: u32,
}

impl SideTotals {
    fn add(&mut self, measures: &SessionMeasures) {
        self.sessions += 1;
        add(&mut self.duration_seconds, measures.duration_seconds);
        add(&mut self.distance_meters, measures.distance_meters);
        add(&mut self.tss, measures.tss);
        add(&mut self.eco, measures.eco);
        self.missing_tss += u32::from(measures.tss.is_none());
        self.missing_eco += u32::from(measures.eco.is_none());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisciplineTotals {
    pub discipline: Discipline,
    pub planned: SideTotals,
    pub completed: SideTotals,
}

/// Load across disciplines; it has no time or distance on purpose.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadTotals {
    pub sessions: u32,
    pub tss: Option<f64>,
    pub eco: Option<f64>,
    pub missing_tss: u32,
    pub missing_eco: u32,
}

impl LoadTotals {
    fn add(&mut self, side: &SideTotals) {
        self.sessions += side.sessions;
        add(&mut self.tss, side.tss);
        add(&mut self.eco, side.eco);
        self.missing_tss += side.missing_tss;
        self.missing_eco += side.missing_eco;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarSummary {
    pub disciplines: Vec<DisciplineTotals>,
    pub planned: LoadTotals,
    pub completed: LoadTotals,
}

fn add(total: &mut Option<f64>, value: Option<f64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or(0.0) + value);
    }
}

/// Planned against completed per discipline; days off are left out.
pub fn summarize(sessions: &[CalendarSession]) -> CalendarSummary {
    let mut disciplines: Vec<DisciplineTotals> = Vec::new();
    for session in sessions {
        if session.discipline == Discipline::DayOff {
            continue;
        }
        let index = match disciplines
            .binary_search_by_key(&session.discipline, |totals| totals.discipline)
        {
            Ok(index) => index,
            Err(index) => {
                disciplines.insert(
                    index,
                    DisciplineTotals {
                        discipline: session.discipline,
                        planned: SideTotals::default(),
                        completed: SideTotals::default(),
                    },
                );
                index
            }
        };
        let totals = &mut disciplines[index];
        if let Some(planned) = &session.planned {
            totals.planned.add(planned);
        }
        if let Some(completed) = &session.completed {
            totals.completed.add(completed);
        }
    }
    let mut planned = LoadTotals::default();
    let mut completed = LoadTotals::default();
    for totals in &disciplines {
        planned.add(&totals.planned);
        completed.add(&totals.completed);
    }
    CalendarSummary {
        disciplines,
        planned,
        completed,
    }
}

/// Parses the raw calendar rows of `start..=end`. A row without its identity or
/// day fails the whole call, so a changed API never silently drops a session.
pub(crate) fn parse_sessions(
    rows: &Value,
    start: NaiveDate,
    end: NaiveDate,
    zones: &[AthleteZoneSet],
) -> Result<Vec<CalendarSession>, CoreError> {
    let invalid =
        |field: &str| CoreError::schema("calendar", format!("{field} missing or invalid"));
    let rows = rows.as_array().ok_or_else(|| invalid("row array"))?;
    let mut sessions = Vec::with_capacity(rows.len());
    for row in rows {
        let workout_id = row
            .get("workoutId")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("workoutId"))?;
        let type_id = row
            .get("workoutTypeValueId")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("workoutTypeValueId"))?;
        let day = row
            .get("workoutDay")
            .and_then(Value::as_str)
            .and_then(|value| value.get(..10))
            .and_then(|value| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
            .filter(|day| (start..=end).contains(day))
            .ok_or_else(|| invalid("workoutDay"))?;

        let number = |key: &str| {
            row.get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
        };
        let measures = |time: &str, distance: &str, tss: &str| SessionMeasures {
            duration_seconds: number(time).map(|hours| hours * 3600.0),
            distance_meters: number(distance),
            tss: number(tss),
            eco: None,
        };
        let positive = |key: &str| number(key).is_some_and(|value| value > 0.0);

        let completed = (row.get("completed").and_then(Value::as_bool) == Some(true)
            || ["totalTime", "distance", "tssActual"]
                .into_iter()
                .any(positive))
        .then(|| measures("totalTime", "distance", "tssActual"));
        let structure = row.get("structure").filter(|value| !value.is_null());
        let discipline = Discipline::from_type_id(type_id);
        let planned = (["totalTimePlanned", "distancePlanned", "tssPlanned"]
            .into_iter()
            .any(positive)
            || structure.is_some()
            || completed.is_none())
        .then(|| {
            let mut planned = measures("totalTimePlanned", "distancePlanned", "tssPlanned");
            planned.eco = structure.and_then(|structure| {
                // Mountain bike rows prefer their own zones over the Bike ones.
                let sport = discipline.endurance_sport()?;
                let zone_sport = u32::try_from(type_id)
                    .ok()
                    .and_then(Sport::from_trainingpeaks_value)
                    .unwrap_or(sport);
                planned_eco(structure, sport, zone_sport, zones)
            });
            planned
        });

        let start_key = if completed.is_some() {
            "startTime"
        } else {
            "startTimePlanned"
        };
        let start_time = row
            .get(start_key)
            .and_then(Value::as_str)
            .and_then(|value| value.get(11..16))
            .filter(|value| validate_start_time(value).is_ok())
            .map(str::to_owned);
        let title = row
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_owned);
        let order = row.get("orderOnDay").and_then(Value::as_u64);

        sessions.push((
            order,
            CalendarSession {
                workout_id,
                day,
                title,
                discipline,
                start_time,
                planned,
                completed,
            },
        ));
    }
    sessions.sort_by(|(left_order, left), (right_order, right)| {
        // `false < true` puts a missing order or start time last.
        (
            left.day,
            left_order.is_none(),
            left_order,
            left.start_time.is_none(),
            &left.start_time,
            left.workout_id,
        )
            .cmp(&(
                right.day,
                right_order.is_none(),
                right_order,
                right.start_time.is_none(),
                &right.start_time,
                right.workout_id,
            ))
    });
    Ok(sessions.into_iter().map(|(_, session)| session).collect())
}

/// ECO of a planned v6 structure. Any step that cannot be placed in a zone
/// makes the whole session `None`; a partial total is never returned.
fn planned_eco(
    structure: &Value,
    sport: Sport,
    zone_sport: Sport,
    zone_sets: &[AthleteZoneSet],
) -> Option<f64> {
    let decoded;
    let structure = match structure {
        Value::String(text) => {
            decoded = serde_json::from_str::<Value>(text).ok()?;
            &decoded
        }
        other => other,
    };
    let (family, metric) = match structure.get("primaryIntensityMetric")?.as_str()? {
        "percentOfFtp" => (ZoneFamily::Power, IntensityMetric::PercentOfFtp),
        "percentOfThresholdHr" => (ZoneFamily::HeartRate, IntensityMetric::PercentOfThresholdHr),
        "percentOfThresholdPace" => (ZoneFamily::Pace, IntensityMetric::PercentOfThresholdPace),
        _ => return None,
    };
    let mut candidates = zone_sets
        .iter()
        .filter(|set| set.family == family && set.primary_intensity == metric);
    let set = candidates
        .clone()
        .find(|set| set.sport == Some(zone_sport))
        .or_else(|| candidates.find(|set| set.sport.is_none()))?;
    let mut zones: Vec<&AthleteZone> = set.zones.iter().collect();
    zones.sort_by(|a, b| a.target.min.total_cmp(&b.target.min));

    let mut seconds = vec![0.0; zones.len()];
    for step in expand_server_structure(structure).ok()? {
        let length = step.get("length")?;
        if length.get("unit")?.as_str()? != "second" {
            return None;
        }
        let duration = length.get("value")?.as_f64()?;
        let intensity = server_target_midpoint(&step)?;
        let index = zones
            .iter()
            .rposition(|zone| zone.target.min <= intensity)
            .unwrap_or(0);
        *seconds.get_mut(index)? += duration;
    }
    eco_from_zone_seconds(sport, &seconds)
}

/// ECO of a completed session from its workout details: bike by power, run and
/// swim by speed, heart rate when the preferred family recorded no time.
pub(crate) fn completed_eco(details: &Value, discipline: Discipline) -> Option<f64> {
    let sport = discipline.endurance_sport()?;
    let preferred = if sport == Sport::Bike {
        "timeInPowerZones"
    } else {
        "timeInSpeedZones"
    };
    let seconds = [preferred, "timeInHeartRateZones"]
        .into_iter()
        .find_map(|family| zone_seconds(details.get(family)?))?;
    eco_from_zone_seconds(sport, &seconds)
}

/// Seconds per zone, lowest first, or `None` when the family holds no time.
fn zone_seconds(family: &Value) -> Option<Vec<f64>> {
    let mut zones = family
        .get("timeInZones")?
        .as_array()?
        .iter()
        .map(|zone| {
            Some((
                zone.get("minimum")?.as_f64()?,
                zone.get("seconds")?
                    .as_f64()
                    .filter(|seconds| *seconds >= 0.0)?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    zones.sort_by(|a, b| a.0.total_cmp(&b.0));
    let seconds: Vec<f64> = zones.into_iter().map(|(_, seconds)| seconds).collect();
    seconds.iter().any(|s| *s > 0.0).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::workout::TargetRange;

    const WEEK: &str =
        include_str!("../../tests/fixtures/trainingpeaks-calendar-week-synthetic.json");
    const DETAILS: &str =
        include_str!("../../tests/fixtures/trainingpeaks-workout-details-synthetic.json");

    fn day(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    /// Seven power zones as percentages of FTP, as the dev mock serves them.
    fn power_zones(count: usize) -> Vec<AthleteZoneSet> {
        let bounds = [0.0, 50.0, 75.0, 90.0, 105.0, 120.0, 150.0, 200.0, 250.0];
        vec![AthleteZoneSet {
            sport: None,
            family: ZoneFamily::Power,
            primary_intensity: IntensityMetric::PercentOfFtp,
            zones: (0..count)
                .map(|i| AthleteZone {
                    id: (i + 1).to_string(),
                    label: format!("Zone {}", i + 1),
                    target: TargetRange {
                        min: bounds[i],
                        max: bounds[i + 1],
                    },
                })
                .collect(),
        }]
    }

    fn parse(rows: &Value) -> Result<Vec<CalendarSession>, CoreError> {
        parse_sessions(rows, day(5), day(11), &power_zones(7))
    }

    fn assert_near(actual: Option<f64>, expected: Option<f64>, what: &str) {
        match (actual, expected) {
            (Some(a), Some(e)) => assert!((a - e).abs() < 1e-6, "{what}: {a} != {e}"),
            (a, e) => assert_eq!(a, e, "{what}"),
        }
    }

    /// (sessions, seconds, meters, tss, eco, missing_tss, missing_eco)
    type Side = (
        u32,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        u32,
        u32,
    );

    fn assert_side(actual: &SideTotals, expected: Side, what: &str) {
        let (sessions, seconds, meters, tss, eco, missing_tss, missing_eco) = expected;
        assert_eq!(actual.sessions, sessions, "{what} sessions");
        assert_near(actual.duration_seconds, seconds, what);
        assert_near(actual.distance_meters, meters, what);
        assert_near(actual.tss, tss, what);
        assert_near(actual.eco, eco, what);
        assert_eq!(actual.missing_tss, missing_tss, "{what} missing tss");
        assert_eq!(actual.missing_eco, missing_eco, "{what} missing eco");
    }

    const NONE: Side = (0, None, None, None, None, 0, 0);

    #[test]
    fn synthetic_week_summarizes_by_discipline() {
        let mut sessions = parse(&serde_json::from_str(WEEK).unwrap()).unwrap();
        let details: Value = serde_json::from_str(DETAILS).unwrap();
        for session in &mut sessions {
            if let Some(completed) = &mut session.completed {
                completed.eco = details
                    .get(session.workout_id.to_string())
                    .and_then(|details| completed_eco(details, session.discipline));
            }
        }
        let summary = summarize(&sessions);
        use Discipline::*;
        let expected: [(Discipline, Side, Side); 6] = [
            (
                Swim,
                (1, Some(3600.0), Some(3000.0), Some(50.0), None, 0, 1),
                (1, Some(3240.0), Some(2800.0), Some(45.0), None, 0, 1),
            ),
            (
                Bike,
                (
                    2,
                    Some(14400.0),
                    Some(90000.0),
                    Some(225.3),
                    Some(90.0),
                    0,
                    1,
                ),
                (1, Some(3780.0), Some(32000.0), Some(78.0), Some(99.0), 0, 0),
            ),
            (
                Run,
                (1, Some(2700.0), None, Some(50.0), None, 0, 1),
                (1, Some(2700.0), Some(9000.0), Some(52.0), Some(80.0), 0, 0),
            ),
            (Brick, (1, Some(3600.0), None, Some(60.0), None, 0, 1), NONE),
            (Strength, NONE, (1, Some(2160.0), None, None, None, 1, 1)),
            (Other, NONE, (1, Some(3600.0), None, Some(30.0), None, 0, 1)),
        ];
        assert_eq!(summary.disciplines.len(), expected.len());
        for (totals, (discipline, planned, completed)) in summary.disciplines.iter().zip(expected) {
            assert_eq!(totals.discipline, discipline);
            assert_side(&totals.planned, planned, &format!("{discipline:?} planned"));
            assert_side(
                &totals.completed,
                completed,
                &format!("{discipline:?} completed"),
            );
        }
        for (load, sessions, tss, eco, missing_tss, missing_eco) in [
            (&summary.planned, 5, 385.3, 90.0, 0, 4),
            (&summary.completed, 5, 205.0, 179.0, 1, 3),
        ] {
            assert_eq!(load.sessions, sessions);
            assert_near(load.tss, Some(tss), "load tss");
            assert_near(load.eco, Some(eco), "load eco");
            assert_eq!(load.missing_tss, missing_tss);
            assert_eq!(load.missing_eco, missing_eco);
        }
    }

    #[test]
    fn rows_are_typed_and_ordered() {
        let sessions = parse(&json!([
            {"workoutId": 3, "workoutTypeValueId": 8, "workoutDay": "2026-01-06T00:00:00",
             "title": "  ", "startTimePlanned": "2026-01-06T23:30:00"},
            {"workoutId": 2, "workoutTypeValueId": 29, "workoutDay": "2026-01-06T00:00:00",
             "orderOnDay": 1, "totalTime": -1.0, "completed": true,
             "startTime": "2026-01-06T99:00:00"},
            {"workoutId": 1, "workoutTypeValueId": 7, "workoutDay": "2026-01-05"},
        ]))
        .unwrap();
        let ids: Vec<u64> = sessions.iter().map(|s| s.workout_id).collect();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(sessions[0].discipline, Discipline::DayOff);
        assert_eq!(sessions[1].discipline, Discipline::Strength);
        assert_eq!(sessions[1].planned, None);
        assert_eq!(sessions[1].start_time, None);
        assert_eq!(
            sessions[1].completed.as_ref().unwrap().duration_seconds,
            None
        );
        assert_eq!(sessions[2].discipline, Discipline::Bike);
        assert_eq!(sessions[2].title, None);
        assert_eq!(sessions[2].start_time.as_deref(), Some("23:30"));
        assert_eq!(sessions[2].completed, None);
    }

    #[test]
    fn empty_week_has_no_sessions_or_load() {
        let sessions = parse(&json!([])).unwrap();
        assert!(sessions.is_empty());
        let summary = summarize(&sessions);
        assert!(summary.disciplines.is_empty());
        assert_eq!(summary.planned, LoadTotals::default());
        assert_eq!(summary.completed, LoadTotals::default());
    }

    #[test]
    fn unusable_rows_fail_the_whole_call() {
        for rows in [
            json!({"workouts": []}),
            json!([{"workoutId": 1, "workoutTypeValueId": 1}]),
            json!([{"workoutId": "1", "workoutTypeValueId": 1, "workoutDay": "2026-01-05"}]),
            json!([{"workoutId": 1, "workoutTypeValueId": 1, "workoutDay": "2026-01-12"}]),
        ] {
            let err = parse(&rows).unwrap_err();
            assert!(
                matches!(&err, CoreError::Schema { endpoint, .. } if endpoint == "calendar"),
                "{rows}: {err:?}"
            );
        }
    }

    #[test]
    fn completed_eco_falls_back_to_heart_rate_and_needs_five_to_seven_zones() {
        let details = |seconds: &[u32]| {
            let zones: Vec<Value> = seconds
                .iter()
                .enumerate()
                .map(|(i, seconds)| json!({"minimum": i * 10, "seconds": seconds}))
                .collect();
            json!({
                "timeInSpeedZones": {"timeInZones": [{"minimum": 0, "seconds": 0}]},
                "timeInHeartRateZones": {"timeInZones": zones},
            })
        };
        let swim = |seconds: &[u32]| completed_eco(&details(seconds), Discipline::Swim);
        assert_near(swim(&[1800, 600, 0, 0, 0]), Some(37.5), "swim");
        assert_eq!(swim(&[1800, 600, 0]), None);
        assert_eq!(swim(&[1800, 600, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(swim(&[0, 0, 0, 0, 0]), None);
        assert_eq!(
            completed_eco(&details(&[600, 0, 0, 0, 0]), Discipline::Strength),
            None
        );
    }

    #[test]
    fn planned_eco_is_never_partial() {
        let step = |unit: &str, targets: Value| {
            json!({"type": "step", "length": {"unit": "repetition", "value": 1},
                   "steps": [{"length": {"unit": unit, "value": 600}, "targets": targets}]})
        };
        let good = step("second", json!([{"minValue": 40, "maxValue": 50}]));
        let eco = |second: &Value, zones: usize| {
            let structure = json!({
                "primaryIntensityMetric": "percentOfFtp",
                "structure": [good.clone(), second.clone()],
            });
            planned_eco(&structure, Sport::Bike, Sport::Bike, &power_zones(zones))
        };
        assert_near(eco(&good, 7), Some(10.0), "two easy steps");
        // A cadence target alone is not an intensity.
        let cadence = json!([{"minValue": 90, "unit": "roundOrStridePerMinute"}]);
        for bad in [
            step("second", json!([])),
            step("second", cadence),
            step("meter", json!([{"minValue": 40, "maxValue": 50}])),
        ] {
            assert_eq!(eco(&bad, 7), None, "{bad}");
        }
        assert_eq!(eco(&good, 3), None);
        assert_eq!(eco(&good, 8), None);
    }
}
