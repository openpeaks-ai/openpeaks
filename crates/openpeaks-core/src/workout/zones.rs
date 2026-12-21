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

/// The athlete's threshold-pace zones that fill targetless warm-up, cool-down
/// and rest steps.
#[derive(Debug, Clone, Copy, Default)]
pub struct PaceZoneDefaults {
    pub zone_one: Option<TargetRange>,
    pub zone_two: Option<TargetRange>,
}

/// The athlete's Zone 1 and Zone 2 threshold-pace targets for `sport`.
///
/// Picks the pace set whose sport equals `sport`; only when none exists, the
/// default (`sport: None`) set. Zones are the exact ids "1" and "2", except for
/// Run on a wholly named set ("Recovery Run", ...), where they are the two
/// slowest bands.
pub fn pace_zone_defaults(zones: &[AthleteZoneSet], sport: Option<Sport>) -> PaceZoneDefaults {
    let mut pace_sets = zones.iter().filter(|set| {
        set.family == ZoneFamily::Pace
            && set.primary_intensity == IntensityMetric::PercentOfThresholdPace
    });
    let Some(chosen) = sport
        .and_then(|sport| pace_sets.clone().find(|set| set.sport == Some(sport)))
        .or_else(|| pace_sets.find(|set| set.sport.is_none()))
    else {
        return PaceZoneDefaults::default();
    };
    let named = chosen
        .zones
        .iter()
        .all(|zone| !zone.id.starts_with(|c: char| c.is_ascii_digit()));
    if sport == Some(Sport::Run) && named {
        let mut targets: Vec<TargetRange> = chosen.zones.iter().map(|zone| zone.target).collect();
        targets.sort_by(|a, b| a.min.total_cmp(&b.min).then(a.max.total_cmp(&b.max)));
        return PaceZoneDefaults {
            zone_one: targets.first().copied(),
            zone_two: targets.get(1).copied(),
        };
    }
    let exact = |id: &str| {
        chosen
            .zones
            .iter()
            .find(|zone| zone.id == id)
            .map(|zone| zone.target)
    };
    PaceZoneDefaults {
        zone_one: exact("1"),
        zone_two: exact("2"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(id: &str, min: f64, max: f64) -> AthleteZone {
        AthleteZone {
            id: id.to_owned(),
            label: format!("Zone {id}"),
            target: TargetRange { min, max },
        }
    }

    fn set(sport: Option<Sport>, zones: Vec<AthleteZone>) -> AthleteZoneSet {
        AthleteZoneSet {
            sport,
            family: ZoneFamily::Pace,
            primary_intensity: IntensityMetric::PercentOfThresholdPace,
            zones,
        }
    }

    #[test]
    fn pace_zone_defaults_use_exact_ids_and_rank_only_named_run_sets() {
        let run = set(
            Some(Sport::Run),
            vec![
                zone("1a", 1.0, 2.0),
                zone("2", 50.0, 70.0),
                zone("2a", 3.0, 4.0),
                zone("1", 0.0, 50.0),
            ],
        );
        // Named zones, as in athlete settings that do not number them.
        let default = set(
            None,
            vec![
                zone("recovery", 56.0, 72.0),
                zone("endurance", 72.0, 91.0),
                zone("steady", 91.0, 97.0),
            ],
        );
        let both = [default.clone(), run.clone()];
        let ranges = |zones: &[AthleteZoneSet], sport| {
            let defaults = pace_zone_defaults(zones, sport);
            let pair = |target: Option<TargetRange>| target.map(|t| (t.min, t.max));
            (pair(defaults.zone_one), pair(defaults.zone_two))
        };
        let run_ranges = (Some((0.0, 50.0)), Some((50.0, 70.0)));
        let default_ranges = (Some((56.0, 72.0)), Some((72.0, 91.0)));

        assert_eq!(ranges(&both, Some(Sport::Run)), run_ranges);
        // A named default set is ranked for Run only.
        let named_only = std::slice::from_ref(&default);
        assert_eq!(ranges(named_only, Some(Sport::Run)), default_ranges);
        assert_eq!(ranges(named_only, Some(Sport::Bike)), (None, None));
        assert_eq!(ranges(named_only, None), (None, None));
        // Numbered sets never substitute "1a"/"2a" for a missing exact id.
        let lettered = set(
            Some(Sport::Run),
            vec![zone("1a", 1.0, 2.0), zone("2a", 3.0, 4.0)],
        );
        assert_eq!(ranges(&[lettered], Some(Sport::Run)), (None, None));
        assert_eq!(ranges(std::slice::from_ref(&run), None), (None, None));
        // A chosen sport set does not fall through to the default set.
        let run_empty = set(Some(Sport::Run), Vec::new());
        assert_eq!(
            ranges(&[default, run_empty], Some(Sport::Run)),
            (None, None)
        );
        // Non-pace sets are never candidates.
        let mut hr = run;
        hr.family = ZoneFamily::HeartRate;
        hr.primary_intensity = IntensityMetric::PercentOfThresholdHr;
        assert_eq!(ranges(&[hr], Some(Sport::Run)), (None, None));
    }
}
