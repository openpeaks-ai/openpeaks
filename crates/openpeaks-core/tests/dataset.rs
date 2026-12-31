use chrono::NaiveDate;
use openpeaks_core::CoreError;
use openpeaks_core::analytics::DateRange;
use openpeaks_core::artifact::{Visual, VisualKind};
use openpeaks_core::dataset::{
    AggFunc, AggSpec, Cell, Column, ColumnKind, DataInput, DataQuery, DataSource, DataTable,
    Encoding, FilterOp, FitKind, LapRecord, MAX_OUTPUT_ROWS, PeakRecord, SampleRecord, Scale, Step,
    WorkoutRecord, ZoneRecord, build_laps, build_peaks, build_samples, build_workouts, build_zones,
    execute_steps, resolve_data_visual, run_query,
};
use openpeaks_core::trainingpeaks::Discipline;
use serde_json::{Value, json};

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn number_column(name: &str) -> Column {
    Column {
        name: name.to_string(),
        label: name.to_string(),
        kind: ColumnKind::Number,
        unit: None,
    }
}

fn text_column(name: &str) -> Column {
    Column {
        name: name.to_string(),
        label: name.to_string(),
        kind: ColumnKind::Text,
        unit: None,
    }
}

fn cell_at(table: &DataTable, row: usize, column: &str) -> Cell {
    let index = table.column_index(column).unwrap();
    table.rows[row][index].clone()
}

fn column_index(table: &DataTable, column: &str) -> usize {
    table.column_index(column).unwrap()
}

fn numbers(table: &DataTable, column: &str) -> Vec<f64> {
    let index = column_index(table, column);
    table
        .rows
        .iter()
        .map(|row| match &row[index] {
            Cell::Number(value) => *value,
            other => panic!("expected number in `{column}`, got {other:?}"),
        })
        .collect()
}

fn assert_close(actual: &Cell, expected: f64, tolerance: f64) {
    match actual {
        Cell::Number(value) => assert!(
            (value - expected).abs() <= tolerance,
            "expected {expected} ± {tolerance}, got {value}"
        ),
        other => panic!("expected number {expected}, got {other:?}"),
    }
}

fn config_message<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
    match result {
        Err(CoreError::Config(message)) => message,
        other => panic!("expected a config error, got {other:?}"),
    }
}

fn derive(name: &str, expr: &str) -> Step {
    Step::Derive {
        name: name.to_string(),
        expr: expr.to_string(),
        label: None,
        unit: None,
    }
}

fn filter(column: &str, op: FilterOp, value: Value) -> Step {
    Step::Filter {
        column: column.to_string(),
        op,
        value,
    }
}

fn agg(func: AggFunc, column: Option<&str>) -> AggSpec {
    AggSpec {
        func,
        column: column.map(str::to_string),
        output: None,
        label: None,
        unit: None,
    }
}

fn workout_record(
    athlete_id: u64,
    athlete: &str,
    workout_id: u64,
    date: &str,
    discipline: Discipline,
) -> WorkoutRecord {
    WorkoutRecord {
        athlete_id,
        athlete: athlete.to_string(),
        workout_id,
        day: day(date),
        title: Some(format!("Workout {workout_id}")),
        discipline,
        start_time: Some("12:00:00".to_string()),
        duration_seconds: Some(3600.0),
        distance_m: Some(30_000.0),
        tss: Some(80.0),
        normalized_power_w: Some(210.0),
        average_power_w: Some(200.0),
        maximum_power_w: Some(600.0),
        average_heart_rate: Some(145.0),
        maximum_heart_rate: Some(175.0),
        average_cadence: Some(90.0),
        maximum_cadence: Some(110.0),
        average_speed_mps: Some(8.3),
        maximum_speed_mps: Some(15.0),
        elevation_gain_m: Some(200.0),
        elevation_loss_m: Some(200.0),
        calories: Some(900.0),
        intensity_factor: Some(0.8),
        work_kj: Some(720.0),
        rpe: Some(6.0),
        feeling: Some(4.0),
        compliance_duration_pct: Some(100.0),
        compliance_tss_pct: Some(100.0),
        last_modified: Some("2026-01-05T13:00:00".to_string()),
    }
}

fn peak_record(
    athlete_id: u64,
    workout_id: u64,
    date: &str,
    discipline: Discipline,
    channel: &str,
    interval_seconds: f64,
    value: f64,
) -> PeakRecord {
    PeakRecord {
        athlete_id,
        athlete: "Ada".to_string(),
        workout_id,
        day: day(date),
        discipline,
        channel: channel.to_string(),
        interval_seconds,
        value,
    }
}

fn zone_record(
    athlete_id: u64,
    workout_id: u64,
    date: &str,
    discipline: Discipline,
    zone_index: u64,
    seconds: f64,
) -> ZoneRecord {
    ZoneRecord {
        athlete_id,
        athlete: "Ada".to_string(),
        workout_id,
        day: day(date),
        discipline,
        channel: "power".to_string(),
        zone_index,
        zone: format!("Zone {zone_index}"),
        minimum: Some(150.0),
        maximum: Some(200.0),
        seconds,
    }
}

fn lap_record(athlete_id: u64, workout_id: u64, date: &str, discipline: Discipline) -> LapRecord {
    LapRecord {
        athlete_id,
        athlete: "Ada".to_string(),
        workout_id,
        day: day(date),
        discipline,
        lap: 1,
        name: Some("Lap 1".to_string()),
        begin_s: Some(0.0),
        end_s: Some(600.0),
        elapsed_s: Some(600.0),
        distance_m: Some(5_000.0),
        average_power_w: Some(240.0),
        maximum_power_w: Some(500.0),
        normalized_power_w: Some(250.0),
        average_heart_rate: Some(150.0),
        maximum_heart_rate: Some(170.0),
        average_cadence: Some(90.0),
        average_speed_mps: Some(8.3),
        elevation_gain_m: Some(20.0),
        tss: Some(15.0),
        variability_index: Some(1.04),
        watts_per_kg: Some(3.4),
    }
}

fn sample_record(
    athlete_id: u64,
    workout_id: u64,
    date: &str,
    discipline: Discipline,
    time_s: f64,
) -> SampleRecord {
    SampleRecord {
        athlete_id,
        athlete: "Ada".to_string(),
        workout_id,
        day: day(date),
        discipline,
        time_s,
        distance_m: Some(time_s * 8.0),
        power_w: Some(240.0),
        heart_rate_bpm: Some(150.0),
        cadence_rpm: Some(90.0),
        speed_mps: Some(8.0),
        elevation_m: Some(100.0),
        lat: Some(40.0),
        lon: Some(-105.0),
    }
}

fn workout_query(athlete_ids: Vec<u64>, range: DateRange) -> DataQuery {
    DataQuery {
        source: DataSource::Workouts,
        athlete_ids,
        range,
        workout_ids: Vec::new(),
        disciplines: Vec::new(),
        max_workouts: None,
        steps: Vec::new(),
    }
}

#[test]
fn builders_expose_contract_columns_and_empty_slices() {
    let expected_workouts = [
        "day",
        "athlete_id",
        "athlete",
        "workout_id",
        "title",
        "discipline",
        "start_time",
        "duration_s",
        "distance_m",
        "tss",
        "normalized_power_w",
        "avg_power_w",
        "max_power_w",
        "avg_hr_bpm",
        "max_hr_bpm",
        "avg_cadence_rpm",
        "max_cadence_rpm",
        "avg_speed_mps",
        "max_speed_mps",
        "elevation_gain_m",
        "elevation_loss_m",
        "calories",
        "intensity_factor",
        "work_kj",
        "rpe",
        "feeling",
        "compliance_duration_pct",
        "compliance_tss_pct",
    ];
    let expected_peaks = [
        "day",
        "athlete_id",
        "athlete",
        "workout_id",
        "discipline",
        "channel",
        "interval_s",
        "value",
    ];
    let expected_zones = [
        "day",
        "athlete_id",
        "athlete",
        "workout_id",
        "discipline",
        "channel",
        "zone_index",
        "zone",
        "minimum",
        "maximum",
        "seconds",
    ];
    let expected_laps = [
        "day",
        "athlete_id",
        "athlete",
        "workout_id",
        "discipline",
        "lap",
        "name",
        "begin_s",
        "end_s",
        "elapsed_s",
        "distance_m",
        "avg_power_w",
        "max_power_w",
        "normalized_power_w",
        "avg_hr_bpm",
        "max_hr_bpm",
        "avg_cadence_rpm",
        "avg_speed_mps",
        "elevation_gain_m",
        "tss",
        "vi",
        "watts_per_kg",
    ];
    let expected_samples = [
        "day",
        "athlete_id",
        "athlete",
        "workout_id",
        "discipline",
        "t_s",
        "distance_m",
        "power_w",
        "heart_rate_bpm",
        "cadence_rpm",
        "speed_mps",
        "elevation_m",
        "lat",
        "lon",
    ];

    for (table, expected) in [
        (build_workouts(&[]).unwrap(), &expected_workouts[..]),
        (build_peaks(&[]).unwrap(), &expected_peaks[..]),
        (build_zones(&[]).unwrap(), &expected_zones[..]),
        (build_laps(&[]).unwrap(), &expected_laps[..]),
        (build_samples(&[]).unwrap(), &expected_samples[..]),
    ] {
        let names: Vec<&str> = table
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect();
        assert_eq!(names, expected);
        assert!(table.rows.is_empty());
    }
}

#[test]
fn builders_map_records_to_cells() {
    let workouts = build_workouts(&[workout_record(
        7,
        "Ada",
        101,
        "2026-01-05",
        Discipline::Bike,
    )])
    .unwrap();
    assert_eq!(workouts.rows.len(), 1);
    assert_eq!(
        cell_at(&workouts, 0, "day"),
        Cell::Text("2026-01-05".into())
    );
    assert_eq!(cell_at(&workouts, 0, "athlete_id"), Cell::Number(7.0));
    assert_eq!(cell_at(&workouts, 0, "athlete"), Cell::Text("Ada".into()));
    assert_eq!(cell_at(&workouts, 0, "workout_id"), Cell::Number(101.0));
    assert_eq!(
        cell_at(&workouts, 0, "title"),
        Cell::Text("Workout 101".into())
    );
    assert_eq!(
        cell_at(&workouts, 0, "discipline"),
        Cell::Text("bike".into())
    );
    assert_eq!(cell_at(&workouts, 0, "duration_s"), Cell::Number(3600.0));
    assert_eq!(cell_at(&workouts, 0, "tss"), Cell::Number(80.0));
    assert_eq!(
        cell_at(&workouts, 0, "compliance_tss_pct"),
        Cell::Number(100.0)
    );
    let day_column = &workouts.columns[column_index(&workouts, "day")];
    assert_eq!(day_column.kind, ColumnKind::Date);
    let duration_column = &workouts.columns[column_index(&workouts, "duration_s")];
    assert_eq!(duration_column.unit.as_deref(), Some("s"));

    let peaks = build_peaks(&[peak_record(
        7,
        101,
        "2026-01-05",
        Discipline::Bike,
        "power",
        300.0,
        320.0,
    )])
    .unwrap();
    assert_eq!(cell_at(&peaks, 0, "channel"), Cell::Text("power".into()));
    assert_eq!(cell_at(&peaks, 0, "interval_s"), Cell::Number(300.0));
    assert_eq!(cell_at(&peaks, 0, "value"), Cell::Number(320.0));

    let zones = build_zones(&[zone_record(
        7,
        101,
        "2026-01-05",
        Discipline::Bike,
        2,
        1200.0,
    )])
    .unwrap();
    assert_eq!(cell_at(&zones, 0, "channel"), Cell::Text("power".into()));
    assert_eq!(cell_at(&zones, 0, "zone_index"), Cell::Number(2.0));
    assert_eq!(cell_at(&zones, 0, "zone"), Cell::Text("Zone 2".into()));
    assert_eq!(cell_at(&zones, 0, "minimum"), Cell::Number(150.0));
    assert_eq!(cell_at(&zones, 0, "seconds"), Cell::Number(1200.0));

    let laps = build_laps(&[lap_record(7, 101, "2026-01-05", Discipline::Bike)]).unwrap();
    assert_eq!(cell_at(&laps, 0, "lap"), Cell::Number(1.0));
    assert_eq!(cell_at(&laps, 0, "name"), Cell::Text("Lap 1".into()));
    assert_eq!(cell_at(&laps, 0, "vi"), Cell::Number(1.04));
    assert_eq!(cell_at(&laps, 0, "watts_per_kg"), Cell::Number(3.4));

    let samples =
        build_samples(&[sample_record(7, 101, "2026-01-05", Discipline::Bike, 5.0)]).unwrap();
    assert_eq!(cell_at(&samples, 0, "t_s"), Cell::Number(5.0));
    assert_eq!(cell_at(&samples, 0, "power_w"), Cell::Number(240.0));
    assert_eq!(cell_at(&samples, 0, "lat"), Cell::Number(40.0));
    assert_eq!(cell_at(&samples, 0, "lon"), Cell::Number(-105.0));
}

#[test]
fn builders_leave_missing_values_null() {
    let mut record = workout_record(7, "Ada", 101, "2026-01-05", Discipline::Run);
    record.title = None;
    record.duration_seconds = None;
    record.tss = None;
    record.average_power_w = Some(f64::NAN);
    let table = build_workouts(&[record]).unwrap();
    assert_eq!(cell_at(&table, 0, "title"), Cell::Null);
    assert_eq!(cell_at(&table, 0, "duration_s"), Cell::Null);
    assert_eq!(cell_at(&table, 0, "tss"), Cell::Null);
    assert_eq!(cell_at(&table, 0, "avg_power_w"), Cell::Null);
    assert_eq!(cell_at(&table, 0, "discipline"), Cell::Text("run".into()));
}

#[test]
fn derive_arithmetic_functions_and_text() {
    let table = DataTable::new(
        vec![
            number_column("a"),
            number_column("b"),
            text_column("label"),
            number_column("empty"),
        ],
        vec![
            vec![
                Cell::Number(6.0),
                Cell::Number(2.0),
                Cell::Text("hi".into()),
                Cell::Null,
            ],
            vec![
                Cell::Number(-3.0),
                Cell::Number(0.0),
                Cell::Text("there".into()),
                Cell::Null,
            ],
        ],
    );
    let steps = vec![
        derive("sum", "a + b * 2"),
        derive("neg", "-a"),
        derive("pos", "+a"),
        derive("not_b", "!b"),
        derive("abs_v", "abs(a)"),
        derive("sqrt_v", "sqrt(abs(a))"),
        derive("ln_v", "ln(a)"),
        derive("log10_v", "log10(a)"),
        derive("exp_v", "exp(b)"),
        derive("round_v", "round(a / 4, 1)"),
        derive("floor_v", "floor(a / 4)"),
        derive("ceil_v", "ceil(a / 4)"),
        derive("min_v", "min(a, b, 100)"),
        derive("max_v", "max(a, b, 100)"),
        derive("clamp_v", "clamp(a, 0, 5)"),
        derive("if_v", "if(a > 0, a, -a)"),
        derive("coalesce_v", "coalesce(empty, b, 9)"),
        derive("isnull_v", "isnull(empty)"),
        derive("concat_v", "label + \"!\""),
        derive("compare_v", "a > b"),
        derive("logic_v", "(a > 0 && b > 0) || a == -3"),
        derive("mod_v", "a % 4"),
        Step::Derive {
            name: "labelled".into(),
            expr: "a + 1".into(),
            label: Some("A plus one".into()),
            unit: Some("W".into()),
        },
    ];
    let table = execute_steps(table, &steps).unwrap();

    assert_eq!(cell_at(&table, 0, "sum"), Cell::Number(10.0));
    assert_eq!(cell_at(&table, 1, "sum"), Cell::Number(-3.0));
    assert_eq!(cell_at(&table, 0, "neg"), Cell::Number(-6.0));
    assert_eq!(cell_at(&table, 1, "neg"), Cell::Number(3.0));
    assert_eq!(cell_at(&table, 0, "pos"), Cell::Number(6.0));
    assert_eq!(cell_at(&table, 0, "not_b"), Cell::Number(0.0));
    assert_eq!(cell_at(&table, 1, "not_b"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 0, "abs_v"), Cell::Number(6.0));
    assert_eq!(cell_at(&table, 1, "abs_v"), Cell::Number(3.0));
    assert_close(&cell_at(&table, 0, "sqrt_v"), 2.449489742783178, 1e-9);
    assert_close(&cell_at(&table, 1, "sqrt_v"), 1.7320508075688772, 1e-9);
    assert_close(&cell_at(&table, 0, "ln_v"), 1.791759469228055, 1e-9);
    assert_eq!(cell_at(&table, 1, "ln_v"), Cell::Null);
    assert_close(&cell_at(&table, 0, "log10_v"), 0.7781512503836436, 1e-9);
    assert_eq!(cell_at(&table, 1, "log10_v"), Cell::Null);
    assert_close(&cell_at(&table, 0, "exp_v"), 7.38905609893065, 1e-9);
    assert_eq!(cell_at(&table, 1, "exp_v"), Cell::Number(1.0));
    assert_close(&cell_at(&table, 0, "round_v"), 1.5, 1e-9);
    assert_close(&cell_at(&table, 1, "round_v"), -0.8, 1e-9);
    assert_close(&cell_at(&table, 0, "floor_v"), 1.0, 1e-9);
    assert_close(&cell_at(&table, 1, "floor_v"), -1.0, 1e-9);
    assert_close(&cell_at(&table, 0, "ceil_v"), 2.0, 1e-9);
    assert_close(&cell_at(&table, 1, "ceil_v"), 0.0, 1e-9);
    assert_eq!(cell_at(&table, 0, "min_v"), Cell::Number(2.0));
    assert_eq!(cell_at(&table, 1, "min_v"), Cell::Number(-3.0));
    assert_eq!(cell_at(&table, 0, "max_v"), Cell::Number(100.0));
    assert_eq!(cell_at(&table, 1, "max_v"), Cell::Number(100.0));
    assert_eq!(cell_at(&table, 0, "clamp_v"), Cell::Number(5.0));
    assert_eq!(cell_at(&table, 1, "clamp_v"), Cell::Number(0.0));
    assert_eq!(cell_at(&table, 0, "if_v"), Cell::Number(6.0));
    assert_eq!(cell_at(&table, 1, "if_v"), Cell::Number(3.0));
    assert_eq!(cell_at(&table, 0, "coalesce_v"), Cell::Number(2.0));
    assert_eq!(cell_at(&table, 1, "coalesce_v"), Cell::Number(0.0));
    assert_eq!(cell_at(&table, 0, "isnull_v"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 0, "concat_v"), Cell::Text("hi!".into()));
    assert_eq!(cell_at(&table, 1, "concat_v"), Cell::Text("there!".into()));
    assert_eq!(cell_at(&table, 0, "compare_v"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 1, "compare_v"), Cell::Number(0.0));
    assert_eq!(cell_at(&table, 0, "logic_v"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 1, "logic_v"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 0, "mod_v"), Cell::Number(2.0));

    let labelled = &table.columns[column_index(&table, "labelled")];
    assert_eq!(labelled.label, "A plus one");
    assert_eq!(labelled.unit.as_deref(), Some("W"));
    assert_eq!(labelled.kind, ColumnKind::Number);
    let concat = &table.columns[column_index(&table, "concat_v")];
    assert_eq!(concat.kind, ColumnKind::Text);
    assert_eq!(concat.label, "concat_v");
}

#[test]
fn derive_invalid_operands_become_null() {
    let table = DataTable::new(
        vec![number_column("a"), number_column("b"), text_column("label")],
        vec![vec![
            Cell::Number(6.0),
            Cell::Number(0.0),
            Cell::Text("x".into()),
        ]],
    );
    let steps = vec![
        derive("div_zero", "a / b"),
        derive("mod_zero", "a % b"),
        derive("text_math", "label * 2"),
        derive("mixed_add", "label + a"),
        derive("null_math", "a + 1 / b"),
        derive("sqrt_negative", "sqrt(-a)"),
        derive("ln_zero", "ln(b)"),
        derive("clamp_bad", "clamp(a, 5, 1)"),
    ];
    let table = execute_steps(table, &steps).unwrap();
    for name in [
        "div_zero",
        "mod_zero",
        "text_math",
        "mixed_add",
        "null_math",
        "sqrt_negative",
        "ln_zero",
        "clamp_bad",
    ] {
        assert_eq!(cell_at(&table, 0, name), Cell::Null, "{name}");
    }
}

#[test]
fn derive_replaces_existing_column() {
    let table = DataTable::new(
        vec![number_column("a")],
        vec![vec![Cell::Number(2.0)], vec![Cell::Number(3.0)]],
    );
    let table = execute_steps(
        table,
        &[Step::Derive {
            name: "a".into(),
            expr: "a * 10".into(),
            label: Some("Scaled".into()),
            unit: Some("m".into()),
        }],
    )
    .unwrap();
    assert_eq!(table.columns.len(), 1);
    assert_eq!(table.columns[0].label, "Scaled");
    assert_eq!(table.columns[0].unit.as_deref(), Some("m"));
    assert_eq!(numbers(&table, "a"), vec![20.0, 30.0]);
}

#[test]
fn derive_rejects_unknown_identifiers_and_limits() {
    let table = DataTable::new(vec![number_column("a")], vec![vec![Cell::Number(1.0)]]);

    let message = config_message(execute_steps(table.clone(), &[derive("x", "missing + 1")]));
    assert!(message.contains("missing"), "{message}");

    let message = config_message(execute_steps(table.clone(), &[derive("x", "A + 1")]));
    assert!(message.contains('A'), "{message}");

    let message = config_message(execute_steps(table.clone(), &[derive("x", "nope(1)")]));
    assert!(message.contains("nope"), "{message}");

    let long = "1".repeat(513);
    let message = config_message(execute_steps(table.clone(), &[derive("x", &long)]));
    assert!(message.contains("512"), "{message}");

    let deep = format!("{}1{}", "(".repeat(33), ")".repeat(33));
    let message = config_message(execute_steps(table.clone(), &[derive("x", &deep)]));
    assert!(message.contains("depth"), "{message}");

    let ok_depth = format!("{}1{}", "(".repeat(32), ")".repeat(32));
    let table = execute_steps(table.clone(), &[derive("x", &ok_depth)]).unwrap();
    assert_eq!(cell_at(&table, 0, "x"), Cell::Number(1.0));

    let message = config_message(execute_steps(table.clone(), &[derive("x", "a +")]));
    assert!(!message.is_empty());
    let message = config_message(execute_steps(table, &[derive("x", "")]));
    assert!(message.contains("empty"), "{message}");
}

#[test]
fn filters_follow_null_and_scalar_semantics() {
    let table = DataTable::new(
        vec![number_column("id"), number_column("x"), text_column("tag")],
        vec![
            vec![
                Cell::Number(1.0),
                Cell::Number(10.0),
                Cell::Text("a".into()),
            ],
            vec![
                Cell::Number(2.0),
                Cell::Number(20.0),
                Cell::Text("b".into()),
            ],
            vec![Cell::Number(3.0), Cell::Null, Cell::Null],
            vec![Cell::Number(4.0), Cell::Number(5.0), Cell::Text("a".into())],
        ],
    );
    let run = |step: Step| -> Vec<f64> {
        let result = execute_steps(table.clone(), &[step]).unwrap();
        numbers(&result, "id")
    };

    assert_eq!(run(filter("x", FilterOp::Eq, json!(10))), vec![1.0]);
    assert_eq!(
        run(filter("x", FilterOp::Ne, json!(10))),
        vec![2.0, 3.0, 4.0]
    );
    assert_eq!(run(filter("x", FilterOp::Gt, json!(10))), vec![2.0]);
    assert_eq!(run(filter("x", FilterOp::Gte, json!(10))), vec![1.0, 2.0]);
    assert_eq!(run(filter("x", FilterOp::Lt, json!(10))), vec![4.0]);
    assert_eq!(run(filter("x", FilterOp::Lte, json!(10))), vec![1.0, 4.0]);
    assert_eq!(
        run(filter("x", FilterOp::In, json!([10, 5]))),
        vec![1.0, 4.0]
    );
    assert_eq!(
        run(filter("x", FilterOp::NotIn, json!([10]))),
        vec![2.0, 3.0, 4.0]
    );
    assert_eq!(run(filter("x", FilterOp::IsNull, Value::Null)), vec![3.0]);
    assert_eq!(
        run(filter("x", FilterOp::NotNull, Value::Null)),
        vec![1.0, 2.0, 4.0]
    );
    assert_eq!(run(filter("tag", FilterOp::Eq, json!("a"))), vec![1.0, 4.0]);
    assert_eq!(
        run(filter("x", FilterOp::Eq, Value::Null)),
        Vec::<f64>::new()
    );
    assert_eq!(
        run(filter("x", FilterOp::Ne, Value::Null)),
        vec![1.0, 2.0, 3.0, 4.0]
    );

    let message = config_message(execute_steps(
        table.clone(),
        &[filter("x", FilterOp::In, json!(10))],
    ));
    assert!(message.contains("array"), "{message}");

    let message = config_message(execute_steps(
        table.clone(),
        &[filter("nope", FilterOp::Eq, json!(1))],
    ));
    assert!(message.contains("nope"), "{message}");

    let message = config_message(execute_steps(
        table,
        &[filter("x", FilterOp::Eq, json!([1, 2]))],
    ));
    assert!(message.contains("scalar"), "{message}");
}

#[test]
fn aggregate_computes_each_function_in_first_seen_group_order() {
    let table = DataTable::new(
        vec![text_column("g"), number_column("v")],
        vec![
            vec![Cell::Text("b".into()), Cell::Number(1.0)],
            vec![Cell::Text("a".into()), Cell::Number(2.0)],
            vec![Cell::Text("b".into()), Cell::Number(3.0)],
            vec![Cell::Text("a".into()), Cell::Null],
            vec![Cell::Text("b".into()), Cell::Number(4.0)],
            vec![Cell::Text("a".into()), Cell::Number(5.0)],
        ],
    );
    let specs = vec![
        agg(AggFunc::Count, None),
        agg(AggFunc::Count, Some("v")),
        agg(AggFunc::Sum, Some("v")),
        agg(AggFunc::Mean, Some("v")),
        agg(AggFunc::Min, Some("v")),
        agg(AggFunc::Max, Some("v")),
        agg(AggFunc::Median, Some("v")),
        agg(AggFunc::P90, Some("v")),
        agg(AggFunc::P95, Some("v")),
        agg(AggFunc::P99, Some("v")),
        agg(AggFunc::First, Some("v")),
        agg(AggFunc::Last, Some("v")),
        AggSpec {
            func: AggFunc::Sum,
            column: Some("v".to_string()),
            output: Some("total".into()),
            label: None,
            unit: None,
        },
    ];
    let table = execute_steps(
        table,
        &[Step::Aggregate {
            by: vec!["g".into()],
            values: specs,
        }],
    )
    .unwrap();

    assert_eq!(table.rows.len(), 2);
    assert_eq!(cell_at(&table, 0, "g"), Cell::Text("b".into()));
    assert_eq!(cell_at(&table, 1, "g"), Cell::Text("a".into()));
    assert_eq!(numbers(&table, "count"), vec![3.0, 3.0]);
    assert_eq!(numbers(&table, "v_count"), vec![3.0, 2.0]);
    assert_eq!(numbers(&table, "v_sum"), vec![8.0, 7.0]);
    assert_close(&cell_at(&table, 0, "v_mean"), 8.0 / 3.0, 1e-9);
    assert_close(&cell_at(&table, 1, "v_mean"), 3.5, 1e-9);
    assert_eq!(numbers(&table, "v_min"), vec![1.0, 2.0]);
    assert_eq!(numbers(&table, "v_max"), vec![4.0, 5.0]);
    assert_eq!(numbers(&table, "v_median"), vec![3.0, 3.5]);
    assert_close(&cell_at(&table, 0, "v_p90"), 3.8, 1e-9);
    assert_close(&cell_at(&table, 1, "v_p90"), 4.7, 1e-9);
    assert_close(&cell_at(&table, 0, "v_p95"), 3.9, 1e-9);
    assert_close(&cell_at(&table, 1, "v_p95"), 4.85, 1e-9);
    assert_close(&cell_at(&table, 0, "v_p99"), 3.98, 1e-9);
    assert_close(&cell_at(&table, 1, "v_p99"), 4.97, 1e-9);
    assert_eq!(numbers(&table, "v_first"), vec![1.0, 2.0]);
    assert_eq!(numbers(&table, "v_last"), vec![4.0, 5.0]);
    assert_eq!(numbers(&table, "total"), vec![8.0, 7.0]);
}

#[test]
fn aggregate_handles_empty_groups_and_empty_tables() {
    let one_row = DataTable::new(
        vec![text_column("g"), number_column("v")],
        vec![vec![Cell::Text("z".into()), Cell::Null]],
    );
    let table = execute_steps(
        one_row,
        &[Step::Aggregate {
            by: vec!["g".into()],
            values: vec![
                agg(AggFunc::Count, None),
                agg(AggFunc::Count, Some("v")),
                agg(AggFunc::Sum, Some("v")),
                agg(AggFunc::Mean, Some("v")),
                agg(AggFunc::Min, Some("v")),
                agg(AggFunc::Max, Some("v")),
                agg(AggFunc::Median, Some("v")),
                agg(AggFunc::First, Some("v")),
                agg(AggFunc::Last, Some("v")),
            ],
        }],
    )
    .unwrap();
    assert_eq!(cell_at(&table, 0, "count"), Cell::Number(1.0));
    assert_eq!(cell_at(&table, 0, "v_count"), Cell::Number(0.0));
    for name in [
        "v_sum", "v_mean", "v_min", "v_max", "v_median", "v_first", "v_last",
    ] {
        assert_eq!(cell_at(&table, 0, name), Cell::Null, "{name}");
    }

    let empty = DataTable::new(vec![text_column("g"), number_column("v")], Vec::new());
    let grouped = execute_steps(
        empty.clone(),
        &[Step::Aggregate {
            by: vec!["g".into()],
            values: vec![agg(AggFunc::Count, None)],
        }],
    )
    .unwrap();
    assert!(grouped.rows.is_empty());

    let ungrouped = execute_steps(
        empty,
        &[Step::Aggregate {
            by: Vec::new(),
            values: vec![agg(AggFunc::Count, None), agg(AggFunc::Sum, Some("v"))],
        }],
    )
    .unwrap();
    assert_eq!(ungrouped.rows.len(), 1);
    assert_eq!(cell_at(&ungrouped, 0, "count"), Cell::Number(0.0));
    assert_eq!(cell_at(&ungrouped, 0, "v_sum"), Cell::Null);

    let bad = config_message(execute_steps(
        DataTable::new(vec![number_column("v")], Vec::new()),
        &[Step::Aggregate {
            by: Vec::new(),
            values: vec![agg(AggFunc::Sum, None)],
        }],
    ));
    assert!(bad.contains("column"), "{bad}");
}

#[test]
fn rolling_uses_previous_rows_including_current_and_skips_nulls() {
    let table = DataTable::new(
        vec![number_column("v")],
        vec![
            vec![Cell::Number(1.0)],
            vec![Cell::Number(2.0)],
            vec![Cell::Null],
            vec![Cell::Number(4.0)],
            vec![Cell::Number(5.0)],
        ],
    );
    let table = execute_steps(
        table,
        &[
            Step::Rolling {
                column: "v".into(),
                window: 3,
                func: AggFunc::Mean,
                output: "roll_mean".into(),
                label: None,
                unit: None,
            },
            Step::Rolling {
                column: "v".into(),
                window: 2,
                func: AggFunc::Sum,
                output: "roll_sum".into(),
                label: None,
                unit: None,
            },
            Step::Rolling {
                column: "v".into(),
                window: 3,
                func: AggFunc::Count,
                output: "roll_count".into(),
                label: None,
                unit: None,
            },
        ],
    )
    .unwrap();
    let means = numbers(&table, "roll_mean");
    for (actual, expected) in means.iter().zip([1.0, 1.5, 1.5, 3.0, 4.5]) {
        assert!((actual - expected).abs() <= 1e-9, "{actual} vs {expected}");
    }
    assert_eq!(numbers(&table, "roll_sum"), vec![1.0, 3.0, 2.0, 4.0, 9.0]);
    assert_eq!(numbers(&table, "roll_count"), vec![1.0, 2.0, 2.0, 2.0, 2.0]);

    let message = config_message(execute_steps(
        DataTable::new(vec![number_column("v")], vec![vec![Cell::Number(1.0)]]),
        &[Step::Rolling {
            column: "v".into(),
            window: 0,
            func: AggFunc::Mean,
            output: "x".into(),
            label: None,
            unit: None,
        }],
    ));
    assert!(message.contains("window"), "{message}");
}

#[test]
fn histogram_counts_nulls_skipped_and_bins_sorted() {
    let table = DataTable::new(
        vec![number_column("power")],
        vec![
            vec![Cell::Number(-1.5)],
            vec![Cell::Number(-0.2)],
            vec![Cell::Number(0.0)],
            vec![Cell::Number(0.1)],
            vec![Cell::Number(1.2)],
            vec![Cell::Number(1.9)],
            vec![Cell::Null],
            vec![Cell::Number(2.0)],
        ],
    );
    let table = execute_steps(
        table,
        &[Step::Histogram {
            column: "power".into(),
            bin_size: 1.0,
            label: Some("Power bin (W)".into()),
        }],
    )
    .unwrap();
    let names: Vec<&str> = table
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["bin", "count"]);
    assert_eq!(table.columns[0].label, "Power bin (W)");
    assert_eq!(table.columns[0].kind, ColumnKind::Number);
    assert_eq!(numbers(&table, "bin"), vec![-2.0, -1.0, 0.0, 1.0, 2.0]);
    assert_eq!(numbers(&table, "count"), vec![1.0, 1.0, 2.0, 2.0, 1.0]);

    let default_label = execute_steps(
        DataTable::new(vec![number_column("power")], vec![vec![Cell::Number(1.0)]]),
        &[Step::Histogram {
            column: "power".into(),
            bin_size: 2.0,
            label: None,
        }],
    )
    .unwrap();
    assert_eq!(default_label.columns[0].label, "power");

    let message = config_message(execute_steps(
        DataTable::new(vec![number_column("power")], Vec::new()),
        &[Step::Histogram {
            column: "power".into(),
            bin_size: 0.0,
            label: None,
        }],
    ));
    assert!(message.contains("bin_size"), "{message}");
}

#[test]
fn linear_fit_reports_parameters_r_squared_predictions_and_note() {
    let mut rows = Vec::new();
    for (x, y) in [(1.0, 3.0), (2.0, 5.0), (3.0, 7.0), (4.0, 9.0), (5.0, 11.0)] {
        rows.push(vec![Cell::Number(x), Cell::Number(y)]);
    }
    let table = DataTable::new(vec![number_column("x"), number_column("y")], rows);
    let table = execute_steps(
        table,
        &[Step::Fit {
            kind: FitKind::Linear,
            x: "x".into(),
            y: "y".into(),
            output: "fit".into(),
            label: None,
            unit: None,
            x_min: None,
            x_max: None,
        }],
    )
    .unwrap();
    let fitted = table.fitted.as_ref().unwrap();
    assert_eq!(fitted.kind, FitKind::Linear);
    assert_eq!(fitted.points, 5);
    assert!((fitted.r_squared - 1.0).abs() <= 1e-9);
    assert_eq!(fitted.params.len(), 2);
    assert_eq!(fitted.params[0].name, "intercept");
    assert!((fitted.params[0].value - 1.0).abs() <= 1e-9);
    assert_eq!(fitted.params[1].name, "slope");
    assert!((fitted.params[1].value - 2.0).abs() <= 1e-9);
    assert_eq!(numbers(&table, "fit"), vec![3.0, 5.0, 7.0, 9.0, 11.0]);
    assert_eq!(
        table.notes.last().unwrap(),
        "Linear fit over 5 points: slope 2, intercept 1, R² 1."
    );

    let bounded = execute_steps(
        DataTable::new(
            vec![number_column("x"), number_column("y")],
            vec![
                vec![Cell::Number(1.0), Cell::Number(3.0)],
                vec![Cell::Number(2.0), Cell::Number(5.0)],
                vec![Cell::Number(3.0), Cell::Number(7.0)],
                vec![Cell::Number(4.0), Cell::Number(9.0)],
                vec![Cell::Number(5.0), Cell::Number(11.0)],
            ],
        ),
        &[Step::Fit {
            kind: FitKind::Linear,
            x: "x".into(),
            y: "y".into(),
            output: "fit".into(),
            label: None,
            unit: None,
            x_min: Some(2.0),
            x_max: Some(4.0),
        }],
    )
    .unwrap();
    assert_eq!(bounded.fitted.as_ref().unwrap().points, 3);
    assert_eq!(cell_at(&bounded, 0, "fit"), Cell::Null);
    assert_eq!(cell_at(&bounded, 1, "fit"), Cell::Number(5.0));
    assert_eq!(cell_at(&bounded, 3, "fit"), Cell::Number(9.0));
    assert_eq!(cell_at(&bounded, 4, "fit"), Cell::Null);
}

#[test]
fn linear_fit_r_squared_matches_least_squares_definition() {
    let table = DataTable::new(
        vec![number_column("x"), number_column("y")],
        vec![
            vec![Cell::Number(1.0), Cell::Number(2.0)],
            vec![Cell::Number(2.0), Cell::Number(4.0)],
            vec![Cell::Number(3.0), Cell::Number(5.0)],
        ],
    );
    let table = execute_steps(
        table,
        &[Step::Fit {
            kind: FitKind::Linear,
            x: "x".into(),
            y: "y".into(),
            output: "fit".into(),
            label: None,
            unit: None,
            x_min: None,
            x_max: None,
        }],
    )
    .unwrap();
    let fitted = table.fitted.as_ref().unwrap();
    assert!((fitted.params[0].value - 2.0 / 3.0).abs() <= 1e-9);
    assert!((fitted.params[1].value - 1.5).abs() <= 1e-9);
    assert!((fitted.r_squared - 27.0 / 28.0).abs() <= 1e-9);
    assert_eq!(
        table.notes.last().unwrap(),
        "Linear fit over 3 points: slope 1.5, intercept 0.6667, R² 0.9643."
    );
}

#[test]
fn critical_power_fit_recovers_cp_and_w_prime() {
    let exact = [120.0, 180.0, 300.0, 600.0, 1200.0];
    let noisy = [(150.0, 3.0), (240.0, -4.0), (420.0, 2.0), (900.0, -2.0)];
    let mut rows = vec![vec![Cell::Number(60.0), Cell::Number(600.0)]];
    for seconds in exact {
        rows.push(vec![
            Cell::Number(seconds),
            Cell::Number(250.0 + 20_000.0 / seconds),
        ]);
    }
    for (seconds, offset) in noisy {
        rows.push(vec![
            Cell::Number(seconds),
            Cell::Number(250.0 + 20_000.0 / seconds + offset),
        ]);
    }
    let table = DataTable::new(vec![number_column("t"), number_column("p")], rows);
    let table = execute_steps(
        table,
        &[Step::Fit {
            kind: FitKind::CriticalPower,
            x: "t".into(),
            y: "p".into(),
            output: "model".into(),
            label: None,
            unit: None,
            x_min: None,
            x_max: None,
        }],
    )
    .unwrap();
    let fitted = table.fitted.as_ref().unwrap();
    assert_eq!(fitted.kind, FitKind::CriticalPower);
    assert_eq!(fitted.points, 9);
    let cp = &fitted.params[0];
    let w_prime = &fitted.params[1];
    assert_eq!(cp.name, "cp");
    assert_eq!(cp.unit.as_deref(), Some("W"));
    assert_eq!(w_prime.name, "w_prime");
    assert_eq!(w_prime.unit.as_deref(), Some("kJ"));
    assert!((cp.value - 250.0).abs() <= 2.0, "cp {}", cp.value);
    let w_prime_j = w_prime.value * 1000.0;
    assert!((w_prime_j - 20_000.0).abs() <= 300.0, "w' {w_prime_j}");
    assert!(fitted.r_squared > 0.99, "r2 {}", fitted.r_squared);

    assert_eq!(cell_at(&table, 0, "model"), Cell::Null);
    assert_close(&cell_at(&table, 1, "model"), 250.0 + 20_000.0 / 120.0, 5.0);
    for row in 1..table.rows.len() {
        assert!(cell_at(&table, row, "model").as_number().is_some());
    }
    let note = table.notes.last().unwrap();
    assert!(
        note.starts_with("Critical power fit over 120–1200 s (9 efforts): CP "),
        "{note}"
    );
    assert!(note.contains(" W, W' 20."), "{note}");
    assert!(note.contains(" kJ, R² 0.9"), "{note}");
    assert!(note.ends_with('.'), "{note}");
}

#[test]
fn fit_errors_are_reported_with_kind_domain_and_count() {
    let errors = |rows: Vec<Vec<Cell>>, kind: FitKind| -> String {
        let table = DataTable::new(vec![number_column("x"), number_column("y")], rows);
        config_message(execute_steps(
            table,
            &[Step::Fit {
                kind,
                x: "x".into(),
                y: "y".into(),
                output: "fit".into(),
                label: None,
                unit: None,
                x_min: None,
                x_max: None,
            }],
        ))
    };

    let message = errors(
        vec![
            vec![Cell::Number(120.0), Cell::Number(400.0)],
            vec![Cell::Number(300.0), Cell::Number(320.0)],
        ],
        FitKind::CriticalPower,
    );
    assert!(message.contains("critical power"), "{message}");
    assert!(message.contains("120–1200"), "{message}");
    assert!(message.contains('2'), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(120.0), Cell::Number(300.0)],
            vec![Cell::Number(180.0), Cell::Number(300.0)],
            vec![Cell::Number(300.0), Cell::Number(300.0)],
        ],
        FitKind::CriticalPower,
    );
    assert!(message.contains("flat"), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(120.0), Cell::Number(100.0)],
            vec![Cell::Number(180.0), Cell::Number(200.0)],
            vec![Cell::Number(300.0), Cell::Number(300.0)],
        ],
        FitKind::CriticalPower,
    );
    assert!(message.contains("W'"), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(60.0), Cell::Number(500.0)],
            vec![Cell::Number(90.0), Cell::Number(450.0)],
            vec![Cell::Number(100.0), Cell::Number(440.0)],
        ],
        FitKind::CriticalPower,
    );
    assert!(message.contains("critical power"), "{message}");
    assert!(message.contains("120–1200"), "{message}");
    assert!(message.contains('0'), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(120.0), Cell::Number(400.0)],
            vec![Cell::Number(120.0), Cell::Number(390.0)],
            vec![Cell::Number(300.0), Cell::Number(320.0)],
        ],
        FitKind::CriticalPower,
    );
    assert!(message.contains("distinct"), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(-1.0), Cell::Number(2.0)],
            vec![Cell::Number(1.0), Cell::Number(4.0)],
            vec![Cell::Number(2.0), Cell::Number(5.0)],
        ],
        FitKind::Linear,
    );
    assert!(message.contains("positive"), "{message}");

    let message = errors(
        vec![
            vec![Cell::Number(1.0), Cell::Number(2.0)],
            vec![Cell::Number(2.0), Cell::Number(4.0)],
        ],
        FitKind::Linear,
    );
    assert!(message.contains("linear"), "{message}");
    assert!(message.contains('3'), "{message}");
}

#[test]
fn sort_keeps_nulls_last_and_limit_truncates() {
    let table = DataTable::new(
        vec![text_column("name"), number_column("v")],
        vec![
            vec![Cell::Text("a".into()), Cell::Number(3.0)],
            vec![Cell::Text("b".into()), Cell::Null],
            vec![Cell::Text("c".into()), Cell::Number(1.0)],
            vec![Cell::Text("d".into()), Cell::Number(2.0)],
        ],
    );
    let ascending = execute_steps(
        table.clone(),
        &[Step::Sort {
            column: "v".into(),
            descending: false,
        }],
    )
    .unwrap();
    let names: Vec<Cell> = ascending.rows.iter().map(|row| row[0].clone()).collect();
    assert_eq!(
        names,
        vec![
            Cell::Text("c".into()),
            Cell::Text("d".into()),
            Cell::Text("a".into()),
            Cell::Text("b".into()),
        ]
    );

    let descending = execute_steps(
        table.clone(),
        &[Step::Sort {
            column: "v".into(),
            descending: true,
        }],
    )
    .unwrap();
    let names: Vec<Cell> = descending.rows.iter().map(|row| row[0].clone()).collect();
    assert_eq!(
        names,
        vec![
            Cell::Text("a".into()),
            Cell::Text("d".into()),
            Cell::Text("c".into()),
            Cell::Text("b".into()),
        ]
    );

    let limited = execute_steps(descending, &[Step::Limit { rows: 2 }]).unwrap();
    assert_eq!(limited.rows.len(), 2);
    assert_eq!(cell_at(&limited, 0, "name"), Cell::Text("a".into()));
    assert_eq!(cell_at(&limited, 1, "name"), Cell::Text("d".into()));
}

#[test]
fn output_over_max_rows_is_an_error_naming_limit_and_count() {
    let rows = vec![vec![Cell::Number(1.0)]; MAX_OUTPUT_ROWS + 1];
    let table = DataTable::new(vec![number_column("v")], rows);
    let message = config_message(execute_steps(table.clone(), &[]));
    assert!(message.contains("5000"), "{message}");
    assert!(message.contains("5001"), "{message}");

    let message = config_message(execute_steps(
        table.clone(),
        &[Step::Limit {
            rows: (MAX_OUTPUT_ROWS + 1) as u32,
        }],
    ));
    assert!(message.contains("5001"), "{message}");

    let allowed = execute_steps(
        table,
        &[Step::Limit {
            rows: MAX_OUTPUT_ROWS as u32,
        }],
    )
    .unwrap();
    assert_eq!(allowed.rows.len(), MAX_OUTPUT_ROWS);
}

fn workout_input() -> DataInput {
    let workouts = vec![
        workout_record(1, "Ada", 101, "2026-01-05", Discipline::Bike),
        workout_record(1, "Ada", 102, "2026-01-10", Discipline::Run),
        workout_record(2, "Bo", 201, "2026-01-08", Discipline::Bike),
        workout_record(2, "Bo", 202, "2026-02-01", Discipline::Swim),
    ];
    let peaks = vec![
        peak_record(
            1,
            101,
            "2026-01-05",
            Discipline::Bike,
            "power",
            300.0,
            320.0,
        ),
        peak_record(
            2,
            201,
            "2026-01-08",
            Discipline::Bike,
            "power",
            300.0,
            280.0,
        ),
        peak_record(2, 202, "2026-02-01", Discipline::Swim, "speed", 60.0, 1.5),
    ];
    DataInput {
        workouts: build_workouts(&workouts).unwrap(),
        peaks: build_peaks(&peaks).unwrap(),
        zones: build_zones(&[]).unwrap(),
        laps: build_laps(&[]).unwrap(),
        samples: build_samples(&[]).unwrap(),
    }
}

fn workout_ids(table: &DataTable) -> Vec<f64> {
    numbers(table, "workout_id")
}

#[test]
fn run_query_filters_source_scope_and_range() {
    let input = workout_input();
    let today = day("2026-01-15");
    let january = DateRange::Fixed {
        start: day("2026-01-01"),
        end: day("2026-01-31"),
    };

    let all = run_query(&workout_query(Vec::new(), january), &input, today).unwrap();
    assert_eq!(workout_ids(&all), vec![101.0, 102.0, 201.0]);
    assert!(all.notes.is_empty());

    let ada = run_query(&workout_query(vec![1], january), &input, today).unwrap();
    assert_eq!(workout_ids(&ada), vec![101.0, 102.0]);

    let mut bikes = workout_query(Vec::new(), january);
    bikes.disciplines = vec![Discipline::Bike];
    let bikes = run_query(&bikes, &input, today).unwrap();
    assert_eq!(workout_ids(&bikes), vec![101.0, 201.0]);

    let mut ada_bikes = workout_query(vec![2], january);
    ada_bikes.disciplines = vec![Discipline::Bike];
    let ada_bikes = run_query(&ada_bikes, &input, today).unwrap();
    assert_eq!(workout_ids(&ada_bikes), vec![201.0]);

    let mut one_workout = workout_query(Vec::new(), january);
    one_workout.workout_ids = vec![102];
    let one_workout = run_query(&one_workout, &input, today).unwrap();
    assert_eq!(workout_ids(&one_workout), vec![102.0]);

    let inclusive = run_query(
        &workout_query(
            Vec::new(),
            DateRange::Fixed {
                start: day("2026-01-01"),
                end: day("2026-01-10"),
            },
        ),
        &input,
        today,
    )
    .unwrap();
    assert_eq!(workout_ids(&inclusive), vec![101.0, 102.0, 201.0]);

    let recent = run_query(
        &workout_query(Vec::new(), DateRange::LastDays { days: 5 }),
        &input,
        today,
    )
    .unwrap();
    assert!(recent.rows.is_empty());
    assert_eq!(
        recent.notes,
        vec!["No completed workouts matched the selected athletes, range and filters."]
    );

    let no_athlete = run_query(&workout_query(vec![999], january), &input, today).unwrap();
    assert!(no_athlete.rows.is_empty());
    assert_eq!(no_athlete.notes.len(), 1);
    assert!(no_athlete.notes[0].contains("No completed workouts"));
}

#[test]
fn run_query_selects_the_requested_source() {
    let input = workout_input();
    let today = day("2026-01-15");
    let mut query = workout_query(
        vec![1],
        DateRange::Fixed {
            start: day("2026-01-01"),
            end: day("2026-01-31"),
        },
    );
    query.source = DataSource::Peaks;
    let table = run_query(&query, &input, today).unwrap();
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell_at(&table, 0, "channel"), Cell::Text("power".into()));
    assert_eq!(cell_at(&table, 0, "value"), Cell::Number(320.0));

    query.source = DataSource::Samples;
    let empty = run_query(&query, &input, today).unwrap();
    assert!(
        empty
            .columns
            .iter()
            .any(|column| column.name == "heart_rate_bpm")
    );
    assert!(empty.rows.is_empty());
}

#[test]
fn run_query_runs_steps_and_adds_empty_notes_appropriately() {
    let input = workout_input();
    let today = day("2026-01-15");
    let january = DateRange::Fixed {
        start: day("2026-01-01"),
        end: day("2026-01-31"),
    };

    let mut filtered_out = workout_query(Vec::new(), january);
    filtered_out.steps = vec![filter("tss", FilterOp::Gt, json!(1000))];
    let table = run_query(&filtered_out, &input, today).unwrap();
    assert!(table.columns.iter().any(|column| column.name == "tss"));
    assert!(table.rows.is_empty());
    assert_eq!(table.notes, vec!["No rows matched."]);

    let mut empty_aggregate = workout_query(vec![999], january);
    empty_aggregate.steps = vec![Step::Aggregate {
        by: Vec::new(),
        values: vec![agg(AggFunc::Count, None)],
    }];
    let table = run_query(&empty_aggregate, &input, today).unwrap();
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell_at(&table, 0, "count"), Cell::Number(0.0));
    assert!(table.notes.is_empty());

    let mut derived = workout_query(Vec::new(), january);
    derived.steps = vec![
        Step::Derive {
            name: "hours".into(),
            expr: "duration_s / 3600".into(),
            label: None,
            unit: Some("h".into()),
        },
        Step::Derive {
            name: "kj_per_hour".into(),
            expr: "work_kj / hours".into(),
            label: None,
            unit: Some("kJ/h".into()),
        },
        Step::Filter {
            column: "discipline".into(),
            op: FilterOp::Eq,
            value: json!("bike"),
        },
        Step::Sort {
            column: "day".into(),
            descending: true,
        },
    ];
    let table = run_query(&derived, &input, today).unwrap();
    assert_eq!(workout_ids(&table), vec![201.0, 101.0]);
    let ratios = numbers(&table, "kj_per_hour");
    assert!(ratios.iter().all(|value| (*value - 720.0).abs() <= 1e-9));
    assert!(table.notes.is_empty());
}

#[test]
fn run_query_empty_input_returns_source_columns_with_note() {
    let mut query = workout_query(vec![1], DateRange::LastDays { days: 7 });
    query.source = DataSource::Samples;
    let table = run_query(&query, &DataInput::empty(), day("2026-01-15")).unwrap();
    assert!(table.columns.is_empty());
    assert!(table.rows.is_empty());
    assert_eq!(
        table.notes,
        vec!["No completed workouts matched the selected athletes, range and filters."]
    );
}

fn trace_table(rows: &[(u64, Option<f64>, Option<f64>)]) -> DataTable {
    DataTable::new(
        vec![
            Column {
                name: "workout_id".to_string(),
                label: "Workout ID".to_string(),
                kind: ColumnKind::Number,
                unit: None,
            },
            Column {
                name: "t_s".to_string(),
                label: "Time".to_string(),
                kind: ColumnKind::Number,
                unit: Some("s".to_string()),
            },
            Column {
                name: "power_w".to_string(),
                label: "Power".to_string(),
                kind: ColumnKind::Number,
                unit: Some("W".to_string()),
            },
        ],
        rows.iter()
            .map(|(workout_id, time, power)| {
                vec![
                    Cell::Number(*workout_id as f64),
                    time.map_or(Cell::Null, Cell::Number),
                    power.map_or(Cell::Null, Cell::Number),
                ]
            })
            .collect(),
    )
}

fn frc_balance_step(cp_w: f64, frc_kj: f64) -> Step {
    Step::FrcBalance {
        power: "power_w".to_string(),
        time: "t_s".to_string(),
        cp_w,
        frc_kj,
        output: "dfrc_kj".to_string(),
    }
}

#[test]
fn frc_balance_depletes_above_cp() {
    let table = trace_table(&[
        (1, Some(0.0), Some(250.0)),
        (1, Some(10.0), Some(400.0)),
        (1, Some(20.0), Some(300.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    assert_eq!(numbers(&result, "dfrc_kj"), vec![18.0, 16.5, 16.0]);
    let column = result
        .columns
        .iter()
        .find(|column| column.name == "dfrc_kj")
        .unwrap();
    assert_eq!(column.label, "dFRC");
    assert_eq!(column.unit.as_deref(), Some("kJ"));
    assert_eq!(
        result.notes[0],
        "dFRC is a differential W' balance model with CP 250 W and FRC 18 kJ; it is not WKO's own calculation."
    );
}

#[test]
fn frc_balance_recovers_asymptotically_without_exceeding_frc() {
    let table = trace_table(&[
        (1, Some(0.0), Some(450.0)),
        (1, Some(10.0), Some(450.0)),
        (1, Some(39.0), Some(0.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    let values = numbers(&result, "dfrc_kj");
    assert_close(&Cell::Number(values[0]), 18.0, 1e-9);
    assert_close(&Cell::Number(values[1]), 16.0, 1e-9);
    let expected = 18.0 - 2.0 * (-(250.0 * 29.0 / 18_000.0_f64)).exp();
    assert_close(&Cell::Number(values[2]), expected, 1e-9);
    assert!(
        values[2] < 18.0,
        "recovery must stay below FRC: {}",
        values[2]
    );
    assert!(values[2] > values[1]);
}

#[test]
fn frc_balance_zero_w_recovers_while_null_power_holds_and_outputs_null() {
    let table = trace_table(&[
        (1, Some(0.0), Some(450.0)),
        (1, Some(10.0), Some(450.0)),
        (1, Some(20.0), None),
        (1, Some(30.0), Some(0.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    assert_eq!(cell_at(&result, 2, "dfrc_kj"), Cell::Null);
    assert_close(&cell_at(&result, 1, "dfrc_kj"), 16.0, 1e-9);
    let expected = 18.0 - 2.0 * (-(250.0 * 10.0 / 18_000.0_f64)).exp();
    assert_close(&cell_at(&result, 3, "dfrc_kj"), expected, 1e-9);
}

#[test]
fn frc_balance_uneven_dt_uses_hand_computed_value() {
    let table = trace_table(&[
        (1, Some(0.0), Some(300.0)),
        (1, Some(3.0), Some(400.0)),
        (1, Some(10.0), Some(300.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    assert_eq!(numbers(&result, "dfrc_kj"), vec![18.0, 17.55, 17.2]);
}

#[test]
fn frc_balance_holds_balance_over_long_recording_gap_and_adds_note() {
    let table = trace_table(&[
        (1, Some(0.0), Some(400.0)),
        (1, Some(10.0), Some(400.0)),
        (1, Some(50.0), Some(400.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    assert_eq!(numbers(&result, "dfrc_kj"), vec![18.0, 16.5, 16.5]);
    assert_eq!(
        result.notes,
        vec![
            "dFRC is a differential W' balance model with CP 250 W and FRC 18 kJ; it is not WKO's own calculation.".to_string(),
            "Balance held over 1 recording gap(s) longer than 30 s.".to_string(),
        ]
    );
}

#[test]
fn frc_balance_resets_per_workout_and_preserves_row_order() {
    let table = trace_table(&[
        (1, Some(10.0), Some(400.0)),
        (2, Some(0.0), Some(400.0)),
        (1, Some(0.0), Some(400.0)),
        (2, Some(10.0), Some(400.0)),
    ]);
    let result = execute_steps(table, &[frc_balance_step(250.0, 18.0)]).unwrap();
    assert_eq!(numbers(&result, "workout_id"), vec![1.0, 2.0, 1.0, 2.0]);
    assert_eq!(numbers(&result, "t_s"), vec![10.0, 0.0, 0.0, 10.0]);
    assert_eq!(numbers(&result, "dfrc_kj"), vec![16.5, 18.0, 18.0, 16.5]);
}

#[test]
fn frc_balance_keeps_negative_balance_and_adds_note() {
    let table = trace_table(&[(1, Some(0.0), Some(400.0)), (1, Some(30.0), Some(600.0))]);
    let result = execute_steps(table, &[frc_balance_step(200.0, 10.0)]).unwrap();
    assert_eq!(numbers(&result, "dfrc_kj"), vec![10.0, -2.0]);
    assert_eq!(
        result.notes.last().map(String::as_str),
        Some("dFRC falls below zero, so CP or FRC is probably set too low for this ride.")
    );
}

#[test]
fn frc_balance_rejects_invalid_parameters() {
    for (cp_w, frc_kj) in [
        (0.0, 18.0),
        (-1.0, 18.0),
        (f64::NAN, 18.0),
        (f64::INFINITY, 18.0),
        (250.0, 0.0),
        (250.0, -2.0),
        (250.0, f64::NAN),
        (250.0, f64::INFINITY),
    ] {
        let message = config_message(execute_steps(
            trace_table(&[(1, Some(0.0), Some(250.0))]),
            &[frc_balance_step(cp_w, frc_kj)],
        ));
        assert!(
            message.contains("cp_w") || message.contains("frc_kj"),
            "{message}"
        );
    }
    let empty_output = Step::FrcBalance {
        power: "power_w".to_string(),
        time: "t_s".to_string(),
        cp_w: 250.0,
        frc_kj: 18.0,
        output: "  ".to_string(),
    };
    let message = config_message(execute_steps(
        trace_table(&[(1, Some(0.0), Some(250.0))]),
        &[empty_output],
    ));
    assert!(message.contains("output"), "{message}");
    let unknown_column = Step::FrcBalance {
        power: "nope".to_string(),
        time: "t_s".to_string(),
        cp_w: 250.0,
        frc_kj: 18.0,
        output: "dfrc_kj".to_string(),
    };
    let message = config_message(execute_steps(
        trace_table(&[(1, Some(0.0), Some(250.0))]),
        &[unknown_column],
    ));
    assert!(message.contains("unknown column `nope`"), "{message}");
}

#[test]
fn frc_balance_step_serializes_from_contract_json() {
    let raw = json!({
        "type": "frc_balance",
        "power": "power_w",
        "time": "t_s",
        "cp_w": 250,
        "frc_kj": 18,
        "output": "dfrc_kj"
    });
    let step: Step = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(
        step,
        Step::FrcBalance {
            power: "power_w".to_string(),
            time: "t_s".to_string(),
            cp_w: 250.0,
            frc_kj: 18.0,
            output: "dfrc_kj".to_string(),
        }
    );
    let encoded = serde_json::to_value(&step).unwrap();
    assert_eq!(encoded["type"], json!("frc_balance"));
    assert_eq!(encoded["cp_w"], json!(250.0));
    assert_eq!(encoded["frc_kj"], json!(18.0));
    let back: Step = serde_json::from_value(encoded).unwrap();
    assert_eq!(back, step);
}

#[test]
fn frc_balance_then_aggregate_preserves_units_and_count_has_none() {
    let table = trace_table(&[
        (1, Some(0.0), Some(300.0)),
        (1, Some(5.0), Some(350.0)),
        (1, Some(10.0), Some(300.0)),
    ]);
    let steps = vec![
        frc_balance_step(250.0, 18.0),
        Step::Derive {
            name: "time_s".to_string(),
            expr: "floor(t_s / 5) * 5".to_string(),
            label: None,
            unit: Some("s".to_string()),
        },
        Step::Aggregate {
            by: vec!["time_s".to_string()],
            values: vec![
                AggSpec {
                    func: AggFunc::Mean,
                    column: Some("power_w".to_string()),
                    output: Some("Power".to_string()),
                    label: None,
                    unit: None,
                },
                AggSpec {
                    func: AggFunc::Mean,
                    column: Some("dfrc_kj".to_string()),
                    output: Some("dFRC".to_string()),
                    label: None,
                    unit: None,
                },
                AggSpec {
                    func: AggFunc::Count,
                    column: None,
                    output: Some("n".to_string()),
                    label: None,
                    unit: None,
                },
            ],
        },
    ];
    let result = execute_steps(table, &steps).unwrap();
    let unit = |name: &str| {
        result
            .columns
            .iter()
            .find(|column| column.name == name)
            .unwrap()
            .unit
            .clone()
    };
    assert_eq!(unit("time_s").as_deref(), Some("s"));
    assert_eq!(unit("Power").as_deref(), Some("W"));
    assert_eq!(unit("dFRC").as_deref(), Some("kJ"));
    assert_eq!(unit("n"), None);
}

#[test]
fn rolling_and_fit_preserve_units() {
    let table = trace_table(&[
        (1, Some(1.0), Some(200.0)),
        (1, Some(11.0), Some(300.0)),
        (1, Some(21.0), Some(400.0)),
    ]);
    let steps = vec![
        Step::Rolling {
            column: "power_w".to_string(),
            window: 2,
            func: AggFunc::Mean,
            output: "roll_w".to_string(),
            label: None,
            unit: None,
        },
        Step::Rolling {
            column: "power_w".to_string(),
            window: 2,
            func: AggFunc::Count,
            output: "roll_n".to_string(),
            label: None,
            unit: None,
        },
        Step::Fit {
            kind: FitKind::Linear,
            x: "t_s".to_string(),
            y: "power_w".to_string(),
            output: "fit_w".to_string(),
            label: None,
            unit: None,
            x_min: None,
            x_max: None,
        },
    ];
    let result = execute_steps(table, &steps).unwrap();
    let unit = |name: &str| {
        result
            .columns
            .iter()
            .find(|column| column.name == name)
            .unwrap()
            .unit
            .clone()
    };
    assert_eq!(unit("roll_w").as_deref(), Some("W"));
    assert_eq!(unit("roll_n"), None);
    assert_eq!(unit("fit_w").as_deref(), Some("W"));
}

fn chart_visual(steps: Vec<Step>, x: &str, y: Vec<&str>) -> Visual {
    Visual {
        title: "Workout chart".to_string(),
        view: VisualKind::Line,
        queries: Vec::new(),
        data: Some(DataQuery {
            source: DataSource::Workouts,
            athlete_ids: vec![1],
            range: DateRange::Fixed {
                start: day("2026-01-01"),
                end: day("2026-01-31"),
            },
            workout_ids: Vec::new(),
            disciplines: Vec::new(),
            max_workouts: None,
            steps,
        }),
        encoding: Some(Encoding {
            x: x.to_string(),
            y: y.into_iter().map(str::to_string).collect(),
            series: None,
            x_scale: Scale::Linear,
            y_scale: Scale::Linear,
            reverse_y: false,
            reference_lines: Vec::new(),
        }),
    }
}

#[test]
fn chart_rejects_step_created_columns_without_readable_label_or_unit() {
    let input = workout_input();
    let today = day("2026-01-15");

    let derived = chart_visual(
        vec![derive("best_20min_w", "tss * 2")],
        "day",
        vec!["best_20min_w"],
    );
    let error = resolve_data_visual(&derived, &input, today, None)
        .error
        .expect("derived column without label or unit must fail");
    assert!(error.contains("best_20min_w"), "{error}");
    assert!(error.contains("no readable label or unit"), "{error}");
    assert!(error.contains("add a label"), "{error}");

    let labeled_without_unit = chart_visual(
        vec![
            Step::Derive {
                name: "best_20min_w".to_string(),
                expr: "tss * 2".to_string(),
                label: Some("Best 20 min".to_string()),
                unit: None,
            },
            Step::Derive {
                name: "same_as_name".to_string(),
                expr: "tss".to_string(),
                label: Some("same_as_name".to_string()),
                unit: Some("TSS".to_string()),
            },
        ],
        "day",
        vec!["best_20min_w"],
    );
    let error = resolve_data_visual(&labeled_without_unit, &input, today, None)
        .error
        .expect("numeric derived column needs a unit");
    assert!(error.contains("best_20min_w"), "{error}");
    assert!(error.contains("no unit"), "{error}");

    let label_equals_name = chart_visual(
        vec![Step::Derive {
            name: "same_as_name".to_string(),
            expr: "tss".to_string(),
            label: Some("same_as_name".to_string()),
            unit: Some("TSS".to_string()),
        }],
        "day",
        vec!["same_as_name"],
    );
    let error = resolve_data_visual(&label_equals_name, &input, today, None)
        .error
        .expect("label equal to the column name is not readable");
    assert!(error.contains("same_as_name"), "{error}");
    assert!(error.contains("no readable label"), "{error}");

    let aggregate_missing_label = chart_visual(
        vec![Step::Aggregate {
            by: vec!["discipline".to_string()],
            values: vec![AggSpec {
                func: AggFunc::Mean,
                column: Some("tss".to_string()),
                output: Some("mean_tss".to_string()),
                label: None,
                unit: Some("TSS".to_string()),
            }],
        }],
        "discipline",
        vec!["mean_tss"],
    );
    let error = resolve_data_visual(&aggregate_missing_label, &input, today, None)
        .error
        .expect("aggregate without label must fail");
    assert!(error.contains("mean_tss"), "{error}");
    assert!(error.contains("no readable label"), "{error}");

    let count_missing_label = chart_visual(
        vec![Step::Aggregate {
            by: vec!["discipline".to_string()],
            values: vec![AggSpec {
                func: AggFunc::Count,
                column: None,
                output: Some("n".to_string()),
                label: None,
                unit: None,
            }],
        }],
        "discipline",
        vec!["n"],
    );
    let error = resolve_data_visual(&count_missing_label, &input, today, None)
        .error
        .expect("count still needs a label");
    assert!(error.contains("n"), "{error}");
    assert!(error.contains("no readable label"), "{error}");
    assert!(!error.contains("or unit"), "{error}");
}

#[test]
fn chart_accepts_aggregate_with_label_and_unit_and_count_without_unit() {
    let input = workout_input();
    let today = day("2026-01-15");
    let visual = chart_visual(
        vec![Step::Aggregate {
            by: vec!["discipline".to_string()],
            values: vec![
                AggSpec {
                    func: AggFunc::Mean,
                    column: Some("tss".to_string()),
                    output: Some("mean_tss".to_string()),
                    label: Some("Mean TSS".to_string()),
                    unit: Some("TSS".to_string()),
                },
                AggSpec {
                    func: AggFunc::Count,
                    column: None,
                    output: Some("sessions".to_string()),
                    label: Some("Sessions".to_string()),
                    unit: None,
                },
            ],
        }],
        "discipline",
        vec!["mean_tss", "sessions"],
    );
    let resolved = resolve_data_visual(&visual, &input, today, None);
    assert_eq!(resolved.error, None);
    let table = resolved.table.expect("data table");
    let column = |name: &str| {
        table
            .columns
            .iter()
            .find(|column| column.name == name)
            .unwrap()
    };
    assert_eq!(column("mean_tss").label, "Mean TSS");
    assert_eq!(column("mean_tss").unit.as_deref(), Some("TSS"));
    assert_eq!(column("sessions").label, "Sessions");
    assert_eq!(column("sessions").unit, None);

    let fit_input = DataInput {
        workouts: DataTable::new(
            vec![
                Column {
                    name: "day".to_string(),
                    label: "Day".to_string(),
                    kind: ColumnKind::Date,
                    unit: None,
                },
                Column {
                    name: "athlete_id".to_string(),
                    label: "Athlete ID".to_string(),
                    kind: ColumnKind::Number,
                    unit: None,
                },
                Column {
                    name: "duration_s".to_string(),
                    label: "Duration".to_string(),
                    kind: ColumnKind::Number,
                    unit: Some("s".to_string()),
                },
                Column {
                    name: "power_w".to_string(),
                    label: "Power".to_string(),
                    kind: ColumnKind::Number,
                    unit: Some("W".to_string()),
                },
            ],
            vec![
                vec![
                    Cell::Text("2026-01-05".into()),
                    Cell::Number(1.0),
                    Cell::Number(3600.0),
                    Cell::Number(180.0),
                ],
                vec![
                    Cell::Text("2026-01-06".into()),
                    Cell::Number(1.0),
                    Cell::Number(5400.0),
                    Cell::Number(220.0),
                ],
                vec![
                    Cell::Text("2026-01-07".into()),
                    Cell::Number(1.0),
                    Cell::Number(7200.0),
                    Cell::Number(260.0),
                ],
            ],
        ),
        ..DataInput::empty()
    };
    let fit_visual = chart_visual(
        vec![Step::Fit {
            kind: FitKind::Linear,
            x: "duration_s".to_string(),
            y: "power_w".to_string(),
            output: "fit_w".to_string(),
            label: Some("Fitted power".to_string()),
            unit: Some("W".to_string()),
            x_min: None,
            x_max: None,
        }],
        "duration_s",
        vec!["fit_w"],
    );
    let resolved = resolve_data_visual(&fit_visual, &fit_input, today, None);
    assert_eq!(resolved.error, None);
    let table = resolved.table.expect("fit data table");
    let fit = table
        .columns
        .iter()
        .find(|column| column.name == "fit_w")
        .unwrap();
    assert_eq!(fit.label, "Fitted power");
    assert_eq!(fit.unit.as_deref(), Some("W"));
}
