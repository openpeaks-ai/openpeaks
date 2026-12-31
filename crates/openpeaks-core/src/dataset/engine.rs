//! Query engine: runs `Step`s over a source table.

use std::cmp::Ordering;

use chrono::NaiveDate;
use serde_json::Value;

use super::build::discipline_name;
use super::expr::Expr;
use super::fit::{fit_critical_power, fit_linear};
use super::{
    AggFunc, AggSpec, Cell, Column, ColumnKind, DataInput, DataQuery, DataTable, FilterOp, FitKind,
    FitSummary, MAX_OUTPUT_ROWS, Step, config_error,
};
use crate::error::CoreError;

const MAX_SAMPLE_GAP_S: f64 = 30.0;

/// Applies steps to a table (used by `run_query` and tests).
pub fn execute_steps(mut table: DataTable, steps: &[Step]) -> Result<DataTable, CoreError> {
    for step in steps {
        table = apply_step(table, step)?;
    }
    if table.rows.len() > MAX_OUTPUT_ROWS {
        return Err(config_error(format!(
            "query returned {} rows, exceeding the maximum of {MAX_OUTPUT_ROWS}; add a filter, aggregate or limit",
            table.rows.len()
        )));
    }
    Ok(table)
}

/// Runs the query's steps over the matching source table.
pub fn run_query(
    query: &DataQuery,
    input: &DataInput,
    today: NaiveDate,
) -> Result<DataTable, CoreError> {
    let mut base = input.source(query.source).clone();
    let (start, end) = crate::analytics::resolve_range(query.range, today);
    let start_text = start.format("%Y-%m-%d").to_string();
    let end_text = end.format("%Y-%m-%d").to_string();

    if !query.athlete_ids.is_empty()
        && let Some(index) = filter_column(&base, "athlete_id")?
    {
        base.rows.retain(|row| {
            row[index]
                .as_number()
                .is_some_and(|id| query.athlete_ids.iter().any(|wanted| *wanted as f64 == id))
        });
    }

    if !query.disciplines.is_empty()
        && let Some(index) = filter_column(&base, "discipline")?
    {
        let names: Vec<&str> = query
            .disciplines
            .iter()
            .map(|discipline| discipline_name(*discipline))
            .collect();
        base.rows.retain(|row| {
            row[index]
                .as_text()
                .is_some_and(|discipline| names.contains(&discipline))
        });
    }

    if !query.workout_ids.is_empty()
        && let Some(index) = filter_column(&base, "workout_id")?
    {
        base.rows.retain(|row| {
            row[index]
                .as_number()
                .is_some_and(|id| query.workout_ids.iter().any(|wanted| *wanted as f64 == id))
        });
    }

    if let Some(index) = filter_column(&base, "day")? {
        base.rows.retain(|row| {
            row[index]
                .as_text()
                .is_some_and(|day| day >= start_text.as_str() && day <= end_text.as_str())
        });
    }

    let can_create_rows = query
        .steps
        .iter()
        .any(|step| matches!(step, Step::Aggregate { by, .. } if by.is_empty()));
    if base.rows.is_empty() && !can_create_rows {
        base.notes.push(
            "No completed workouts matched the selected athletes, range and filters.".to_string(),
        );
        return Ok(base);
    }

    let mut table = execute_steps(base, &query.steps)?;
    if table.rows.is_empty() {
        table.notes.push("No rows matched.".to_string());
    }
    Ok(table)
}

/// Returns the column index for a source-level filter; an empty table with no
/// columns (e.g. `DataInput::empty()`) simply has nothing to filter.
fn filter_column(table: &DataTable, name: &str) -> Result<Option<usize>, CoreError> {
    match table.column_index(name) {
        Some(index) => Ok(Some(index)),
        None if table.rows.is_empty() => Ok(None),
        None => Err(config_error(format!("source table has no `{name}` column"))),
    }
}

fn column_index(table: &DataTable, name: &str) -> Result<usize, CoreError> {
    table
        .column_index(name)
        .ok_or_else(|| config_error(format!("unknown column `{name}`")))
}

fn apply_step(table: DataTable, step: &Step) -> Result<DataTable, CoreError> {
    match step {
        Step::Filter { column, op, value } => filter_table(table, column, *op, value),
        Step::Derive {
            name,
            expr,
            label,
            unit,
        } => derive_column(table, name, expr, label.as_deref(), unit.as_deref()),
        Step::Aggregate { by, values } => aggregate(table, by, values),
        Step::Rolling {
            column,
            window,
            func,
            output,
            label,
            unit,
        } => rolling(
            table,
            column,
            *window,
            *func,
            output,
            label.as_deref(),
            unit.as_deref(),
        ),
        Step::FrcBalance {
            power,
            time,
            cp_w,
            frc_kj,
            output,
        } => frc_balance(table, power, time, *cp_w, *frc_kj, output),
        Step::Histogram {
            column,
            bin_size,
            label,
        } => histogram(table, column, *bin_size, label.as_deref()),
        Step::Fit {
            kind,
            x,
            y,
            output,
            label,
            unit,
            x_min,
            x_max,
        } => fit_step(
            table,
            *kind,
            x,
            y,
            output,
            label.as_deref(),
            unit.as_deref(),
            *x_min,
            *x_max,
        ),
        Step::Sort { column, descending } => sort_table(table, column, *descending),
        Step::Limit { rows } => {
            let mut table = table;
            table.rows.truncate(*rows as usize);
            Ok(table)
        }
    }
}

fn json_to_cell(value: &Value, column: &str) -> Result<Cell, CoreError> {
    match value {
        Value::Null => Ok(Cell::Null),
        Value::Bool(flag) => Ok(Cell::Text(flag.to_string())),
        Value::Number(number) => Ok(Cell::number(number.as_f64())),
        Value::String(text) => Ok(Cell::Text(text.clone())),
        Value::Array(_) | Value::Object(_) => Err(config_error(format!(
            "filter on column `{column}` expects a scalar value"
        ))),
    }
}

fn filter_op_name(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Eq => "eq",
        FilterOp::Ne => "ne",
        FilterOp::Gt => "gt",
        FilterOp::Gte => "gte",
        FilterOp::Lt => "lt",
        FilterOp::Lte => "lte",
        FilterOp::In => "in",
        FilterOp::NotIn => "not_in",
        FilterOp::IsNull => "is_null",
        FilterOp::NotNull => "not_null",
    }
}

fn filter_table(
    mut table: DataTable,
    column: &str,
    op: FilterOp,
    value: &Value,
) -> Result<DataTable, CoreError> {
    let index = column_index(&table, column)?;
    let targets: Vec<Cell> = match op {
        FilterOp::IsNull | FilterOp::NotNull => Vec::new(),
        FilterOp::In | FilterOp::NotIn => match value.as_array() {
            Some(items) => items
                .iter()
                .map(|item| json_to_cell(item, column))
                .collect::<Result<Vec<_>, _>>()?,
            None => {
                return Err(config_error(format!(
                    "filter `{}` on column `{column}` requires an array value",
                    filter_op_name(op)
                )));
            }
        },
        _ => vec![json_to_cell(value, column)?],
    };
    table.rows.retain(|row| {
        let cell = &row[index];
        match op {
            FilterOp::IsNull => cell.is_null(),
            FilterOp::NotNull => !cell.is_null(),
            FilterOp::In | FilterOp::NotIn => {
                let found = !cell.is_null()
                    && targets
                        .iter()
                        .any(|target| !target.is_null() && cell.compare(target).is_eq());
                if op == FilterOp::In { found } else { !found }
            }
            _ => {
                let target = &targets[0];
                let cell_null = cell.is_null();
                let target_null = target.is_null();
                match op {
                    FilterOp::Eq => !cell_null && !target_null && cell.compare(target).is_eq(),
                    FilterOp::Ne => cell_null || target_null || !cell.compare(target).is_eq(),
                    FilterOp::Gt => !cell_null && !target_null && cell.compare(target).is_gt(),
                    FilterOp::Gte => !cell_null && !target_null && !cell.compare(target).is_lt(),
                    FilterOp::Lt => !cell_null && !target_null && cell.compare(target).is_lt(),
                    FilterOp::Lte => !cell_null && !target_null && !cell.compare(target).is_gt(),
                    FilterOp::In | FilterOp::NotIn | FilterOp::IsNull | FilterOp::NotNull => {
                        unreachable!()
                    }
                }
            }
        }
    });
    Ok(table)
}

fn derive_column(
    mut table: DataTable,
    name: &str,
    expr: &str,
    label: Option<&str>,
    unit: Option<&str>,
) -> Result<DataTable, CoreError> {
    if name.trim().is_empty() {
        return Err(config_error("derive column name cannot be empty"));
    }
    let parsed = Expr::parse(expr, &table.columns)?;
    let values: Vec<Cell> = table.rows.iter().map(|row| parsed.eval(row)).collect();
    let kind = if values.iter().any(|cell| matches!(cell, Cell::Text(_))) {
        ColumnKind::Text
    } else {
        ColumnKind::Number
    };
    let column = Column {
        name: name.to_string(),
        label: label.unwrap_or(name).to_string(),
        kind,
        unit: unit.map(str::to_string),
    };
    put_column(&mut table, column, values);
    Ok(table)
}

fn put_column(table: &mut DataTable, column: Column, values: Vec<Cell>) {
    let name = column.name.clone();
    if let Some(index) = table.column_index(&name) {
        table.columns[index] = column;
        for (row, value) in table.rows.iter_mut().zip(values) {
            row[index] = value;
        }
    } else {
        table.columns.push(column);
        for (row, value) in table.rows.iter_mut().zip(values) {
            row.push(value);
        }
    }
}

struct AggPlan {
    func: AggFunc,
    column: Option<usize>,
    output: String,
    label: String,
    unit: Option<String>,
}

pub(crate) fn agg_func_name(func: AggFunc) -> &'static str {
    match func {
        AggFunc::Count => "count",
        AggFunc::Sum => "sum",
        AggFunc::Mean => "mean",
        AggFunc::Min => "min",
        AggFunc::Max => "max",
        AggFunc::Median => "median",
        AggFunc::P90 => "p90",
        AggFunc::P95 => "p95",
        AggFunc::P99 => "p99",
        AggFunc::First => "first",
        AggFunc::Last => "last",
    }
}

fn aggregate(table: DataTable, by: &[String], specs: &[AggSpec]) -> Result<DataTable, CoreError> {
    let by_indices: Vec<usize> = by
        .iter()
        .map(|name| column_index(&table, name))
        .collect::<Result<_, _>>()?;
    let mut seen: Vec<String> = by.to_vec();
    let mut plans = Vec::with_capacity(specs.len());
    for spec in specs {
        let column = match &spec.column {
            Some(name) => Some(column_index(&table, name)?),
            None => {
                if spec.func != AggFunc::Count {
                    return Err(config_error(format!(
                        "aggregate `{}` requires a column",
                        agg_func_name(spec.func)
                    )));
                }
                None
            }
        };
        let output = match &spec.output {
            Some(name) => name.clone(),
            None => match (&spec.column, spec.func) {
                (Some(name), func) => format!("{name}_{}", agg_func_name(func)),
                (None, _) => "count".to_string(),
            },
        };
        if output.trim().is_empty() {
            return Err(config_error("aggregate output column name cannot be empty"));
        }
        if seen.contains(&output) {
            return Err(config_error(format!(
                "aggregate output `{output}` duplicates another column"
            )));
        }
        let label = spec
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| output.clone());
        let unit = spec
            .unit
            .clone()
            .filter(|unit| !unit.trim().is_empty())
            .or_else(|| {
                if spec.func == AggFunc::Count {
                    None
                } else {
                    column.and_then(|index| table.columns[index].unit.clone())
                }
            });
        seen.push(output.clone());
        plans.push(AggPlan {
            func: spec.func,
            column,
            output,
            label,
            unit,
        });
    }

    let mut groups: Vec<(Vec<Cell>, Vec<usize>)> = Vec::new();
    for (row_index, row) in table.rows.iter().enumerate() {
        let key: Vec<Cell> = by_indices.iter().map(|&index| row[index].clone()).collect();
        if let Some(group) = groups
            .iter_mut()
            .find(|(existing, _)| existing.as_slice() == key.as_slice())
        {
            group.1.push(row_index);
        } else {
            groups.push((key, vec![row_index]));
        }
    }
    if groups.is_empty() && by.is_empty() {
        groups.push((Vec::new(), Vec::new()));
    }

    let mut columns: Vec<Column> = by_indices
        .iter()
        .map(|&index| table.columns[index].clone())
        .collect();
    for plan in &plans {
        columns.push(Column {
            name: plan.output.clone(),
            label: plan.label.clone(),
            kind: ColumnKind::Number,
            unit: plan.unit.clone(),
        });
    }
    let mut rows = Vec::with_capacity(groups.len());
    for (key, indices) in groups {
        let mut row = key;
        for plan in &plans {
            row.push(compute_aggregate(
                &table.rows,
                &indices,
                plan.column,
                plan.func,
            ));
        }
        rows.push(row);
    }
    Ok(DataTable {
        columns,
        rows,
        notes: table.notes,
        coverage: table.coverage,
        fitted: table.fitted,
    })
}

fn compute_aggregate(
    rows: &[Vec<Cell>],
    indices: &[usize],
    column: Option<usize>,
    func: AggFunc,
) -> Cell {
    match func {
        AggFunc::Count => {
            let count = match column {
                Some(index) => indices
                    .iter()
                    .filter(|&&row_index| !rows[row_index][index].is_null())
                    .count(),
                None => indices.len(),
            };
            Cell::Number(count as f64)
        }
        _ => {
            let Some(index) = column else {
                return Cell::Null;
            };
            let values: Vec<f64> = indices
                .iter()
                .filter_map(|&row_index| rows[row_index][index].as_number())
                .collect();
            numeric_aggregate(&values, func)
        }
    }
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let rank = fraction * (sorted.len() - 1) as f64;
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    if lower == upper {
        sorted[lower]
    } else {
        let weight = rank - lower as f64;
        sorted[lower] + (sorted[upper] - sorted[lower]) * weight
    }
}

fn numeric_aggregate(values: &[f64], func: AggFunc) -> Cell {
    if values.is_empty() {
        return if func == AggFunc::Count {
            Cell::Number(0.0)
        } else {
            Cell::Null
        };
    }
    match func {
        AggFunc::Count => Cell::Number(values.len() as f64),
        AggFunc::Sum => Cell::number(Some(values.iter().sum())),
        AggFunc::Mean => Cell::number(Some(values.iter().sum::<f64>() / values.len() as f64)),
        AggFunc::Min => values
            .iter()
            .copied()
            .reduce(|best, value| {
                if value.total_cmp(&best).is_lt() {
                    value
                } else {
                    best
                }
            })
            .map_or(Cell::Null, |value| Cell::number(Some(value))),
        AggFunc::Max => values
            .iter()
            .copied()
            .reduce(|best, value| {
                if value.total_cmp(&best).is_gt() {
                    value
                } else {
                    best
                }
            })
            .map_or(Cell::Null, |value| Cell::number(Some(value))),
        AggFunc::Median | AggFunc::P90 | AggFunc::P95 | AggFunc::P99 => {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let result = match func {
                AggFunc::Median => {
                    let middle = sorted.len() / 2;
                    if sorted.len() % 2 == 1 {
                        sorted[middle]
                    } else {
                        (sorted[middle - 1] + sorted[middle]) / 2.0
                    }
                }
                AggFunc::P90 => percentile(&sorted, 0.90),
                AggFunc::P95 => percentile(&sorted, 0.95),
                AggFunc::P99 => percentile(&sorted, 0.99),
                _ => unreachable!(),
            };
            Cell::number(Some(result))
        }
        AggFunc::First => Cell::number(Some(values[0])),
        AggFunc::Last => Cell::number(Some(values[values.len() - 1])),
    }
}

fn frc_balance(
    mut table: DataTable,
    power: &str,
    time: &str,
    cp_w: f64,
    frc_kj: f64,
    output: &str,
) -> Result<DataTable, CoreError> {
    if !cp_w.is_finite() || cp_w <= 0.0 {
        return Err(config_error(format!(
            "frc_balance cp_w must be positive and finite, got {cp_w}"
        )));
    }
    if !frc_kj.is_finite() || frc_kj <= 0.0 {
        return Err(config_error(format!(
            "frc_balance frc_kj must be positive and finite, got {frc_kj}"
        )));
    }
    if output.trim().is_empty() {
        return Err(config_error(
            "frc_balance output column name cannot be empty",
        ));
    }
    let power_index = column_index(&table, power)?;
    let time_index = column_index(&table, time)?;
    let workout_index = table.column_index("workout_id");

    let mut order: Vec<usize> = (0..table.rows.len()).collect();
    order.sort_by(|&a, &b| {
        let left = &table.rows[a];
        let right = &table.rows[b];
        let workout_ord = match workout_index {
            Some(index) => left[index].compare(&right[index]),
            None => Ordering::Equal,
        };
        workout_ord.then_with(|| left[time_index].compare(&right[time_index]))
    });

    let frc = frc_kj * 1000.0;
    let mut outputs = vec![Cell::Null; table.rows.len()];
    let mut balance = frc;
    let mut started = false;
    let mut prev_time = 0.0;
    let mut current_workout: Option<Cell> = None;
    let mut gaps = 0usize;
    let mut any_negative = false;

    for &row_index in &order {
        let row = &table.rows[row_index];
        if let Some(index) = workout_index {
            let key = &row[index];
            let new_workout = match &current_workout {
                Some(existing) => !existing.compare(key).is_eq(),
                None => true,
            };
            if new_workout {
                current_workout = Some(key.clone());
                started = false;
                balance = frc;
            }
        }
        let Some(t) = row[time_index].as_number() else {
            continue;
        };
        let power_value = row[power_index].as_number();
        let result = if !started {
            started = true;
            prev_time = t;
            balance = frc;
            power_value.map(|_| balance / 1000.0)
        } else {
            let dt = t - prev_time;
            prev_time = t;
            if dt > MAX_SAMPLE_GAP_S {
                gaps += 1;
                power_value.map(|_| balance / 1000.0)
            } else {
                match power_value {
                    None => None,
                    Some(p) => {
                        if p > cp_w {
                            balance -= (p - cp_w) * dt;
                        } else {
                            balance = frc - (frc - balance) * (-(cp_w - p) * dt / frc).exp();
                        }
                        Some(balance / 1000.0)
                    }
                }
            }
        };
        if balance < 0.0 {
            any_negative = true;
        }
        if let Some(value) = result {
            outputs[row_index] = Cell::Number(value);
        }
    }

    let column = Column {
        name: output.to_string(),
        label: "dFRC".to_string(),
        kind: ColumnKind::Number,
        unit: Some("kJ".to_string()),
    };
    put_column(&mut table, column, outputs);
    table.notes.push(format!(
        "dFRC is a differential W' balance model with CP {} W and FRC {} kJ; it is not WKO's own calculation.",
        format_number(cp_w),
        format_number(frc_kj)
    ));
    if gaps > 0 {
        table.notes.push(format!(
            "Balance held over {gaps} recording gap(s) longer than 30 s."
        ));
    }
    if any_negative {
        table.notes.push(
            "dFRC falls below zero, so CP or FRC is probably set too low for this ride."
                .to_string(),
        );
    }
    Ok(table)
}

fn rolling(
    mut table: DataTable,
    column: &str,
    window: u32,
    func: AggFunc,
    output: &str,
    label: Option<&str>,
    unit: Option<&str>,
) -> Result<DataTable, CoreError> {
    let index = column_index(&table, column)?;
    if window == 0 {
        return Err(config_error("rolling window must be at least 1"));
    }
    if output.trim().is_empty() {
        return Err(config_error("rolling output column name cannot be empty"));
    }
    let window = window as usize;
    let mut values = Vec::with_capacity(table.rows.len());
    for row_index in 0..table.rows.len() {
        let start = row_index.saturating_sub(window - 1);
        let slice = &table.rows[start..=row_index];
        let cell = match func {
            AggFunc::Count => {
                let count = slice.iter().filter(|row| !row[index].is_null()).count();
                Cell::Number(count as f64)
            }
            _ => {
                let numbers: Vec<f64> = slice
                    .iter()
                    .filter_map(|row| row[index].as_number())
                    .collect();
                numeric_aggregate(&numbers, func)
            }
        };
        values.push(cell);
    }
    let unit = unit
        .map(str::trim)
        .filter(|unit| !unit.is_empty())
        .map(str::to_string)
        .or_else(|| {
            if func == AggFunc::Count {
                None
            } else {
                table.columns[index].unit.clone()
            }
        });
    let label = label
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(output);
    let column = Column {
        name: output.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Number,
        unit,
    };
    put_column(&mut table, column, values);
    Ok(table)
}

fn histogram(
    table: DataTable,
    column: &str,
    bin_size: f64,
    label: Option<&str>,
) -> Result<DataTable, CoreError> {
    let index = column_index(&table, column)?;
    if !bin_size.is_finite() || bin_size <= 0.0 {
        return Err(config_error(format!(
            "histogram bin_size must be positive and finite, got {bin_size}"
        )));
    }
    let mut bins: Vec<f64> = table
        .rows
        .iter()
        .filter_map(|row| row[index].as_number())
        .map(|value| (value / bin_size).floor() * bin_size)
        .collect();
    bins.sort_by(f64::total_cmp);
    let mut rows = Vec::new();
    let mut iter = bins.into_iter().peekable();
    while let Some(bin) = iter.next() {
        let mut count = 1u64;
        while let Some(&next) = iter.peek() {
            if next == bin {
                count += 1;
                iter.next();
            } else {
                break;
            }
        }
        rows.push(vec![Cell::Number(bin), Cell::Number(count as f64)]);
    }
    let columns = vec![
        Column {
            name: "bin".to_string(),
            label: label
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or(column)
                .to_string(),
            kind: ColumnKind::Number,
            unit: table.columns[index].unit.clone(),
        },
        Column {
            name: "count".to_string(),
            label: "Count".to_string(),
            kind: ColumnKind::Number,
            unit: None,
        },
    ];
    Ok(DataTable {
        columns,
        rows,
        notes: table.notes,
        coverage: table.coverage,
        fitted: table.fitted,
    })
}

fn fit_kind_name(kind: FitKind) -> &'static str {
    match kind {
        FitKind::Linear => "linear",
        FitKind::CriticalPower => "critical power",
    }
}

fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "NaN".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let abs = value.abs();
    if abs < 0.0001 {
        return format!("{value:.4e}");
    }
    let decimals = if abs >= 100.0 {
        1
    } else if abs >= 1.0 {
        2
    } else {
        4
    };
    let text = format!("{value:.decimals$}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_string()
}

fn domain_text(lo: f64, hi: f64) -> String {
    match (lo.is_finite(), hi.is_finite()) {
        (true, true) => format!("[{}–{}]", format_number(lo), format_number(hi)),
        (true, false) => format!("x >= {}", format_number(lo)),
        (false, true) => format!("x <= {}", format_number(hi)),
        (false, false) => "all x".to_string(),
    }
}

fn fit_step(
    mut table: DataTable,
    kind: FitKind,
    x_name: &str,
    y_name: &str,
    output: &str,
    label: Option<&str>,
    unit: Option<&str>,
    x_min: Option<f64>,
    x_max: Option<f64>,
) -> Result<DataTable, CoreError> {
    let x_index = column_index(&table, x_name)?;
    let y_index = column_index(&table, y_name)?;
    if output.trim().is_empty() {
        return Err(config_error("fit output column name cannot be empty"));
    }
    for (bound, name) in [(x_min, "x_min"), (x_max, "x_max")] {
        if let Some(value) = bound
            && !value.is_finite()
        {
            return Err(config_error(format!(
                "fit {name} must be finite, got {value}"
            )));
        }
    }
    if let (Some(lo), Some(hi)) = (x_min, x_max)
        && lo > hi
    {
        return Err(config_error(format!(
            "fit domain is empty: x_min {lo} is greater than x_max {hi}"
        )));
    }
    let (lo, hi) = match kind {
        FitKind::Linear => (
            x_min.unwrap_or(f64::NEG_INFINITY),
            x_max.unwrap_or(f64::INFINITY),
        ),
        FitKind::CriticalPower => (x_min.unwrap_or(120.0), x_max.unwrap_or(1200.0)),
    };
    let mut points = Vec::new();
    for row in &table.rows {
        if let (Some(x), Some(y)) = (row[x_index].as_number(), row[y_index].as_number())
            && x >= lo
            && x <= hi
        {
            points.push((x, y));
        }
    }
    let kind_name = fit_kind_name(kind);
    if points.len() < 3 {
        let domain = match kind {
            FitKind::CriticalPower => format!("{} s", domain_text(lo, hi)),
            FitKind::Linear => domain_text(lo, hi),
        };
        return Err(config_error(format!(
            "{kind_name} fit has only {} qualifying point(s) in x domain {domain} (need at least 3) with non-null `{x_name}` and `{y_name}`",
            points.len()
        )));
    }
    let result = match kind {
        FitKind::Linear => fit_linear(&points)?,
        FitKind::CriticalPower => fit_critical_power(&points)?,
    };
    let mut predictions = Vec::with_capacity(table.rows.len());
    for row in &table.rows {
        let prediction = match row[x_index].as_number() {
            Some(x) if x >= lo && x <= hi => match kind {
                FitKind::Linear => Cell::number(Some(result.raw_a + result.raw_b * x)),
                FitKind::CriticalPower => {
                    if x > 0.0 {
                        Cell::number(Some(result.raw_a + result.raw_b / x))
                    } else {
                        Cell::Null
                    }
                }
            },
            _ => Cell::Null,
        };
        predictions.push(prediction);
    }
    let label = label
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(output);
    let unit = unit
        .map(str::trim)
        .filter(|unit| !unit.is_empty())
        .map(str::to_string)
        .or_else(|| table.columns[y_index].unit.clone());
    let column = Column {
        name: output.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Number,
        unit,
    };
    put_column(&mut table, column, predictions);
    let note = match kind {
        FitKind::Linear => format!(
            "Linear fit over {} points: slope {}, intercept {}, R² {}.",
            points.len(),
            format_number(result.raw_b),
            format_number(result.raw_a),
            format_number(result.r_squared)
        ),
        FitKind::CriticalPower => {
            let cp = result
                .params
                .iter()
                .find(|param| param.name == "cp")
                .map_or(result.raw_a, |param| param.value);
            let w_prime_kj = result
                .params
                .iter()
                .find(|param| param.name == "w_prime")
                .map_or(result.raw_b / 1000.0, |param| param.value);
            format!(
                "Critical power fit over {}–{} s ({} efforts): CP {:.1} W, W' {:.1} kJ, R² {:.3}.",
                format_number(lo),
                format_number(hi),
                points.len(),
                cp,
                w_prime_kj,
                result.r_squared
            )
        }
    };
    table.notes.push(note);
    table.fitted = Some(FitSummary {
        kind,
        params: result.params,
        r_squared: result.r_squared,
        points: points.len() as u32,
    });
    Ok(table)
}

fn sort_table(
    mut table: DataTable,
    column: &str,
    descending: bool,
) -> Result<DataTable, CoreError> {
    let index = column_index(&table, column)?;
    table.rows.sort_by(|left, right| {
        let a = &left[index];
        let b = &right[index];
        match (a.is_null(), b.is_null()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                let ordering = a.compare(b);
                if descending {
                    ordering.reverse()
                } else {
                    ordering
                }
            }
        }
    });
    Ok(table)
}
