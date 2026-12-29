use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::CoreError;

use super::{
    AthleteZoneSet, Block, IntensityClass, IntensityMetric, Issue, LengthUnit, PaceZoneDefaults,
    Sport, Step, TargetRange, WorkoutDraft, pace_zone_defaults,
};

pub const MAX_EXPANDED_STEPS: usize = 1000;

#[derive(Debug, Clone, Copy)]
pub struct ExpandedStep<'a> {
    pub block_index: usize,
    pub step_index: usize,
    pub step: &'a Step,
}

fn block_steps(block: &Block) -> &[Step] {
    match block {
        Block::Step(step) => std::slice::from_ref(step),
        Block::Repeat { steps, .. } => steps,
    }
}

fn expanded_step_count(blocks: &[Block]) -> u64 {
    blocks
        .iter()
        .map(|block| match block {
            Block::Step(_) => 1,
            Block::Repeat { repetitions, steps } => u64::from(*repetitions) * steps.len() as u64,
        })
        .sum()
}

impl WorkoutDraft {
    pub fn expand(&self) -> Result<Vec<ExpandedStep<'_>>, Issue> {
        let count = expanded_step_count(&self.blocks);
        if count > MAX_EXPANDED_STEPS as u64 {
            return Err(Issue::new(
                "blocks",
                format!("expanded workout has {count} steps, more than {MAX_EXPANDED_STEPS}"),
            ));
        }
        let capacity = usize::try_from(count).unwrap_or(0);
        let mut expanded = Vec::with_capacity(capacity);
        for (block_index, block) in self.blocks.iter().enumerate() {
            match block {
                Block::Step(step) => expanded.push(ExpandedStep {
                    block_index,
                    step_index: 0,
                    step,
                }),
                Block::Repeat { repetitions, steps } => {
                    for _ in 0..*repetitions {
                        for (step_index, step) in steps.iter().enumerate() {
                            expanded.push(ExpandedStep {
                                block_index,
                                step_index,
                                step,
                            });
                        }
                    }
                }
            }
        }
        Ok(expanded)
    }

    pub fn total_length(&self) -> Option<u64> {
        let expanded = self.expand().ok()?;
        Some(
            expanded
                .iter()
                .map(|expanded_step| u64::from(expanded_step.step.length_value))
                .sum(),
        )
    }
}

fn enum_str<T: Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn number(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0 {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

const WATT_FTP_REQUIRED: &str =
    "set the athlete's Bike Power threshold in TrainingPeaks to upload absolute-watt targets";

fn wire_metric(metric: IntensityMetric) -> &'static str {
    match metric {
        IntensityMetric::PercentOfFtp => "percentOfFtp",
        IntensityMetric::PercentOfMaxHr => "percentOfMaxHr",
        IntensityMetric::PercentOfThresholdHr => "percentOfThresholdHr",
        IntensityMetric::PercentOfThresholdPace => "percentOfThresholdPace",
        IntensityMetric::Rpe => "rpe",
        IntensityMetric::Watt => "percentOfFtp",
    }
}

fn valid_watt_ftp(metric: IntensityMetric, ftp_watts: Option<f64>) -> Result<Option<f64>, Issue> {
    if metric != IntensityMetric::Watt {
        return Ok(None);
    }
    match ftp_watts {
        Some(ftp) if ftp.is_finite() && ftp > 0.0 => Ok(Some(ftp)),
        _ => Err(Issue::new("primary_intensity", WATT_FTP_REQUIRED)),
    }
}

/// A warm-up, cool-down or rest step with no stated target: upload fills in a default.
fn is_targetless_default_step(step: &Step) -> bool {
    step.target.is_none()
        && matches!(
            step.intensity_class,
            IntensityClass::WarmUp | IntensityClass::CoolDown | IntensityClass::Rest
        )
}

/// True when upload needs the athlete's pace zones: a threshold-pace draft with
/// at least one targetless warm-up, cool-down or rest step.
pub(crate) fn needs_pace_zone_defaults(draft: &WorkoutDraft) -> bool {
    draft.primary_intensity == Some(IntensityMetric::PercentOfThresholdPace)
        && draft
            .blocks
            .iter()
            .flat_map(block_steps)
            .any(is_targetless_default_step)
}

/// The default target for a warm-up, cool-down or rest step with no stated target.
///
/// Run threshold-pace warm-ups and cool-downs span the athlete's Zone 1 through the
/// middle of Zone 2; without zones, 0-83% (half of Friel's 78-88% speed Zone 2).
/// Other threshold-pace steps use the athlete's Zone 1; without it, Run uses 0-78%
/// (Friel's Zone 1) and other sports the reciprocal of the 110-120 pace-time values
/// (the wire metric is speed-based). Every other metric uses a fixed zone-1 range.
fn tp_targetless_default(
    step: &Step,
    sport: Option<Sport>,
    metric: IntensityMetric,
    pace_zones: PaceZoneDefaults,
) -> Option<TargetRange> {
    if !is_targetless_default_step(step) {
        return None;
    }
    if metric == IntensityMetric::PercentOfThresholdPace {
        let run = sport == Some(Sport::Run);
        if run
            && matches!(
                step.intensity_class,
                IntensityClass::WarmUp | IntensityClass::CoolDown
            )
        {
            // TrainingPeaks zone sets are complete: both zones exist or neither does.
            return Some(match (pace_zones.zone_one, pace_zones.zone_two) {
                (Some(one), Some(two)) => TargetRange {
                    min: one.min,
                    max: (two.min + two.max) / 2.0,
                },
                _ => TargetRange {
                    min: 0.0,
                    max: 83.0,
                },
            });
        }
        if let Some(zone_one) = pace_zones.zone_one {
            return Some(zone_one);
        }
        if run {
            return Some(TargetRange {
                min: 0.0,
                max: 78.0,
            });
        }
    }
    let (min, max) = match metric {
        IntensityMetric::PercentOfFtp | IntensityMetric::Watt => (40.0, 50.0),
        IntensityMetric::PercentOfMaxHr => (50.0, 60.0),
        IntensityMetric::PercentOfThresholdHr => (80.0, 85.0),
        IntensityMetric::PercentOfThresholdPace => (10000.0 / 120.0, 10000.0 / 110.0),
        IntensityMetric::Rpe => (1.0, 2.0),
    };
    Some(TargetRange { min, max })
}

/// One targetless warm-up, cool-down or rest step and the default target
/// upload will supply for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetlessDefaultTarget {
    pub block: usize,
    pub step: usize,
    pub text: Option<String>,
    pub is_default: bool,
}

/// Lists every targetless warm-up, cool-down and rest step in `draft` with the
/// concrete default upload uses for the athlete. `zones == None` means the
/// athlete context could not be loaded, so every `text` is `None`.
pub fn targetless_default_targets(
    draft: &WorkoutDraft,
    zones: Option<&[AthleteZoneSet]>,
    ftp_watts: Option<f64>,
) -> Vec<TargetlessDefaultTarget> {
    let pace_zones = zones
        .map(|zones| pace_zone_defaults(zones, draft.sport))
        .unwrap_or_default();
    let metric = draft.primary_intensity;
    let mut targets = Vec::new();
    let mut push = |block: usize, step_index: usize, step: &Step| {
        if !is_targetless_default_step(step) {
            return;
        }
        let text = zones.and_then(|_| {
            let metric = metric?;
            let range = tp_targetless_default(step, draft.sport, metric, pace_zones)?;
            targetless_default_text(metric, range, ftp_watts)
        });
        targets.push(TargetlessDefaultTarget {
            block,
            step: step_index,
            text,
            is_default: true,
        });
    };
    for (block_index, block) in draft.blocks.iter().enumerate() {
        match block {
            Block::Step(step) => push(block_index, 0, step),
            Block::Repeat { steps, .. } => {
                for (step_index, step) in steps.iter().enumerate() {
                    push(block_index, step_index, step);
                }
            }
        }
    }
    targets
}

fn targetless_default_text(
    metric: IntensityMetric,
    range: TargetRange,
    ftp_watts: Option<f64>,
) -> Option<String> {
    let (min, max) = match metric {
        IntensityMetric::Watt => {
            let ftp = ftp_watts.filter(|ftp| ftp.is_finite() && *ftp > 0.0)?;
            (range.min * ftp / 100.0, range.max * ftp / 100.0)
        }
        _ => (range.min, range.max),
    };
    let range_text = format_default_range(min, max);
    let suffix = match metric {
        IntensityMetric::PercentOfFtp => "% FTP",
        IntensityMetric::PercentOfMaxHr => "% max HR",
        IntensityMetric::PercentOfThresholdHr => "% threshold HR",
        IntensityMetric::PercentOfThresholdPace => "% threshold pace",
        IntensityMetric::Rpe => " RPE",
        IntensityMetric::Watt => " W",
    };
    Some(format!("{range_text}{suffix}"))
}

fn format_default_range(min: f64, max: f64) -> String {
    let lo = format_default_number(min);
    let hi = format_default_number(max);
    if min == 0.0 && max > 0.0 {
        format!("up to {hi}")
    } else if lo == hi {
        lo
    } else {
        format!("{lo}–{hi}")
    }
}

fn format_default_number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn inner_step(
    step: &Step,
    sport: Option<Sport>,
    metric: IntensityMetric,
    ftp_watts: Option<f64>,
    pace_zones: PaceZoneDefaults,
) -> Value {
    let mut targets = Vec::new();
    if let Some(default) = tp_targetless_default(step, sport, metric, pace_zones) {
        let mut entry = Map::new();
        entry.insert("minValue".to_owned(), number(default.min));
        entry.insert("maxValue".to_owned(), number(default.max));
        targets.push(Value::Object(entry));
    }
    if let Some(target) = step.target {
        let (min, max) = match (metric, ftp_watts) {
            // Unit-less wire targets: watt drafts convert to percentOfFtp only here.
            (IntensityMetric::Watt, Some(ftp)) => {
                (target.min / ftp * 100.0, target.max / ftp * 100.0)
            }
            _ => (target.min, target.max),
        };
        // Unit-less: the target inherits primaryIntensityMetric (real builder capture).
        let mut entry = Map::new();
        entry.insert("minValue".to_owned(), number(min));
        entry.insert("maxValue".to_owned(), number(max));
        targets.push(Value::Object(entry));
    }
    if let Some(cadence) = step.cadence {
        let mut entry = Map::new();
        entry.insert("unit".to_owned(), json!("roundOrStridePerMinute"));
        entry.insert("minValue".to_owned(), number(cadence.min));
        entry.insert("maxValue".to_owned(), number(cadence.max));
        targets.push(Value::Object(entry));
    }
    let unit = match step.length_unit {
        LengthUnit::Second => "second",
        LengthUnit::Meter => "meter",
    };
    json!({
        "name": step.name,
        "type": "step",
        "length": {
            "value": step.length_value,
            "unit": unit,
        },
        "targets": targets,
        "intensityClass": enum_str(step.intensity_class),
        "openDuration": step.open_duration,
    })
}

fn polyline_intensity(
    step: &Step,
    sport: Option<Sport>,
    metric: IntensityMetric,
    ftp_watts: Option<f64>,
    pace_zones: PaceZoneDefaults,
) -> f64 {
    if let Some(default) = tp_targetless_default(step, sport, metric, pace_zones) {
        return match metric {
            IntensityMetric::Rpe => default.max / 10.0,
            _ => default.max / 100.0,
        };
    }
    let max = step.target.map(|target| target.max).unwrap_or(0.0);
    match (metric, ftp_watts) {
        (IntensityMetric::Rpe, _) => max / 10.0,
        (IntensityMetric::Watt, Some(ftp)) => max / ftp,
        // Percentage metrics and the validated watt conversion.
        _ => max / 100.0,
    }
}

pub fn to_trainingpeaks_structure(
    draft: &WorkoutDraft,
    ftp_watts: Option<f64>,
    pace_zones: PaceZoneDefaults,
) -> Result<Value, CoreError> {
    let issues = draft.validate_mapping();
    if !issues.is_empty() {
        return Err(CoreError::Validation(issues));
    }
    let metric = draft.primary_intensity.ok_or_else(|| {
        CoreError::Validation(vec![Issue::new(
            "primary_intensity",
            "primary intensity metric is required",
        )])
    })?;
    let ftp_watts =
        valid_watt_ftp(metric, ftp_watts).map_err(|issue| CoreError::Validation(vec![issue]))?;
    let expanded = draft
        .expand()
        .map_err(|issue| CoreError::Validation(vec![issue]))?;

    let target_or_range = if draft
        .blocks
        .iter()
        .flat_map(block_steps)
        .filter_map(|step| step.target)
        .any(|target| target.min != target.max)
    {
        "range"
    } else {
        "target"
    };

    let mut structure = Vec::with_capacity(draft.blocks.len());
    let mut offset: u64 = 0;
    for block in &draft.blocks {
        match block {
            Block::Step(step) => {
                let begin = offset;
                offset += u64::from(step.length_value);
                structure.push(json!({
                    "type": "step",
                    "length": { "value": 1, "unit": "repetition" },
                    "steps": [inner_step(step, draft.sport, metric, ftp_watts, pace_zones)],
                    "begin": begin,
                    "end": offset,
                }));
            }
            Block::Repeat { repetitions, steps } => {
                let begin = offset;
                let mut inner = Vec::with_capacity(steps.len());
                let mut per_rep = 0_u64;
                for step in steps {
                    per_rep += u64::from(step.length_value);
                    inner.push(inner_step(step, draft.sport, metric, ftp_watts, pace_zones));
                }
                offset += per_rep * u64::from(*repetitions);
                structure.push(json!({
                    "type": "repetition",
                    "length": { "value": repetitions, "unit": "repetition" },
                    "steps": inner,
                    "begin": begin,
                    "end": offset,
                }));
            }
        }
    }

    let total: f64 = expanded
        .iter()
        .map(|expanded_step| f64::from(expanded_step.step.length_value))
        .sum();
    let mut polyline = Vec::with_capacity(expanded.len() * 4);
    let mut cursor = 0.0_f64;
    for expanded_step in &expanded {
        let step = expanded_step.step;
        let length = f64::from(step.length_value);
        let (start, end) = if total > 0.0 {
            (
                (cursor / total * 10_000.0).round() / 10_000.0,
                ((cursor + length) / total * 10_000.0).round() / 10_000.0,
            )
        } else {
            (0.0, 0.0)
        };
        let intensity = polyline_intensity(step, draft.sport, metric, ftp_watts, pace_zones);
        polyline.push(json!([number(start), 0]));
        polyline.push(json!([number(start), number(intensity)]));
        polyline.push(json!([number(end), number(intensity)]));
        polyline.push(json!([number(end), 0]));
        cursor += length;
    }

    Ok(json!({
        "structure": structure,
        "polyline": polyline,
        "primaryLengthMetric": enum_str(draft.primary_length),
        "primaryIntensityMetric": wire_metric(metric),
        "primaryIntensityTargetOrRange": target_or_range,
    }))
}

fn approx_eq(left: f64, right: f64) -> bool {
    (left - right).abs() <= 0.0001
}

fn fmt_num(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0 {
        let rounded = value as i64;
        format!("{rounded}")
    } else {
        format!("{value}")
    }
}

struct ServerTarget {
    unit: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
}

fn parse_server_target(value: &Value) -> ServerTarget {
    ServerTarget {
        unit: value.get("unit").and_then(Value::as_str).map(str::to_owned),
        min: value.get("minValue").and_then(Value::as_f64),
        max: value.get("maxValue").and_then(Value::as_f64),
    }
}

/// Midpoint of a server step's first non-cadence target.
pub(crate) fn server_target_midpoint(step: &Value) -> Option<f64> {
    let target = step
        .get("targets")?
        .as_array()?
        .iter()
        .map(parse_server_target)
        .find(|target| target.unit.as_deref() != Some("roundOrStridePerMinute"))?;
    match (target.min, target.max) {
        (Some(min), Some(max)) => Some((min + max) / 2.0),
        (min, max) => min.or(max),
    }
}

pub(crate) fn expand_server_structure(server: &Value) -> Result<Vec<Value>, String> {
    let blocks = server
        .get("structure")
        .and_then(Value::as_array)
        .ok_or_else(|| "server structure is missing the 'structure' array".to_owned())?;
    let mut steps_out = Vec::new();
    for (block_index, block) in blocks.iter().enumerate() {
        let Some(object) = block.as_object() else {
            return Err(format!("server block {block_index} is not an object"));
        };
        let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
        let steps = object.get("steps").and_then(Value::as_array);
        match kind {
            "repetition" => {
                let reps = object
                    .get("length")
                    .and_then(|length| length.get("value"))
                    .and_then(Value::as_f64)
                    .ok_or_else(|| {
                        format!("server repetition block {block_index} has no repetition count")
                    })?;
                if !reps.is_finite() || reps < 0.0 || reps.fract() != 0.0 || reps > 1000.0 {
                    return Err(format!(
                        "server repetition block {block_index} has an invalid repetition count"
                    ));
                }
                let steps = steps
                    .ok_or_else(|| format!("server repetition block {block_index} has no steps"))?;
                for _ in 0..(reps as usize) {
                    for step in steps {
                        steps_out.push(step.clone());
                    }
                }
            }
            "step" => match steps {
                Some(steps) => {
                    for step in steps {
                        steps_out.push(step.clone());
                    }
                }
                None => steps_out.push(block.clone()),
            },
            other => {
                return Err(format!(
                    "server block {block_index} has an unknown type {other:?}"
                ));
            }
        }
    }
    Ok(steps_out)
}

fn compare_range(
    label: &str,
    step_number: usize,
    expected: Option<TargetRange>,
    server: Option<&ServerTarget>,
    differences: &mut Vec<String>,
) {
    match (expected, server) {
        (Some(expected), Some(server)) => {
            match server.min {
                Some(min) if approx_eq(min, expected.min) => {}
                Some(min) => differences.push(format!(
                    "step {step_number}: {label} min {} != {}",
                    fmt_num(min),
                    fmt_num(expected.min)
                )),
                None => {
                    differences.push(format!("step {step_number}: {label} min missing on server"))
                }
            }
            match server.max {
                Some(max) if approx_eq(max, expected.max) => {}
                Some(max) => differences.push(format!(
                    "step {step_number}: {label} max {} != {}",
                    fmt_num(max),
                    fmt_num(expected.max)
                )),
                None => {
                    differences.push(format!("step {step_number}: {label} max missing on server"))
                }
            }
        }
        (Some(_), None) => {
            differences.push(format!("step {step_number}: {label} missing on server"))
        }
        (None, Some(_)) => {
            differences.push(format!("step {step_number}: {label} unexpected on server"))
        }
        (None, None) => {}
    }
}

fn compare_watt_range(
    label: &str,
    step_number: usize,
    expected: Option<TargetRange>,
    server: Option<&ServerTarget>,
    ftp_watts: f64,
    differences: &mut Vec<String>,
) {
    const TOLERANCE_WATTS: f64 = 0.05;
    match (expected, server) {
        (Some(expected), Some(server)) => {
            for (bound, expected_value, server_value) in [
                ("min", expected.min, server.min),
                ("max", expected.max, server.max),
            ] {
                match server_value {
                    Some(percent) => {
                        let watts = percent * ftp_watts / 100.0;
                        if (watts - expected_value).abs() > TOLERANCE_WATTS + 1e-9 {
                            differences.push(format!(
                                "step {step_number}: {label} {bound} {} != {}",
                                fmt_num(watts),
                                fmt_num(expected_value)
                            ));
                        }
                    }
                    None => differences.push(format!(
                        "step {step_number}: {label} {bound} missing on server"
                    )),
                }
            }
        }
        (Some(_), None) => {
            differences.push(format!("step {step_number}: {label} missing on server"))
        }
        (None, Some(_)) => {
            differences.push(format!("step {step_number}: {label} unexpected on server"))
        }
        (None, None) => {}
    }
}

pub fn structure_differences(
    draft: &WorkoutDraft,
    server: &Value,
    ftp_watts: Option<f64>,
) -> Vec<String> {
    let mut differences = Vec::new();

    let expected_length = enum_str(draft.primary_length);
    match server.get("primaryLengthMetric").and_then(Value::as_str) {
        Some(value) if value == expected_length => {}
        Some(value) => {
            differences.push(format!("primaryLengthMetric {value} != {expected_length}"))
        }
        None => differences.push(format!(
            "primaryLengthMetric missing on server (expected {expected_length})"
        )),
    }

    let expected_metric = draft.primary_intensity.map(wire_metric).unwrap_or("null");
    match server.get("primaryIntensityMetric").and_then(Value::as_str) {
        Some(value) if value == expected_metric => {}
        Some(value) => differences.push(format!(
            "primaryIntensityMetric {value} != {expected_metric}"
        )),
        None => differences.push(format!(
            "primaryIntensityMetric missing on server (expected {expected_metric})"
        )),
    }

    let is_watt = draft.primary_intensity == Some(IntensityMetric::Watt);
    let watt_ftp = if is_watt {
        match ftp_watts.filter(|ftp| ftp.is_finite() && *ftp > 0.0) {
            Some(ftp) => Some(ftp),
            None => {
                differences.push(format!("primary_intensity: {WATT_FTP_REQUIRED}"));
                return differences;
            }
        }
    } else {
        None
    };

    let expanded = match draft.expand() {
        Ok(expanded) => expanded,
        Err(issue) => {
            differences.push(format!(
                "draft cannot be expanded: {}: {}",
                issue.path, issue.message
            ));
            return differences;
        }
    };
    let server_steps = match expand_server_structure(server) {
        Ok(steps) => steps,
        Err(message) => {
            differences.push(message);
            return differences;
        }
    };
    if server_steps.len() != expanded.len() {
        differences.push(format!(
            "server has {} expanded steps, draft has {}",
            server_steps.len(),
            expanded.len()
        ));
    }

    for (index, expanded_step) in expanded.iter().enumerate() {
        let Some(server_step) = server_steps.get(index) else {
            break;
        };
        let step_number = index + 1;
        let step = expanded_step.step;

        let expected_class = enum_str(step.intensity_class);
        match server_step.get("intensityClass").and_then(Value::as_str) {
            Some(class) if class == expected_class => {}
            Some(class) => differences.push(format!(
                "step {step_number}: intensity class {class} != {expected_class}"
            )),
            None => differences.push(format!(
                "step {step_number}: intensity class missing on server"
            )),
        }

        let server_length_value = server_step
            .get("length")
            .and_then(|length| length.get("value"))
            .and_then(Value::as_f64);
        let expected_length_value = f64::from(step.length_value);
        match server_length_value {
            Some(value) if approx_eq(value, expected_length_value) => {}
            Some(value) => differences.push(format!(
                "step {step_number}: length value {} != {}",
                fmt_num(value),
                fmt_num(expected_length_value)
            )),
            None => differences.push(format!(
                "step {step_number}: length value missing on server"
            )),
        }
        let expected_unit = enum_str(step.length_unit);
        match server_step
            .get("length")
            .and_then(|length| length.get("unit"))
            .and_then(Value::as_str)
        {
            Some(unit) if unit == expected_unit => {}
            Some(unit) => differences.push(format!(
                "step {step_number}: length unit {unit} != {expected_unit}"
            )),
            None => differences.push(format!("step {step_number}: length unit missing on server")),
        }

        let targets: Vec<ServerTarget> = server_step
            .get("targets")
            .and_then(Value::as_array)
            .map(|targets| targets.iter().map(parse_server_target).collect())
            .unwrap_or_default();
        let mut first_target: Option<&ServerTarget> = None;
        let mut cadence: Option<&ServerTarget> = None;
        for target in &targets {
            if target.unit.as_deref() == Some("roundOrStridePerMinute") {
                if cadence.is_none() {
                    cadence = Some(target);
                }
            } else if first_target.is_none() {
                first_target = Some(target);
            }
        }
        // TrainingPeaks fills in its zone-1 default for targetless warm-up/cool-down/rest steps.
        let defer_to_server_target = step.target.is_none()
            && matches!(
                step.intensity_class,
                IntensityClass::WarmUp | IntensityClass::CoolDown | IntensityClass::Rest
            );
        if !defer_to_server_target {
            match (is_watt, watt_ftp) {
                (true, Some(ftp)) => compare_watt_range(
                    "target",
                    step_number,
                    step.target,
                    first_target,
                    ftp,
                    &mut differences,
                ),
                _ => compare_range(
                    "target",
                    step_number,
                    step.target,
                    first_target,
                    &mut differences,
                ),
            }
        }
        compare_range(
            "cadence",
            step_number,
            step.cadence,
            cadence,
            &mut differences,
        );

        let server_open = server_step
            .get("openDuration")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if server_open != step.open_duration {
            differences.push(format!(
                "step {step_number}: openDuration {server_open} != {}",
                step.open_duration
            ));
        }
    }

    differences
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::workout::{
        EcoZone, IntensityClass, LengthMetric, MetricValue, PaceZoneDefaults, RecoveryKind, Sport,
    };
    use serde_json::json;

    fn target(min: f64, max: f64) -> Option<TargetRange> {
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
            title: "Test workout".to_owned(),
            sport,
            description: None,
            primary_length,
            primary_intensity: intensity,
            blocks,
        }
    }

    fn ftp_canonical() -> WorkoutDraft {
        draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![
                Block::Step(step(
                    "Warm up",
                    IntensityClass::WarmUp,
                    LengthUnit::Second,
                    1200,
                    target(45.0, 65.0),
                )),
                Block::Step(step(
                    "Main",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    4800,
                    target(56.0, 76.0),
                )),
                Block::Step(step(
                    "Cool down",
                    IntensityClass::CoolDown,
                    LengthUnit::Second,
                    1200,
                    target(45.0, 65.0),
                )),
            ],
        )
    }

    #[test]
    fn canonical_ftp_structure() {
        let draft = ftp_canonical();
        assert!(draft.validate().is_empty());
        assert_eq!(draft.total_length(), Some(7200));
        let expanded = draft.expand().unwrap();
        assert_eq!(expanded.len(), 3);

        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        assert_eq!(structure["primaryLengthMetric"], json!("duration"));
        assert_eq!(structure["primaryIntensityMetric"], json!("percentOfFtp"));
        assert_eq!(structure["primaryIntensityTargetOrRange"], json!("range"));
        let blocks = structure["structure"].as_array().unwrap();
        assert_eq!(blocks.len(), 3);
        let offsets = [(0, 1200), (1200, 6000), (6000, 7200)];
        let ranges = [(45, 65), (56, 76), (45, 65)];
        for (index, (begin, end)) in offsets.iter().enumerate() {
            let block = &blocks[index];
            assert_eq!(block["type"], json!("step"));
            assert_eq!(block["begin"], json!(begin));
            assert_eq!(block["end"], json!(end));
            assert_eq!(block["length"]["value"], json!(1));
            assert_eq!(block["length"]["unit"], json!("repetition"));
            let inner = &block["steps"][0];
            assert_eq!(inner["type"], json!("step"));
            assert_eq!(inner["length"]["unit"], json!("second"));
            assert_eq!(inner["openDuration"], json!(false));
            let targets = inner["targets"].as_array().unwrap();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0]["minValue"].as_i64(), Some(ranges[index].0));
            assert_eq!(targets[0]["maxValue"].as_i64(), Some(ranges[index].1));
        }
        assert_eq!(structure["polyline"].as_array().unwrap().len(), 12);
        assert_eq!(structure["polyline"][0], json!([0, 0]));
        assert_eq!(structure["polyline"][2], json!([0.1667, 0.65]));
        assert_eq!(structure["polyline"][4], json!([0.1667, 0]));
        assert_eq!(structure["polyline"][5], json!([0.1667, 0.76]));
        assert!(structure_differences(&draft, &structure, None).is_empty());
    }

    fn watt_draft(min: f64, max: f64) -> WorkoutDraft {
        draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Watt),
            vec![Block::Step(step(
                "Effort 250-300 W",
                IntensityClass::Active,
                LengthUnit::Second,
                900,
                target(min, max),
            ))],
        )
    }

    #[test]
    fn watt_draft_converts_to_percent_of_ftp_at_the_wire() {
        let draft = watt_draft(250.0, 300.0);
        assert!(draft.validate().is_empty(), "{:?}", draft.validate());
        // Draft keeps absolute watts.
        assert_eq!(draft.primary_intensity, Some(IntensityMetric::Watt));

        let structure =
            to_trainingpeaks_structure(&draft, Some(250.0), PaceZoneDefaults::default()).unwrap();
        assert_eq!(structure["primaryIntensityMetric"], json!("percentOfFtp"));
        assert_eq!(
            structure["structure"][0]["steps"][0]["targets"][0],
            json!({"minValue": 100, "maxValue": 120})
        );
        assert_eq!(structure["polyline"][1], json!([0, 1.2]));
        assert_eq!(structure["polyline"][2], json!([1, 1.2]));
        assert!(structure_differences(&draft, &structure, Some(250.0)).is_empty());

        // Original draft bounds are untouched.
        let Block::Step(step) = &draft.blocks[0] else {
            panic!("expected step");
        };
        assert_eq!(step.target, target(250.0, 300.0));
    }

    #[test]
    fn watt_conversion_is_not_rounded() {
        let draft = watt_draft(200.0, 250.0);
        let structure =
            to_trainingpeaks_structure(&draft, Some(300.0), PaceZoneDefaults::default()).unwrap();
        let targets = &structure["structure"][0]["steps"][0]["targets"][0];
        let min = targets["minValue"].as_f64().unwrap();
        let max = targets["maxValue"].as_f64().unwrap();
        assert!((min - 200.0 / 300.0 * 100.0).abs() <= 1e-9, "{min}");
        assert!((max - 250.0 / 300.0 * 100.0).abs() <= 1e-9, "{max}");
    }

    #[test]
    fn watt_readback_uses_original_watts_and_point_zero_five_tolerance() {
        let draft = watt_draft(250.0, 300.0);
        let structure =
            to_trainingpeaks_structure(&draft, Some(250.0), PaceZoneDefaults::default()).unwrap();

        // Exactly 0.05 W changed is within tolerance (120.02% of 250 = 300.05 W).
        let mut within = structure.clone();
        within["structure"][0]["steps"][0]["targets"][0]["maxValue"] = json!(120.02);
        assert!(
            structure_differences(&draft, &within, Some(250.0)).is_empty(),
            "{:?}",
            structure_differences(&draft, &within, Some(250.0))
        );

        // A larger alteration is reported in watts.
        let mut altered = structure;
        altered["structure"][0]["steps"][0]["targets"][0]["maxValue"] = json!(121.0);
        altered["structure"][0]["steps"][0]["targets"][0]["minValue"] = json!(99.0);
        let differences = structure_differences(&draft, &altered, Some(250.0));
        assert_eq!(
            differences,
            vec![
                "step 1: target min 247.5 != 250",
                "step 1: target max 302.5 != 300"
            ]
        );
    }

    #[test]
    fn watt_requires_positive_ftp_and_bike_sport() {
        let draft = watt_draft(250.0, 300.0);
        for ftp in [None, Some(0.0), Some(-250.0), Some(f64::NAN)] {
            match to_trainingpeaks_structure(&draft, ftp, PaceZoneDefaults::default()) {
                Err(CoreError::Validation(issues)) => {
                    assert_eq!(
                        issues,
                        vec![Issue::new(
                            "primary_intensity",
                            "set the athlete's Bike Power threshold in TrainingPeaks to upload absolute-watt targets"
                        )],
                        "ftp={ftp:?}"
                    );
                }
                other => panic!("unexpected {other:?} for ftp={ftp:?}"),
            }
        }

        let mut run = draft.clone();
        run.sport = Some(Sport::Run);
        let issues = run.validate();
        assert!(
            issues.contains(&Issue::new(
                "primary_intensity",
                "absolute watts require bike or mtb sport"
            )),
            "{issues:?}"
        );
        assert!(matches!(
            to_trainingpeaks_structure(&run, Some(250.0), PaceZoneDefaults::default()),
            Err(CoreError::Validation(_))
        ));

        let mut mtb = draft;
        mtb.sport = Some(Sport::Mtb);
        assert!(mtb.validate().is_empty());
        assert!(to_trainingpeaks_structure(&mtb, Some(250.0), PaceZoneDefaults::default()).is_ok());
    }

    #[test]
    fn single_target_percent_structure() {
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![
                    step(
                        "Effort",
                        IntensityClass::Active,
                        LengthUnit::Second,
                        900,
                        target(95.0, 95.0),
                    ),
                    step(
                        "Recovery",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        300,
                        target(50.0, 50.0),
                    ),
                ],
            }],
        );
        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        assert_eq!(structure["primaryIntensityTargetOrRange"], json!("target"));
        let blocks = structure["structure"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], json!("repetition"));
        assert_eq!(blocks[0]["end"], json!(2400));
        assert_eq!(
            blocks[0]["steps"][0]["targets"][0],
            json!({"minValue": 95, "maxValue": 95})
        );
        assert_eq!(structure["polyline"].as_array().unwrap().len(), 16);
        assert!(structure_differences(&draft, &structure, None).is_empty());
    }

    #[test]
    fn distance_structure_offsets() {
        let mut fast = step(
            "Fast 100",
            IntensityClass::Active,
            LengthUnit::Meter,
            100,
            target(95.0, 100.0),
        );
        fast.estimated_duration = target(90.0, 90.0);
        let mut easy = step(
            "Easy 50",
            IntensityClass::Rest,
            LengthUnit::Meter,
            50,
            target(60.0, 70.0),
        );
        easy.estimated_duration = target(60.0, 60.0);
        let mut warmup = step(
            "Warm up",
            IntensityClass::WarmUp,
            LengthUnit::Meter,
            400,
            target(70.0, 80.0),
        );
        warmup.estimated_duration = target(400.0, 400.0);
        let draft = draft(
            Some(Sport::Swim),
            LengthMetric::Distance,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![
                Block::Step(warmup),
                Block::Repeat {
                    repetitions: 3,
                    steps: vec![fast, easy],
                },
            ],
        );
        assert_eq!(draft.total_length(), Some(850));
        assert_eq!(draft.expand().unwrap().len(), 7);
        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        assert_eq!(structure["primaryLengthMetric"], json!("distance"));
        let blocks = structure["structure"].as_array().unwrap();
        assert_eq!(blocks[0]["begin"], json!(0));
        assert_eq!(blocks[0]["end"], json!(400));
        assert_eq!(blocks[1]["begin"], json!(400));
        assert_eq!(blocks[1]["end"], json!(850));
        assert_eq!(blocks[1]["steps"][0]["length"]["unit"], json!("meter"));
        assert_eq!(blocks[1]["steps"][0]["length"]["value"], json!(100));
        assert_eq!(structure["polyline"].as_array().unwrap().len(), 28);
        assert!(structure_differences(&draft, &structure, None).is_empty());
    }

    #[test]
    fn validation_reports_paths_and_problems() {
        // Mixed units.
        let mixed = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Bad unit",
                IntensityClass::Active,
                LengthUnit::Meter,
                100,
                target(80.0, 90.0),
            ))],
        );
        let issues = mixed.validate();
        assert!(issues.iter().any(|i| i.path == "blocks[0].length_unit"));
        assert!(matches!(
            to_trainingpeaks_structure(&mixed, None, PaceZoneDefaults::default()),
            Err(CoreError::Validation(_))
        ));

        // Reversed and NaN targets.
        let reversed = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Reversed",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                target(70.0, 60.0),
            ))],
        );
        assert!(
            reversed
                .validate()
                .iter()
                .any(|i| i.path == "blocks[0].target")
        );
        let nan = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "NaN",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                target(f64::NAN, 60.0),
            ))],
        );
        assert!(nan.validate().iter().any(|i| i.path == "blocks[0].target"));

        // Non-integer RPE.
        let rpe = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Rpe),
            vec![Block::Step(step(
                "RPE",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                target(5.5, 6.0),
            ))],
        );
        assert!(rpe.validate().iter().any(|i| i.path == "blocks[0].target"));

        // Missing sport, intensity, target.
        let missing = draft(
            None,
            LengthMetric::Duration,
            None,
            vec![Block::Step(step(
                "Untargeted",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                None,
            ))],
        );
        let paths: Vec<String> = missing.validate().into_iter().map(|i| i.path).collect();
        assert!(paths.contains(&"sport".to_owned()));
        assert!(paths.contains(&"primary_intensity".to_owned()));
        assert!(paths.contains(&"blocks[0].target".to_owned()));

        // Bare 300 without a watt/intensity metric cannot be validated as 300 W.
        let bare = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            None,
            vec![Block::Step(step(
                "Bare 300",
                IntensityClass::Active,
                LengthUnit::Second,
                900,
                target(300.0, 300.0),
            ))],
        );
        assert!(
            bare.validate()
                .iter()
                .any(|i| i.path == "primary_intensity")
        );

        // Watt above 4000 (an extra issue beyond the watt upload block).
        let watt = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Watt),
            vec![Block::Step(step(
                "Too hard",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                target(4001.0, 4001.0),
            ))],
        );
        assert!(watt.validate().iter().any(|i| i.path == "blocks[0].target"));

        // Cadence rejected for swim, accepted for bike, no sport-cadence issue without sport.
        let mut swim_step = step(
            "Swim",
            IntensityClass::Active,
            LengthUnit::Second,
            600,
            target(80.0, 90.0),
        );
        swim_step.cadence = target(70.0, 80.0);
        let swim = draft(
            Some(Sport::Swim),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(swim_step.clone())],
        );
        assert!(
            swim.validate()
                .iter()
                .any(|i| i.path == "blocks[0].cadence")
        );

        let mut bike_step = swim_step.clone();
        bike_step.cadence = target(80.0, 90.0);
        let bike = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(bike_step)],
        );
        assert!(bike.validate().is_empty());

        let no_sport = draft(
            None,
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(swim_step)],
        );
        let issues = no_sport.validate();
        assert!(issues.iter().all(|i| i.path != "blocks[0].cadence"));

        // Title rules.
        let mut untitled = ftp_canonical();
        untitled.title = "   ".to_owned();
        assert!(untitled.validate().iter().any(|i| i.path == "title"));
        untitled.title = "x".repeat(501);
        assert!(untitled.validate().iter().any(|i| i.path == "title"));

        // Zero length and repeat counts.
        let zero = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Repeat {
                repetitions: 0,
                steps: vec![step(
                    "Zero",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    0,
                    target(80.0, 90.0),
                )],
            }],
        );
        let paths: Vec<String> = zero.validate().into_iter().map(|i| i.path).collect();
        assert!(paths.contains(&"blocks[0].repetitions".to_owned()));
        assert!(paths.contains(&"blocks[0].steps[0].length_value".to_owned()));
    }

    #[test]
    fn percentage_targets_are_limited_per_metric() {
        let single = |metric: IntensityMetric, min: f64, max: f64| {
            draft(
                Some(Sport::Bike),
                LengthMetric::Duration,
                Some(metric),
                vec![Block::Step(step(
                    "Hard",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    600,
                    target(min, max),
                ))],
            )
        };
        let cases = [
            (IntensityMetric::PercentOfFtp, "% FTP", 1000.0),
            (IntensityMetric::PercentOfMaxHr, "% maximum HR", 100.0),
            (
                IntensityMetric::PercentOfThresholdHr,
                "% threshold HR",
                150.0,
            ),
            (
                IntensityMetric::PercentOfThresholdPace,
                "% threshold pace",
                500.0,
            ),
        ];
        for (metric, label, limit) in cases {
            assert!(
                single(metric, limit, limit).validate().is_empty(),
                "{label} at its limit must be valid"
            );
            let issues = single(metric, limit + 1.0, limit + 1.0).validate();
            let expected = format!("{label} target must not exceed {limit}");
            assert!(
                issues
                    .iter()
                    .any(|i| i.path == "blocks[0].target" && i.message == expected),
                "{label} above its limit must be rejected: {issues:?}"
            );
        }

        let sentinel = single(IntensityMetric::PercentOfFtp, 121.5, 1075.27).validate();
        assert!(
            sentinel.iter().any(|i| i.path == "blocks[0].target"
                && i.message == "% FTP target must not exceed 1000"),
            "{sentinel:?}"
        );
    }

    #[test]
    fn nested_repeat_not_representable() {
        let value = json!({
            "title": "Nested",
            "sport": "bike",
            "description": null,
            "primary_length": "duration",
            "primary_intensity": "percentOfFtp",
            "blocks": [{
                "type": "repeat",
                "repetitions": 2,
                "steps": [{
                    "type": "repeat",
                    "repetitions": 3,
                    "steps": []
                }]
            }]
        });
        let result: Result<WorkoutDraft, _> = serde_json::from_value(value);
        assert!(result.is_err());
    }

    #[test]
    fn excess_expansion_rejected() {
        let mut steps = Vec::new();
        for _ in 0..20 {
            steps.push(step(
                "Work",
                IntensityClass::Active,
                LengthUnit::Second,
                30,
                target(80.0, 90.0),
            ));
        }
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Repeat {
                repetitions: 100,
                steps,
            }],
        );
        assert!(
            draft
                .validate()
                .iter()
                .any(|i| i.path == "blocks" && i.message.contains("1000"))
        );
        let issue = draft.expand().unwrap_err();
        assert_eq!(issue.path, "blocks");
        assert_eq!(draft.total_length(), None);
        assert!(matches!(
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()),
            Err(CoreError::Validation(_))
        ));
        let analysis = draft.analyze();
        assert_eq!(analysis.expanded_step_count, None);
        assert_eq!(analysis.total_length, None);
        assert!(matches!(
            analysis.metrics.density,
            MetricValue::Unavailable { .. }
        ));
        assert!(matches!(
            analysis.metrics.eco,
            MetricValue::Unavailable { .. }
        ));
    }

    #[test]
    fn open_duration_uses_nominal_length() {
        let mut open = step(
            "Open",
            IntensityClass::Active,
            LengthUnit::Second,
            3600,
            target(80.0, 90.0),
        );
        open.open_duration = true;
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(open)],
        );
        assert!(draft.validate().is_empty());
        assert_eq!(draft.total_length(), Some(3600));
        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        assert_eq!(structure["structure"][0]["end"], json!(3600));
        assert_eq!(
            structure["structure"][0]["steps"][0]["openDuration"],
            json!(true)
        );
    }

    #[test]
    fn analytics_fields_never_reach_structure() {
        let mut work = step(
            "Work",
            IntensityClass::Active,
            LengthUnit::Second,
            600,
            target(80.0, 90.0),
        );
        work.estimated_duration = target(600.0, 600.0);
        work.send_off_seconds = Some(700);
        work.eco_zone = Some(EcoZone::A2);
        work.recovery_kind = Some(RecoveryKind::Active);
        work.cadence = target(85.0, 95.0);
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(work)],
        );
        assert!(draft.validate().is_empty());
        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        let text = serde_json::to_string(&structure).unwrap();
        for forbidden in [
            "estimated",
            "sendOff",
            "send_off",
            "ecoZone",
            "eco_zone",
            "recoveryKind",
            "recovery_kind",
        ] {
            assert!(
                !text.contains(forbidden),
                "unexpected {forbidden} in {text}"
            );
        }
        assert!(text.contains("roundOrStridePerMinute"));
    }

    #[test]
    fn structure_differences_detects_fields_and_ignores_metadata() {
        let draft = ftp_canonical();
        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        assert!(structure_differences(&draft, &structure, None).is_empty());

        // Name/polyline/begin/end/extra keys ignored.
        let mut benign = structure.clone();
        benign["structure"][1]["steps"][0]["name"] = json!("Renamed");
        benign["structure"][1]["begin"] = json!(999);
        benign["structure"][1]["end"] = json!(1);
        benign["polyline"] = json!([]);
        benign["serverExtra"] = json!({"ignored": true});
        assert!(structure_differences(&draft, &benign, None).is_empty());

        // Altered target max on step 2.
        let mut altered = structure.clone();
        altered["structure"][1]["steps"][0]["targets"][0]["maxValue"] = json!(75.0);
        let differences = structure_differences(&draft, &altered, None);
        assert_eq!(differences, vec!["step 2: target max 75 != 76"]);

        // Altered class and length.
        let mut altered = structure.clone();
        altered["structure"][0]["steps"][0]["intensityClass"] = json!("active");
        altered["structure"][0]["steps"][0]["length"]["value"] = json!(1000);
        altered["structure"][0]["steps"][0]["openDuration"] = json!(true);
        let differences = structure_differences(&draft, &altered, None);
        assert!(differences.iter().any(|d| d.contains("intensity class")));
        assert!(differences.iter().any(|d| d.contains("length value")));
        assert!(differences.iter().any(|d| d.contains("openDuration")));

        // Altered top-level metrics.
        let mut altered = structure.clone();
        altered["primaryLengthMetric"] = json!("distance");
        altered["primaryIntensityMetric"] = json!("watt");
        let differences = structure_differences(&draft, &altered, None);
        assert!(
            differences
                .iter()
                .any(|d| d.contains("primaryLengthMetric"))
        );
        assert!(
            differences
                .iter()
                .any(|d| d.contains("primaryIntensityMetric"))
        );
    }

    fn targetless_tp_draft(metric: IntensityMetric) -> WorkoutDraft {
        draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(metric),
            vec![
                Block::Step(step(
                    "Warm up",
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
                    target(80.0, 90.0),
                )),
                Block::Step(step(
                    "Cool down",
                    IntensityClass::CoolDown,
                    LengthUnit::Second,
                    600,
                    None,
                )),
            ],
        )
    }

    #[test]
    fn targetless_default_targets_list_upload_defaults_for_pace_and_bike() {
        use crate::workout::{AthleteZone, AthleteZoneSet, ZoneFamily};

        let pace_zones = vec![AthleteZoneSet {
            sport: Some(Sport::Run),
            family: ZoneFamily::Pace,
            primary_intensity: IntensityMetric::PercentOfThresholdPace,
            zones: vec![
                AthleteZone {
                    id: "1".into(),
                    label: "Zone 1".into(),
                    target: TargetRange {
                        min: 55.25,
                        max: 72.75,
                    },
                },
                AthleteZone {
                    id: "2".into(),
                    label: "Zone 2".into(),
                    target: TargetRange {
                        min: 75.5,
                        max: 87.25,
                    },
                },
            ],
        }];
        let pace = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![
                Block::Step(step(
                    "Warm up",
                    IntensityClass::WarmUp,
                    LengthUnit::Second,
                    600,
                    None,
                )),
                Block::Repeat {
                    repetitions: 2,
                    steps: vec![
                        step(
                            "Work",
                            IntensityClass::Active,
                            LengthUnit::Second,
                            60,
                            target(105.0, 115.0),
                        ),
                        step("Rest", IntensityClass::Rest, LengthUnit::Second, 60, None),
                    ],
                },
                Block::Step(step(
                    "Cool down",
                    IntensityClass::CoolDown,
                    LengthUnit::Second,
                    600,
                    None,
                )),
            ],
        );
        let targets = targetless_default_targets(&pace, Some(&pace_zones), None);
        assert_eq!(targets.len(), 3);
        assert_eq!(
            targets[0],
            TargetlessDefaultTarget {
                block: 0,
                step: 0,
                text: Some("55.25–81.38% threshold pace".into()),
                is_default: true,
            }
        );
        assert_eq!(targets[1].block, 1);
        assert_eq!(targets[1].step, 1);
        assert_eq!(
            targets[1].text.as_deref(),
            Some("55.25–72.75% threshold pace")
        );
        assert_eq!(
            targets[2],
            TargetlessDefaultTarget {
                block: 2,
                step: 0,
                text: Some("55.25–81.38% threshold pace".into()),
                is_default: true,
            }
        );
        let without_context = targetless_default_targets(&pace, None, None);
        assert_eq!(without_context.len(), 3);
        assert!(without_context.iter().all(|target| target.text.is_none()));

        let ftp_bike = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Warm up",
                IntensityClass::WarmUp,
                LengthUnit::Second,
                600,
                None,
            ))],
        );
        assert_eq!(
            targetless_default_targets(&ftp_bike, Some(&[]), None)[0]
                .text
                .as_deref(),
            Some("40–50% FTP")
        );

        let watt_bike = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::Watt),
            vec![Block::Step(step(
                "Rest",
                IntensityClass::Rest,
                LengthUnit::Second,
                120,
                None,
            ))],
        );
        assert_eq!(
            targetless_default_targets(&watt_bike, Some(&[]), Some(500.0))[0]
                .text
                .as_deref(),
            Some("200–250 W")
        );
        assert!(
            targetless_default_targets(&watt_bike, Some(&[]), None)[0]
                .text
                .is_none()
        );

        let zero_min_zones = vec![AthleteZoneSet {
            sport: Some(Sport::Run),
            family: ZoneFamily::Pace,
            primary_intensity: IntensityMetric::PercentOfThresholdPace,
            zones: vec![
                AthleteZone {
                    id: "1".into(),
                    label: "Zone 1".into(),
                    target: TargetRange {
                        min: 0.0,
                        max: 70.0,
                    },
                },
                AthleteZone {
                    id: "2".into(),
                    label: "Zone 2".into(),
                    target: TargetRange {
                        min: 80.0,
                        max: 85.2,
                    },
                },
            ],
        }];
        let zero_min_pace = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![
                Block::Step(step(
                    "Warm up",
                    IntensityClass::WarmUp,
                    LengthUnit::Second,
                    600,
                    None,
                )),
                Block::Step(step(
                    "Rest",
                    IntensityClass::Rest,
                    LengthUnit::Second,
                    120,
                    None,
                )),
            ],
        );
        let up_to = targetless_default_targets(&zero_min_pace, Some(&zero_min_zones), None);
        assert_eq!(up_to[0].text.as_deref(), Some("up to 82.6% threshold pace"));
        assert_eq!(up_to[1].text.as_deref(), Some("up to 70% threshold pace"));
    }

    #[test]
    fn targetless_default_covers_every_metric() {
        let warm = step("w", IntensityClass::WarmUp, LengthUnit::Second, 60, None);
        let cool = step("c", IntensityClass::CoolDown, LengthUnit::Second, 60, None);
        let rest = step("r", IntensityClass::Rest, LengthUnit::Second, 60, None);
        let default_of = |step: &Step, metric| {
            tp_targetless_default(step, Some(Sport::Run), metric, PaceZoneDefaults::default())
        };
        let cases = [
            (IntensityMetric::PercentOfFtp, 40.0, 50.0),
            (IntensityMetric::Watt, 40.0, 50.0),
            (IntensityMetric::PercentOfMaxHr, 50.0, 60.0),
            (IntensityMetric::PercentOfThresholdHr, 80.0, 85.0),
            (IntensityMetric::Rpe, 1.0, 2.0),
        ];
        for (metric, min, max) in cases {
            for s in [&warm, &cool, &rest] {
                let range = default_of(s, metric).unwrap();
                assert_eq!((range.min, range.max), (min, max), "{metric:?}");
            }
        }
        for s in [&warm, &cool] {
            let range = default_of(s, IntensityMetric::PercentOfThresholdPace).unwrap();
            assert_eq!((range.min, range.max), (0.0, 83.0));
        }
        let range = default_of(&rest, IntensityMetric::PercentOfThresholdPace).unwrap();
        assert_eq!((range.min, range.max), (0.0, 78.0));
        let range = tp_targetless_default(
            &rest,
            Some(Sport::Bike),
            IntensityMetric::PercentOfThresholdPace,
            PaceZoneDefaults::default(),
        )
        .unwrap();
        assert_eq!((range.min, range.max), (10000.0 / 120.0, 10000.0 / 110.0));
        let active = step("a", IntensityClass::Active, LengthUnit::Second, 60, None);
        assert!(default_of(&active, IntensityMetric::PercentOfFtp).is_none());
        for class in [IntensityClass::WarmUp, IntensityClass::Rest] {
            let explicit = step("e", class, LengthUnit::Second, 60, target(60.0, 70.0));
            assert!(default_of(&explicit, IntensityMetric::PercentOfFtp).is_none());
        }
    }

    #[test]
    fn targetless_pace_steps_use_zone_one_to_mid_zone_two_or_fallback() {
        let rest = || {
            step(
                "Recovery",
                IntensityClass::Rest,
                LengthUnit::Second,
                180,
                None,
            )
        };
        let warm_up = || {
            step(
                "Warm up",
                IntensityClass::WarmUp,
                LengthUnit::Second,
                900,
                None,
            )
        };
        let d = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![
                Block::Step(warm_up()),
                Block::Repeat {
                    repetitions: 3,
                    steps: vec![
                        step(
                            "Work",
                            IntensityClass::Active,
                            LengthUnit::Second,
                            15,
                            target(102.25, 120.0),
                        ),
                        rest(),
                    ],
                },
                Block::Step(rest()),
                Block::Step(step(
                    "Cool down",
                    IntensityClass::CoolDown,
                    LengthUnit::Second,
                    600,
                    None,
                )),
            ],
        );
        assert!(needs_pace_zone_defaults(&d));
        let zones = PaceZoneDefaults {
            zone_one: Some(TargetRange {
                min: 55.25,
                max: 72.75,
            }),
            zone_two: Some(TargetRange {
                min: 75.5,
                max: 87.25,
            }),
        };
        for (supplied, edge, rest) in [
            (zones, (55.25, 81.375), (55.25, 72.75)),
            (PaceZoneDefaults::default(), (0.0, 83.0), (0.0, 78.0)),
        ] {
            let structure = to_trainingpeaks_structure(&d, None, supplied).unwrap();
            let blocks = structure["structure"].as_array().unwrap();
            let targets_of = |block: usize, step: usize| {
                blocks[block]["steps"][step]["targets"]
                    .as_array()
                    .unwrap()
                    .clone()
            };
            // Warm-up, in-repeat rest, standalone rest and cool-down: one default each.
            for (block, inner, (min, max)) in
                [(0, 0, edge), (1, 1, rest), (2, 0, rest), (3, 0, edge)]
            {
                let targets = targets_of(block, inner);
                assert_eq!(targets.len(), 1, "block {block}");
                assert_eq!(targets[0]["minValue"], number(min), "block {block}");
                assert_eq!(targets[0]["maxValue"], number(max), "block {block}");
            }
            // The all-out step keeps its explicit target.
            let work = targets_of(1, 0);
            assert_eq!(work.len(), 1);
            assert_eq!(work[0]["minValue"], number(102.25));
            assert_eq!(work[0]["maxValue"], number(120.0));
            // Polyline plateaus: warm-up, then work/rest x3, standalone rest, cool-down.
            let polyline = structure["polyline"].as_array().unwrap();
            let plateau = |index: usize| polyline[index * 4 + 1][1].clone();
            for (index, (_, max)) in [
                (0, edge),
                (2, rest),
                (4, rest),
                (6, rest),
                (7, rest),
                (8, edge),
            ] {
                assert_eq!(plateau(index), number(max / 100.0), "plateau {index}");
            }
            assert_eq!(plateau(1), number(1.2));
        }

        // Only Run widens warm-ups; other sports keep Zone 1.
        let bike = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Step(warm_up())],
        );
        let structure = to_trainingpeaks_structure(&bike, None, zones).unwrap();
        assert_eq!(
            structure["structure"][0]["steps"][0]["targets"],
            json!([{"minValue": 55.25, "maxValue": 72.75}])
        );

        // An explicit rest target is passed through unchanged, even with zones supplied.
        let explicit = draft(
            Some(Sport::Run),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfThresholdPace),
            vec![Block::Step(step(
                "Recovery",
                IntensityClass::Rest,
                LengthUnit::Second,
                180,
                target(60.0, 70.0),
            ))],
        );
        assert!(!needs_pace_zone_defaults(&explicit));
        let structure = to_trainingpeaks_structure(&explicit, None, zones).unwrap();
        let targets = structure["structure"][0]["steps"][0]["targets"]
            .as_array()
            .unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0]["minValue"], number(60.0));
        assert_eq!(targets[0]["maxValue"], number(70.0));
        assert_eq!(structure["polyline"][1][1], number(0.7));
    }

    #[test]
    fn targetless_rest_uploads_zone_one_default_and_explicit_rest_is_unchanged() {
        for (metric, min, max, level) in [
            (IntensityMetric::PercentOfFtp, 40.0, 50.0, 0.5),
            (IntensityMetric::Rpe, 1.0, 2.0, 0.2),
        ] {
            let d = draft(
                Some(Sport::Bike),
                LengthMetric::Duration,
                Some(metric),
                vec![Block::Step(step(
                    "Recovery",
                    IntensityClass::Rest,
                    LengthUnit::Second,
                    600,
                    None,
                ))],
            );
            let structure =
                to_trainingpeaks_structure(&d, None, PaceZoneDefaults::default()).unwrap();
            let target = &structure["structure"][0]["steps"][0]["targets"][0];
            assert_eq!(target["minValue"], number(min), "{metric:?}");
            assert_eq!(target["maxValue"], number(max), "{metric:?}");
            assert_eq!(structure["polyline"][1][1], number(level), "{metric:?}");
        }

        let explicit = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Recovery",
                IntensityClass::Rest,
                LengthUnit::Second,
                600,
                target(55.0, 60.0),
            ))],
        );
        let structure =
            to_trainingpeaks_structure(&explicit, None, PaceZoneDefaults::default()).unwrap();
        let targets = structure["structure"][0]["steps"][0]["targets"]
            .as_array()
            .unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0]["minValue"], number(55.0));
        assert_eq!(targets[0]["maxValue"], number(60.0));
    }

    #[test]
    fn targetless_warmup_cooldown_upload_zone_one_defaults() {
        for (metric, ftp, min, max, level) in [
            (IntensityMetric::PercentOfFtp, None, 40.0, 50.0, 0.5),
            (IntensityMetric::Watt, Some(250.0), 40.0, 50.0, 0.5),
            (IntensityMetric::Rpe, None, 1.0, 2.0, 0.2),
        ] {
            let mut d = targetless_tp_draft(metric);
            if metric == IntensityMetric::Rpe {
                d.blocks[1] = Block::Step(step(
                    "Main",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    600,
                    target(6.0, 7.0),
                ));
            }
            if metric == IntensityMetric::Watt {
                d.blocks[1] = Block::Step(step(
                    "Main",
                    IntensityClass::Active,
                    LengthUnit::Second,
                    600,
                    target(200.0, 225.0),
                ));
            }
            let structure =
                to_trainingpeaks_structure(&d, ftp, PaceZoneDefaults::default()).unwrap();
            for index in [0, 2] {
                let target = &structure["structure"][index]["steps"][0]["targets"][0];
                assert_eq!(target["minValue"], number(min), "{metric:?}");
                assert_eq!(target["maxValue"], number(max), "{metric:?}");
            }
            assert_eq!(structure["polyline"][1][1], number(level), "{metric:?}");
            assert_eq!(structure["polyline"][9][1], number(level), "{metric:?}");
        }
    }

    #[test]
    fn structure_differences_tolerates_server_default_on_targetless_warmup_cooldown() {
        let d = targetless_tp_draft(IntensityMetric::PercentOfFtp);
        let mut server = to_trainingpeaks_structure(&d, None, PaceZoneDefaults::default()).unwrap();
        assert!(structure_differences(&d, &server, None).is_empty());
        server["structure"][0]["steps"][0]["targets"][0]["minValue"] = json!(45.0);
        server["structure"][0]["steps"][0]["targets"][0]["maxValue"] = json!(55.0);
        server["structure"][2]["steps"][0]["targets"] = json!([]);
        assert!(structure_differences(&d, &server, None).is_empty());

        // A targetless rest tolerates the server's zone-1 default too.
        let rest = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Recovery",
                IntensityClass::Rest,
                LengthUnit::Second,
                600,
                None,
            ))],
        );
        let mut server =
            to_trainingpeaks_structure(&rest, None, PaceZoneDefaults::default()).unwrap();
        assert!(structure_differences(&rest, &server, None).is_empty());
        server["structure"][0]["steps"][0]["targets"][0]["minValue"] = json!(45.0);
        server["structure"][0]["steps"][0]["targets"][0]["maxValue"] = json!(55.0);
        assert!(structure_differences(&rest, &server, None).is_empty());

        // The active step still reports an unexpected server target.
        let active = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Step(step(
                "Open",
                IntensityClass::Active,
                LengthUnit::Second,
                600,
                None,
            ))],
        );
        let mut server = to_trainingpeaks_structure(
            &targetless_tp_draft(IntensityMetric::PercentOfFtp),
            None,
            PaceZoneDefaults::default(),
        )
        .unwrap();
        server["structure"] = json!([server["structure"][0].clone()]);
        server["structure"][0]["steps"][0]["intensityClass"] = json!("active");
        let differences = structure_differences(&active, &server, None);
        assert!(
            differences
                .iter()
                .any(|d| d.contains("target unexpected on server")),
            "{differences:?}"
        );
    }

    #[test]
    fn structure_differences_readbacks_handle_repetitions() {
        let draft = draft(
            Some(Sport::Bike),
            LengthMetric::Duration,
            Some(IntensityMetric::PercentOfFtp),
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![
                    step(
                        "Effort",
                        IntensityClass::Active,
                        LengthUnit::Second,
                        900,
                        target(300.0, 300.0),
                    ),
                    step(
                        "Recovery",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        300,
                        target(50.0, 50.0),
                    ),
                ],
            }],
        );
        let mut server =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        // Server may omit polyline/begin/end and add extra inner keys.
        server.as_object_mut().unwrap().remove("polyline");
        server["structure"][0]
            .as_object_mut()
            .unwrap()
            .remove("begin");
        server["structure"][0]
            .as_object_mut()
            .unwrap()
            .remove("end");
        server["structure"][0]["steps"][0]["unknown"] = json!(1);
        assert!(structure_differences(&draft, &server, None).is_empty());

        let mut altered = server;
        altered["structure"][0]["steps"][0]["targets"][0]["minValue"] = json!(299.0);
        let differences = structure_differences(&draft, &altered, None);
        assert_eq!(
            differences,
            vec![
                "step 1: target min 299 != 300",
                "step 3: target min 299 != 300"
            ]
        );
    }
}
