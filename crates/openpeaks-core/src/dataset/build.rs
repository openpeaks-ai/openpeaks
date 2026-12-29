//! Builds source tables from fetched records.

use super::{
    Cell, Column, ColumnKind, DataTable, LapRecord, PeakRecord, SampleRecord, WorkoutRecord,
    ZoneRecord,
};
use crate::error::CoreError;
use crate::trainingpeaks::Discipline;

pub(crate) fn discipline_name(discipline: Discipline) -> &'static str {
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

fn number_column(name: &str, label: &str, unit: Option<&str>) -> Column {
    Column {
        name: name.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Number,
        unit: unit.map(str::to_string),
    }
}

fn text_column(name: &str, label: &str) -> Column {
    Column {
        name: name.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        unit: None,
    }
}

fn date_column(name: &str, label: &str) -> Column {
    Column {
        name: name.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Date,
        unit: None,
    }
}

fn id_cell(id: u64) -> Cell {
    Cell::number(Some(id as f64))
}

fn table(columns: Vec<Column>, rows: Vec<Vec<Cell>>) -> Result<DataTable, CoreError> {
    Ok(DataTable::new(columns, rows))
}

pub fn build_workouts(records: &[WorkoutRecord]) -> Result<DataTable, CoreError> {
    let columns = vec![
        date_column("day", "Day"),
        number_column("athlete_id", "Athlete ID", None),
        text_column("athlete", "Athlete"),
        number_column("workout_id", "Workout ID", None),
        text_column("title", "Title"),
        text_column("discipline", "Discipline"),
        text_column("start_time", "Start Time"),
        number_column("duration_s", "Duration", Some("s")),
        number_column("distance_m", "Distance", Some("m")),
        number_column("tss", "TSS", None),
        number_column("normalized_power_w", "Normalized Power", Some("W")),
        number_column("avg_power_w", "Average Power", Some("W")),
        number_column("max_power_w", "Maximum Power", Some("W")),
        number_column("avg_hr_bpm", "Average Heart Rate", Some("bpm")),
        number_column("max_hr_bpm", "Maximum Heart Rate", Some("bpm")),
        number_column("avg_cadence_rpm", "Average Cadence", Some("rpm")),
        number_column("max_cadence_rpm", "Maximum Cadence", Some("rpm")),
        number_column("avg_speed_mps", "Average Speed", Some("m/s")),
        number_column("max_speed_mps", "Maximum Speed", Some("m/s")),
        number_column("elevation_gain_m", "Elevation Gain", Some("m")),
        number_column("elevation_loss_m", "Elevation Loss", Some("m")),
        number_column("calories", "Calories", Some("kcal")),
        number_column("intensity_factor", "Intensity Factor", None),
        number_column("work_kj", "Work", Some("kJ")),
        number_column("rpe", "RPE", None),
        number_column("feeling", "Feeling", None),
        number_column("compliance_duration_pct", "Compliance Duration", Some("%")),
        number_column("compliance_tss_pct", "Compliance TSS", Some("%")),
    ];
    let mut rows = Vec::with_capacity(records.len());
    for record in records {
        rows.push(vec![
            Cell::date(record.day),
            id_cell(record.athlete_id),
            Cell::text(Some(&record.athlete)),
            id_cell(record.workout_id),
            Cell::text(record.title.as_deref()),
            Cell::text(Some(discipline_name(record.discipline))),
            Cell::text(record.start_time.as_deref()),
            Cell::number(record.duration_seconds),
            Cell::number(record.distance_m),
            Cell::number(record.tss),
            Cell::number(record.normalized_power_w),
            Cell::number(record.average_power_w),
            Cell::number(record.maximum_power_w),
            Cell::number(record.average_heart_rate),
            Cell::number(record.maximum_heart_rate),
            Cell::number(record.average_cadence),
            Cell::number(record.maximum_cadence),
            Cell::number(record.average_speed_mps),
            Cell::number(record.maximum_speed_mps),
            Cell::number(record.elevation_gain_m),
            Cell::number(record.elevation_loss_m),
            Cell::number(record.calories),
            Cell::number(record.intensity_factor),
            Cell::number(record.work_kj),
            Cell::number(record.rpe),
            Cell::number(record.feeling),
            Cell::number(record.compliance_duration_pct),
            Cell::number(record.compliance_tss_pct),
        ]);
    }
    table(columns, rows)
}

pub fn build_peaks(records: &[PeakRecord]) -> Result<DataTable, CoreError> {
    let columns = vec![
        date_column("day", "Day"),
        number_column("athlete_id", "Athlete ID", None),
        text_column("athlete", "Athlete"),
        number_column("workout_id", "Workout ID", None),
        text_column("discipline", "Discipline"),
        text_column("channel", "Channel"),
        number_column("interval_s", "Interval", Some("s")),
        number_column("value", "Value", None),
    ];
    let mut rows = Vec::with_capacity(records.len());
    for record in records {
        rows.push(vec![
            Cell::date(record.day),
            id_cell(record.athlete_id),
            Cell::text(Some(&record.athlete)),
            id_cell(record.workout_id),
            Cell::text(Some(discipline_name(record.discipline))),
            Cell::text(Some(&record.channel)),
            Cell::number(Some(record.interval_seconds)),
            Cell::number(Some(record.value)),
        ]);
    }
    table(columns, rows)
}

pub fn build_zones(records: &[ZoneRecord]) -> Result<DataTable, CoreError> {
    let columns = vec![
        date_column("day", "Day"),
        number_column("athlete_id", "Athlete ID", None),
        text_column("athlete", "Athlete"),
        number_column("workout_id", "Workout ID", None),
        text_column("discipline", "Discipline"),
        text_column("channel", "Channel"),
        number_column("zone_index", "Zone Index", None),
        text_column("zone", "Zone"),
        number_column("minimum", "Minimum", None),
        number_column("maximum", "Maximum", None),
        number_column("seconds", "Seconds", Some("s")),
    ];
    let mut rows = Vec::with_capacity(records.len());
    for record in records {
        rows.push(vec![
            Cell::date(record.day),
            id_cell(record.athlete_id),
            Cell::text(Some(&record.athlete)),
            id_cell(record.workout_id),
            Cell::text(Some(discipline_name(record.discipline))),
            Cell::text(Some(&record.channel)),
            id_cell(record.zone_index),
            Cell::text(Some(&record.zone)),
            Cell::number(record.minimum),
            Cell::number(record.maximum),
            Cell::number(Some(record.seconds)),
        ]);
    }
    table(columns, rows)
}

pub fn build_laps(records: &[LapRecord]) -> Result<DataTable, CoreError> {
    let columns = vec![
        date_column("day", "Day"),
        number_column("athlete_id", "Athlete ID", None),
        text_column("athlete", "Athlete"),
        number_column("workout_id", "Workout ID", None),
        text_column("discipline", "Discipline"),
        number_column("lap", "Lap", None),
        text_column("name", "Name"),
        number_column("begin_s", "Begin", Some("s")),
        number_column("end_s", "End", Some("s")),
        number_column("elapsed_s", "Elapsed", Some("s")),
        number_column("distance_m", "Distance", Some("m")),
        number_column("avg_power_w", "Average Power", Some("W")),
        number_column("max_power_w", "Maximum Power", Some("W")),
        number_column("normalized_power_w", "Normalized Power", Some("W")),
        number_column("avg_hr_bpm", "Average Heart Rate", Some("bpm")),
        number_column("max_hr_bpm", "Maximum Heart Rate", Some("bpm")),
        number_column("avg_cadence_rpm", "Average Cadence", Some("rpm")),
        number_column("avg_speed_mps", "Average Speed", Some("m/s")),
        number_column("elevation_gain_m", "Elevation Gain", Some("m")),
        number_column("tss", "TSS", None),
        number_column("vi", "Variability Index", None),
        number_column("watts_per_kg", "Watts per kg", None),
    ];
    let mut rows = Vec::with_capacity(records.len());
    for record in records {
        rows.push(vec![
            Cell::date(record.day),
            id_cell(record.athlete_id),
            Cell::text(Some(&record.athlete)),
            id_cell(record.workout_id),
            Cell::text(Some(discipline_name(record.discipline))),
            id_cell(record.lap),
            Cell::text(record.name.as_deref()),
            Cell::number(record.begin_s),
            Cell::number(record.end_s),
            Cell::number(record.elapsed_s),
            Cell::number(record.distance_m),
            Cell::number(record.average_power_w),
            Cell::number(record.maximum_power_w),
            Cell::number(record.normalized_power_w),
            Cell::number(record.average_heart_rate),
            Cell::number(record.maximum_heart_rate),
            Cell::number(record.average_cadence),
            Cell::number(record.average_speed_mps),
            Cell::number(record.elevation_gain_m),
            Cell::number(record.tss),
            Cell::number(record.variability_index),
            Cell::number(record.watts_per_kg),
        ]);
    }
    table(columns, rows)
}

pub fn build_samples(records: &[SampleRecord]) -> Result<DataTable, CoreError> {
    let columns = vec![
        date_column("day", "Day"),
        number_column("athlete_id", "Athlete ID", None),
        text_column("athlete", "Athlete"),
        number_column("workout_id", "Workout ID", None),
        text_column("discipline", "Discipline"),
        number_column("t_s", "Time", Some("s")),
        number_column("distance_m", "Distance", Some("m")),
        number_column("power_w", "Power", Some("W")),
        number_column("heart_rate_bpm", "Heart Rate", Some("bpm")),
        number_column("cadence_rpm", "Cadence", Some("rpm")),
        number_column("speed_mps", "Speed", Some("m/s")),
        number_column("elevation_m", "Elevation", Some("m")),
        number_column("lat", "Latitude", None),
        number_column("lon", "Longitude", None),
    ];
    let mut rows = Vec::with_capacity(records.len());
    for record in records {
        rows.push(vec![
            Cell::date(record.day),
            id_cell(record.athlete_id),
            Cell::text(Some(&record.athlete)),
            id_cell(record.workout_id),
            Cell::text(Some(discipline_name(record.discipline))),
            Cell::number(Some(record.time_s)),
            Cell::number(record.distance_m),
            Cell::number(record.power_w),
            Cell::number(record.heart_rate_bpm),
            Cell::number(record.cadence_rpm),
            Cell::number(record.speed_mps),
            Cell::number(record.elevation_m),
            Cell::number(record.lat),
            Cell::number(record.lon),
        ]);
    }
    table(columns, rows)
}
