//! Coaching-prompt fixtures and provider evaluation.
//!
//! This file never constructs any TrainingPeaks type or client, so the
//! evaluation proves the provider path cannot upload anything: only
//! `WorkoutModel::complete_workout` and local analysis are exercised.

use std::collections::HashSet;
use std::sync::Arc;

use openpeaks_core::model::{
    ModelEndpoints, ModelProvider, ModelService, OAuthManager, WorkoutModel,
    prompt_with_athlete_data,
};
use openpeaks_core::secret::{KeychainSecretStore, SecretAccounts};
use openpeaks_core::workout::{
    AthleteZoneSet, Block, DraftAnalysis, MetricRange, MetricValue, SessionMetrics, WorkoutDraft,
};
use serde::Deserialize;

const FIXTURES_JSON: &str = include_str!("fixtures/coaching_prompts.json");
const TOLERANCE: f64 = 1e-6;

#[derive(Debug, Deserialize)]
struct Fixture {
    id: String,
    prompt: String,
    #[serde(default)]
    athlete_zones: Vec<AthleteZoneSet>,
    #[serde(default)]
    athlete_ftp_watts: Option<f64>,
    expected_draft: WorkoutDraft,
    expect_valid: bool,
    expected_metrics: Option<SessionMetrics>,
}

fn load_fixtures() -> Vec<Fixture> {
    serde_json::from_str(FIXTURES_JSON).expect("coaching_prompts.json parses")
}

/// Extracts every `cada …` send-off expression from a prompt: from `cada `
/// up to the next `.`, `;`, `,` or end of text, trimmed.
fn send_off_expressions(prompt: &str) -> Vec<String> {
    let mut expressions = Vec::new();
    let mut rest = prompt;
    while let Some(start) = rest.find("cada ") {
        let tail = &rest[start..];
        let end = tail.find(['.', ';', ',']).unwrap_or(tail.len());
        expressions.push(tail[..end].trim().to_string());
        rest = &tail[end..];
    }
    expressions
}

fn range_differs(expected: &MetricRange, actual: &MetricRange) -> bool {
    (expected.min - actual.min).abs() > TOLERANCE || (expected.max - actual.max).abs() > TOLERANCE
}

fn metric_mismatches(name: &str, expected: &MetricValue, actual: &MetricValue) -> Vec<String> {
    match (expected, actual) {
        (
            MetricValue::Available {
                value: expected_range,
                estimated: expected_estimated,
            },
            MetricValue::Available {
                value: actual_range,
                estimated: actual_estimated,
            },
        ) => {
            let mut mismatches = Vec::new();
            if range_differs(expected_range, actual_range) {
                mismatches.push(format!(
                    "metrics.{name}: expected range {}-{}, got {}-{}",
                    expected_range.min, expected_range.max, actual_range.min, actual_range.max
                ));
            }
            if expected_estimated != actual_estimated {
                mismatches.push(format!(
                    "metrics.{name}: expected estimated={expected_estimated}, got {actual_estimated}"
                ));
            }
            mismatches
        }
        (MetricValue::Unavailable { .. }, MetricValue::Unavailable { .. }) => Vec::new(),
        (MetricValue::Available { .. }, MetricValue::Unavailable { .. }) => {
            vec![format!(
                "metrics.{name}: expected available, got unavailable"
            )]
        }
        (MetricValue::Unavailable { .. }, MetricValue::Available { .. }) => {
            vec![format!(
                "metrics.{name}: expected unavailable, got available"
            )]
        }
    }
}

fn metrics_mismatches(expected: &SessionMetrics, actual: &SessionMetrics) -> Vec<String> {
    let mut mismatches = metric_mismatches("density", &expected.density, &actual.density);
    mismatches.extend(metric_mismatches("eco", &expected.eco, &actual.eco));
    mismatches
}

fn range_option_mismatches(
    path: &str,
    expected: Option<openpeaks_core::workout::TargetRange>,
    actual: Option<openpeaks_core::workout::TargetRange>,
) -> Vec<String> {
    match (expected, actual) {
        (None, None) => Vec::new(),
        (Some(e), Some(a)) => {
            if (e.min - a.min).abs() > TOLERANCE || (e.max - a.max).abs() > TOLERANCE {
                vec![format!(
                    "{path}: expected {}-{}, got {}-{}",
                    e.min, e.max, a.min, a.max
                )]
            } else {
                Vec::new()
            }
        }
        (Some(e), None) => vec![format!("{path}: expected {}-{}, got null", e.min, e.max)],
        (None, Some(a)) => vec![format!("{path}: expected null, got {}-{}", a.min, a.max)],
    }
}

fn step_mismatches(
    path: &str,
    expected: &openpeaks_core::workout::Step,
    actual: &openpeaks_core::workout::Step,
) -> Vec<String> {
    let mut mismatches = Vec::new();
    let compare_exact = |field: &str, e: String, a: String, out: &mut Vec<String>| {
        if e != a {
            out.push(format!("{path}.{field}: expected {e}, got {a}"));
        }
    };
    compare_exact(
        "intensity_class",
        format!("{:?}", expected.intensity_class),
        format!("{:?}", actual.intensity_class),
        &mut mismatches,
    );
    compare_exact(
        "length_unit",
        format!("{:?}", expected.length_unit),
        format!("{:?}", actual.length_unit),
        &mut mismatches,
    );
    compare_exact(
        "length_value",
        expected.length_value.to_string(),
        actual.length_value.to_string(),
        &mut mismatches,
    );
    compare_exact(
        "open_duration",
        expected.open_duration.to_string(),
        actual.open_duration.to_string(),
        &mut mismatches,
    );
    mismatches.extend(range_option_mismatches(
        &format!("{path}.target"),
        expected.target,
        actual.target,
    ));
    mismatches.extend(range_option_mismatches(
        &format!("{path}.cadence"),
        expected.cadence,
        actual.cadence,
    ));
    mismatches.extend(range_option_mismatches(
        &format!("{path}.estimated_duration"),
        expected.estimated_duration,
        actual.estimated_duration,
    ));
    compare_exact(
        "send_off_seconds",
        format!("{:?}", expected.send_off_seconds),
        format!("{:?}", actual.send_off_seconds),
        &mut mismatches,
    );
    compare_exact(
        "eco_zone",
        format!("{:?}", expected.eco_zone),
        format!("{:?}", actual.eco_zone),
        &mut mismatches,
    );
    compare_exact(
        "recovery_kind",
        format!("{:?}", expected.recovery_kind),
        format!("{:?}", actual.recovery_kind),
        &mut mismatches,
    );
    compare_exact(
        "is_default_recovery",
        expected.is_default_recovery.to_string(),
        actual.is_default_recovery.to_string(),
        &mut mismatches,
    );
    mismatches
}

fn structural_mismatches(expected: &WorkoutDraft, actual: &WorkoutDraft) -> Vec<String> {
    let mut mismatches = Vec::new();
    if expected.sport != actual.sport {
        mismatches.push(format!(
            "sport: expected {:?}, got {:?}",
            expected.sport, actual.sport
        ));
    }
    if expected.primary_length != actual.primary_length {
        mismatches.push(format!(
            "primary_length: expected {:?}, got {:?}",
            expected.primary_length, actual.primary_length
        ));
    }
    if expected.primary_intensity != actual.primary_intensity {
        mismatches.push(format!(
            "primary_intensity: expected {:?}, got {:?}",
            expected.primary_intensity, actual.primary_intensity
        ));
    }
    if expected.blocks.len() != actual.blocks.len() {
        mismatches.push(format!(
            "blocks: expected {}, got {}",
            expected.blocks.len(),
            actual.blocks.len()
        ));
        return mismatches;
    }
    for (block_index, (expected_block, actual_block)) in
        expected.blocks.iter().zip(actual.blocks.iter()).enumerate()
    {
        let path = format!("blocks[{block_index}]");
        match (expected_block, actual_block) {
            (Block::Step(expected_step), Block::Step(actual_step)) => {
                mismatches.extend(step_mismatches(&path, expected_step, actual_step));
            }
            (
                Block::Repeat {
                    repetitions: expected_reps,
                    steps: expected_steps,
                },
                Block::Repeat {
                    repetitions: actual_reps,
                    steps: actual_steps,
                },
            ) => {
                if expected_reps != actual_reps {
                    mismatches.push(format!(
                        "{path}.repetitions: expected {expected_reps}, got {actual_reps}"
                    ));
                }
                if expected_steps.len() != actual_steps.len() {
                    mismatches.push(format!(
                        "{path}.steps: expected {}, got {}",
                        expected_steps.len(),
                        actual_steps.len()
                    ));
                    continue;
                }
                for (step_index, (expected_step, actual_step)) in
                    expected_steps.iter().zip(actual_steps.iter()).enumerate()
                {
                    mismatches.extend(step_mismatches(
                        &format!("{path}.steps[{step_index}]"),
                        expected_step,
                        actual_step,
                    ));
                }
            }
            (Block::Step(_), Block::Repeat { .. }) => {
                mismatches.push(format!("{path}: expected step, got repeat"));
            }
            (Block::Repeat { .. }, Block::Step(_)) => {
                mismatches.push(format!("{path}: expected repeat, got step"));
            }
        }
    }
    mismatches
}

fn row_evaluation_mismatches(
    fixture: &Fixture,
    draft: &WorkoutDraft,
    analysis: &DraftAnalysis,
) -> Vec<String> {
    let mut mismatches = structural_mismatches(&fixture.expected_draft, draft);
    if analysis.issues.is_empty() != fixture.expect_valid {
        mismatches.push(format!(
            "validity: expected issues empty={}, got {} issues: {:?}",
            fixture.expect_valid,
            analysis.issues.len(),
            analysis.issues
        ));
    }
    let description = draft.description.as_deref().unwrap_or("");
    for expression in send_off_expressions(&fixture.prompt) {
        if !description.contains(&expression) {
            mismatches.push(format!(
                "description: missing send-off expression `{expression}`"
            ));
        }
    }
    if let Some(expected_metrics) = &fixture.expected_metrics {
        mismatches.extend(metrics_mismatches(expected_metrics, &analysis.metrics));
    }
    mismatches
}

#[test]
fn fixtures_are_self_consistent() {
    let fixtures = load_fixtures();
    assert_eq!(fixtures.len(), 27, "expected 27 fixture rows");

    let mut seen_ids = HashSet::new();
    let mut failures = Vec::new();
    for fixture in &fixtures {
        assert!(
            seen_ids.insert(fixture.id.clone()),
            "duplicate fixture id {}",
            fixture.id
        );
        let issues = fixture.expected_draft.validate();
        if issues.is_empty() != fixture.expect_valid {
            failures.push(format!(
                "{}: expect_valid={} but validate() returned {} issues: {:?}",
                fixture.id,
                fixture.expect_valid,
                issues.len(),
                issues
            ));
        }
        let description = fixture.expected_draft.description.as_deref().unwrap_or("");
        for expression in send_off_expressions(&fixture.prompt) {
            if !description.contains(&expression) {
                failures.push(format!(
                    "{}: description missing send-off `{expression}`",
                    fixture.id
                ));
            }
        }
        let analysis = fixture.expected_draft.analyze();
        if let Some(expected_metrics) = &fixture.expected_metrics {
            for mismatch in metrics_mismatches(expected_metrics, &analysis.metrics) {
                failures.push(format!("{}: {mismatch}", fixture.id));
            }
        }
    }

    let canonical = &fixtures[0];
    assert_eq!(canonical.id, "canonical-20-80-20");
    assert_eq!(canonical.expected_draft.blocks.len(), 3);
    assert_eq!(canonical.expected_draft.total_length(), Some(7200));

    assert!(
        failures.is_empty(),
        "fixture failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn structural_comparator_ignores_wording_but_catches_shape() {
    let fixtures = load_fixtures();
    let expected = &fixtures[0].expected_draft;

    assert!(structural_mismatches(expected, expected).is_empty());

    let mut reworded = expected.clone();
    reworded.title = "Different title".to_string();
    reworded.description = Some("Other wording".to_string());
    if let Block::Step(step) = &mut reworded.blocks[0] {
        step.name = "Renamed step".to_string();
    }
    assert!(structural_mismatches(expected, &reworded).is_empty());

    let repeat_fixture = &fixtures[1].expected_draft;
    let mut changed_reps = repeat_fixture.clone();
    if let Block::Repeat { repetitions, .. } = &mut changed_reps.blocks[0] {
        *repetitions += 1;
    }
    assert!(!structural_mismatches(repeat_fixture, &changed_reps).is_empty());

    let mut changed_target = expected.clone();
    if let Block::Step(step) = &mut changed_target.blocks[1] {
        step.target = Some(openpeaks_core::workout::TargetRange {
            min: 56.0,
            max: 77.0,
        });
    }
    assert!(!structural_mismatches(expected, &changed_target).is_empty());
}

/// Live provider evaluation. Requires a real in-app provider sign-in stored in
/// OpenPeaks' own Keychain entries; never touches TrainingPeaks.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_provider_eval() {
    let provider = match std::env::var("OPENPEAKS_EVAL_PROVIDER").as_deref() {
        Ok("anthropic") => ModelProvider::Anthropic,
        Ok("openai-codex") => ModelProvider::OpenAiCodex,
        other => {
            panic!("OPENPEAKS_EVAL_PROVIDER must be `anthropic` or `openai-codex`, got {other:?}")
        }
    };
    let accounts = match std::env::var("OPENPEAKS_EVAL_ACCOUNTS").as_deref() {
        Ok("release") => SecretAccounts::release(),
        Ok("debug") | Err(std::env::VarError::NotPresent) => SecretAccounts::debug_live(),
        other => panic!("OPENPEAKS_EVAL_ACCOUNTS must be `debug` or `release`, got {other:?}"),
    };
    let oauth = Arc::new(OAuthManager::new(
        ModelEndpoints::production(),
        Arc::new(KeychainSecretStore::new()),
        accounts,
    ));
    let service = ModelService::new(oauth);

    let fixtures = load_fixtures();
    let mut failures = Vec::new();
    for fixture in &fixtures {
        let prompt = prompt_with_athlete_data(
            &fixture.prompt,
            &fixture.athlete_zones,
            fixture.athlete_ftp_watts,
        )
        .expect("fixture athlete data serializes");
        let model = match provider {
            ModelProvider::Anthropic => "claude-opus-5-5",
            ModelProvider::OpenAiCodex => "gpt-6.2-sol",
        };
        match service.complete_workout(provider, model, &prompt).await {
            Ok(result) => {
                let mismatches =
                    row_evaluation_mismatches(fixture, &result.draft, &result.analysis);
                if mismatches.is_empty() {
                    println!("PASS {}", fixture.id);
                } else {
                    println!("FAIL {}: {}", fixture.id, mismatches.join("; "));
                    failures.push(fixture.id.clone());
                }
            }
            Err(error) => {
                println!("FAIL {}: provider error: {error}", fixture.id);
                failures.push(fixture.id.clone());
            }
        }
    }
    assert!(
        failures.is_empty(),
        "live provider eval failed rows: {}",
        failures.join(", ")
    );
}
