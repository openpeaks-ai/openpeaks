use super::{
    Block, IntensityMetric, Issue, LengthUnit, MAX_EXPANDED_STEPS, Step, TargetRange, WorkoutDraft,
};

impl WorkoutDraft {
    pub fn validate(&self) -> Vec<Issue> {
        let mut issues = Vec::new();

        let title = self.title.trim();
        if title.is_empty() {
            issues.push(Issue::new("title", "title must not be empty"));
        } else if title.chars().count() > 500 {
            issues.push(Issue::new("title", "title must be at most 500 characters"));
        }

        if self.sport.is_none() {
            issues.push(Issue::new("sport", "sport is required"));
        }
        if self.primary_intensity.is_none() {
            issues.push(Issue::new(
                "primary_intensity",
                "primary intensity metric is required",
            ));
        }
        // Live evidence: TrainingPeaks answers 400 "Workout structure is invalid"
        // for an absolute-watt structure, and its own builder stores power as %FTP.
        if self.primary_intensity == Some(IntensityMetric::Watt) {
            issues.push(Issue::new(
                "primary_intensity",
                "TrainingPeaks does not accept absolute-watt structured workouts; convert the targets to % FTP using the athlete's FTP before uploading",
            ));
        }

        if self.blocks.is_empty() || self.blocks.len() > 50 {
            issues.push(Issue::new(
                "blocks",
                "workout must have 1 to 50 top-level blocks",
            ));
        }

        let primary_unit = self.primary_length.unit();
        for (bi, block) in self.blocks.iter().enumerate() {
            match block {
                Block::Step(step) => {
                    validate_step(
                        step,
                        &format!("blocks[{bi}]"),
                        primary_unit,
                        self.primary_intensity,
                        self.sport.map(|s| s.accepts_cadence()),
                        &mut issues,
                    );
                }
                Block::Repeat { repetitions, steps } => {
                    if !(1..=100).contains(repetitions) {
                        issues.push(Issue::new(
                            format!("blocks[{bi}].repetitions"),
                            "repetitions must be between 1 and 100",
                        ));
                    }
                    if steps.is_empty() || steps.len() > 20 {
                        issues.push(Issue::new(
                            format!("blocks[{bi}].steps"),
                            "repeat must contain 1 to 20 steps",
                        ));
                    }
                    for (si, step) in steps.iter().enumerate() {
                        validate_step(
                            step,
                            &format!("blocks[{bi}].steps[{si}]"),
                            primary_unit,
                            self.primary_intensity,
                            self.sport.map(|s| s.accepts_cadence()),
                            &mut issues,
                        );
                    }
                }
            }
        }

        let expanded: u64 = self
            .blocks
            .iter()
            .map(|block| match block {
                Block::Step(_) => 1,
                Block::Repeat { repetitions, steps } => {
                    u64::from(*repetitions) * steps.len() as u64
                }
            })
            .sum();
        if expanded > MAX_EXPANDED_STEPS as u64 {
            issues.push(Issue::new(
                "blocks",
                format!("workout expands to {expanded} steps, more than {MAX_EXPANDED_STEPS}"),
            ));
        }

        issues
    }
}

fn validate_step(
    step: &Step,
    path: &str,
    primary_unit: LengthUnit,
    metric: Option<IntensityMetric>,
    cadence_sport: Option<bool>,
    issues: &mut Vec<Issue>,
) {
    if step.length_unit != primary_unit {
        issues.push(Issue::new(
            format!("{path}.length_unit"),
            "step length unit must match the workout primary length",
        ));
    }
    let max_length = match step.length_unit {
        LengthUnit::Second => 86_400,
        LengthUnit::Meter => 1_000_000,
    };
    if step.length_value == 0 || step.length_value > max_length {
        issues.push(Issue::new(
            format!("{path}.length_value"),
            format!("step length must be between 1 and {max_length}"),
        ));
    }

    match &step.target {
        None => issues.push(Issue::new(
            format!("{path}.target"),
            "every step requires an intensity target",
        )),
        Some(target) => validate_target(target, path, metric, issues),
    }

    if let Some(cadence) = &step.cadence {
        if cadence_sport == Some(false) {
            issues.push(Issue::new(
                format!("{path}.cadence"),
                "cadence is not supported for this sport",
            ));
        }
        validate_cadence(cadence, path, issues);
    }
}

fn validate_target(
    target: &TargetRange,
    path: &str,
    metric: Option<IntensityMetric>,
    issues: &mut Vec<Issue>,
) {
    if !target.min.is_finite() || !target.max.is_finite() {
        issues.push(Issue::new(
            format!("{path}.target"),
            "target values must be finite",
        ));
        return;
    }
    if target.min < 0.0 || target.max < 0.0 {
        issues.push(Issue::new(
            format!("{path}.target"),
            "target values must not be negative",
        ));
    }
    if target.min > target.max {
        issues.push(Issue::new(
            format!("{path}.target"),
            "target min must not exceed target max",
        ));
    }
    match metric {
        Some(m) if m.is_percentage() => {
            if target.max > 300.0 {
                issues.push(Issue::new(
                    format!("{path}.target"),
                    "percentage target must not exceed 300",
                ));
            }
        }
        Some(IntensityMetric::Watt) => {
            if target.max > 4000.0 {
                issues.push(Issue::new(
                    format!("{path}.target"),
                    "watt target must not exceed 4000",
                ));
            }
        }
        Some(IntensityMetric::Rpe) => {
            if target.min < 0.0
                || target.max > 10.0
                || target.min.fract() != 0.0
                || target.max.fract() != 0.0
            {
                issues.push(Issue::new(
                    format!("{path}.target"),
                    "RPE target must be whole numbers between 0 and 10",
                ));
            }
        }
        Some(_) | None => {}
    }
}

fn validate_cadence(cadence: &TargetRange, path: &str, issues: &mut Vec<Issue>) {
    if !cadence.min.is_finite() || !cadence.max.is_finite() {
        issues.push(Issue::new(
            format!("{path}.cadence"),
            "cadence values must be finite",
        ));
        return;
    }
    if cadence.min < 0.0 || cadence.max < 0.0 {
        issues.push(Issue::new(
            format!("{path}.cadence"),
            "cadence values must not be negative",
        ));
    }
    if cadence.min > cadence.max {
        issues.push(Issue::new(
            format!("{path}.cadence"),
            "cadence min must not exceed cadence max",
        ));
    }
    if cadence.max > 300.0 {
        issues.push(Issue::new(
            format!("{path}.cadence"),
            "cadence must not exceed 300",
        ));
    }
}
