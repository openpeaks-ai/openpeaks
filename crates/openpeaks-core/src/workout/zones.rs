//! Athlete-configured training zones, normalized to the draft's numeric
//! target metrics so a zone reference can be copied verbatim into a step.

use serde::{Deserialize, Serialize};

use super::{IntensityMetric, Sport, TargetRange};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneFamily {
    Power,
    HeartRate,
    Pace,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AthleteZone {
    /// Normalized label: "1", "2", "5a", ...
    pub id: String,
    /// Original TrainingPeaks label.
    pub label: String,
    pub target: TargetRange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AthleteZoneSet {
    /// `None` is the TrainingPeaks Default group (`workoutTypeId` 0).
    pub sport: Option<Sport>,
    pub family: ZoneFamily,
    pub primary_intensity: IntensityMetric,
    pub zones: Vec<AthleteZone>,
}

/// Normalizes a zone label or prompt token: trim, lowercase, strip a leading
/// `zone`/`zona`/`z`, then take the token before whitespace or `:`. `None`
/// when nothing alphanumeric remains.
pub fn normalize_zone_id(label: &str) -> Option<String> {
    let lowered = label.trim().to_lowercase();
    let rest = ["zone", "zona", "z"]
        .iter()
        .find_map(|prefix| lowered.strip_prefix(prefix))
        .unwrap_or(&lowered)
        .trim_start();
    let token = rest.split(|c: char| c.is_whitespace() || c == ':').next()?;
    let id = token.trim_end_matches([',', '.', ';']);
    (!id.is_empty() && id.chars().all(char::is_alphanumeric)).then(|| id.to_owned())
}
