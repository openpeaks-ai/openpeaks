//! Data-driven visuals: typed rows built from TrainingPeaks workout data.
//!
//! A query names a source (`workouts`, `peaks`, `zones`, `laps`, `samples`),
//! a scope (athletes, date range, disciplines, optional workout ids) and a
//! pipeline of steps (filter, derive, aggregate, rolling, histogram, fit,
//! frc_balance, sort, limit). Every number is computed here from fetched records; the model never
//! supplies values and never runs code.

use chrono::NaiveDate;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::analytics::DateRange;
use crate::error::CoreError;
use crate::trainingpeaks::Discipline;

mod build;
mod engine;
mod expr;
mod fit;
mod visual;

pub use build::{build_laps, build_peaks, build_samples, build_workouts, build_zones};
pub use engine::{execute_steps, run_query};
pub use visual::{column_names, resolve_data_visual};

/// Largest output table a query may return; larger results are an error, never
/// a silent truncation.
pub const MAX_OUTPUT_ROWS: usize = 5_000;
/// Default and maximum number of workouts (calendar rows) a query may cover.
pub const DEFAULT_MAX_WORKOUTS: u32 = 200;
pub const MAX_WORKOUTS: u32 = 500;
/// Maximum samples drawn for one workout before an explicit limit is needed.
pub const MAX_SAMPLES_PER_WORKOUT: u32 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataSource {
    /// Completed calendar rows (one per workout), every scalar TrainingPeaks returns.
    Workouts,
    /// Best value per workout, channel and interval (peak powers, heart rate, speed, cadence).
    Peaks,
    /// Time in zones per workout, channel and zone.
    Zones,
    /// Lap statistics per workout.
    Laps,
    /// Recorded samples per workout: time, distance and every recorded channel.
    Samples,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Number,
    Text,
    Date,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub label: String,
    pub kind: ColumnKind,
    #[serde(default)]
    pub unit: Option<String>,
}

/// One table cell. Dates are text cells (`YYYY-MM-DD`); the column kind says so.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Number(f64),
    Text(String),
}

impl Cell {
    pub fn number(value: Option<f64>) -> Self {
        match value {
            Some(number) if number.is_finite() => Self::Number(number),
            _ => Self::Null,
        }
    }

    pub fn text(value: Option<&str>) -> Self {
        match value.map(str::trim).filter(|text| !text.is_empty()) {
            Some(text) => Self::Text(text.to_owned()),
            None => Self::Null,
        }
    }

    pub fn date(value: NaiveDate) -> Self {
        Self::Text(value.format("%Y-%m-%d").to_string())
    }

    pub fn is_null(&self) -> bool {
        match self {
            Self::Null => true,
            Self::Number(number) => !number.is_finite(),
            Self::Text(_) => false,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(number) if number.is_finite() => Some(*number),
            Self::Text(text) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Compares with another cell for filtering and sorting (`Null` is smallest).
    pub fn compare(&self, other: &Cell) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Null, _) => Ordering::Less,
            (_, Self::Null) => Ordering::Greater,
            (Self::Number(a), Self::Number(b)) => a.total_cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Number(a), Self::Text(b)) => b
                .parse::<f64>()
                .map_or(Ordering::Greater, |b| a.total_cmp(&b)),
            (Self::Text(a), Self::Number(b)) => {
                a.parse::<f64>().map_or(Ordering::Less, |a| a.total_cmp(b))
            }
        }
    }
}

impl Serialize for Cell {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Number(number) if number.is_finite() => serializer.serialize_f64(*number),
            Self::Number(_) => serializer.serialize_unit(),
            Self::Text(text) => serializer.serialize_str(text),
        }
    }
}

impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(match value {
            Value::Null => Self::Null,
            Value::Number(number) => number
                .as_f64()
                .filter(|n| n.is_finite())
                .map_or(Self::Null, Self::Number),
            Value::String(text) => Self::Text(text),
            Value::Bool(flag) => Self::Text(flag.to_string()),
            _ => Self::Null,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    pub requested_athletes: u32,
    pub included_athletes: u32,
    /// One entry per requested athlete that could not be included: "{name}: {reason}".
    #[serde(default)]
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitParam {
    pub name: String,
    pub value: f64,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitSummary {
    pub kind: FitKind,
    pub params: Vec<FitParam>,
    pub r_squared: f64,
    pub points: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataTable {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub coverage: Option<Coverage>,
    #[serde(default)]
    pub fitted: Option<FitSummary>,
}

impl DataTable {
    pub fn new(columns: Vec<Column>, rows: Vec<Vec<Cell>>) -> Self {
        Self {
            columns,
            rows,
            notes: Vec::new(),
            coverage: None,
            fitted: None,
        }
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DataInput {
    pub workouts: DataTable,
    pub peaks: DataTable,
    pub zones: DataTable,
    pub laps: DataTable,
    pub samples: DataTable,
}

impl DataInput {
    pub fn source(&self, source: DataSource) -> &DataTable {
        match source {
            DataSource::Workouts => &self.workouts,
            DataSource::Peaks => &self.peaks,
            DataSource::Zones => &self.zones,
            DataSource::Laps => &self.laps,
            DataSource::Samples => &self.samples,
        }
    }

    pub fn empty() -> Self {
        Self {
            workouts: DataTable::new(Vec::new(), Vec::new()),
            peaks: DataTable::new(Vec::new(), Vec::new()),
            zones: DataTable::new(Vec::new(), Vec::new()),
            laps: DataTable::new(Vec::new(), Vec::new()),
            samples: DataTable::new(Vec::new(), Vec::new()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataQuery {
    pub source: DataSource,
    pub athlete_ids: Vec<u64>,
    pub range: DateRange,
    /// Empty means every completed workout in the range.
    #[serde(default)]
    pub workout_ids: Vec<u64>,
    /// Empty means every discipline.
    #[serde(default)]
    pub disciplines: Vec<Discipline>,
    #[serde(default)]
    pub max_workouts: Option<u32>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    In,
    NotIn,
    IsNull,
    NotNull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggFunc {
    Count,
    Sum,
    Mean,
    Min,
    Max,
    Median,
    P90,
    P95,
    P99,
    First,
    Last,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AggSpec {
    pub func: AggFunc,
    /// Omitted (or null) only for `count`.
    #[serde(default)]
    pub column: Option<String>,
    /// Output column name; defaults to "<column>_<func>" or "count".
    #[serde(default)]
    pub output: Option<String>,
    /// Readable label shown in charts and exports; defaults to the output name.
    #[serde(default)]
    pub label: Option<String>,
    /// Unit of the aggregated values; defaults to the source column's unit
    /// (none for `count`).
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitKind {
    /// y = intercept + slope * x
    Linear,
    /// P(t) = CP + W' / t, fitted by linear regression of P on 1/t.
    CriticalPower,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Filter {
        column: String,
        op: FilterOp,
        #[serde(default)]
        value: Value,
    },
    /// Adds a numeric (or text) column computed from an expression over columns.
    Derive {
        name: String,
        expr: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
    },
    Aggregate {
        by: Vec<String>,
        values: Vec<AggSpec>,
    },
    /// Rolling aggregate over the `window` previous rows (including the current
    /// row, in current row order). `output` is a new column name.
    Rolling {
        column: String,
        window: u32,
        func: AggFunc,
        output: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
    },
    /// Differential W' balance from power and time samples: depletes above CP and
    /// recovers exponentially at or below CP. `output` is in kJ.
    FrcBalance {
        power: String,
        time: String,
        cp_w: f64,
        frc_kj: f64,
        output: String,
    },
    /// Replaces the table with bins of `column`: bin start and count.
    Histogram {
        column: String,
        bin_size: f64,
        #[serde(default)]
        label: Option<String>,
    },
    /// Adds column `output` predicted by the fit for each row's `x` where the
    /// row is in the fit domain (`x_min`..`x_max`, defaults to all rows; for
    /// critical power the default domain is 120..1200 seconds). Adds a note
    /// with the parameters and R² and records them in `DataTable.fitted`.
    Fit {
        kind: FitKind,
        x: String,
        y: String,
        output: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        x_min: Option<f64>,
        #[serde(default)]
        x_max: Option<f64>,
    },
    Sort {
        column: String,
        #[serde(default)]
        descending: bool,
    },
    Limit {
        rows: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    #[default]
    Linear,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceLine {
    pub axis: Axis,
    pub value: f64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Encoding {
    pub x: String,
    #[serde(default)]
    pub y: Vec<String>,
    /// Column whose distinct values become separate series (e.g. athlete, channel, metric, discipline).
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub x_scale: Scale,
    #[serde(default)]
    pub y_scale: Scale,
    #[serde(default)]
    pub reverse_y: bool,
    #[serde(default)]
    pub reference_lines: Vec<ReferenceLine>,
}

// ---------------------------------------------------------------------------
// Records produced by `trainingpeaks::workout_data`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct WorkoutRecord {
    pub athlete_id: u64,
    pub athlete: String,
    pub workout_id: u64,
    pub day: NaiveDate,
    pub title: Option<String>,
    pub discipline: Discipline,
    pub start_time: Option<String>,
    pub duration_seconds: Option<f64>,
    pub distance_m: Option<f64>,
    pub tss: Option<f64>,
    pub normalized_power_w: Option<f64>,
    pub average_power_w: Option<f64>,
    pub maximum_power_w: Option<f64>,
    pub average_heart_rate: Option<f64>,
    pub maximum_heart_rate: Option<f64>,
    pub average_cadence: Option<f64>,
    pub maximum_cadence: Option<f64>,
    pub average_speed_mps: Option<f64>,
    pub maximum_speed_mps: Option<f64>,
    pub elevation_gain_m: Option<f64>,
    pub elevation_loss_m: Option<f64>,
    pub calories: Option<f64>,
    pub intensity_factor: Option<f64>,
    pub work_kj: Option<f64>,
    pub rpe: Option<f64>,
    pub feeling: Option<f64>,
    pub compliance_duration_pct: Option<f64>,
    pub compliance_tss_pct: Option<f64>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PeakRecord {
    pub athlete_id: u64,
    pub athlete: String,
    pub workout_id: u64,
    pub day: NaiveDate,
    pub discipline: Discipline,
    /// "power", "heart_rate", "speed" or "cadence".
    pub channel: String,
    pub interval_seconds: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZoneRecord {
    pub athlete_id: u64,
    pub athlete: String,
    pub workout_id: u64,
    pub day: NaiveDate,
    pub discipline: Discipline,
    /// "power", "heart_rate" or "speed".
    pub channel: String,
    pub zone_index: u64,
    pub zone: String,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LapRecord {
    pub athlete_id: u64,
    pub athlete: String,
    pub workout_id: u64,
    pub day: NaiveDate,
    pub discipline: Discipline,
    pub lap: u64,
    pub name: Option<String>,
    pub begin_s: Option<f64>,
    pub end_s: Option<f64>,
    pub elapsed_s: Option<f64>,
    pub distance_m: Option<f64>,
    pub average_power_w: Option<f64>,
    pub maximum_power_w: Option<f64>,
    pub normalized_power_w: Option<f64>,
    pub average_heart_rate: Option<f64>,
    pub maximum_heart_rate: Option<f64>,
    pub average_cadence: Option<f64>,
    pub average_speed_mps: Option<f64>,
    pub elevation_gain_m: Option<f64>,
    pub tss: Option<f64>,
    pub variability_index: Option<f64>,
    pub watts_per_kg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SampleRecord {
    pub athlete_id: u64,
    pub athlete: String,
    pub workout_id: u64,
    pub day: NaiveDate,
    pub discipline: Discipline,
    /// Seconds from the recording start.
    pub time_s: f64,
    pub distance_m: Option<f64>,
    pub power_w: Option<f64>,
    pub heart_rate_bpm: Option<f64>,
    pub cadence_rpm: Option<f64>,
    pub speed_mps: Option<f64>,
    pub elevation_m: Option<f64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

/// Error helper shared by the dataset modules.
pub(crate) fn config_error(message: impl Into<String>) -> CoreError {
    CoreError::Config(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_serializes_null_numbers_and_text() {
        let cells = vec![Cell::Null, Cell::Number(2.5), Cell::Text("a".into())];
        let value = serde_json::to_value(&cells).unwrap();
        assert_eq!(value, serde_json::json!([null, 2.5, "a"]));
        let back: Vec<Cell> = serde_json::from_value(value).unwrap();
        assert_eq!(back, cells);
    }

    #[test]
    fn cell_numbers_and_comparisons() {
        assert_eq!(Cell::number(Some(f64::NAN)), Cell::Null);
        assert_eq!(Cell::text(Some("  ")), Cell::Null);
        assert_eq!(
            Cell::date(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap()),
            Cell::Text("2026-01-05".into())
        );
        assert!(Cell::Null.compare(&Cell::Number(0.0)).is_lt());
        assert!(Cell::Number(1.0).compare(&Cell::Number(2.0)).is_lt());
        assert_eq!(
            Cell::Text("b".into()).compare(&Cell::Number(9.0)),
            std::cmp::Ordering::Less
        );
    }
}
