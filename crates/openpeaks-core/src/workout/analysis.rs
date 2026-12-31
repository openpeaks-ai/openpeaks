use serde::{Deserialize, Serialize};

use super::{
    Block, EcoZone, ExpandedStep, IntensityClass, Issue, LengthUnit, RecoveryKind, Sport, Step,
    WorkoutDraft,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftAnalysis {
    pub issues: Vec<Issue>,
    pub warnings: Vec<Issue>,
    pub metrics: SessionMetrics,
    pub total_length: Option<u64>,
    pub expanded_step_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMetrics {
    pub density: MetricValue,
    pub eco: MetricValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MetricRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MetricValue {
    Available { value: MetricRange, estimated: bool },
    Unavailable { reasons: Vec<String> },
}

impl WorkoutDraft {
    pub fn analyze(&self) -> DraftAnalysis {
        let issues = self.validate();
        let warnings = self.default_recovery_warnings();
        let expanded = self.expand();
        let (total_length, expanded_step_count) = match &expanded {
            Ok(steps) => (
                Some(
                    steps
                        .iter()
                        .map(|e| u64::from(e.step.length_value))
                        .sum::<u64>(),
                ),
                Some(steps.len()),
            ),
            Err(_) => (None, None),
        };
        let metrics = match &expanded {
            Ok(steps) => SessionMetrics {
                density: compute_density(self, steps),
                eco: compute_eco(self, steps),
            },
            Err(issue) => {
                let reason = format!("{}: {}", issue.path, issue.message);
                let unavailable = MetricValue::Unavailable {
                    reasons: vec![reason],
                };
                SessionMetrics {
                    density: unavailable.clone(),
                    eco: unavailable,
                }
            }
        };
        DraftAnalysis {
            issues,
            warnings,
            metrics,
            total_length,
            expanded_step_count,
        }
    }

    fn default_recovery_warnings(&self) -> Vec<Issue> {
        const MESSAGE: &str = "recovery was added automatically at one third of the work interval; review before upload";
        let mut warnings = Vec::new();
        for (block_index, block) in self.blocks.iter().enumerate() {
            match block {
                Block::Step(step) => {
                    if step.is_default_recovery {
                        warnings.push(Issue::new(format!("blocks[{block_index}]"), MESSAGE));
                    }
                }
                Block::Repeat { steps, .. } => {
                    for (step_index, step) in steps.iter().enumerate() {
                        if step.is_default_recovery {
                            warnings.push(Issue::new(
                                format!("blocks[{block_index}].steps[{step_index}]"),
                                MESSAGE,
                            ));
                        }
                    }
                }
            }
        }
        warnings
    }
}

fn unavailable(reasons: Vec<String>) -> MetricValue {
    MetricValue::Unavailable { reasons }
}

fn available(min: f64, max: f64, estimated: bool) -> MetricValue {
    MetricValue::Available {
        value: MetricRange { min, max },
        estimated,
    }
}

fn push_once(reasons: &mut Vec<String>, reason: String) {
    if !reasons.iter().any(|existing| existing == &reason) {
        reasons.push(reason);
    }
}

fn step_label(step: &Step) -> &str {
    let name = step.name.trim();
    if name.is_empty() {
        "Unnamed step"
    } else {
        name
    }
}

/// Human-readable step reference for metric reasons, matching the Builder's
/// timeline naming: step name plus block/step position.
fn step_reference(blocks: &[Block], block_index: usize, step_index: usize) -> String {
    let block_number = block_index + 1;
    match &blocks[block_index] {
        Block::Step(step) => format!("{} (block {block_number})", step_label(step)),
        Block::Repeat { steps, .. } => {
            let name = steps
                .get(step_index)
                .map(step_label)
                .unwrap_or("Unnamed step");
            format!("{name} (block {block_number}, step {})", step_index + 1)
        }
    }
}

/// Seconds range for a step plus whether the value is estimated. Missing or
/// invalid inputs append step-named reasons and return `None`.
fn step_seconds(step: &Step, path: &str, reasons: &mut Vec<String>) -> Option<(f64, f64, bool)> {
    match step.length_unit {
        LengthUnit::Second => {
            let value = f64::from(step.length_value);
            Some((value, value, step.open_duration))
        }
        LengthUnit::Meter => match &step.estimated_duration {
            None => {
                push_once(
                    reasons,
                    format!("{path}: distance step has no estimated duration"),
                );
                None
            }
            Some(range) => {
                if !range.min.is_finite()
                    || !range.max.is_finite()
                    || range.min < 0.0
                    || range.max < 0.0
                    || range.min > range.max
                {
                    push_once(reasons, format!("{path}: invalid estimated duration"));
                    None
                } else {
                    Some((range.min, range.max, true))
                }
            }
        },
    }
}

/// Whether expansion index `idx` is a Rest step directly following a non-Rest
/// step that carries a send-off interval (nominal recovery derived from it).
fn sendoff_recovery(expanded: &[ExpandedStep<'_>], idx: usize) -> bool {
    idx > 0
        && expanded[idx].step.intensity_class == IntensityClass::Rest
        && expanded[idx - 1].step.intensity_class != IntensityClass::Rest
        && expanded[idx - 1].step.send_off_seconds.is_some()
}

fn compute_density(draft: &WorkoutDraft, expanded: &[ExpandedStep<'_>]) -> MetricValue {
    if expanded.is_empty() {
        return unavailable(vec!["workout has no steps".to_owned()]);
    }
    let has_rest = expanded
        .iter()
        .any(|e| e.step.intensity_class == IntensityClass::Rest);
    if !has_rest {
        return available(0.0, 0.0, false);
    }

    if let Some(metric) = uniform_density(draft, expanded) {
        return metric;
    }

    // Only a trailing recovery after the final effort is excluded from density.
    let last_rest_idx = expanded
        .last()
        .filter(|e| e.step.intensity_class == IntensityClass::Rest)
        .map(|_| expanded.len() - 1);
    let mut reasons = Vec::new();
    let mut work_min = 0.0;
    let mut work_max = 0.0;
    let mut recovery_min = 0.0;
    let mut recovery_max = 0.0;
    let mut estimated = false;

    for (idx, exp) in expanded.iter().enumerate() {
        let is_rest = exp.step.intensity_class == IntensityClass::Rest;
        if is_rest && Some(idx) == last_rest_idx {
            continue;
        }
        let path = step_reference(&draft.blocks, exp.block_index, exp.step_index);
        let Some((min, max, est)) = step_seconds(exp.step, &path, &mut reasons) else {
            continue;
        };
        if est || (is_rest && sendoff_recovery(expanded, idx)) {
            estimated = true;
        }
        if is_rest {
            recovery_min += min;
            recovery_max += max;
        } else {
            work_min += min;
            work_max += max;
        }
    }

    if !reasons.is_empty() {
        return unavailable(reasons);
    }
    if work_min <= 0.0 || work_max <= 0.0 {
        return unavailable(vec!["work time is zero".to_owned()]);
    }
    let min = recovery_min / work_max;
    let max = recovery_max / work_min;
    if !min.is_finite() || !max.is_finite() || min < 0.0 || max < 0.0 {
        return unavailable(vec!["density is not finite".to_owned()]);
    }
    available(min, max, estimated)
}

/// The lecture's uniform-session formula rest/work for a lone
/// `Repeat(n, [work, rest])` block with exactly one work and one Rest step.
fn uniform_density(draft: &WorkoutDraft, expanded: &[ExpandedStep<'_>]) -> Option<MetricValue> {
    if draft.blocks.len() != 1 {
        return None;
    }
    let Block::Repeat { steps, .. } = &draft.blocks[0] else {
        return None;
    };
    if steps.len() != 2 {
        return None;
    }
    let rest_positions: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step.intensity_class == IntensityClass::Rest)
        .map(|(idx, _)| idx)
        .collect();
    if rest_positions.len() != 1 {
        return None;
    }
    let rest_idx = rest_positions[0];
    let work_idx = 1 - rest_idx;

    let mut reasons = Vec::new();
    let work = step_seconds(
        &steps[work_idx],
        &step_reference(&draft.blocks, 0, work_idx),
        &mut reasons,
    );
    let rest = step_seconds(
        &steps[rest_idx],
        &step_reference(&draft.blocks, 0, rest_idx),
        &mut reasons,
    );
    if !reasons.is_empty() {
        return Some(unavailable(reasons));
    }
    let (Some((work_min, work_max, work_est)), Some((rest_min, rest_max, rest_est))) = (work, rest)
    else {
        return Some(unavailable(vec!["missing step duration".to_owned()]));
    };
    if work_min <= 0.0 || work_max <= 0.0 {
        return Some(unavailable(vec!["work time is zero".to_owned()]));
    }
    let sendoff = expanded
        .iter()
        .enumerate()
        .any(|(idx, exp)| exp.step_index == rest_idx && sendoff_recovery(expanded, idx));
    let min = rest_min / work_max;
    let max = rest_max / work_min;
    if !min.is_finite() || !max.is_finite() || min < 0.0 || max < 0.0 {
        return Some(unavailable(vec!["density is not finite".to_owned()]));
    }
    Some(available(min, max, work_est || rest_est || sendoff))
}

fn sport_factor(sport: Option<Sport>) -> Option<f64> {
    match sport {
        Some(Sport::Run) => Some(1.0),
        Some(Sport::Swim) => Some(0.75),
        Some(Sport::Bike | Sport::Mtb) => Some(0.5),
        _ => None,
    }
}

/// ECO of time in the athlete's training zones, mapped to ECO zones by
/// position: index 0 (the lowest zone) is A0. Only five to seven zones fit that
/// mapping; `None` otherwise, without an ECO factor, or without any time.
pub(crate) fn eco_from_zone_seconds(sport: Sport, seconds: &[f64]) -> Option<f64> {
    let factor = sport_factor(Some(sport))?;
    if !(5..=7).contains(&seconds.len()) || seconds.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    Some(
        factor
            * seconds
                .iter()
                .zip(EcoZone::ALL)
                .map(|(seconds, zone)| seconds / 60.0 * zone.score())
                .sum::<f64>(),
    )
}

fn compute_eco(draft: &WorkoutDraft, expanded: &[ExpandedStep<'_>]) -> MetricValue {
    let mut reasons = Vec::new();
    let factor = match sport_factor(draft.sport) {
        Some(factor) => factor,
        None => {
            let reason = match draft.sport {
                Some(sport) => format!("sport {sport:?} has no ECO factor"),
                None => "sport is missing".to_owned(),
            };
            reasons.push(reason);
            0.0
        }
    };
    if expanded.is_empty() {
        push_once(&mut reasons, "workout has no steps".to_owned());
        return unavailable(reasons);
    }

    let mut min_total = 0.0;
    let mut max_total = 0.0;
    let mut estimated = false;

    for (idx, exp) in expanded.iter().enumerate() {
        let is_rest = exp.step.intensity_class == IntensityClass::Rest;
        let path = step_reference(&draft.blocks, exp.block_index, exp.step_index);
        if is_rest {
            match exp.step.recovery_kind {
                Some(RecoveryKind::Passive) => continue,
                None => {
                    push_once(
                        &mut reasons,
                        format!("{path}: recovery kind is unspecified"),
                    );
                    continue;
                }
                Some(RecoveryKind::Active) => {}
            }
        }

        let zone = match exp.step.eco_zone {
            Some(zone) => Some(zone),
            None => {
                push_once(&mut reasons, format!("{path}: missing ECO zone"));
                None
            }
        };
        let seconds = step_seconds(exp.step, &path, &mut reasons);
        let (Some(zone), Some((min, max, est))) = (zone, seconds) else {
            continue;
        };
        if est || (is_rest && sendoff_recovery(expanded, idx)) {
            estimated = true;
        }
        let score = zone.score();
        min_total += min / 60.0 * score * factor;
        max_total += max / 60.0 * score * factor;
    }

    if !reasons.is_empty() {
        return unavailable(reasons);
    }
    if !min_total.is_finite() || !max_total.is_finite() {
        return unavailable(vec!["ECO is not finite".to_owned()]);
    }
    available(min_total, max_total, estimated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workout::{Block, EcoZone, IntensityMetric, LengthMetric, TargetRange};
    use serde_json::json;

    fn range(min: f64, max: f64) -> Option<TargetRange> {
        Some(TargetRange { min, max })
    }

    fn step(
        name: &str,
        class: IntensityClass,
        unit: LengthUnit,
        value: u32,
        target_range: Option<TargetRange>,
    ) -> Step {
        Step {
            name: name.to_owned(),
            intensity_class: class,
            length_unit: unit,
            length_value: value,
            open_duration: false,
            target: target_range,
            cadence: None,
            estimated_duration: None,
            send_off_seconds: None,
            eco_zone: None,
            recovery_kind: None,
            is_default_recovery: false,
        }
    }

    fn draft(
        sport: Option<Sport>,
        primary_length: LengthMetric,
        intensity: Option<IntensityMetric>,
        blocks: Vec<Block>,
    ) -> WorkoutDraft {
        WorkoutDraft {
            title: "Analysis test".to_owned(),
            sport,
            description: None,
            primary_length,
            primary_intensity: intensity,
            blocks,
        }
    }

    fn bike_ftp(blocks: Vec<Block>) -> WorkoutDraft {
        draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            blocks,
        )
    }

    #[test]
    fn targetless_warmup_and_cooldown_validate_but_active_still_requires_target() {
        let ok = bike_ftp(vec![
            Block::Step(step(
                "Warm",
                IntensityClass::WarmUp,
                LengthUnit::Second,
                600,
                None,
            )),
            Block::Step(step(
                "Main",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                range(80.0, 90.0),
            )),
            Block::Step(step(
                "Cool",
                IntensityClass::CoolDown,
                LengthUnit::Second,
                600,
                None,
            )),
        ]);
        assert!(ok.validate().is_empty(), "{:?}", ok.validate());

        let bad = bike_ftp(vec![Block::Step(step(
            "Main",
            IntensityClass::Active,
            LengthUnit::Second,
            600,
            None,
        ))]);
        assert!(
            bad.validate()
                .iter()
                .any(|issue| issue.message == "every step requires an intensity target")
        );
    }

    fn available_range(value: &MetricValue) -> (f64, f64, bool) {
        match value {
            MetricValue::Available {
                value: MetricRange { min, max },
                estimated,
            } => (*min, *max, *estimated),
            MetricValue::Unavailable { reasons } => {
                panic!("expected available metric, got unavailable: {reasons:?}")
            }
        }
    }

    fn unavailable_reasons(value: &MetricValue) -> &[String] {
        match value {
            MetricValue::Unavailable { reasons } => reasons,
            MetricValue::Available { value, estimated } => {
                panic!("expected unavailable metric, got {value:?} estimated={estimated}")
            }
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn continuous_workout_has_zero_density() {
        let draft = bike_ftp(vec![
            Block::Step(step(
                "Warm up",
                IntensityClass::WarmUp,
                LengthUnit::Second,
                1200,
                range(45.0, 65.0),
            )),
            Block::Step(step(
                "Main",
                IntensityClass::Active,
                LengthUnit::Second,
                4800,
                range(56.0, 76.0),
            )),
            Block::Step(step(
                "Cool down",
                IntensityClass::CoolDown,
                LengthUnit::Second,
                1200,
                range(45.0, 65.0),
            )),
        ]);
        let analysis = draft.analyze();
        assert_eq!(analysis.expanded_step_count, Some(3));
        assert_eq!(analysis.total_length, Some(7200));
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        assert_eq!((min, max, estimated), (0.0, 0.0, false));
    }

    #[test]
    fn uniform_repeat_density_uses_rest_over_work() {
        let draft = bike_ftp(vec![Block::Repeat {
            repetitions: 4,
            steps: vec![
                step(
                    "Work",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    600,
                    range(80.0, 90.0),
                ),
                step(
                    "Rest",
                    IntensityClass::Rest,
                    LengthUnit::Second,
                    300,
                    range(50.0, 60.0),
                ),
            ],
        }]);
        assert!(draft.validate().is_empty());
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        assert_close(min, 0.5);
        assert_close(max, 0.5);
        assert!(!estimated);
    }

    #[test]
    fn mixed_layout_excludes_final_rest_only() {
        let draft = bike_ftp(vec![
            Block::Step(step(
                "Warm up",
                IntensityClass::Active,
                LengthUnit::Second,
                1200,
                range(80.0, 90.0),
            )),
            Block::Repeat {
                repetitions: 3,
                steps: vec![
                    step(
                        "Work",
                        IntensityClass::Active,
                        LengthUnit::Second,
                        600,
                        range(80.0, 90.0),
                    ),
                    step(
                        "Rest",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        300,
                        range(50.0, 60.0),
                    ),
                ],
            },
            Block::Step(step(
                "Final rest",
                IntensityClass::Rest,
                LengthUnit::Second,
                180,
                range(50.0, 60.0),
            )),
        ]);
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        // Work: 1200 + 3*600 = 3000. Counted rest: 3*300 = 900; final 180 excluded.
        assert_close(min, 0.3);
        assert_close(max, 0.3);
        assert!(!estimated);
    }

    #[test]
    fn sourced_swim_set_density() {
        let mut blocks = Vec::new();
        let sets = [
            (10_u32, 100_u32, 90.0, 15_u32),
            (5, 200, 180.0, 15),
            (3, 300, 270.0, 20),
        ];
        for (reps, meters, estimated, rest) in sets {
            let mut work = step(
                "Swim",
                IntensityClass::Active,
                LengthUnit::Meter,
                meters,
                range(90.0, 90.0),
            );
            work.estimated_duration = range(estimated, estimated);
            let rest_step = step(
                "Recovery",
                IntensityClass::Rest,
                LengthUnit::Second,
                rest,
                range(60.0, 60.0),
            );
            blocks.push(Block::Repeat {
                repetitions: reps,
                steps: vec![work, rest_step],
            });
        }
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            blocks,
        );
        let analysis = draft.analyze();
        assert!(analysis.expanded_step_count.is_some());
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        let expected = 265.0 / 2610.0;
        assert!((min - 0.101_533).abs() <= 1e-6);
        assert!((max - expected).abs() <= 1e-9);
        assert!(estimated);
        assert_eq!(analysis.expanded_step_count, Some(36));
        // Validation still reports the mixed distance/time units.
        assert!(!analysis.issues.is_empty());
    }

    #[test]
    fn missing_distance_estimate_makes_density_unavailable() {
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![
                    step(
                        "Swim",
                        IntensityClass::Active,
                        LengthUnit::Meter,
                        100,
                        range(90.0, 100.0),
                    ),
                    step(
                        "Rest",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        15,
                        range(60.0, 60.0),
                    ),
                ],
            }],
        );
        let analysis = draft.analyze();
        let reasons = unavailable_reasons(&analysis.metrics.density);
        assert!(
            reasons
                .iter()
                .any(|r| r == "Swim (block 1, step 1): distance step has no estimated duration"),
            "reasons: {reasons:?}"
        );
    }

    #[test]
    fn estimated_ranges_propagate_min_and_max() {
        let mut work = step(
            "Swim",
            IntensityClass::Active,
            LengthUnit::Meter,
            100,
            range(90.0, 100.0),
        );
        work.estimated_duration = range(80.0, 100.0);
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![
                    work,
                    step(
                        "Rest",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        20,
                        range(60.0, 60.0),
                    ),
                ],
            }],
        );
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        assert_close(min, 20.0 / 100.0);
        assert_close(max, 20.0 / 80.0);
        assert!(estimated);
    }

    #[test]
    fn non_finite_estimate_is_unavailable() {
        let mut work = step(
            "Swim",
            IntensityClass::Active,
            LengthUnit::Meter,
            100,
            range(90.0, 100.0),
        );
        work.estimated_duration = range(f64::NAN, 100.0);
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Step(work)],
        );
        let analysis = draft.analyze();
        // No Rest steps -> density rule answers 0 regardless of missing estimates.
        assert_eq!(
            available_range(&analysis.metrics.density),
            (0.0, 0.0, false)
        );
        let reasons = unavailable_reasons(&analysis.metrics.eco);
        assert!(
            reasons
                .iter()
                .any(|r| r.contains("Swim (block 1): invalid estimated duration")),
            "reasons: {reasons:?}"
        );
    }

    fn eco_step(class: IntensityClass, seconds: u32, zone: Option<EcoZone>) -> Step {
        let mut s = step("Step", class, LengthUnit::Second, seconds, range(2.0, 2.0));
        s.eco_zone = zone;
        s
    }

    #[test]
    fn eco_published_swim_example() {
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![
                Block::Step(eco_step(IntensityClass::Active, 1200, Some(EcoZone::A0))),
                Block::Step(eco_step(IntensityClass::Active, 1200, Some(EcoZone::Ant))),
            ],
        );
        assert!(draft.validate().is_empty());
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.eco);
        assert_close(min, 75.0);
        assert_close(max, 75.0);
        assert!(!estimated);
    }

    #[test]
    fn eco_sport_factors_and_blocks() {
        let bike = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(eco_step(
                IntensityClass::Active,
                7200,
                Some(EcoZone::A0),
            ))],
        );
        assert_close(available_range(&bike.analyze().metrics.eco).0, 60.0);

        let run = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(eco_step(
                IntensityClass::Active,
                3600,
                Some(EcoZone::A0),
            ))],
        );
        assert_close(available_range(&run.analyze().metrics.eco).0, 60.0);

        let bike_repeat = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![eco_step(IntensityClass::Active, 900, Some(EcoZone::Ant))],
            }],
        );
        assert_close(available_range(&bike_repeat.analyze().metrics.eco).0, 60.0);

        let intervals = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![
                Block::Step(eco_step(IntensityClass::WarmUp, 1200, Some(EcoZone::A0))),
                Block::Step(eco_step(IntensityClass::Active, 4800, Some(EcoZone::A2))),
                Block::Step(eco_step(IntensityClass::CoolDown, 1200, Some(EcoZone::A0))),
            ],
        );
        let analysis = intervals.analyze();
        assert_close(available_range(&analysis.metrics.eco).0, 140.0);
        assert_eq!(
            available_range(&analysis.metrics.density),
            (0.0, 0.0, false)
        );
    }

    #[test]
    fn eco_all_zone_weights_exact() {
        let expected_scores = [1.0, 2.0, 3.0, 4.0, 6.0, 9.0, 15.0, 50.0];
        for (zone, expected_score) in EcoZone::ALL.into_iter().zip(expected_scores) {
            let draft = draft(
                Some(Sport::Run),
                LengthMetric::Duration,
                Some(IntensityMetric::Rpe),
                vec![Block::Step(eco_step(
                    IntensityClass::Active,
                    3600,
                    Some(zone),
                ))],
            );
            let analysis = draft.analyze();
            let (min, max, _) = available_range(&analysis.metrics.eco);
            assert_close(min, 60.0 * expected_score);
            assert_close(max, 60.0 * expected_score);
        }
    }

    #[test]
    fn eco_active_recovery_counts_and_passive_is_excluded() {
        let mut active = eco_step(IntensityClass::Rest, 300, Some(EcoZone::A1));
        active.recovery_kind = Some(RecoveryKind::Active);
        let mut passive = eco_step(IntensityClass::Rest, 300, Some(EcoZone::A2));
        passive.recovery_kind = Some(RecoveryKind::Passive);
        let draft = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![
                Block::Step(eco_step(IntensityClass::Active, 600, Some(EcoZone::A0))),
                Block::Step(active),
                Block::Step(passive),
            ],
        );
        assert!(draft.validate().is_empty());
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.eco);
        // 10 min * 1 + 5 min * 2 = 20; passive rest excluded.
        assert_close(min, 20.0);
        assert_close(max, 20.0);
        assert!(!estimated);
    }

    #[test]
    fn eco_unavailable_reasons() {
        // Missing zone.
        let missing_zone = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(eco_step(IntensityClass::Active, 600, None))],
        );
        let reasons = unavailable_reasons(&missing_zone.analyze().metrics.eco).to_vec();
        assert!(
            reasons
                .iter()
                .any(|r| r == "Step (block 1): missing ECO zone"),
            "reasons: {reasons:?}"
        );

        // Unknown recovery kind on a Rest step.
        let mut unknown_rest = eco_step(IntensityClass::Rest, 300, Some(EcoZone::A0));
        unknown_rest.recovery_kind = None;
        let unknown = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![
                Block::Step(eco_step(IntensityClass::Active, 600, Some(EcoZone::A0))),
                Block::Step(unknown_rest),
            ],
        );
        let reasons = unavailable_reasons(&unknown.analyze().metrics.eco).to_vec();
        assert!(
            reasons
                .iter()
                .any(|r| r == "Step (block 2): recovery kind is unspecified"),
            "reasons: {reasons:?}"
        );

        // Missing distance estimate.
        let mut distance_step = step(
            "Swim",
            IntensityClass::Active,
            LengthUnit::Meter,
            100,
            range(95.0, 100.0),
        );
        distance_step.eco_zone = Some(EcoZone::A0);
        let missing_distance = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Step(distance_step)],
        );
        let reasons = unavailable_reasons(&missing_distance.analyze().metrics.eco).to_vec();
        assert!(
            reasons
                .iter()
                .any(|r| r == "Swim (block 1): distance step has no estimated duration"),
            "reasons: {reasons:?}"
        );

        // Unsupported sport.
        let unsupported = draft(
            Some(Sport::Rowing),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(eco_step(
                IntensityClass::Active,
                3600,
                Some(EcoZone::A0),
            ))],
        );
        let reasons = unavailable_reasons(&unsupported.analyze().metrics.eco).to_vec();
        assert!(
            reasons.iter().any(|r| r.contains("Rowing")),
            "reasons: {reasons:?}"
        );

        // Missing sport.
        let no_sport = draft(
            None,
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(eco_step(
                IntensityClass::Active,
                3600,
                Some(EcoZone::A0),
            ))],
        );
        let reasons = unavailable_reasons(&no_sport.analyze().metrics.eco).to_vec();
        assert!(
            reasons.iter().any(|r| r.contains("sport")),
            "reasons: {reasons:?}"
        );
    }

    #[test]
    fn eco_reasons_deduplicated_per_original_step_path() {
        let mut rest = step(
            "Rest",
            IntensityClass::Rest,
            LengthUnit::Second,
            300,
            range(50.0, 60.0),
        );
        rest.recovery_kind = None;
        let draft = bike_ftp(vec![Block::Repeat {
            repetitions: 3,
            steps: vec![
                step(
                    "Work",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    600,
                    range(80.0, 90.0),
                ),
                rest,
            ],
        }]);
        let analysis = draft.analyze();
        let reasons = unavailable_reasons(&analysis.metrics.eco);
        assert_eq!(reasons.len(), 2, "reasons: {reasons:?}");
        assert_eq!(
            reasons
                .iter()
                .filter(|r| r.contains("Work (block 1, step 1)"))
                .count(),
            1
        );
        assert_eq!(
            reasons
                .iter()
                .filter(|r| r.contains("Rest (block 1, step 2)"))
                .count(),
            1
        );
    }

    #[test]
    fn send_off_recovery_marks_estimates() {
        let mut work = step(
            "Sprint",
            IntensityClass::Active,
            LengthUnit::Second,
            20,
            range(10.0, 10.0),
        );
        work.send_off_seconds = Some(240);
        work.eco_zone = Some(EcoZone::Ant);
        let mut rest = step(
            "Recovery",
            IntensityClass::Rest,
            LengthUnit::Second,
            220,
            range(5.0, 5.0),
        );
        rest.recovery_kind = Some(RecoveryKind::Active);
        rest.eco_zone = Some(EcoZone::A0);
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Repeat {
                repetitions: 8,
                steps: vec![work, rest],
            }],
        );
        assert!(draft.validate().is_empty());
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.density);
        assert_close(min, 11.0);
        assert_close(max, 11.0);
        assert!(estimated);
        let (eco_min, _, eco_estimated) = available_range(&analysis.metrics.eco);
        assert_close(eco_min, 20.0);
        assert!(eco_estimated);
    }

    #[test]
    fn open_duration_eco_is_estimated() {
        let mut open = step(
            "Open",
            IntensityClass::Active,
            LengthUnit::Second,
            1200,
            range(2.0, 2.0),
        );
        open.open_duration = true;
        open.eco_zone = Some(EcoZone::A0);
        let draft = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(open)],
        );
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.eco);
        assert_close(min, 20.0);
        assert_close(max, 20.0);
        assert!(estimated);
    }

    #[test]
    fn estimated_distance_range_propagates_eco_range() {
        let mut distance_step = step(
            "Run",
            IntensityClass::Active,
            LengthUnit::Meter,
            1000,
            range(90.0, 100.0),
        );
        distance_step.estimated_duration = range(600.0, 1200.0);
        distance_step.eco_zone = Some(EcoZone::A0);
        let draft = draft(
            Some(Sport::Run),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Step(distance_step)],
        );
        assert!(draft.validate().is_empty());
        let analysis = draft.analyze();
        let (min, max, estimated) = available_range(&analysis.metrics.eco);
        assert_close(min, 10.0);
        assert_close(max, 20.0);
        assert!(estimated);
    }

    #[test]
    fn metrics_computed_even_with_validation_issues() {
        let mut work = step(
            "Work",
            IntensityClass::Active,
            LengthUnit::Second,
            600,
            range(80.0, 90.0),
        );
        work.eco_zone = Some(EcoZone::A0);
        let mut draft_with_issue = bike_ftp(vec![Block::Step(work)]);
        draft_with_issue.title = String::new();
        let analysis = draft_with_issue.analyze();
        assert!(!analysis.issues.is_empty());
        assert_eq!(
            available_range(&analysis.metrics.density),
            (0.0, 0.0, false)
        );
        assert_close(available_range(&analysis.metrics.eco).0, 5.0);
        // Serialized analysis shape matches the contract tag.
        let serialized = serde_json::to_value(&analysis).unwrap();
        assert_eq!(
            serialized["metrics"]["density"]["status"],
            json!("available")
        );
        assert!(analysis.total_length.is_some());
    }
}
