use super::{
    Block, IntensityClass, IntensityMetric, Issue, LengthUnit, MAX_EXPANDED_STEPS, Sport, Step,
    TargetRange, WorkoutDraft,
};

impl WorkoutDraft {
    /// Full validation, including the upload-time rule that repeated work
    /// intervals keep recovery between efforts.
    pub fn validate(&self) -> Vec<Issue> {
        self.validate_inner(true)
    }

    /// Validation for the structure mapper, which maps any structurally valid
    /// repeat verbatim (including recovery-free repeats captured from
    /// TrainingPeaks); upload paths call `validate` first.
    pub(super) fn validate_mapping(&self) -> Vec<Issue> {
        self.validate_inner(false)
    }

    fn validate_inner(&self, require_recovery: bool) -> Vec<Issue> {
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
        if self.primary_intensity == Some(IntensityMetric::Watt)
            && !matches!(self.sport, Some(Sport::Bike | Sport::Mtb))
        {
            issues.push(Issue::new(
                "primary_intensity",
                "absolute watts require bike or mtb sport",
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
                    let active_count = steps
                        .iter()
                        .filter(|step| step.intensity_class == IntensityClass::Active)
                        .count();
                    let has_rest = steps
                        .iter()
                        .any(|step| step.intensity_class == IntensityClass::Rest);
                    if *repetitions > 1 && active_count == 1 && !has_rest && require_recovery {
                        issues.push(Issue::new(
                            format!("blocks[{bi}].steps"),
                            "repeated work intervals require recovery between efforts",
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
        None if matches!(
            step.intensity_class,
            IntensityClass::Rest | IntensityClass::WarmUp | IntensityClass::CoolDown
        ) => {}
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
    // Percentage ceilings are OpenPeaks sanity limits, not TrainingPeaks limits: the
    // Workout Structure Object defines numeric percentages without a maximum.
    //  - % FTP = 1000: elite track sprint cycling reports 1729-2282 W laboratory peak power
    //    (https://www.tandfonline.com/doi/abs/10.1080/24748668.2005.11868345); even 2282 W
    //    against a low 250 W FTP is 912.8%.
    //  - % maximum HR = 100: the denominator is maximum heart rate by definition.
    //  - % threshold HR = 150: LT2 measured at 90.6 +/- 2.5% HRmax in 165 runners
    //    (https://pmc.ncbi.nlm.nih.gov/articles/PMC12354492/), so HRmax is about 110% of
    //    threshold; 150 leaves substantial individual headroom.
    //  - % threshold pace = 500: Bolt's world-record velocity was 12.32 m/s
    //    (https://www.mdpi.com/2306-5354/10/11/1254) against a recreational LT2 speed of
    //    about 3.8 m/s in the same Nuuttila study, a ratio of about 325%.
    let percentage_limit = match metric {
        Some(IntensityMetric::PercentOfFtp) => Some(("% FTP", 1000.0)),
        Some(IntensityMetric::PercentOfMaxHr) => Some(("% maximum HR", 100.0)),
        Some(IntensityMetric::PercentOfThresholdHr) => Some(("% threshold HR", 150.0)),
        Some(IntensityMetric::PercentOfThresholdPace) => Some(("% threshold pace", 500.0)),
        _ => None,
    };
    if let Some((label, limit)) = percentage_limit
        && target.max > limit
    {
        issues.push(Issue::new(
            format!("{path}.target"),
            format!("{label} target must not exceed {limit}"),
        ));
    }
    match metric {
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
