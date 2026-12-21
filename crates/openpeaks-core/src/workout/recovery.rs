use super::{Block, IntensityClass, LengthUnit, RecoveryKind, Step, WorkoutDraft};

const DEFAULT_RECOVERY_NAME: &str = "Recovery (default)";

impl WorkoutDraft {
    /// Inserts a reviewable default recovery between efforts for each simple
    /// repeated active-duration interval that has no explicit rest.
    pub fn apply_default_recovery(&mut self) {
        let mut blocks = Vec::with_capacity(self.blocks.len());
        for block in self.blocks.drain(..) {
            match block {
                Block::Repeat { repetitions, steps }
                    if repetitions >= 2 && is_simple_effort(&steps) =>
                {
                    let mut work = steps[0].clone();
                    work.is_default_recovery = false;
                    let rest = Step {
                        name: DEFAULT_RECOVERY_NAME.to_owned(),
                        intensity_class: IntensityClass::Rest,
                        length_unit: LengthUnit::Second,
                        length_value: default_recovery_seconds(work.length_value),
                        open_duration: false,
                        target: None,
                        cadence: None,
                        estimated_duration: None,
                        send_off_seconds: None,
                        eco_zone: None,
                        recovery_kind: Some(RecoveryKind::Active),
                        is_default_recovery: true,
                    };
                    blocks.push(Block::Repeat {
                        repetitions: repetitions - 1,
                        steps: vec![work.clone(), rest],
                    });
                    blocks.push(Block::Step(work));
                }
                other => blocks.push(other),
            }
        }
        self.blocks = blocks;
    }
}

fn is_simple_effort(steps: &[Step]) -> bool {
    matches!(
        steps,
        [step]
            if step.intensity_class == IntensityClass::Active
                && step.length_unit == LengthUnit::Second
                && !step.open_duration
    )
}

fn default_recovery_seconds(work_seconds: u32) -> u32 {
    let seconds = (f64::from(work_seconds) / 3.0).round() as u32;
    seconds.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workout::{
        DraftAnalysis, IntensityMetric, Issue, LengthMetric, PaceZoneDefaults, Sport, TargetRange,
        to_trainingpeaks_structure,
    };

    const WARNING: &str =
        "recovery was added automatically at one third of the work interval; review before upload";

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

    fn draft(blocks: Vec<Block>) -> WorkoutDraft {
        WorkoutDraft {
            title: "Recovery test".to_owned(),
            sport: Some(Sport::Bike),
            description: None,
            primary_length: LengthMetric::Duration,
            primary_intensity: Some(IntensityMetric::PercentOfFtp),
            blocks,
        }
    }

    fn effort(value: u32) -> Step {
        step(
            "Effort",
            IntensityClass::Active,
            LengthUnit::Second,
            value,
            target(76.0, 90.0),
        )
    }

    #[test]
    fn three_by_thirty_minutes_becomes_two_recoveries_and_no_trailing_rest() {
        let mut draft = draft(vec![Block::Repeat {
            repetitions: 3,
            steps: vec![effort(1800)],
        }]);
        draft.apply_default_recovery();

        assert_eq!(draft.blocks.len(), 2);
        let Block::Repeat { repetitions, steps } = &draft.blocks[0] else {
            panic!("expected repeat first");
        };
        assert_eq!(*repetitions, 2);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].name, "Effort");
        assert!(!steps[0].is_default_recovery);
        assert_eq!(steps[1].name, "Recovery (default)");
        assert_eq!(steps[1].intensity_class, IntensityClass::Rest);
        assert_eq!(steps[1].length_unit, LengthUnit::Second);
        assert_eq!(steps[1].length_value, 600);
        assert!(!steps[1].open_duration);
        assert_eq!(steps[1].target, None);
        assert_eq!(steps[1].cadence, None);
        assert_eq!(steps[1].estimated_duration, None);
        assert_eq!(steps[1].send_off_seconds, None);
        assert_eq!(steps[1].eco_zone, None);
        assert_eq!(steps[1].recovery_kind, Some(RecoveryKind::Active));
        assert!(steps[1].is_default_recovery);

        let Block::Step(final_work) = &draft.blocks[1] else {
            panic!("expected final work step");
        };
        assert_eq!(final_work.name, "Effort");
        assert_eq!(final_work.length_value, 1800);
        assert!(!final_work.is_default_recovery);
        assert_eq!(final_work.target, target(76.0, 90.0));

        let expanded = draft.expand().unwrap();
        assert_eq!(expanded.len(), 5);
        assert_eq!(
            expanded
                .iter()
                .map(|e| (e.step.intensity_class, e.step.length_value))
                .collect::<Vec<_>>(),
            vec![
                (IntensityClass::Active, 1800),
                (IntensityClass::Rest, 600),
                (IntensityClass::Active, 1800),
                (IntensityClass::Rest, 600),
                (IntensityClass::Active, 1800),
            ]
        );
        assert_eq!(draft.total_length(), Some(6600));
        assert!(draft.validate().is_empty(), "{:?}", draft.validate());

        let analysis = draft.analyze();
        assert!(analysis.issues.is_empty(), "{:?}", analysis.issues);
        assert_eq!(analysis.warnings.len(), 1);
        assert_eq!(
            analysis.warnings[0],
            Issue::new("blocks[0].steps[1]", WARNING)
        );
        assert_eq!(analysis.expanded_step_count, Some(5));
        assert_eq!(analysis.total_length, Some(6600));
        let crate::workout::MetricValue::Available { value, estimated } = &analysis.metrics.density
        else {
            panic!("expected density");
        };
        assert!((value.min - 1200.0 / 5400.0).abs() <= 1e-9, "{value:?}");
        assert!((value.max - 1200.0 / 5400.0).abs() <= 1e-9, "{value:?}");
        assert!(!estimated);

        let structure =
            to_trainingpeaks_structure(&draft, None, PaceZoneDefaults::default()).unwrap();
        let steps_json = structure["structure"][0]["steps"].as_array().unwrap();
        assert_eq!(steps_json.len(), 2);
        assert_eq!(steps_json[1]["intensityClass"], "rest");
        assert_eq!(
            steps_json[1]["targets"],
            serde_json::json!([{"minValue": 40, "maxValue": 50}])
        );
        assert_eq!(structure["structure"][0]["length"]["value"], 2);
        assert_eq!(
            structure["structure"][1]["steps"][0]["intensityClass"],
            "active"
        );
    }

    #[test]
    fn two_minute_work_gets_forty_second_recovery() {
        let mut draft = draft(vec![Block::Repeat {
            repetitions: 2,
            steps: vec![effort(120)],
        }]);
        draft.apply_default_recovery();
        let Block::Repeat { steps, .. } = &draft.blocks[0] else {
            panic!("expected repeat");
        };
        assert_eq!(steps[1].length_value, 40);
        assert!(steps[1].is_default_recovery);
    }

    #[test]
    fn recovery_rounds_to_nearest_second_with_one_second_minimum() {
        for (work, expected) in [(1, 1), (2, 1), (4, 1), (5, 2), (7, 2), (8, 3)] {
            let mut draft = draft(vec![Block::Repeat {
                repetitions: 2,
                steps: vec![effort(work)],
            }]);
            draft.apply_default_recovery();
            let Block::Repeat { steps, .. } = &draft.blocks[0] else {
                panic!("expected repeat");
            };
            assert_eq!(steps[1].length_value, expected, "work={work}");
        }
    }

    #[test]
    fn explicit_and_ineligible_repeats_are_unchanged() {
        let cases = vec![
            // Explicit recovery wins.
            vec![Block::Repeat {
                repetitions: 3,
                steps: vec![
                    effort(600),
                    step(
                        "Explicit rest",
                        IntensityClass::Rest,
                        LengthUnit::Second,
                        300,
                        None,
                    ),
                ],
            }],
            // Multiple steps without a rest stay untouched.
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![
                    effort(600),
                    step(
                        "Sprint",
                        IntensityClass::WarmUp,
                        LengthUnit::Second,
                        30,
                        target(45.0, 65.0),
                    ),
                ],
            }],
            // Distance work is untouched.
            vec![Block::Repeat {
                repetitions: 3,
                steps: vec![step(
                    "Swim",
                    IntensityClass::Active,
                    LengthUnit::Meter,
                    100,
                    None,
                )],
            }],
            // One repetition needs no recovery.
            vec![Block::Repeat {
                repetitions: 1,
                steps: vec![effort(600)],
            }],
            // Open work is untouched.
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![{
                    let mut open = effort(600);
                    open.open_duration = true;
                    open
                }],
            }],
            // Non-active single step is untouched.
            vec![Block::Repeat {
                repetitions: 2,
                steps: vec![step(
                    "Run",
                    IntensityClass::WarmUp,
                    LengthUnit::Second,
                    600,
                    target(60.0, 70.0),
                )],
            }],
        ];
        for blocks in cases {
            let before = draft(blocks);
            let mut after = before.clone();
            after.apply_default_recovery();
            assert_eq!(after, before);
        }
    }

    #[test]
    fn rest_without_target_validates_but_work_without_target_does_not() {
        let rest = draft(vec![Block::Step(step(
            "Recovery",
            IntensityClass::Rest,
            LengthUnit::Second,
            300,
            None,
        ))]);
        assert!(rest.validate().is_empty(), "{:?}", rest.validate());

        let work = draft(vec![Block::Step(step(
            "Work",
            IntensityClass::Active,
            LengthUnit::Second,
            300,
            None,
        ))]);
        let issues = work.validate();
        assert!(
            issues.iter().any(|issue| issue.path == "blocks[0].target"),
            "{issues:?}"
        );
    }

    #[test]
    fn recovery_free_repeat_between_warm_up_and_cool_down_blocks_upload() {
        let warm = step(
            "Warm up",
            IntensityClass::WarmUp,
            LengthUnit::Second,
            600,
            target(50.0, 60.0),
        );
        let cool = step(
            "Cool down",
            IntensityClass::CoolDown,
            LengthUnit::Second,
            600,
            target(40.0, 55.0),
        );
        let draft = draft(vec![
            Block::Step(warm),
            Block::Repeat {
                repetitions: 3,
                steps: vec![effort(1800)],
            },
            Block::Step(cool),
        ]);
        let expected = Issue::new(
            "blocks[1].steps",
            "repeated work intervals require recovery between efforts",
        );
        assert!(draft.validate().contains(&expected));
        assert!(matches!(
            crate::trainingpeaks::create_body(
                1,
                chrono::NaiveDate::from_ymd_opt(2030, 1, 1).unwrap(),
                None,
                &draft,
                None,
                crate::workout::PaceZoneDefaults::default(),
            ),
            Err(crate::error::CoreError::Validation(_))
        ));
    }

    #[test]
    fn deleting_recovery_from_a_simple_repeat_blocks_upload() {
        let draft = draft(vec![Block::Repeat {
            repetitions: 2,
            steps: vec![effort(600)],
        }]);
        let issues = draft.validate();
        let expected = Issue::new(
            "blocks[0].steps",
            "repeated work intervals require recovery between efforts",
        );
        assert!(issues.contains(&expected), "{issues:?}");
        assert!(matches!(
            crate::trainingpeaks::create_body(
                1,
                chrono::NaiveDate::from_ymd_opt(2030, 1, 1).unwrap(),
                None,
                &draft,
                None,
                crate::workout::PaceZoneDefaults::default(),
            ),
            Err(crate::error::CoreError::Validation(_))
        ));
        let analysis: DraftAnalysis = draft.analyze();
        assert!(analysis.warnings.is_empty());
        assert!(
            analysis
                .issues
                .contains(&Issue::new("blocks[0].steps", expected.message))
        );
    }

    #[test]
    fn warnings_report_actual_paths_for_top_level_and_repeat_steps() {
        let mut rest = step(
            "Recovery (default)",
            IntensityClass::Rest,
            LengthUnit::Second,
            200,
            None,
        );
        rest.is_default_recovery = true;
        let mut draft = draft(vec![
            Block::Step(effort(600)),
            Block::Step(rest.clone()),
            Block::Repeat {
                repetitions: 2,
                steps: vec![effort(600), rest],
            },
        ]);
        let analysis = draft.analyze();
        assert!(analysis.issues.is_empty(), "{:?}", analysis.issues);
        assert_eq!(
            analysis.warnings,
            vec![
                Issue::new("blocks[1]", WARNING),
                Issue::new("blocks[2].steps[1]", WARNING),
            ]
        );
        // Deserialization tolerance for the provenance flag.
        let mut value = serde_json::to_value(&draft).unwrap();
        value["blocks"][0]
            .as_object_mut()
            .unwrap()
            .remove("is_default_recovery");
        draft = serde_json::from_value(value).unwrap();
        assert!(!draft.blocks[0].as_step().unwrap().is_default_recovery);
    }

    impl Block {
        fn as_step(&self) -> Option<&Step> {
            match self {
                Block::Step(step) => Some(step),
                Block::Repeat { .. } => None,
            }
        }
    }
}
