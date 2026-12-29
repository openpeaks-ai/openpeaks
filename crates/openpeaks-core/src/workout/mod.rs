//! The single structured-workout model.
//!
//! A `WorkoutDraft` is what the model returns, what the coach edits and what
//! upload serializes. Validation reports path-addressed issues and never
//! coerces values; analytics-only step fields (`cadence` aside) never reach
//! TrainingPeaks.

mod analysis;
mod recovery;
mod schema;
mod structure;
mod validate;
mod zones;

use serde::{Deserialize, Serialize};

pub(crate) use analysis::eco_from_zone_seconds;
pub use analysis::{DraftAnalysis, MetricRange, MetricValue, SessionMetrics};
pub use schema::workout_draft_schema;
pub use structure::{
    ExpandedStep, MAX_EXPANDED_STEPS, TargetlessDefaultTarget, structure_differences,
    targetless_default_targets, to_trainingpeaks_structure,
};
pub(crate) use structure::{
    expand_server_structure, needs_pace_zone_defaults, server_target_midpoint,
};
pub use zones::{
    AthleteZone, AthleteZoneSet, PaceZoneDefaults, ZoneFamily, normalize_zone_id,
    pace_zone_defaults,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkoutDraft {
    pub title: String,
    pub sport: Option<Sport>,
    pub description: Option<String>,
    pub primary_length: LengthMetric,
    pub primary_intensity: Option<IntensityMetric>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sport {
    Bike,
    Run,
    Swim,
    Mtb,
    Rowing,
    Walk,
    XTrain,
    XcSki,
    Other,
}

impl Sport {
    pub const ALL: [Sport; 9] = [
        Sport::Bike,
        Sport::Run,
        Sport::Swim,
        Sport::Mtb,
        Sport::Rowing,
        Sport::Walk,
        Sport::XTrain,
        Sport::XcSki,
        Sport::Other,
    ];

    /// TrainingPeaks `(workoutTypeFamilyId, workoutTypeValueId)`.
    pub fn trainingpeaks_type(self) -> (u32, u32) {
        match self {
            Sport::Bike => (2, 2),
            Sport::Run => (3, 3),
            Sport::Swim => (1, 1),
            Sport::Mtb => (8, 8),
            Sport::Rowing => (12, 12),
            Sport::Walk => (13, 13),
            Sport::XTrain => (5, 5),
            Sport::XcSki => (11, 11),
            Sport::Other => (100, 100),
        }
    }

    pub fn from_trainingpeaks_value(value_id: u32) -> Option<Sport> {
        Sport::ALL
            .into_iter()
            .find(|sport| sport.trainingpeaks_type().1 == value_id)
    }

    /// Cadence targets are accepted only for these sports.
    pub fn accepts_cadence(self) -> bool {
        matches!(self, Sport::Bike | Sport::Mtb | Sport::Run | Sport::Walk)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthMetric {
    Duration,
    Distance,
}

impl LengthMetric {
    pub fn unit(self) -> LengthUnit {
        match self {
            LengthMetric::Duration => LengthUnit::Second,
            LengthMetric::Distance => LengthUnit::Meter,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthUnit {
    Second,
    Meter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IntensityMetric {
    PercentOfFtp,
    PercentOfMaxHr,
    PercentOfThresholdHr,
    PercentOfThresholdPace,
    Rpe,
    Watt,
}

/// Top-level block. Repeats contain steps only; nested repeats cannot be represented.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Step(Step),
    Repeat { repetitions: u32, steps: Vec<Step> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub intensity_class: IntensityClass,
    pub length_unit: LengthUnit,
    pub length_value: u32,
    pub open_duration: bool,
    /// In the workout's primary intensity unit. Equal min/max = single target.
    pub target: Option<TargetRange>,
    /// roundOrStridePerMinute.
    pub cadence: Option<TargetRange>,
    /// Analytics only: estimated seconds for a meter step.
    pub estimated_duration: Option<TargetRange>,
    /// Analytics only: dynamic send-off interval in seconds.
    pub send_off_seconds: Option<u32>,
    /// Analytics only: explicit ECO zone.
    pub eco_zone: Option<EcoZone>,
    /// Analytics only: Rest steps; otherwise null.
    pub recovery_kind: Option<RecoveryKind>,
    /// True only on a deterministic default recovery inserted after parsing.
    #[serde(default)]
    pub is_default_recovery: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TargetRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IntensityClass {
    WarmUp,
    Active,
    Rest,
    CoolDown,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryKind {
    Active,
    Passive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EcoZone {
    A0,
    A1,
    A2,
    Ant,
    AboveAnt,
    Map,
    LacCap,
    LacPow,
}

impl EcoZone {
    pub const ALL: [EcoZone; 8] = [
        EcoZone::A0,
        EcoZone::A1,
        EcoZone::A2,
        EcoZone::Ant,
        EcoZone::AboveAnt,
        EcoZone::Map,
        EcoZone::LacCap,
        EcoZone::LacPow,
    ];

    /// Cejuela-Anta & Esteve-Lanao Table 2 zone score.
    pub fn score(self) -> f64 {
        match self {
            EcoZone::A0 => 1.0,
            EcoZone::A1 => 2.0,
            EcoZone::A2 => 3.0,
            EcoZone::Ant => 4.0,
            EcoZone::AboveAnt => 6.0,
            EcoZone::Map => 9.0,
            EcoZone::LacCap => 15.0,
            EcoZone::LacPow => 50.0,
        }
    }
}

/// A path-addressed draft problem, e.g. `blocks[1].steps[0].target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub path: String,
    pub message: String,
}

impl Issue {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}
