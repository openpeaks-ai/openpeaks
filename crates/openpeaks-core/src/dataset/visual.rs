//! Resolves a data-driven `Visual` from an already-built `DataInput`.

use std::collections::HashSet;

use chrono::NaiveDate;

use super::engine::agg_func_name;
use super::{
    AggFunc, Column, ColumnKind, Coverage, DataInput, DataQuery, Step, config_error, run_query,
};
use crate::artifact::{ResolvedVisual, Visual};
use crate::error::CoreError;

/// Runs the visual's `data` query and validates its `encoding` against the
/// resulting columns. Any error becomes `ResolvedVisual.error` so the other
/// visuals of a dashboard still render.
pub fn resolve_data_visual(
    visual: &Visual,
    input: &DataInput,
    today: NaiveDate,
    coverage: Option<Coverage>,
) -> ResolvedVisual {
    match resolve_inner(visual, input, today, coverage) {
        Ok(table) => ResolvedVisual {
            title: visual.title.clone(),
            view: visual.view,
            results: Vec::new(),
            table: Some(table),
            encoding: visual.encoding.clone(),
            error: None,
        },
        Err(error) => ResolvedVisual {
            title: visual.title.clone(),
            view: visual.view,
            results: Vec::new(),
            table: None,
            encoding: visual.encoding.clone(),
            error: Some(error_text(error)),
        },
    }
}

pub(crate) fn error_text(error: CoreError) -> String {
    match error {
        CoreError::Config(message) => message,
        other => other.to_string(),
    }
}

fn resolve_inner(
    visual: &Visual,
    input: &DataInput,
    today: NaiveDate,
    coverage: Option<Coverage>,
) -> Result<super::DataTable, CoreError> {
    let Some(query) = &visual.data else {
        return Err(config_error("this visual has no data query"));
    };
    let Some(encoding) = &visual.encoding else {
        return Err(config_error(
            "data visuals require encoding: { x: \"<column>\", y: [\"<column>\", ...] }",
        ));
    };
    let mut table = run_query(query, input, today)?;
    if coverage.is_some() {
        table.coverage = coverage;
    }
    for line in &encoding.reference_lines {
        if !line.value.is_finite() {
            return Err(config_error(format!(
                "reference line \"{}\" needs a finite value",
                line.label
            )));
        }
    }
    let Some(x_index) = table.column_index(&encoding.x) else {
        return Err(config_error(format!(
            "encoding.x \"{}\" is not a column of the result; columns: {}",
            encoding.x,
            column_names(&table)
        )));
    };
    let _ = x_index;
    if encoding.y.is_empty() {
        return Err(config_error(
            "encoding.y must list at least one numeric column",
        ));
    }
    for name in &encoding.y {
        match table.column_index(name) {
            Some(index) if matches!(table.columns[index].kind, super::ColumnKind::Number) => {}
            Some(_) => {
                return Err(config_error(format!(
                    "encoding.y \"{name}\" is not a numeric column"
                )));
            }
            None => {
                return Err(config_error(format!(
                    "encoding.y \"{name}\" is not a column of the result; columns: {}",
                    column_names(&table)
                )));
            }
        }
    }
    if let Some(series) = &encoding.series
        && table.column_index(series).is_none()
    {
        return Err(config_error(format!(
            "encoding.series \"{series}\" is not a column of the result; columns: {}",
            column_names(&table)
        )));
    }
    validate_step_columns(&table, query, encoding)?;
    Ok(table)
}

/// Names of columns created or replaced by the query's steps, and of the
/// aggregate count outputs (the only numeric step outputs allowed no unit).
fn step_columns(query: &DataQuery) -> (HashSet<String>, HashSet<String>) {
    let mut created = HashSet::new();
    let mut counts = HashSet::new();
    for step in &query.steps {
        match step {
            Step::Derive { name, .. } => {
                created.insert(name.clone());
            }
            Step::Aggregate { values, .. } => {
                for spec in values {
                    let output = match &spec.output {
                        Some(name) => name.clone(),
                        None => match (&spec.column, spec.func) {
                            (Some(name), func) => format!("{name}_{}", agg_func_name(func)),
                            (None, _) => "count".to_string(),
                        },
                    };
                    if spec.func == AggFunc::Count {
                        counts.insert(output.clone());
                    }
                    created.insert(output);
                }
            }
            Step::Rolling { output, .. }
            | Step::FrcBalance { output, .. }
            | Step::Fit { output, .. } => {
                created.insert(output.clone());
            }
            Step::Histogram { .. } => {
                created.insert("bin".to_string());
                created.insert("count".to_string());
                counts.insert("count".to_string());
            }
            Step::Filter { .. } | Step::Sort { .. } | Step::Limit { .. } => {}
        }
    }
    (created, counts)
}

fn validate_step_columns(
    table: &super::DataTable,
    query: &DataQuery,
    encoding: &super::Encoding,
) -> Result<(), CoreError> {
    let (created, counts) = step_columns(query);
    if created.is_empty() {
        return Ok(());
    }
    let column = |name: &str| table.columns.iter().find(|column| column.name == name);
    let mut checked: HashSet<&str> = HashSet::new();
    let mut columns: Vec<&Column> = Vec::new();
    for name in std::iter::once(encoding.x.as_str()).chain(encoding.y.iter().map(String::as_str)) {
        if created.contains(name)
            && checked.insert(name)
            && let Some(column) = column(name)
        {
            columns.push(column);
        }
    }
    if let Some(series) = &encoding.series
        && created.contains(series)
        && checked.insert(series)
        && let Some(column) = column(series)
        && column.kind == ColumnKind::Number
    {
        columns.push(column);
    }
    for column in columns {
        validate_step_column(column, counts.contains(&column.name))?;
    }
    Ok(())
}

fn validate_step_column(column: &Column, count_output: bool) -> Result<(), CoreError> {
    let label = column.label.trim();
    let readable_label = !label.is_empty() && label != column.name;
    let has_unit = column
        .unit
        .as_deref()
        .is_some_and(|unit| !unit.trim().is_empty());
    let needs_unit = column.kind == ColumnKind::Number && !count_output;
    if readable_label && (!needs_unit || has_unit) {
        return Ok(());
    }
    let problem = match (readable_label, needs_unit && !has_unit) {
        (false, true) => "no readable label or unit",
        (false, false) => "no readable label",
        (true, true) => "no unit",
        (true, false) => unreachable!("validated above"),
    };
    let fix = match (readable_label, needs_unit && !has_unit) {
        (false, true) => {
            "add a label like \"Best 20 min\" and a unit like \"W\" to that derive/aggregate step"
        }
        (false, false) => "add a label like \"Best 20 min\" to that derive/aggregate step",
        (true, true) => "add a unit like \"W\" to that derive/aggregate step",
        (true, false) => unreachable!("validated above"),
    };
    Err(config_error(format!(
        "column \"{}\" comes from a step with {problem}; {fix}",
        column.name
    )))
}

pub fn column_names(table: &super::DataTable) -> String {
    table
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
