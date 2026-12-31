//! Deterministic training metrics over calendar sessions.
//!
//! The assistant chooses a query; every number comes from here. A bucket with no
//! usable value is `None`, never zero. Like the calendar summary, time and
//! distance are never added across disciplines.

use chrono::{Datelike, Days, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::trainingpeaks::{CalendarSession, Discipline};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    PlannedDuration,
    CompletedDuration,
    PlannedDistance,
    CompletedDistance,
    PlannedTss,
    CompletedTss,
    PlannedSessions,
    CompletedSessions,
    /// Completed ÷ planned duration of planned sessions that are already due, in percent.
    DurationCompliance,
    /// Estimated 42-day exponentially weighted completed TSS.
    Fitness,
    /// Estimated 7-day exponentially weighted completed TSS.
    Fatigue,
    /// The previous day's fitness minus fatigue.
    Form,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricUnit {
    Seconds,
    Meters,
    Tss,
    Sessions,
    Percent,
}

/// Both ends are inclusive once resolved against the athlete-local "today".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DateRange {
    Fixed {
        start: NaiveDate,
        end: NaiveDate,
    },
    /// The `days` days ending today.
    LastDays {
        days: u32,
    },
    /// The `days` days starting today.
    NextDays {
        days: u32,
    },
    /// The `weeks` Monday-based weeks ending with the current one.
    LastWeeks {
        weeks: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    Day,
    /// Monday-based.
    Week,
    Month,
    Total,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    None,
    Discipline,
    Athlete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricQuery {
    pub athlete_ids: Vec<u64>,
    pub metric: Metric,
    pub range: DateRange,
    pub bucket: Bucket,
    pub group_by: GroupBy,
    /// Empty means every discipline.
    #[serde(default)]
    pub disciplines: Vec<Discipline>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AthleteSessions {
    pub athlete_id: u64,
    pub display_name: String,
    pub sessions: Vec<CalendarSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricPoint {
    /// First day of the bucket, clipped to the range.
    pub start: NaiveDate,
    pub value: Option<f64>,
    /// Sessions that contributed a value.
    pub sessions: u32,
    /// Sessions that should have contributed but have no value.
    pub missing: u32,
    /// Planned sessions that were not done.
    #[serde(default)]
    pub missed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricSeries {
    pub key: String,
    pub label: String,
    pub points: Vec<MetricPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricResult {
    pub metric: Metric,
    pub unit: MetricUnit,
    pub bucket: Bucket,
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// The athlete-local date relative ranges were resolved against.
    #[serde(default)]
    pub today: Option<NaiveDate>,
    pub series: Vec<MetricSeries>,
    /// Caveats a coach must see, e.g. "OpenPeaks estimate from 180 days of history".
    pub notes: Vec<String>,
}

const MAX_RANGE_DAYS: i64 = 730;
const MAX_LAST_DAYS: u32 = 730;
const MAX_NEXT_DAYS: u32 = 730;
const MAX_LAST_WEEKS: u32 = 104;

fn gap_note(bucket: Bucket) -> &'static str {
    match bucket {
        Bucket::Day => "Days without data are shown as gaps (never zero).",
        Bucket::Week => "Weeks without data are shown as gaps (never zero).",
        Bucket::Month => "Months without data are shown as gaps (never zero).",
        Bucket::Total => "Periods without data are shown as gaps (never zero).",
    }
}
const COMPLIANCE_NOTE: &str =
    "Compliance is the completed share of planned duration for planned sessions up to today.";
const FITNESS_NOTE: &str = "Fitness and fatigue are OpenPeaks estimates: 42-day and 7-day exponentially weighted averages of daily completed TSS up to today, computed from the earliest fetched session; days without completed TSS count as 0, days before the earliest fetched session have no value, and days after today have no value.";
const FORM_NOTE: &str = "Form is the previous day's fitness minus fatigue.";

/// Resolves `range` against `today`; both ends are inclusive.
///
/// Invalid inputs (an out-of-bounds count, `start > end` or a span longer than
/// 730 days) are rejected by [`resolve_query`]; this infallible helper falls
/// back to `(today, today)` when the arithmetic cannot be represented.
pub fn resolve_range(range: DateRange, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    resolve_range_checked(range, today).unwrap_or((today, today))
}

fn resolve_range_checked(
    range: DateRange,
    today: NaiveDate,
) -> Result<(NaiveDate, NaiveDate), CoreError> {
    let (start, end) = match range {
        DateRange::Fixed { start, end } => {
            if start > end {
                return Err(CoreError::Config(format!(
                    "range start {start} is after range end {end}; pass start <= end"
                )));
            }
            (start, end)
        }
        DateRange::LastDays { days } => {
            if !(1..=MAX_LAST_DAYS).contains(&days) {
                return Err(CoreError::Config(format!(
                    "last_days must be between 1 and {MAX_LAST_DAYS}, got {days}"
                )));
            }
            let start = today
                .checked_sub_days(Days::new(u64::from(days - 1)))
                .ok_or_else(|| CoreError::Config("range start is out of range".into()))?;
            (start, today)
        }
        DateRange::NextDays { days } => {
            if !(1..=MAX_NEXT_DAYS).contains(&days) {
                return Err(CoreError::Config(format!(
                    "next_days must be between 1 and {MAX_NEXT_DAYS}, got {days}"
                )));
            }
            let end = today
                .checked_add_days(Days::new(u64::from(days - 1)))
                .ok_or_else(|| CoreError::Config("range end is out of range".into()))?;
            (today, end)
        }
        DateRange::LastWeeks { weeks } => {
            if !(1..=MAX_LAST_WEEKS).contains(&weeks) {
                return Err(CoreError::Config(format!(
                    "last_weeks must be between 1 and {MAX_LAST_WEEKS}, got {weeks}"
                )));
            }
            let monday = monday_of(today)?;
            let start = monday
                .checked_sub_days(Days::new(u64::from(weeks - 1) * 7))
                .ok_or_else(|| CoreError::Config("range start is out of range".into()))?;
            let end = monday
                .checked_add_days(Days::new(6))
                .ok_or_else(|| CoreError::Config("range end is out of range".into()))?;
            (start, end)
        }
    };
    let span = (end - start).num_days() + 1;
    if span > MAX_RANGE_DAYS {
        return Err(CoreError::Config(format!(
            "range spans {span} days; the maximum is {MAX_RANGE_DAYS} days"
        )));
    }
    Ok((start, end))
}

fn monday_of(date: NaiveDate) -> Result<NaiveDate, CoreError> {
    let offset = i64::from(date.weekday().num_days_from_monday());
    date.checked_sub_days(Days::new(offset as u64))
        .ok_or_else(|| CoreError::Config("date is out of range".into()))
}

fn unit_for(metric: Metric) -> MetricUnit {
    match metric {
        Metric::PlannedDuration | Metric::CompletedDuration => MetricUnit::Seconds,
        Metric::PlannedDistance | Metric::CompletedDistance => MetricUnit::Meters,
        Metric::PlannedTss
        | Metric::CompletedTss
        | Metric::Fitness
        | Metric::Fatigue
        | Metric::Form => MetricUnit::Tss,
        Metric::PlannedSessions | Metric::CompletedSessions => MetricUnit::Sessions,
        Metric::DurationCompliance => MetricUnit::Percent,
    }
}

fn discipline_key(discipline: Discipline) -> &'static str {
    match discipline {
        Discipline::Swim => "swim",
        Discipline::Bike => "bike",
        Discipline::Run => "run",
        Discipline::Brick => "brick",
        Discipline::Strength => "strength",
        Discipline::Other => "other",
        Discipline::DayOff => "day_off",
    }
}

fn discipline_label(discipline: Discipline) -> &'static str {
    match discipline {
        Discipline::Swim => "Swim",
        Discipline::Bike => "Bike",
        Discipline::Run => "Run",
        Discipline::Brick => "Brick",
        Discipline::Strength => "Strength",
        Discipline::Other => "Other",
        Discipline::DayOff => "Day off",
    }
}

const DISCIPLINES: [Discipline; 6] = [
    Discipline::Swim,
    Discipline::Bike,
    Discipline::Run,
    Discipline::Brick,
    Discipline::Strength,
    Discipline::Other,
];

/// One bucket: `start` is the point's clipped start and `end` its inclusive end.
#[derive(Debug, Clone, Copy)]
struct BucketRange {
    start: NaiveDate,
    end: NaiveDate,
}

fn buckets(
    range_start: NaiveDate,
    range_end: NaiveDate,
    bucket: Bucket,
) -> Result<Vec<BucketRange>, CoreError> {
    let mut out = Vec::new();
    match bucket {
        Bucket::Day => {
            let mut day = range_start;
            loop {
                out.push(BucketRange {
                    start: day,
                    end: day,
                });
                if day >= range_end {
                    break;
                }
                day = day
                    .succ_opt()
                    .ok_or_else(|| CoreError::Config("date is out of range".into()))?;
            }
        }
        Bucket::Week => {
            let mut cursor = range_start;
            loop {
                let monday = monday_of(cursor)?;
                let sunday = monday
                    .checked_add_days(Days::new(6))
                    .ok_or_else(|| CoreError::Config("date is out of range".into()))?;
                let end = sunday.min(range_end);
                out.push(BucketRange {
                    start: cursor.max(monday),
                    end,
                });
                if end >= range_end {
                    break;
                }
                cursor = end
                    .succ_opt()
                    .ok_or_else(|| CoreError::Config("date is out of range".into()))?;
            }
        }
        Bucket::Month => {
            let mut cursor = range_start;
            loop {
                let first = cursor
                    .with_day(1)
                    .ok_or_else(|| CoreError::Config("date is out of range".into()))?;
                let end = last_day_of_month(cursor.year(), cursor.month())?.min(range_end);
                out.push(BucketRange {
                    start: cursor.max(first),
                    end,
                });
                if end >= range_end {
                    break;
                }
                cursor = end
                    .succ_opt()
                    .ok_or_else(|| CoreError::Config("date is out of range".into()))?;
            }
        }
        Bucket::Total => out.push(BucketRange {
            start: range_start,
            end: range_end,
        }),
    }
    Ok(out)
}

fn last_day_of_month(year: i32, month: u32) -> Result<NaiveDate, CoreError> {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .and_then(|first| first.pred_opt())
        .ok_or_else(|| CoreError::Config("date is out of range".into()))
}

/// Computes `query` from the fetched sessions. `today` anchors relative ranges.
/// Fails with `CoreError::Config` describing the fix when the query is
/// ambiguous (unknown athlete, cross-discipline sum, range too long).
///
/// Missing-value semantics:
/// - Planned duration/distance/TSS ignore sessions with no planned side; a
///   planned session whose measure is `None` counts as `missing`.
/// - Completed duration/distance/TSS ignore sessions with neither side, count a
///   completed side with a `None` measure as `missing`, and count a planned
///   session that was not done as `missed`.
/// - Duration compliance counts planned sessions due up to today: a session
///   without a completed side is `missed`, and a completed session without a
///   recorded duration is `missing`.
/// - `value` is `None` whenever no session contributed a value; `missed` stays
///   0 for planned metrics and every other metric.
pub fn resolve_query(
    query: &MetricQuery,
    athletes: &[AthleteSessions],
    today: NaiveDate,
) -> Result<MetricResult, CoreError> {
    if query.athlete_ids.is_empty() {
        return Err(CoreError::Config(
            "query requires at least one athlete_id; pass the athlete_ids to include".into(),
        ));
    }
    let mut unique_ids: Vec<u64> = Vec::with_capacity(query.athlete_ids.len());
    for &id in &query.athlete_ids {
        if !unique_ids.contains(&id) {
            unique_ids.push(id);
        }
    }
    let mut selected: Vec<&AthleteSessions> = Vec::with_capacity(unique_ids.len());
    for id in unique_ids {
        let athlete = athletes.iter().find(|a| a.athlete_id == id).ok_or_else(|| {
            CoreError::Config(format!(
                "athlete_id {id} is not attached to this conversation; use one of the attached athlete_ids"
            ))
        })?;
        selected.push(athlete);
    }

    let (range_start, range_end) = resolve_range_checked(query.range, today)?;

    let time_or_distance = matches!(
        query.metric,
        Metric::PlannedDuration
            | Metric::CompletedDuration
            | Metric::PlannedDistance
            | Metric::CompletedDistance
            | Metric::DurationCompliance
    );
    if time_or_distance && query.group_by != GroupBy::Discipline {
        let mut distinct = query.disciplines.clone();
        distinct.sort_by_key(|discipline| *discipline);
        distinct.dedup();
        if distinct.len() != 1 {
            return Err(CoreError::Config(
                "time and distance are never summed across disciplines: pass exactly one discipline or group_by \"discipline\"".into(),
            ));
        }
    }

    let combined_label = if selected.len() == 1 {
        display_name_or_unknown(&selected[0].display_name)
    } else {
        format!("{} athletes combined", selected.len())
    };
    let ewma_metric = matches!(
        query.metric,
        Metric::Fitness | Metric::Fatigue | Metric::Form
    );
    let series_sessions: Vec<(String, String, Vec<&CalendarSession>, Vec<&CalendarSession>)> =
        match query.group_by {
            GroupBy::None => {
                let mut all = Vec::new();
                let mut history = Vec::new();
                for athlete in &selected {
                    all.extend(included_sessions(
                        athlete,
                        range_start,
                        range_end,
                        &query.disciplines,
                        query.group_by,
                    ));
                    history.extend(matching_sessions(
                        athlete,
                        &query.disciplines,
                        query.group_by,
                    ));
                }
                vec![("all".to_string(), combined_label.clone(), all, history)]
            }
            GroupBy::Discipline => {
                let mut all_by_discipline: Vec<Vec<&CalendarSession>> =
                    vec![Vec::new(); DISCIPLINES.len()];
                let mut history_by_discipline: Vec<Vec<&CalendarSession>> =
                    vec![Vec::new(); DISCIPLINES.len()];
                for athlete in &selected {
                    for session in included_sessions(
                        athlete,
                        range_start,
                        range_end,
                        &query.disciplines,
                        query.group_by,
                    ) {
                        if let Some(index) =
                            DISCIPLINES.iter().position(|d| *d == session.discipline)
                        {
                            all_by_discipline[index].push(session);
                        }
                    }
                    for session in matching_sessions(athlete, &query.disciplines, query.group_by) {
                        if let Some(index) =
                            DISCIPLINES.iter().position(|d| *d == session.discipline)
                        {
                            history_by_discipline[index].push(session);
                        }
                    }
                }
                DISCIPLINES
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| query.disciplines.is_empty() || query.disciplines.contains(d))
                    .filter_map(|(index, discipline)| {
                        let sessions = &all_by_discipline[index];
                        let has_history = ewma_metric && !history_by_discipline[index].is_empty();
                        if sessions.is_empty() && !has_history {
                            None
                        } else {
                            Some((
                                discipline_key(*discipline).to_string(),
                                discipline_label(*discipline).to_string(),
                                sessions.clone(),
                                history_by_discipline[index].clone(),
                            ))
                        }
                    })
                    .collect()
            }
            GroupBy::Athlete => selected
                .iter()
                .map(|athlete| {
                    (
                        athlete.athlete_id.to_string(),
                        display_name_or_unknown(&athlete.display_name),
                        included_sessions(
                            athlete,
                            range_start,
                            range_end,
                            &query.disciplines,
                            query.group_by,
                        ),
                        matching_sessions(athlete, &query.disciplines, query.group_by),
                    )
                })
                .collect(),
        };

    let bucket_layout = buckets(range_start, range_end, query.bucket)?;
    let mut series = Vec::with_capacity(series_sessions.len());
    for (key, label, sessions, history) in series_sessions {
        let points = compute_series_points(
            query.metric,
            query.bucket,
            range_end,
            today,
            &bucket_layout,
            &sessions,
            &history,
        )?;
        series.push(MetricSeries { key, label, points });
    }

    let mut notes = Vec::new();
    match query.metric {
        Metric::Fitness | Metric::Fatigue | Metric::Form => {
            notes.push(FITNESS_NOTE.to_string());
            if query.metric == Metric::Form {
                notes.push(FORM_NOTE.to_string());
            }
        }
        Metric::DurationCompliance => notes.push(COMPLIANCE_NOTE.to_string()),
        _ => {}
    }
    if series
        .iter()
        .any(|s| s.points.iter().any(|p| p.missing > 0))
    {
        notes.push(gap_note(query.bucket).to_string());
    }

    Ok(MetricResult {
        metric: query.metric,
        unit: unit_for(query.metric),
        bucket: query.bucket,
        start: range_start,
        end: range_end,
        today: Some(today),
        series,
        notes,
    })
}

fn display_name_or_unknown(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Unknown athlete".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Sessions matching the discipline filter and grouping, over all fetched days.
fn matching_sessions<'a>(
    athlete: &'a AthleteSessions,
    disciplines: &[Discipline],
    group_by: GroupBy,
) -> Vec<&'a CalendarSession> {
    athlete
        .sessions
        .iter()
        .filter(|s| {
            (disciplines.is_empty() || disciplines.contains(&s.discipline))
                && !(group_by == GroupBy::Discipline && s.discipline == Discipline::DayOff)
        })
        .collect()
}

/// Sessions inside the window, matching the discipline filter and grouping.
fn included_sessions<'a>(
    athlete: &'a AthleteSessions,
    range_start: NaiveDate,
    range_end: NaiveDate,
    disciplines: &[Discipline],
    group_by: GroupBy,
) -> Vec<&'a CalendarSession> {
    athlete
        .sessions
        .iter()
        .filter(|s| {
            s.day >= range_start
                && s.day <= range_end
                && (disciplines.is_empty() || disciplines.contains(&s.discipline))
                && !(group_by == GroupBy::Discipline && s.discipline == Discipline::DayOff)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn compute_series_points(
    metric: Metric,
    bucket: Bucket,
    range_end: NaiveDate,
    today: NaiveDate,
    buckets: &[BucketRange],
    sessions: &[&CalendarSession],
    history: &[&CalendarSession],
) -> Result<Vec<MetricPoint>, CoreError> {
    match metric {
        Metric::PlannedSessions | Metric::CompletedSessions => {
            let planned = metric == Metric::PlannedSessions;
            Ok(buckets
                .iter()
                .map(|b| {
                    let count = sessions
                        .iter()
                        .filter(|s| {
                            s.day >= b.start
                                && s.day <= b.end
                                && if planned {
                                    s.planned.is_some()
                                } else {
                                    s.completed.is_some()
                                }
                        })
                        .count() as u32;
                    MetricPoint {
                        start: b.start,
                        value: Some(f64::from(count)),
                        sessions: count,
                        missing: 0,
                        missed: 0,
                    }
                })
                .collect())
        }
        Metric::PlannedDuration
        | Metric::CompletedDuration
        | Metric::PlannedDistance
        | Metric::CompletedDistance
        | Metric::PlannedTss
        | Metric::CompletedTss => {
            let planned = matches!(
                metric,
                Metric::PlannedDuration | Metric::PlannedDistance | Metric::PlannedTss
            );
            Ok(buckets
                .iter()
                .map(|b| {
                    let mut sum = 0.0;
                    let mut contributing = 0u32;
                    let mut missing = 0u32;
                    let mut missed = 0u32;
                    for session in sessions
                        .iter()
                        .filter(|s| s.day >= b.start && s.day <= b.end)
                    {
                        let side = if planned {
                            session.planned.as_ref()
                        } else {
                            session.completed.as_ref()
                        };
                        match side {
                            Some(measures) => {
                                let value = match metric {
                                    Metric::PlannedDuration | Metric::CompletedDuration => {
                                        measures.duration_seconds
                                    }
                                    Metric::PlannedDistance | Metric::CompletedDistance => {
                                        measures.distance_meters
                                    }
                                    Metric::PlannedTss | Metric::CompletedTss => measures.tss,
                                    _ => None,
                                };
                                if let Some(value) = value {
                                    sum += value;
                                    contributing += 1;
                                } else {
                                    missing += 1;
                                }
                            }
                            None => {
                                if !planned && session.planned.is_some() {
                                    missed += 1;
                                }
                            }
                        }
                    }
                    MetricPoint {
                        start: b.start,
                        value: (contributing > 0).then_some(sum),
                        sessions: contributing,
                        missing,
                        missed,
                    }
                })
                .collect())
        }
        Metric::DurationCompliance => Ok(buckets
            .iter()
            .map(|b| {
                let mut planned_seconds = 0.0;
                let mut completed_seconds = 0.0;
                let mut included = 0u32;
                let mut missing = 0u32;
                let mut missed = 0u32;
                for session in sessions
                    .iter()
                    .filter(|s| s.day >= b.start && s.day <= b.end && s.day <= today)
                {
                    let Some(planned) = &session.planned else {
                        continue;
                    };
                    let Some(planned_duration) = planned.duration_seconds else {
                        continue;
                    };
                    if planned_duration <= 0.0 {
                        continue;
                    }
                    included += 1;
                    planned_seconds += planned_duration;
                    match session.completed.as_ref() {
                        Some(completed) => match completed.duration_seconds {
                            Some(seconds) => completed_seconds += seconds,
                            None => missing += 1,
                        },
                        None => missed += 1,
                    }
                }
                MetricPoint {
                    start: b.start,
                    value: (planned_seconds > 0.0)
                        .then_some(100.0 * completed_seconds / planned_seconds),
                    sessions: included,
                    missing,
                    missed,
                }
            })
            .collect()),
        Metric::Fitness | Metric::Fatigue | Metric::Form => Ok(fitness_points(
            metric,
            bucket,
            range_end.min(today),
            today,
            buckets,
            sessions,
            history,
        )),
    }
}

/// Estimates stop at `today`: later days have no completed load yet, so decaying
/// through them would draw a decline that has not happened.
#[allow(clippy::too_many_arguments)]
fn fitness_points(
    metric: Metric,
    bucket: Bucket,
    range_end: NaiveDate,
    today: NaiveDate,
    buckets: &[BucketRange],
    sessions: &[&CalendarSession],
    history: &[&CalendarSession],
) -> Vec<MetricPoint> {
    let history_start = history
        .iter()
        .filter(|s| s.day <= range_end)
        .map(|s| s.day)
        .min();
    let Some(history_start) = history_start else {
        return buckets
            .iter()
            .map(|b| MetricPoint {
                start: b.start,
                value: None,
                sessions: sessions
                    .iter()
                    .filter(|s| s.day >= b.start && s.day <= b.end)
                    .count() as u32,
                missing: 0,
                missed: 0,
            })
            .collect();
    };

    // Daily completed TSS from the earliest fetched session up to today.
    let mut daily_tss = std::collections::BTreeMap::new();
    for session in history {
        if session.day < history_start || session.day > range_end {
            continue;
        }
        let tss = session
            .completed
            .as_ref()
            .and_then(|c| c.tss)
            .unwrap_or(0.0);
        if tss != 0.0 {
            *daily_tss.entry(session.day).or_insert(0.0) += tss;
        }
    }

    // State at the end of each local day: (ctl, atl, form).
    let mut states: std::collections::BTreeMap<NaiveDate, (f64, f64, f64)> =
        std::collections::BTreeMap::new();
    let mut ctl = 0.0_f64;
    let mut atl = 0.0_f64;
    let mut day = history_start;
    loop {
        let previous_day_form = ctl - atl;
        let tss = daily_tss.get(&day).copied().unwrap_or(0.0);
        ctl += (tss - ctl) / 42.0;
        atl += (tss - atl) / 7.0;
        states.insert(day, (ctl, atl, previous_day_form));
        if day >= range_end {
            break;
        }
        match day.succ_opt() {
            Some(next) => day = next,
            None => break,
        }
    }

    buckets
        .iter()
        .map(|b| {
            let final_day = match bucket {
                Bucket::Day => b.end,
                Bucket::Week | Bucket::Month => b.end.min(range_end),
                Bucket::Total => range_end,
            };
            let value = if b.start > today || final_day < history_start {
                None
            } else {
                states
                    .get(&final_day)
                    .map(|&(ctl, atl, form)| match metric {
                        Metric::Fitness => ctl,
                        Metric::Fatigue => atl,
                        Metric::Form => form,
                        _ => 0.0,
                    })
            };
            MetricPoint {
                start: b.start,
                value,
                sessions: sessions
                    .iter()
                    .filter(|s| s.day >= b.start && s.day <= b.end)
                    .count() as u32,
                missing: 0,
                missed: 0,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trainingpeaks::SessionMeasures;
    use chrono::NaiveDate;

    impl MetricQuery {
        fn with_disciplines(mut self, disciplines: Vec<Discipline>) -> Self {
            self.disciplines = disciplines;
            self
        }
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn session(
        workout_id: u64,
        day: NaiveDate,
        discipline: Discipline,
        planned: Option<(Option<f64>, Option<f64>, Option<f64>)>,
        completed: Option<(Option<f64>, Option<f64>, Option<f64>)>,
    ) -> CalendarSession {
        let measures = |m: Option<(Option<f64>, Option<f64>, Option<f64>)>| {
            m.map(|(duration_seconds, distance_meters, tss)| SessionMeasures {
                duration_seconds,
                distance_meters,
                tss,
                eco: None,
            })
        };
        CalendarSession {
            workout_id,
            day,
            title: None,
            discipline,
            start_time: None,
            planned: measures(planned),
            completed: measures(completed),
        }
    }

    fn athlete(id: u64, name: &str, sessions: Vec<CalendarSession>) -> AthleteSessions {
        AthleteSessions {
            athlete_id: id,
            display_name: name.to_string(),
            sessions,
        }
    }

    fn query(metric: Metric, range: DateRange, bucket: Bucket, group_by: GroupBy) -> MetricQuery {
        MetricQuery {
            athlete_ids: vec![1],
            metric,
            range,
            bucket,
            group_by,
            disciplines: Vec::new(),
        }
    }

    #[test]
    fn resolves_relative_ranges() {
        let today = day(2026, 12, 28); // Thursday
        assert_eq!(
            resolve_range(
                DateRange::Fixed {
                    start: day(2026, 1, 1),
                    end: day(2026, 1, 2)
                },
                today
            ),
            (day(2026, 1, 1), day(2026, 1, 2))
        );
        assert_eq!(
            resolve_range(DateRange::LastDays { days: 1 }, today),
            (today, today)
        );
        assert_eq!(
            resolve_range(DateRange::LastDays { days: 7 }, today),
            (day(2026, 12, 22), today)
        );
        assert_eq!(
            resolve_range(DateRange::NextDays { days: 7 }, today),
            (today, day(2027, 1, 3))
        );
        assert_eq!(
            resolve_range(DateRange::LastWeeks { weeks: 1 }, today),
            (day(2026, 12, 28), day(2027, 1, 3))
        );
        assert_eq!(
            resolve_range(DateRange::LastWeeks { weeks: 2 }, today),
            (day(2026, 12, 21), day(2027, 1, 3))
        );
    }

    #[test]
    fn validates_range_and_athletes() {
        let today = day(2026, 12, 28);
        let athletes = vec![athlete(1, "A", vec![])];
        let mut q = query(
            Metric::CompletedTss,
            DateRange::LastDays { days: 0 },
            Bucket::Day,
            GroupBy::None,
        );
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::LastDays { days: 731 };
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::LastWeeks { weeks: 105 };
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::NextDays { days: 731 };
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 1),
        };
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::Fixed {
            start: day(2024, 1, 1),
            end: day(2026, 1, 1),
        };
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.range = DateRange::LastDays { days: 7 };
        q.athlete_ids = vec![];
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
        q.athlete_ids = vec![1, 99];
        assert!(matches!(
            resolve_query(&q, &athletes, today),
            Err(CoreError::Config(_))
        ));
    }

    #[test]
    fn refuses_cross_discipline_time_or_distance_sums() {
        let today = day(2026, 12, 28);
        let athletes = vec![athlete(1, "A", vec![])];
        for metric in [
            Metric::PlannedDuration,
            Metric::CompletedDuration,
            Metric::PlannedDistance,
            Metric::CompletedDistance,
            Metric::DurationCompliance,
        ] {
            let q = query(
                metric,
                DateRange::LastDays { days: 7 },
                Bucket::Day,
                GroupBy::None,
            );
            let err = resolve_query(&q, &athletes, today).unwrap_err();
            assert_eq!(
                err.to_string(),
                "invalid configuration: time and distance are never summed across disciplines: pass exactly one discipline or group_by \"discipline\""
            );
            let ok = MetricQuery {
                disciplines: vec![Discipline::Bike],
                ..q.clone()
            };
            assert!(resolve_query(&ok, &athletes, today).is_ok());
            let by_discipline = MetricQuery {
                group_by: GroupBy::Discipline,
                ..q
            };
            assert!(resolve_query(&by_discipline, &athletes, today).is_ok());
        }
    }

    #[test]
    fn refuses_multi_discipline_sums_without_discipline_grouping() {
        let today = day(2026, 12, 28);
        let athletes = vec![athlete(
            1,
            "A",
            vec![
                session(
                    1,
                    today,
                    Discipline::Bike,
                    None,
                    Some((Some(3600.0), Some(30_000.0), Some(50.0))),
                ),
                session(
                    2,
                    today,
                    Discipline::Run,
                    None,
                    Some((Some(1800.0), Some(5_000.0), Some(40.0))),
                ),
            ],
        )];
        for metric in [
            Metric::CompletedDuration,
            Metric::CompletedDistance,
            Metric::DurationCompliance,
        ] {
            for group_by in [GroupBy::None, GroupBy::Athlete] {
                let q = MetricQuery {
                    disciplines: vec![Discipline::Bike, Discipline::Run],
                    ..query(
                        metric,
                        DateRange::LastDays { days: 7 },
                        Bucket::Day,
                        group_by,
                    )
                };
                assert!(
                    matches!(
                        resolve_query(&q, &athletes, today),
                        Err(CoreError::Config(_))
                    ),
                    "{metric:?} {group_by:?}"
                );
            }
            let grouped = MetricQuery {
                disciplines: vec![Discipline::Bike, Discipline::Run],
                ..query(
                    metric,
                    DateRange::LastDays { days: 7 },
                    Bucket::Day,
                    GroupBy::Discipline,
                )
            };
            let result = resolve_query(&grouped, &athletes, today).unwrap();
            let keys: Vec<&str> = result.series.iter().map(|s| s.key.as_str()).collect();
            assert_eq!(keys, ["bike", "run"], "{metric:?}");
        }
    }

    #[test]
    fn duplicate_athlete_ids_are_not_double_counted() {
        let today = day(2026, 12, 28);
        let athletes = vec![athlete(
            1,
            "A",
            vec![session(
                1,
                today,
                Discipline::Bike,
                None,
                Some((Some(3600.0), Some(30_000.0), Some(50.0))),
            )],
        )];
        let single = query(
            Metric::CompletedTss,
            DateRange::LastDays { days: 7 },
            Bucket::Day,
            GroupBy::None,
        );
        let doubled = MetricQuery {
            athlete_ids: vec![1, 1],
            ..single.clone()
        };
        let one = resolve_query(&single, &athletes, today).unwrap();
        let two = resolve_query(&doubled, &athletes, today).unwrap();
        assert_eq!(one, two);
        let last = two.series[0].points.last().unwrap();
        assert_eq!(last.value, Some(50.0));
        let by_athlete = MetricQuery {
            athlete_ids: vec![1, 1],
            group_by: GroupBy::Athlete,
            ..single
        };
        let grouped = resolve_query(&by_athlete, &athletes, today).unwrap();
        assert_eq!(grouped.series.len(), 1);
    }

    #[test]
    fn sums_planned_and_completed_with_missing_semantics() {
        let today = day(2026, 1, 3);
        let athletes = vec![athlete(
            1,
            "A",
            vec![
                session(
                    1,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(3600.0), None, Some(50.0))),
                    Some((Some(1800.0), None, Some(40.0))),
                ),
                session(
                    2,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((None, None, Some(30.0))),
                    None,
                ),
                session(
                    3,
                    day(2026, 1, 3),
                    Discipline::Bike,
                    Some((Some(1800.0), None, Some(20.0))),
                    Some((None, None, None)),
                ),
            ],
        )];
        let range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 3),
        };
        let planned = resolve_query(
            &query(Metric::PlannedDuration, range, Bucket::Day, GroupBy::None)
                .with_disciplines(vec![Discipline::Bike]),
            &athletes,
            today,
        )
        .unwrap();
        assert_eq!(planned.unit, MetricUnit::Seconds);
        assert_eq!(planned.series.len(), 1);
        assert_eq!(planned.series[0].key, "all");
        assert_eq!(planned.series[0].label, "A");
        let p = &planned.series[0].points;
        assert_eq!(p[0].start, day(2026, 1, 2));
        assert_eq!(p[0].value, Some(3600.0));
        assert_eq!((p[0].sessions, p[0].missing, p[0].missed), (1, 1, 0));
        assert_eq!(p[1].value, Some(1800.0));
        assert_eq!((p[1].sessions, p[1].missing, p[1].missed), (1, 0, 0));

        let completed = resolve_query(
            &query(Metric::CompletedDuration, range, Bucket::Day, GroupBy::None)
                .with_disciplines(vec![Discipline::Bike]),
            &athletes,
            today,
        )
        .unwrap();
        let p = &completed.series[0].points;
        assert_eq!(p[0].value, Some(1800.0));
        // Session 2 is scheduled but not completed.
        assert_eq!((p[0].sessions, p[0].missing, p[0].missed), (1, 0, 1));
        // Session 3 is completed with no duration measure.
        assert_eq!(p[1].value, None);
        assert_eq!((p[1].sessions, p[1].missing, p[1].missed), (0, 1, 0));
        assert!(
            completed
                .notes
                .iter()
                .any(|n| n == "Days without data are shown as gaps (never zero).")
        );

        let sessions = resolve_query(
            &query(Metric::CompletedSessions, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let p = &sessions.series[0].points;
        assert_eq!(p[0].value, Some(1.0));
        assert_eq!((p[0].sessions, p[0].missing, p[0].missed), (1, 0, 0));
        assert_eq!(p[1].value, Some(1.0));
        assert_eq!((p[1].sessions, p[1].missing, p[1].missed), (1, 0, 0));
    }

    #[test]
    fn completed_missed_and_missing_sessions_are_distinct() {
        let today = day(2026, 1, 5);
        let athletes = vec![athlete(
            1,
            "A",
            vec![
                session(
                    1,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(3600.0), None, Some(60.0))),
                    Some((Some(3600.0), None, Some(50.0))),
                ),
                session(
                    2,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(3600.0), None, Some(40.0))),
                    None,
                ),
                session(
                    3,
                    day(2026, 1, 3),
                    Discipline::Bike,
                    Some((Some(3600.0), None, Some(30.0))),
                    Some((Some(3600.0), None, None)),
                ),
            ],
        )];
        let range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 3),
        };
        let tss = resolve_query(
            &query(Metric::CompletedTss, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let p = &tss.series[0].points;
        // Jan 2: 50 completed TSS; the other planned session was not done.
        assert_eq!(p[0].value, Some(50.0));
        assert_eq!((p[0].sessions, p[0].missing, p[0].missed), (1, 0, 1));
        // Jan 3: a completed session with no TSS measure.
        assert_eq!(p[1].value, None);
        assert_eq!((p[1].sessions, p[1].missing, p[1].missed), (0, 1, 0));

        // Compliance counts a planned session that was not done as missed.
        let compliance_range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 2),
        };
        let compliance = resolve_query(
            &query(
                Metric::DurationCompliance,
                compliance_range,
                Bucket::Total,
                GroupBy::None,
            )
            .with_disciplines(vec![Discipline::Bike]),
            &athletes,
            today,
        )
        .unwrap();
        let point = &compliance.series[0].points[0];
        assert_eq!(point.value, Some(50.0));
        assert_eq!((point.sessions, point.missing, point.missed), (2, 0, 1));
    }

    #[test]
    fn groups_by_discipline_and_athlete() {
        let today = day(2026, 1, 3);
        let athletes = vec![
            athlete(
                1,
                "Alice",
                vec![
                    session(
                        1,
                        day(2026, 1, 2),
                        Discipline::Bike,
                        Some((Some(3600.0), None, Some(50.0))),
                        None,
                    ),
                    session(
                        2,
                        day(2026, 1, 2),
                        Discipline::Run,
                        Some((Some(1800.0), None, Some(30.0))),
                        None,
                    ),
                    session(3, day(2026, 1, 2), Discipline::DayOff, None, None),
                ],
            ),
            athlete(2, "Bob", vec![]),
        ];
        let range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 3),
        };
        let mut q = query(
            Metric::PlannedDuration,
            range,
            Bucket::Total,
            GroupBy::Discipline,
        );
        q.athlete_ids = vec![1, 2];
        let by_discipline = resolve_query(&q, &athletes, today).unwrap();
        let keys: Vec<_> = by_discipline
            .series
            .iter()
            .map(|s| (s.key.as_str(), s.label.as_str()))
            .collect();
        assert_eq!(keys, vec![("bike", "Bike"), ("run", "Run")]);
        assert_eq!(by_discipline.series[0].points[0].value, Some(3600.0));
        assert_eq!(by_discipline.series[1].points[0].value, Some(1800.0));

        let mut by_athlete = query(Metric::PlannedTss, range, Bucket::Total, GroupBy::Athlete);
        by_athlete.athlete_ids = vec![1, 2];
        let result = resolve_query(&by_athlete, &athletes, today).unwrap();
        assert_eq!(result.series.len(), 2);
        assert_eq!(result.series[0].key, "1");
        assert_eq!(result.series[0].label, "Alice");
        assert_eq!(result.series[0].points[0].value, Some(80.0));
        assert_eq!(result.series[1].key, "2");
        assert_eq!(result.series[1].label, "Bob");
        assert_eq!(result.series[1].points[0].value, None);
    }

    #[test]
    fn buckets_clip_and_split_by_week_and_month() {
        let today = day(2026, 1, 31);
        let athletes = vec![athlete(1, "A", vec![])];
        let range = DateRange::Fixed {
            start: day(2026, 1, 29), // Thursday
            end: day(2026, 2, 3),    // Tuesday
        };
        let weekly = resolve_query(
            &query(Metric::PlannedTss, range, Bucket::Week, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let starts: Vec<_> = weekly.series[0].points.iter().map(|p| p.start).collect();
        assert_eq!(starts, vec![day(2026, 1, 29), day(2026, 2, 2)]);

        let monthly = resolve_query(
            &query(Metric::PlannedTss, range, Bucket::Month, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let starts: Vec<_> = monthly.series[0].points.iter().map(|p| p.start).collect();
        assert_eq!(starts, vec![day(2026, 1, 29), day(2026, 2, 1)]);
        let total = resolve_query(
            &query(Metric::PlannedTss, range, Bucket::Total, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        assert_eq!(total.series[0].points.len(), 1);
        assert_eq!(total.series[0].points[0].start, day(2026, 1, 29));
    }

    #[test]
    fn compliance_uses_planned_sessions_due_up_to_today() {
        let today = day(2026, 1, 4);
        let athletes = vec![athlete(
            1,
            "A",
            vec![
                session(
                    1,
                    day(2026, 1, 1),
                    Discipline::Bike,
                    Some((Some(3600.0), None, None)),
                    Some((Some(1800.0), None, None)),
                ),
                session(
                    2,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(3600.0), None, None)),
                    None,
                ),
                session(
                    3,
                    day(2026, 1, 5),
                    Discipline::Bike,
                    Some((Some(3600.0), None, None)),
                    None,
                ),
                session(
                    4,
                    day(2026, 1, 3),
                    Discipline::Bike,
                    None,
                    Some((Some(7200.0), None, None)),
                ),
            ],
        )];
        let range = DateRange::Fixed {
            start: day(2026, 1, 1),
            end: day(2026, 1, 5),
        };
        let result = resolve_query(
            &query(
                Metric::DurationCompliance,
                range,
                Bucket::Total,
                GroupBy::None,
            )
            .with_disciplines(vec![Discipline::Bike]),
            &athletes,
            today,
        )
        .unwrap();
        let p = &result.series[0].points[0];
        // Jan 1: 1800/3600, Jan 2: 0/3600 (missed), Jan 5 excluded (future),
        // Jan 3 has no planned side so excluded.
        assert_eq!(p.value, Some(25.0));
        assert_eq!((p.sessions, p.missing, p.missed), (2, 0, 1));
        assert!(result.notes.iter().any(|n| n == COMPLIANCE_NOTE));
        assert!(
            !result
                .notes
                .iter()
                .any(|n| n == "Periods without data are shown as gaps (never zero).")
        );
    }

    #[test]
    fn fitness_fatigue_and_form_follow_ewma() {
        let today = day(2026, 1, 3);
        let athletes = vec![athlete(
            1,
            "A",
            vec![
                session(
                    1,
                    day(2026, 1, 1),
                    Discipline::Bike,
                    None,
                    Some((None, None, Some(42.0))),
                ),
                session(
                    2,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    None,
                    Some((None, None, Some(7.0))),
                ),
            ],
        )];
        let range = DateRange::Fixed {
            start: day(2026, 1, 1),
            end: day(2026, 1, 3),
        };
        let fitness = resolve_query(
            &query(Metric::Fitness, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let fatigue = resolve_query(
            &query(Metric::Fatigue, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let form = resolve_query(
            &query(Metric::Form, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let f = &fitness.series[0].points;
        let g = &fatigue.series[0].points;
        let m = &form.series[0].points;

        // Day 1: ctl=42/42=1, atl=42/7=6, form was 0 before update.
        assert!((f[0].value.unwrap() - 1.0).abs() < 1e-12);
        assert!((g[0].value.unwrap() - 6.0).abs() < 1e-12);
        assert_eq!(m[0].value, Some(0.0));
        // Day 2: ctl=1+(7-1)/42, atl=6+(7-6)/7; form = prev ctl - prev atl.
        let ctl2 = 1.0 + (7.0 - 1.0) / 42.0;
        let atl2 = 6.0 + (7.0 - 6.0) / 7.0;
        assert!((f[1].value.unwrap() - ctl2).abs() < 1e-12);
        assert!((g[1].value.unwrap() - atl2).abs() < 1e-12);
        assert!((m[1].value.unwrap() - (1.0 - 6.0)).abs() < 1e-12);
        // Day 3: no session, TSS 0 decays.
        let ctl3 = ctl2 + (0.0 - ctl2) / 42.0;
        let atl3 = atl2 + (0.0 - atl2) / 7.0;
        assert!((f[2].value.unwrap() - ctl3).abs() < 1e-12);
        assert!((g[2].value.unwrap() - atl3).abs() < 1e-12);
        assert!((m[2].value.unwrap() - (ctl2 - atl2)).abs() < 1e-12);
        assert!(fitness.notes.iter().any(|n| n == FITNESS_NOTE));
        assert!(form.notes.iter().any(|n| n == FORM_NOTE));
        assert!(!fatigue.notes.iter().any(|n| n == FORM_NOTE));
    }

    #[test]
    fn fitness_stops_at_today_instead_of_decaying_into_the_future() {
        let today = day(2026, 12, 28);
        let athletes = vec![athlete(
            1,
            "A",
            vec![session(
                1,
                today,
                Discipline::Bike,
                None,
                Some((Some(3600.0), Some(30_000.0), Some(84.0))),
            )],
        )];
        let range = DateRange::NextDays { days: 7 };
        for metric in [Metric::Fitness, Metric::Fatigue, Metric::Form] {
            let result = resolve_query(
                &query(metric, range, Bucket::Day, GroupBy::None),
                &athletes,
                today,
            )
            .unwrap();
            let points = &result.series[0].points;
            assert_eq!(points[0].start, today);
            assert!(points[0].value.is_some(), "{metric:?} has a value today");
            assert!(
                points[1..].iter().all(|p| p.value.is_none()),
                "{metric:?} has no value after today"
            );
        }
        // A bucket that spans today reports the estimate as of today.
        let total = resolve_query(
            &query(Metric::Fitness, range, Bucket::Total, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        assert_eq!(total.series[0].points[0].value, Some(2.0));
    }

    #[test]
    fn fitness_without_sessions_is_none() {
        let today = day(2026, 1, 3);
        let athletes = vec![athlete(1, "A", vec![])];
        let range = DateRange::Fixed {
            start: day(2026, 1, 1),
            end: day(2026, 1, 3),
        };
        let result = resolve_query(
            &query(Metric::Fitness, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        assert!(result.series[0].points.iter().all(|p| p.value.is_none()));
    }

    #[test]
    fn fitness_history_is_independent_of_requested_range_and_none_before_first_session() {
        let today = day(2026, 3, 31);
        let mut sessions = Vec::new();
        for offset in 0..120 {
            let session_day = today - chrono::Duration::days(offset);
            let tss = if offset % 3 == 0 { 60.0 } else { 30.0 };
            sessions.push(session(
                offset as u64 + 1,
                session_day,
                Discipline::Bike,
                None,
                Some((None, None, Some(tss))),
            ));
        }
        let athletes = vec![athlete(1, "Alice", sessions)];
        let shared_day = day(2026, 3, 20);
        let four_week = resolve_query(
            &query(
                Metric::Fitness,
                DateRange::LastDays { days: 28 },
                Bucket::Day,
                GroupBy::None,
            ),
            &athletes,
            today,
        )
        .unwrap();
        let twelve_week = resolve_query(
            &query(
                Metric::Fitness,
                DateRange::LastDays { days: 84 },
                Bucket::Day,
                GroupBy::None,
            ),
            &athletes,
            today,
        )
        .unwrap();
        let value_at = |result: &MetricResult| {
            result.series[0]
                .points
                .iter()
                .find(|point| point.start == shared_day)
                .and_then(|point| point.value)
                .expect("shared day has a value")
        };
        assert_eq!(value_at(&four_week), value_at(&twelve_week));

        let range = DateRange::Fixed {
            start: today - chrono::Duration::days(150),
            end: today,
        };
        let wide = resolve_query(
            &query(Metric::Fitness, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        let first_session_day = today - chrono::Duration::days(119);
        let points = &wide.series[0].points;
        let before = points
            .iter()
            .find(|point| point.start < first_session_day)
            .unwrap();
        assert_eq!(before.value, None);
        let at_first = points
            .iter()
            .find(|point| point.start == first_session_day)
            .unwrap();
        assert!(at_first.value.is_some());
    }

    #[test]
    fn series_labels_name_athletes_or_disciplines() {
        let today = day(2026, 1, 3);
        let athletes = vec![
            athlete(
                1,
                "Alice",
                vec![session(
                    1,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(3600.0), None, Some(50.0))),
                    None,
                )],
            ),
            athlete(
                2,
                "Bob",
                vec![session(
                    2,
                    day(2026, 1, 2),
                    Discipline::Bike,
                    Some((Some(1800.0), None, Some(30.0))),
                    None,
                )],
            ),
        ];
        let range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 3),
        };
        let single = resolve_query(
            &query(Metric::CompletedTss, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        assert_eq!(single.series[0].label, "Alice");
        let combined = MetricQuery {
            athlete_ids: vec![1, 2],
            ..query(Metric::PlannedTss, range, Bucket::Day, GroupBy::None)
        };
        let combined = resolve_query(&combined, &athletes, today).unwrap();
        assert_eq!(combined.series[0].label, "2 athletes combined");
        let by_athlete = MetricQuery {
            athlete_ids: vec![1, 2],
            ..query(Metric::PlannedTss, range, Bucket::Day, GroupBy::Athlete)
        };
        let by_athlete = resolve_query(&by_athlete, &athletes, today).unwrap();
        let labels: Vec<&str> = by_athlete
            .series
            .iter()
            .map(|series| series.label.as_str())
            .collect();
        assert_eq!(labels, vec!["Alice", "Bob"]);
        let single_discipline = MetricQuery {
            disciplines: vec![Discipline::Bike],
            ..query(Metric::PlannedTss, range, Bucket::Day, GroupBy::Discipline)
        };
        let single_discipline = resolve_query(&single_discipline, &athletes, today).unwrap();
        assert_eq!(single_discipline.series.len(), 1);
        assert_eq!(single_discipline.series[0].label, "Bike");
    }

    #[test]
    fn gap_note_names_the_query_bucket() {
        assert_eq!(
            gap_note(Bucket::Day),
            "Days without data are shown as gaps (never zero)."
        );
        assert_eq!(
            gap_note(Bucket::Week),
            "Weeks without data are shown as gaps (never zero)."
        );
        assert_eq!(
            gap_note(Bucket::Month),
            "Months without data are shown as gaps (never zero)."
        );
        assert_eq!(
            gap_note(Bucket::Total),
            "Periods without data are shown as gaps (never zero)."
        );
    }

    #[test]
    fn metric_result_carries_today_and_deserializes_old_rows_without_it() {
        let today = day(2026, 1, 3);
        let range = DateRange::Fixed {
            start: day(2026, 1, 2),
            end: day(2026, 1, 3),
        };
        let athletes = vec![athlete(
            1,
            "Alice",
            vec![session(
                1,
                day(2026, 1, 2),
                Discipline::Bike,
                Some((Some(3600.0), None, Some(50.0))),
                None,
            )],
        )];
        let result = resolve_query(
            &query(Metric::CompletedTss, range, Bucket::Day, GroupBy::None),
            &athletes,
            today,
        )
        .unwrap();
        assert_eq!(result.today, Some(today));
        let mut value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["today"], "2026-01-03");
        value.as_object_mut().unwrap().remove("today");
        let old: MetricResult = serde_json::from_value(value).unwrap();
        assert_eq!(old.today, None);
    }
}
