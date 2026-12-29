//! Resolves a data-driven `Visual` from an already-built `DataInput`.

use chrono::NaiveDate;

use super::{Coverage, DataInput, config_error, run_query};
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
    Ok(table)
}

pub fn column_names(table: &super::DataTable) -> String {
    table
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
