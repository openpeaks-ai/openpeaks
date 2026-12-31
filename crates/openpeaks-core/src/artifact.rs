//! Declarative charts, dashboards and reports.
//!
//! Specs hold metric queries, never numbers or markup, so model output cannot
//! invent chart data or run code in the app.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use chrono::{Datelike, NaiveDate};

use crate::analytics::{
    AthleteSessions, Bucket, Metric, MetricPoint, MetricQuery, MetricResult, MetricUnit,
};
use crate::dataset::{DataQuery, DataTable, Encoding, FilterOp, Step};
use crate::error::CoreError;
pub use crate::store::Artifact;
use crate::store::ProjectAthlete;
use crate::trainingpeaks::Athlete;

/// Most visuals a dashboard may hold; each data visual fetches its own workouts.
pub const MAX_DASHBOARD_VISUALS: usize = 6;

/// Stands for the selected athlete's name in the visual titles of an
/// athlete dashboard.
const ATHLETE_TOKEN: &str = "{{athlete}}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualKind {
    Line,
    Bar,
    StackedBar,
    Area,
    /// Exactly two queries: x then y, paired by bucket and series key.
    Scatter,
    Stat,
    Table,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Visual {
    pub title: String,
    pub view: VisualKind,
    /// Metric queries (the original calendar-metric charts). Empty for data visuals.
    #[serde(default)]
    pub queries: Vec<MetricQuery>,
    /// Data query over workout records; exclusive with `queries`.
    #[serde(default)]
    pub data: Option<DataQuery>,
    /// How to draw a data visual (x, y series, scales, reference lines).
    #[serde(default)]
    pub encoding: Option<Encoding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtifactSpec {
    Chart {
        visual: Box<Visual>,
    },
    /// Resolved again on every refresh.
    Dashboard {
        visuals: Vec<Visual>,
    },
    /// A dashboard about one selectable athlete. The stored athlete replaces
    /// the athletes of every visual; see `bound_visuals`.
    AthleteDashboard {
        athlete: ProjectAthlete,
        visuals: Vec<Visual>,
    },
    /// A dated snapshot. A line containing only `{{visual:N}}` (zero-based) places a visual.
    Report {
        markdown: String,
        visuals: Vec<Visual>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedVisual {
    pub title: String,
    pub view: VisualKind,
    pub results: Vec<MetricResult>,
    /// Resolved rows of a data visual.
    #[serde(default)]
    pub table: Option<DataTable>,
    /// Encoding of a data visual (echoed for the renderer).
    #[serde(default)]
    pub encoding: Option<Encoding>,
    /// Set when this visual could not be computed; the others still render.
    pub error: Option<String>,
}

/// The visuals an artifact stores, in order. Those of an athlete dashboard are
/// templates: compute and display `bound_visuals` instead.
pub fn visuals(spec: &ArtifactSpec) -> &[Visual] {
    match spec {
        ArtifactSpec::Chart { visual } => std::slice::from_ref(visual.as_ref()),
        ArtifactSpec::Dashboard { visuals }
        | ArtifactSpec::AthleteDashboard { visuals, .. }
        | ArtifactSpec::Report { visuals, .. } => visuals,
    }
}

/// The visuals to compute: an athlete dashboard's are bound to its athlete.
pub fn bound_visuals(spec: &ArtifactSpec) -> Cow<'_, [Visual]> {
    match spec {
        ArtifactSpec::AthleteDashboard { athlete, visuals } => visuals
            .iter()
            .map(|visual| bind_visual(visual, athlete))
            .collect(),
        _ => Cow::Borrowed(visuals(spec)),
    }
}

fn bind_visual(visual: &Visual, athlete: &ProjectAthlete) -> Visual {
    let mut bound = visual.clone();
    bound.title = visual.title.replace(ATHLETE_TOKEN, &athlete.display_name);
    bound.queries.clear();
    for query in &visual.queries {
        let mut query = query.clone();
        query.athlete_ids = vec![athlete.athlete_id];
        // Queries that differed only by athlete are now the same series.
        if !bound.queries.contains(&query) {
            bound.queries.push(query);
        }
    }
    if let Some(data) = &mut bound.data {
        data.athlete_ids = vec![athlete.athlete_id];
    }
    bound
}

/// Builds an athlete dashboard from visuals made for any athletes. Athlete
/// names in titles become a placeholder and fixed reference lines are removed
/// (a threshold line belongs to one athlete). Visuals that only make sense for
/// their original athletes are refused.
pub fn athlete_dashboard(
    visuals: Vec<Visual>,
    athlete: ProjectAthlete,
    roster: &[Athlete],
) -> Result<ArtifactSpec, CoreError> {
    if !(1..=MAX_DASHBOARD_VISUALS).contains(&visuals.len()) {
        return Err(CoreError::Input(format!(
            "a dashboard holds 1 to {MAX_DASHBOARD_VISUALS} charts, got {}",
            visuals.len()
        )));
    }
    let visuals = visuals
        .into_iter()
        .map(|visual| athlete_template(visual, roster))
        .collect::<Result<_, _>>()?;
    Ok(ArtifactSpec::AthleteDashboard { athlete, visuals })
}

/// First reason any visual of `spec` can never follow a selected athlete.
pub fn compose_blocker(spec: &ArtifactSpec) -> Option<String> {
    visuals(spec)
        .iter()
        .find_map(visual_blocker)
        .map(str::to_string)
}

/// Reasons that hold regardless of which athlete is selected. The
/// roster-dependent checks live in `athlete_template`.
fn visual_blocker(visual: &Visual) -> Option<&'static str> {
    if let Some(data) = &visual.data {
        let pinned = data.steps.iter().any(|step| {
            matches!(step, Step::Filter { column, op, .. }
                if matches!(column.as_str(), "athlete_id" | "athlete" | "workout_id")
                    && !matches!(op, FilterOp::IsNull | FilterOp::NotNull))
        });
        if pinned || !data.workout_ids.is_empty() {
            return Some("it is tied to specific workouts or athletes");
        }
        if data
            .steps
            .iter()
            .any(|step| matches!(step, Step::FrcBalance { .. }))
        {
            return Some("its dFRC uses one athlete's CP and FRC");
        }
    }
    if visual.view == VisualKind::Scatter
        && visual.queries.len() == 2
        && queries_collapse_without_athletes(&visual.queries[0], &visual.queries[1])
    {
        return Some("it compares two athletes");
    }
    None
}

fn queries_collapse_without_athletes(first: &MetricQuery, second: &MetricQuery) -> bool {
    let mut first = first.clone();
    let mut second = second.clone();
    first.athlete_ids.clear();
    second.athlete_ids.clear();
    first == second
}

fn athlete_template(mut visual: Visual, roster: &[Athlete]) -> Result<Visual, CoreError> {
    let refuse = |reason: &str| {
        Err(CoreError::Input(format!(
            "\"{}\" can't follow the selected athlete: {reason}",
            visual.title
        )))
    };
    if let Some(reason) = visual_blocker(&visual) {
        return refuse(reason);
    }

    let queried = visual
        .queries
        .iter()
        .flat_map(|query| &query.athlete_ids)
        .chain(visual.data.iter().flat_map(|data| &data.athlete_ids));
    let mut seen: Vec<u64> = Vec::new();
    let mut title = visual.title.clone();
    let mut named = 0;
    for id in queried {
        if seen.contains(id) {
            continue;
        }
        seen.push(*id);
        let Some(source) = roster.iter().find(|entry| entry.id == *id) else {
            continue;
        };
        let replaced = replace_name(&title, &source.display_name);
        if replaced != title {
            named += 1;
            title = replaced;
        }
    }
    if named > 1 {
        return refuse("its title names several athletes");
    }
    visual.title = title;
    if let Some(encoding) = &mut visual.encoding {
        encoding.reference_lines.clear();
    }
    Ok(visual)
}

/// Replaces an athlete's full name, then their first name, as whole words.
fn replace_name(title: &str, display_name: &str) -> String {
    let full = display_name.trim();
    let replaced = replace_word(title, full);
    match full.split_whitespace().next() {
        Some(first) if first.chars().count() > 2 => replace_word(&replaced, first),
        _ => replaced,
    }
}

fn replace_word(text: &str, word: &str) -> String {
    if word.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, _) in text.match_indices(word) {
        let end = start + word.len();
        let inside_word = text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            || text[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if !inside_word {
            out.push_str(&text[copied..start]);
            out.push_str(ATHLETE_TOKEN);
            copied = end;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Computes one visual from its queries. `today` anchors relative ranges.
pub fn resolve_visual(
    visual: &Visual,
    athletes: &[AthleteSessions],
    today: NaiveDate,
) -> ResolvedVisual {
    let count = visual.queries.len();
    let requirement = match visual.view {
        VisualKind::Line | VisualKind::Bar | VisualKind::StackedBar | VisualKind::Area => {
            (!(1..=4).contains(&count)).then(|| {
                format!(
                    "{} view requires 1 to 4 queries, got {count}",
                    view_name(visual.view)
                )
            })
        }
        VisualKind::Scatter => (count != 2)
            .then(|| format!("scatter view requires exactly 2 queries (x then y), got {count}")),
        VisualKind::Stat => {
            (count != 1).then(|| format!("stat view requires exactly 1 query, got {count}"))
        }
        VisualKind::Table => (count == 0 || count > 6)
            .then(|| format!("table view requires 1 to 6 queries, got {count}")),
    };
    if visual.data.is_some() {
        return ResolvedVisual {
            title: visual.title.clone(),
            view: visual.view,
            results: Vec::new(),
            table: None,
            encoding: visual.encoding.clone(),
            error: Some(
                "data visuals are resolved with workout data, not calendar sessions".into(),
            ),
        };
    }
    if let Some(message) = requirement {
        return ResolvedVisual {
            title: visual.title.clone(),
            view: visual.view,
            results: Vec::new(),
            table: None,
            encoding: visual.encoding.clone(),
            error: Some(message),
        };
    }

    let mut results = Vec::with_capacity(count);
    for query in &visual.queries {
        match crate::analytics::resolve_query(query, athletes, today) {
            Ok(result) => results.push(result),
            Err(error) => {
                let message = match error {
                    CoreError::Config(message) => message,
                    other => other.to_string(),
                };
                return ResolvedVisual {
                    title: visual.title.clone(),
                    view: visual.view,
                    results,
                    table: None,
                    encoding: visual.encoding.clone(),
                    error: Some(message),
                };
            }
        }
    }
    ResolvedVisual {
        title: visual.title.clone(),
        view: visual.view,
        results,
        table: None,
        encoding: visual.encoding.clone(),
        error: None,
    }
}

fn view_name(view: VisualKind) -> &'static str {
    match view {
        VisualKind::Line => "line",
        VisualKind::Bar => "bar",
        VisualKind::StackedBar => "stacked_bar",
        VisualKind::Area => "area",
        VisualKind::Scatter => "scatter",
        VisualKind::Stat => "stat",
        VisualKind::Table => "table",
    }
}

fn format_duration(seconds: f64) -> String {
    let total_minutes = (seconds / 60.0).round().max(0.0) as i64;
    format!("{}:{:02}", total_minutes / 60, total_minutes % 60)
}

fn format_value(value: f64, unit: MetricUnit) -> String {
    match unit {
        MetricUnit::Seconds => format_duration(value),
        MetricUnit::Meters => {
            if value.abs() < 1000.0 {
                format!("{value:.1} m")
            } else {
                format!("{:.1} km", value / 1000.0)
            }
        }
        MetricUnit::Tss => format!("{value:.1}"),
        MetricUnit::Sessions => format!("{value:.1}"),
        MetricUnit::Percent => format!("{value:.1}%"),
    }
}

fn metric_name(metric: Metric) -> &'static str {
    match metric {
        Metric::PlannedDuration => "Planned duration",
        Metric::CompletedDuration => "Completed duration",
        Metric::PlannedDistance => "Planned distance",
        Metric::CompletedDistance => "Completed distance",
        Metric::PlannedTss => "Planned TSS",
        Metric::CompletedTss => "Completed TSS",
        Metric::PlannedSessions => "Planned sessions",
        Metric::CompletedSessions => "Completed sessions",
        Metric::DurationCompliance => "Duration compliance",
        Metric::Fitness => "Fitness",
        Metric::Fatigue => "Fatigue",
        Metric::Form => "Form",
    }
}

fn metric_unit_suffix(metric: Metric, unit: MetricUnit) -> &'static str {
    match (metric, unit) {
        (Metric::PlannedDuration | Metric::CompletedDuration, MetricUnit::Seconds) => " (s)",
        (Metric::PlannedDistance | Metric::CompletedDistance, MetricUnit::Meters) => " (m)",
        (Metric::DurationCompliance, MetricUnit::Percent) => " (%)",
        _ => "",
    }
}

struct Column<'a> {
    metric: Metric,
    label: String,
    result: &'a MetricResult,
    series: usize,
}

impl Column<'_> {
    fn markdown_header(&self) -> String {
        format!("{} · {}", metric_name(self.metric), self.label)
    }

    fn csv_header(&self) -> String {
        format!(
            "{}{} · {}",
            metric_name(self.metric),
            metric_unit_suffix(self.metric, self.result.unit),
            self.label
        )
    }

    fn point(&self, row: usize) -> Option<&MetricPoint> {
        self.result.series[self.series].points.get(row)
    }
}

fn columns(results: &[MetricResult]) -> Vec<Column<'_>> {
    let mut out = Vec::new();
    for result in results {
        for (series_index, series) in result.series.iter().enumerate() {
            let label = series.label.trim();
            let label = if label.is_empty() {
                series.key.clone()
            } else {
                label.to_owned()
            };
            out.push(Column {
                metric: result.metric,
                label,
                result,
                series: series_index,
            });
        }
    }
    out
}

fn row_count(columns: &[Column<'_>]) -> usize {
    columns
        .iter()
        .map(|column| column.result.series[column.series].points.len())
        .max()
        .unwrap_or(0)
}

fn row_start(columns: &[Column<'_>], row: usize) -> Option<NaiveDate> {
    columns
        .iter()
        .find_map(|column| column.point(row).map(|point| point.start))
}

/// Whether the exported value must be marked `≥`: only when a total exists,
/// sessions are missing, and the metric is not DurationCompliance (whose
/// `missing` counts completed sessions lacking a duration, not a partial total).
fn partial_total(metric: Metric, point: &MetricPoint) -> Option<bool> {
    point
        .value
        .map(|_| point.missing > 0 && metric != Metric::DurationCompliance)
}

fn push_period_note(
    periods: &mut Vec<(String, String, u32)>,
    column: &str,
    period: String,
    count: u32,
) {
    match periods
        .iter_mut()
        .find(|(existing_column, existing_period, _)| {
            existing_column == column && *existing_period == period
        }) {
        Some(entry) => entry.2 = entry.2.max(count),
        None => periods.push((column.to_string(), period, count)),
    }
}

fn sessions_wording(count: u32) -> &'static str {
    if count == 1 { "session" } else { "sessions" }
}

fn period_details(periods: &[(String, String, u32)]) -> String {
    periods
        .iter()
        .map(|(column, period, count)| {
            format!("{column}: {period}: {count} {}", sessions_wording(*count))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn markdown_table(results: &[MetricResult]) -> String {
    let columns = columns(results);
    let mut header = vec!["Start".to_string()];
    header.extend(columns.iter().map(Column::markdown_header));
    let mut lines = vec![
        format!("| {} |", header.join(" | ")),
        format!("| {} |", vec!["---"; header.len()].join(" | ")),
    ];
    for row in 0..row_count(&columns) {
        let Some(start) = row_start(&columns, row) else {
            continue;
        };
        let mut cells = vec![start.format("%Y-%m-%d").to_string()];
        for column in &columns {
            let text = match column.point(row) {
                Some(point) => match point.value {
                    Some(value) => {
                        let text = format_value(value, column.result.unit);
                        if partial_total(column.result.metric, point) == Some(true) {
                            format!("≥ {text}")
                        } else {
                            text
                        }
                    }
                    None => "—".to_string(),
                },
                None => "—".to_string(),
            };
            cells.push(text);
        }
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    let mut out = lines.join("\n");
    if let Some(note) = partial_note(results) {
        out.push_str("\n\n");
        out.push_str(&note);
    }
    out
}

/// `Dec 14 week`, `Dec 14`, `Dec 2025` or `total`, for the partial-total note.
fn period_label(bucket: Bucket, start: NaiveDate) -> String {
    match bucket {
        Bucket::Day => format!("{} {}", start.format("%b"), start.day()),
        Bucket::Week => {
            let offset = i64::from(start.weekday().num_days_from_monday());
            let monday = start - chrono::Duration::days(offset);
            format!("{} {} week", monday.format("%b"), monday.day())
        }
        Bucket::Month => start.format("%b %Y").to_string(),
        Bucket::Total => "total".to_string(),
    }
}

/// Footnotes naming every column and period whose value is marked `≥`, had
/// missed planned sessions, or is compliance over completed sessions lacking a
/// duration. `None` when no exported point needs one.
fn partial_note(results: &[MetricResult]) -> Option<String> {
    let mut missing: Vec<(String, String, u32)> = Vec::new();
    let mut missed: Vec<(String, String, u32)> = Vec::new();
    let mut compliance_missing: Vec<(String, String, u32)> = Vec::new();
    for column in columns(results) {
        let header = column.markdown_header();
        let points = &column.result.series[column.series].points;
        for point in points {
            let period = period_label(column.result.bucket, point.start);
            if column.metric == Metric::DurationCompliance {
                if point.missing > 0 {
                    push_period_note(
                        &mut compliance_missing,
                        &header,
                        period.clone(),
                        point.missing,
                    );
                }
            } else if partial_total(column.metric, point) == Some(true) {
                push_period_note(&mut missing, &header, period.clone(), point.missing);
            }
            if point.missed > 0 {
                push_period_note(&mut missed, &header, period, point.missed);
            }
        }
    }
    let mut notes = Vec::new();
    if !missing.is_empty() {
        notes.push(format!(
            "≥ marks totals where some sessions had no data ({}).",
            period_details(&missing)
        ));
    }
    if !missed.is_empty() {
        let details: Vec<String> = missed
            .iter()
            .map(|(column, period, count)| {
                format!(
                    "{column}: {period}: {count} planned {} missed",
                    sessions_wording(*count)
                )
            })
            .collect();
        notes.push(format!("Planned sessions missed: {}.", details.join(", ")));
    }
    if !compliance_missing.is_empty() {
        notes.push(format!(
            "Completed sessions lacking duration: {}.",
            period_details(&compliance_missing)
        ));
    }
    (!notes.is_empty()).then(|| notes.join("\n"))
}

/// Number for CSV and Markdown data tables. Whole numbers stay exact, so ids
/// and counts never gain a ".0"; other values keep up to seven decimals with
/// trailing zeros removed, so GPS coordinates survive the export.
fn format_data_number(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        return format!("{value:.0}");
    }
    let text = format!("{value:.7}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "0" || trimmed == "-0" {
        // Smaller than the export precision: keep the full value, not zero.
        return format!("{value}");
    }
    trimmed.to_string()
}

fn data_column_label(column: &crate::dataset::Column) -> String {
    match &column.unit {
        Some(unit) if !unit.is_empty() => format!("{} ({unit})", column.label),
        _ => column.label.clone(),
    }
}

fn data_cell_markdown(cell: &crate::dataset::Cell) -> String {
    use crate::dataset::Cell;
    match cell {
        Cell::Null => "—".to_string(),
        Cell::Number(number) => format_data_number(*number),
        Cell::Text(text) => text.clone(),
    }
}

/// Data table as a markdown table (reports and dashboards).
fn data_table_markdown(table: &DataTable) -> String {
    if table.columns.is_empty() {
        return String::new();
    }
    let header: Vec<String> = table.columns.iter().map(data_column_label).collect();
    let mut lines = vec![
        format!("| {} |", header.join(" | ")),
        format!("| {} |", vec!["---"; header.len()].join(" | ")),
    ];
    for row in &table.rows {
        let cells: Vec<String> = (0..table.columns.len())
            .map(|index| {
                row.get(index)
                    .map(data_cell_markdown)
                    .unwrap_or_else(|| "—".to_string())
                    .replace('|', "\\|")
            })
            .collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

/// Data table as CSV (chart export).
fn data_table_csv(table: &DataTable) -> String {
    if table.columns.is_empty() {
        return String::new();
    }
    let header: Vec<String> = table
        .columns
        .iter()
        .map(|column| {
            let label = data_column_label(column);
            csv_cell(&label)
        })
        .collect();
    let mut lines = vec![header.join(",")];
    for row in &table.rows {
        let cells: Vec<String> = (0..table.columns.len())
            .map(|index| match row.get(index) {
                Some(crate::dataset::Cell::Number(number)) => {
                    let text = format_data_number(*number);
                    csv_cell(&text)
                }
                Some(crate::dataset::Cell::Text(text)) => csv_cell(text),
                _ => String::new(),
            })
            .collect();
        lines.push(cells.join(","));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn visual_markdown(visual: &ResolvedVisual) -> String {
    let mut out = format!("### {}", visual.title);
    if let Some(error) = &visual.error {
        out.push_str("\n\n_");
        out.push_str(error);
        out.push('_');
    } else if let Some(table) = &visual.table {
        if !table.columns.is_empty() {
            out.push_str("\n\n");
            out.push_str(&data_table_markdown(table));
        }
        for note in &table.notes {
            out.push_str("\n\n_");
            out.push_str(note);
            out.push('_');
        }
    } else if !visual.results.is_empty() {
        out.push_str("\n\n");
        out.push_str(&markdown_table(&visual.results));
    }
    out
}

fn artifact_markdown(artifact: &Artifact) -> String {
    let mut out = format!("# {}", artifact.title);
    if let ArtifactSpec::AthleteDashboard { athlete, .. } = &artifact.spec {
        out.push_str("\n\nAthlete: ");
        out.push_str(&athlete.display_name);
    }
    for visual in &artifact.resolved {
        out.push_str("\n\n");
        out.push_str(&visual_markdown(visual));
    }
    out
}

/// Report: markdown with each `{{visual:N}}` line replaced by the visual's title
/// and data table. Other specs: title plus every visual's table.
pub fn report_markdown(artifact: &Artifact) -> String {
    match &artifact.spec {
        ArtifactSpec::Report { markdown, .. } => {
            let mut lines = Vec::new();
            for line in markdown.split('\n') {
                let trimmed = line.trim();
                let placeholder = trimmed
                    .strip_prefix("{{visual:")
                    .and_then(|rest| rest.strip_suffix("}}"));
                match placeholder.map(str::parse::<usize>) {
                    Some(Ok(index)) => {
                        if let Some(visual) = artifact.resolved.get(index) {
                            lines.push(visual_markdown(visual));
                        } else {
                            lines.push(format!("_Missing visual {index}_"));
                        }
                    }
                    _ => lines.push(line.to_string()),
                }
            }
            lines.join("\n")
        }
        _ => artifact_markdown(artifact),
    }
}

fn csv_cell(cell: &str) -> String {
    if cell.chars().any(|ch| matches!(ch, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

fn csv_document(results: &[MetricResult]) -> String {
    let columns = columns(results);
    let mut header = vec!["start".to_string()];
    header.extend(columns.iter().map(Column::csv_header));
    let mut lines = vec![
        header
            .iter()
            .map(|cell| csv_cell(cell))
            .collect::<Vec<_>>()
            .join(","),
    ];
    for row in 0..row_count(&columns) {
        let Some(start) = row_start(&columns, row) else {
            continue;
        };
        let mut cells = vec![start.format("%Y-%m-%d").to_string()];
        for column in &columns {
            let value = match column.point(row) {
                Some(point) => match point.value {
                    Some(value) => {
                        let text = format!("{value:.1}");
                        if partial_total(column.result.metric, point) == Some(true) {
                            format!("≥ {text}")
                        } else {
                            text
                        }
                    }
                    None => String::new(),
                },
                None => String::new(),
            };
            cells.push(value);
        }
        lines.push(
            cells
                .iter()
                .map(|cell| csv_cell(cell))
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Some(note) = partial_note(results) {
        lines.push(csv_cell(&note));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

pub fn safe_filename(title: &str) -> String {
    let mut name = String::new();
    for ch in title.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            name.push(ch);
        } else if ch == ' ' {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches('-');
    let truncated: String = trimmed.chars().take(60).collect();
    let stem = truncated.trim_matches('-');
    if stem.is_empty() {
        "artifact".to_string()
    } else {
        stem.to_string()
    }
}

/// Returns (file name, content): Chart -> CSV; Dashboard and Report -> Markdown.
pub fn export_text(artifact: &Artifact) -> (String, String) {
    let stem = safe_filename(&artifact.title);
    match &artifact.spec {
        ArtifactSpec::Chart { .. } => {
            if let Some(table) = artifact
                .resolved
                .first()
                .and_then(|visual| visual.table.as_ref())
                .filter(|table| !table.columns.is_empty())
            {
                return (format!("{stem}.csv"), data_table_csv(table));
            }
            let results: Vec<MetricResult> = artifact
                .resolved
                .iter()
                .flat_map(|visual| visual.results.iter().cloned())
                .collect();
            (format!("{stem}.csv"), csv_document(&results))
        }
        ArtifactSpec::Dashboard { .. } | ArtifactSpec::AthleteDashboard { .. } => {
            (format!("{stem}.md"), artifact_markdown(artifact))
        }
        ArtifactSpec::Report { .. } => (format!("{stem}.md"), report_markdown(artifact)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::{
        AthleteSessions, Bucket, DateRange, GroupBy, Metric, MetricPoint, MetricSeries,
    };
    use chrono::{DateTime, Utc};

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn result(
        metric: Metric,
        unit: MetricUnit,
        key: &str,
        values: &[(NaiveDate, Option<f64>)],
    ) -> MetricResult {
        let points = values
            .iter()
            .map(|(start, value)| MetricPoint {
                start: *start,
                value: *value,
                sessions: value.is_some() as u32,
                missing: 0,
                missed: 0,
            })
            .collect();
        MetricResult {
            metric,
            unit,
            bucket: Bucket::Day,
            start: values[0].0,
            end: values[values.len() - 1].0,
            today: None,
            series: vec![MetricSeries {
                key: key.to_string(),
                label: key.to_string(),
                points,
            }],
            notes: Vec::new(),
        }
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn artifact(title: &str, spec: ArtifactSpec, resolved: Vec<ResolvedVisual>) -> Artifact {
        Artifact {
            id: "a1".to_string(),
            project_id: None,
            conversation_id: None,
            title: title.to_string(),
            version: 1,
            spec,
            resolved,
            resolved_at: now(),
            created_at: now(),
            updated_at: now(),
        }
    }

    fn query(metric: Metric, athlete_ids: Vec<u64>) -> MetricQuery {
        MetricQuery {
            athlete_ids,
            metric,
            range: DateRange::LastDays { days: 7 },
            bucket: Bucket::Day,
            group_by: GroupBy::None,
            disciplines: Vec::new(),
        }
    }

    fn visual(view: VisualKind, queries: Vec<MetricQuery>) -> Visual {
        Visual {
            title: "Chart".to_string(),
            view,
            queries,
            data: None,
            encoding: None,
        }
    }

    #[test]
    fn formats_values_by_unit() {
        assert_eq!(format_value(5400.0, MetricUnit::Seconds), "1:30");
        assert_eq!(format_value(3660.0, MetricUnit::Seconds), "1:01");
        assert_eq!(format_value(500.0, MetricUnit::Meters), "500.0 m");
        assert_eq!(format_value(1500.0, MetricUnit::Meters), "1.5 km");
        assert_eq!(format_value(42.0, MetricUnit::Tss), "42.0");
        assert_eq!(format_value(3.0, MetricUnit::Sessions), "3.0");
        assert_eq!(format_value(75.5, MetricUnit::Percent), "75.5%");
    }

    #[test]
    fn resolve_visual_enforces_view_query_counts() {
        let athletes = vec![AthleteSessions {
            athlete_id: 1,
            display_name: "A".to_string(),
            sessions: Vec::new(),
        }];
        let today = day(2026, 1, 7);
        let valid = query(Metric::CompletedTss, vec![1]);

        let empty_line = resolve_visual(&visual(VisualKind::Line, Vec::new()), &athletes, today);
        assert!(empty_line.error.is_some());
        assert!(empty_line.results.is_empty());

        let bad_scatter = resolve_visual(
            &visual(VisualKind::Scatter, vec![valid.clone()]),
            &athletes,
            today,
        );
        assert!(bad_scatter.error.as_deref().unwrap().contains("scatter"));
        assert!(bad_scatter.results.is_empty());

        let bad_stat = resolve_visual(
            &visual(VisualKind::Stat, vec![valid.clone(), valid.clone()]),
            &athletes,
            today,
        );
        assert!(bad_stat.error.is_some());

        let bad_table = resolve_visual(
            &visual(VisualKind::Table, vec![valid.clone(); 7]),
            &athletes,
            today,
        );
        assert!(bad_table.error.is_some());

        let ok_table = resolve_visual(&visual(VisualKind::Table, vec![valid; 6]), &athletes, today);
        assert!(ok_table.error.is_none());
        assert_eq!(ok_table.results.len(), 6);
    }

    #[test]
    fn resolve_visual_keeps_earlier_results_when_a_query_fails() {
        let athletes = vec![AthleteSessions {
            athlete_id: 1,
            display_name: "A".to_string(),
            sessions: Vec::new(),
        }];
        let today = day(2026, 1, 7);
        let v = visual(
            VisualKind::Table,
            vec![
                query(Metric::CompletedTss, vec![1]),
                query(Metric::CompletedTss, vec![99]),
            ],
        );
        let resolved = resolve_visual(&v, &athletes, today);
        assert_eq!(resolved.title, "Chart");
        assert_eq!(resolved.results.len(), 1);
        assert!(resolved.error.as_deref().unwrap().contains("99"));
    }

    #[test]
    fn report_replaces_placeholders_and_reports_missing_visuals() {
        let data = result(
            Metric::CompletedTss,
            MetricUnit::Tss,
            "all",
            &[(day(2026, 1, 1), Some(42.0)), (day(2026, 1, 2), None)],
        );
        let resolved = vec![ResolvedVisual {
            title: "Weekly TSS".to_string(),
            view: VisualKind::Bar,
            results: vec![data],
            table: None,
            encoding: None,
            error: None,
        }];
        let spec = ArtifactSpec::Report {
            markdown: "# Report\n\n{{visual:0}}\n\n{{visual:9}}\nplain".to_string(),
            visuals: Vec::new(),
        };
        let markdown = report_markdown(&artifact("Report", spec, resolved));
        assert!(markdown.contains("# Report"));
        assert!(markdown.contains("### Weekly TSS"));
        assert!(markdown.contains("| Start | Completed TSS · all |"));
        assert!(markdown.contains("| 2026-01-01 | 42.0 |"));
        assert!(markdown.contains("| 2026-01-02 | — |"));
        assert!(markdown.contains("_Missing visual 9_"));
        assert!(markdown.contains("plain"));
    }

    #[test]
    fn export_chart_uses_csv_and_dashboard_uses_markdown() {
        let data = result(
            Metric::CompletedDuration,
            MetricUnit::Seconds,
            "all",
            &[(day(2026, 1, 1), Some(5400.0)), (day(2026, 1, 2), None)],
        );
        let resolved = vec![ResolvedVisual {
            title: "Duration".to_string(),
            view: VisualKind::Line,
            results: vec![data],
            table: None,
            encoding: None,
            error: None,
        }];
        let chart = artifact(
            "My Chart! 2026",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Line, Vec::new())),
            },
            resolved.clone(),
        );
        let (name, content) = export_text(&chart);
        assert_eq!(name, "My-Chart-2026.csv");
        assert_eq!(
            content,
            "start,Completed duration (s) · all\n2026-01-01,5400.0\n2026-01-02,\n"
        );

        let dashboard = artifact(
            "Board",
            ArtifactSpec::Dashboard {
                visuals: Vec::new(),
            },
            resolved,
        );
        let (name, content) = export_text(&dashboard);
        assert_eq!(name, "Board.md");
        assert!(content.starts_with("# Board"));
        assert!(content.contains("### Duration"));
        assert!(content.contains("| Start | Completed duration · all |"));
        assert!(content.contains("| 2026-01-01 | 1:30 |"));
    }

    #[test]
    fn multi_query_csv_names_metrics_and_quotes_when_needed() {
        let first = result(
            Metric::CompletedTss,
            MetricUnit::Tss,
            "all",
            &[(day(2026, 1, 1), Some(1.5))],
        );
        let second = result(
            Metric::PlannedTss,
            MetricUnit::Tss,
            "a,b",
            &[(day(2026, 1, 1), None)],
        );
        let csv = csv_document(&[first, second]);
        assert_eq!(
            csv,
            "start,Completed TSS · all,\"Planned TSS · a,b\"\n2026-01-01,1.5,\n"
        );
        assert_eq!(csv_cell("a\"b"), "\"a\"\"b\"");
    }

    type SeriesFixture<'a> = Vec<(&'a str, &'a str, Vec<(NaiveDate, Option<f64>)>)>;

    fn series_result(metric: Metric, unit: MetricUnit, series: SeriesFixture<'_>) -> MetricResult {
        let series: Vec<MetricSeries> = series
            .into_iter()
            .map(|(key, label, values)| MetricSeries {
                key: key.to_string(),
                label: label.to_string(),
                points: values
                    .into_iter()
                    .map(|(start, value)| MetricPoint {
                        start,
                        value,
                        sessions: value.is_some() as u32,
                        missing: 0,
                        missed: 0,
                    })
                    .collect(),
            })
            .collect();
        let start = series
            .first()
            .and_then(|series| series.points.first())
            .map(|point| point.start)
            .unwrap();
        let end = series
            .first()
            .and_then(|series| series.points.last())
            .map(|point| point.start)
            .unwrap();
        MetricResult {
            metric,
            unit,
            bucket: Bucket::Day,
            start,
            end,
            today: None,
            series,
            notes: Vec::new(),
        }
    }

    #[test]
    fn chart_csv_exports_two_metrics_and_two_athletes_as_four_labeled_columns() {
        let date = day(2026, 1, 1);
        let fitness = series_result(
            Metric::Fitness,
            MetricUnit::Tss,
            vec![
                ("1", "Ana Prado", vec![(date, Some(63.64))]),
                ("2", "Luis Ortega", vec![(date, Some(61.26))]),
            ],
        );
        let fatigue = series_result(
            Metric::Fatigue,
            MetricUnit::Tss,
            vec![
                ("1", "Ana Prado", vec![(date, Some(40.04))]),
                ("2", "Luis Ortega", vec![(date, Some(35.26))]),
            ],
        );
        let resolved = vec![ResolvedVisual {
            title: "Fitness and fatigue".to_string(),
            view: VisualKind::Line,
            results: vec![fitness, fatigue],
            table: None,
            encoding: None,
            error: None,
        }];
        let chart = artifact(
            "Training load",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Line, Vec::new())),
            },
            resolved,
        );
        let (_, csv) = export_text(&chart);
        let mut lines = csv.lines();
        assert_eq!(
            lines.next(),
            Some(
                "start,Fitness · Ana Prado,Fitness · Luis Ortega,Fatigue · Ana Prado,Fatigue · Luis Ortega"
            )
        );
        assert_eq!(lines.next(), Some("2026-01-01,63.6,61.3,40.0,35.3"));
    }

    #[test]
    fn planned_and_completed_chart_exports_every_result() {
        let date = day(2026, 1, 1);
        let planned = result(
            Metric::PlannedTss,
            MetricUnit::Tss,
            "Ana Prado",
            &[(date, Some(50.04))],
        );
        let completed = result(
            Metric::CompletedTss,
            MetricUnit::Tss,
            "Ana Prado",
            &[(date, Some(42.05))],
        );
        let resolved = vec![ResolvedVisual {
            title: "Planned vs completed".to_string(),
            view: VisualKind::Bar,
            results: vec![planned, completed],
            table: None,
            encoding: None,
            error: None,
        }];
        let chart = artifact(
            "Planned and completed",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Bar, Vec::new())),
            },
            resolved,
        );
        let (_, csv) = export_text(&chart);
        let mut lines = csv.lines();
        assert_eq!(
            lines.next(),
            Some("start,Planned TSS · Ana Prado,Completed TSS · Ana Prado")
        );
        assert_eq!(lines.next(), Some("2026-01-01,50.0,42.0"));
    }

    #[test]
    fn markdown_headers_name_metric_and_series_without_query_prefixes() {
        let date = day(2026, 1, 1);
        let fitness = series_result(
            Metric::Fitness,
            MetricUnit::Tss,
            vec![
                ("1", "Ana Prado", vec![(date, Some(63.64))]),
                ("2", "Luis Ortega", vec![(date, Some(61.26))]),
            ],
        );
        let fatigue = series_result(
            Metric::Fatigue,
            MetricUnit::Tss,
            vec![
                ("1", "Ana Prado", vec![(date, Some(40.04))]),
                ("2", "Luis Ortega", vec![(date, Some(35.26))]),
            ],
        );
        let markdown = markdown_table(&[fitness, fatigue]);
        assert!(markdown.contains(
            "| Start | Fitness · Ana Prado | Fitness · Luis Ortega | Fatigue · Ana Prado | Fatigue · Luis Ortega |"
        ));
        assert!(markdown.contains("| 2026-01-01 | 63.6 | 61.3 | 40.0 | 35.3 |"));
        assert!(!markdown.contains("q1_"));
        assert!(!markdown.contains("q2_"));
    }

    #[test]
    fn csv_headers_include_units_where_defined() {
        let date = day(2026, 1, 1);
        let duration = result(
            Metric::CompletedDuration,
            MetricUnit::Seconds,
            "Ana Prado",
            &[(date, Some(5400.0))],
        );
        let distance = result(
            Metric::CompletedDistance,
            MetricUnit::Meters,
            "Ana Prado",
            &[(date, Some(1500.0))],
        );
        let compliance = result(
            Metric::DurationCompliance,
            MetricUnit::Percent,
            "Ana Prado",
            &[(date, Some(75.5))],
        );
        let tss = result(
            Metric::CompletedTss,
            MetricUnit::Tss,
            "Ana Prado",
            &[(date, Some(42.0))],
        );
        let csv = csv_document(&[duration, distance, compliance, tss]);
        assert_eq!(
            csv.lines().next(),
            Some(
                "start,Completed duration (s) · Ana Prado,Completed distance (m) · Ana Prado,Duration compliance (%) · Ana Prado,Completed TSS · Ana Prado"
            )
        );
        assert_eq!(
            csv.lines().nth(1),
            Some("2026-01-01,5400.0,1500.0,75.5,42.0")
        );
    }

    #[test]
    fn data_table_exports_keep_ids_exact_and_coordinates_precise() {
        use crate::dataset::{Cell, Column, ColumnKind, DataTable};
        let number = |name: &str, label: &str, unit: Option<&str>| Column {
            name: name.to_string(),
            label: label.to_string(),
            kind: ColumnKind::Number,
            unit: unit.map(str::to_owned),
        };
        let table = DataTable::new(
            vec![
                number("workout_id", "Workout ID", None),
                number("lat", "Latitude", None),
                number("power_w", "Power", Some("W")),
                number("t_s", "Time", Some("s")),
                number("ratio", "Ratio", None),
                number("tiny", "Tiny", None),
            ],
            vec![vec![
                Cell::Number(4000000001.0),
                Cell::Number(40.1234567),
                Cell::Number(200.0),
                Cell::Number(0.0),
                Cell::Number(117.63),
                Cell::Number(1e-9),
            ]],
        );
        let csv = data_table_csv(&table);
        let mut lines = csv.lines();
        assert_eq!(
            lines.next(),
            Some("Workout ID,Latitude,Power (W),Time (s),Ratio,Tiny")
        );
        assert_eq!(
            lines.next(),
            Some("4000000001,40.1234567,200,0,117.63,0.000000001")
        );
        let markdown = data_table_markdown(&table);
        assert!(
            markdown.contains("| 4000000001 | 40.1234567 | 200 | 0 | 117.63 | 0.000000001 |"),
            "{markdown}"
        );
    }

    #[test]
    fn data_table_exports_write_non_finite_numbers_as_empty() {
        use crate::dataset::{Cell, Column, ColumnKind, DataTable};
        let table = DataTable::new(
            vec![
                Column {
                    name: "value".to_string(),
                    label: "Value".to_string(),
                    kind: ColumnKind::Number,
                    unit: None,
                },
                Column {
                    name: "note".to_string(),
                    label: "Note".to_string(),
                    kind: ColumnKind::Text,
                    unit: None,
                },
            ],
            vec![
                vec![Cell::Number(f64::NAN), Cell::Text("a,b".to_string())],
                vec![Cell::Null, Cell::Number(-0.0)],
            ],
        );
        assert_eq!(data_table_csv(&table), "Value,Note\n,\"a,b\"\n,0\n");
        assert!(data_table_markdown(&table).contains("|  | a,b |"));
    }

    #[test]
    fn safe_filename_rules_and_fallback() {
        assert_eq!(safe_filename("!!!"), "artifact");
        assert_eq!(safe_filename("  --Hello, World--  "), "Hello-World");
        let long = "x".repeat(80);
        assert_eq!(safe_filename(&long).chars().count(), 60);
    }

    fn roster() -> Vec<Athlete> {
        vec![
            Athlete {
                id: 1,
                display_name: "Ana Prado".to_string(),
            },
            Athlete {
                id: 2,
                display_name: "Luis Ortega".to_string(),
            },
            Athlete {
                id: 3,
                display_name: "Mara Silva".to_string(),
            },
        ]
    }

    fn selected(athlete_id: u64, display_name: &str) -> ProjectAthlete {
        ProjectAthlete {
            athlete_id,
            display_name: display_name.to_string(),
        }
    }

    fn data_visual(steps: Vec<Step>, workout_ids: Vec<u64>) -> Visual {
        use crate::dataset::DataSource;
        Visual {
            title: "Power trace".to_string(),
            view: VisualKind::Line,
            queries: Vec::new(),
            data: Some(DataQuery {
                source: DataSource::Workouts,
                athlete_ids: vec![1],
                range: DateRange::LastDays { days: 14 },
                workout_ids,
                disciplines: Vec::new(),
                max_workouts: None,
                steps,
            }),
            encoding: Some(Encoding {
                x: "day".to_string(),
                y: vec!["tss".to_string()],
                series: None,
                x_scale: crate::dataset::Scale::Linear,
                y_scale: crate::dataset::Scale::Linear,
                reverse_y: false,
                reference_lines: Vec::new(),
            }),
        }
    }

    #[test]
    fn dashboard_json_without_athlete_loads_and_round_trips_unchanged() {
        use serde_json::json;
        let raw = json!({"kind": "dashboard", "visuals": []});
        let spec: ArtifactSpec = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(
            spec,
            ArtifactSpec::Dashboard {
                visuals: Vec::new()
            }
        );
        assert_eq!(serde_json::to_value(&spec).unwrap(), raw);
    }

    #[test]
    fn athlete_dashboard_round_trips_through_json() {
        use serde_json::json;
        let spec = athlete_dashboard(
            vec![visual(
                VisualKind::Line,
                vec![query(Metric::CompletedTss, vec![1])],
            )],
            selected(2, "Luis Ortega"),
            &roster(),
        )
        .unwrap();
        let json = serde_json::to_value(&spec).unwrap();
        assert_eq!(json["kind"], json!("athlete_dashboard"));
        assert_eq!(
            json["athlete"],
            json!({"athlete_id": 2, "display_name": "Luis Ortega"})
        );
        let back: ArtifactSpec = serde_json::from_value(json).unwrap();
        assert_eq!(back, spec);
    }

    #[test]
    fn binding_collapses_multi_athlete_queries_to_the_selected_athlete() {
        let mut multi = visual(
            VisualKind::Bar,
            vec![
                query(Metric::CompletedTss, vec![1, 2]),
                query(Metric::Fitness, vec![1]),
            ],
        );
        multi.title = "Ana Prado · TSS".to_string();
        let spec = athlete_dashboard(vec![multi], selected(2, "Luis Ortega"), &roster()).unwrap();
        let ArtifactSpec::AthleteDashboard { visuals, .. } = &spec else {
            panic!("expected athlete dashboard");
        };
        assert_eq!(visuals[0].title, "{{athlete}} · TSS");
        assert_eq!(visuals[0].queries[0].athlete_ids, vec![1, 2]);
        assert_eq!(visuals[0].queries[1].athlete_ids, vec![1]);

        let bound = bound_visuals(&spec);
        assert_eq!(bound[0].title, "Luis Ortega · TSS");
        assert_eq!(bound[0].queries.len(), 2);
        assert!(bound[0].queries.iter().all(|q| q.athlete_ids == vec![2]));
    }

    #[test]
    fn binding_dedupes_queries_that_differed_only_by_athlete() {
        let twin = visual(
            VisualKind::Line,
            vec![
                query(Metric::CompletedTss, vec![1]),
                query(Metric::CompletedTss, vec![2]),
            ],
        );
        let spec = athlete_dashboard(vec![twin], selected(3, "Mara Silva"), &roster()).unwrap();
        let bound = bound_visuals(&spec);
        assert_eq!(bound[0].queries.len(), 1);
        assert_eq!(bound[0].queries[0].athlete_ids, vec![3]);
    }

    #[test]
    fn athlete_template_replaces_first_name_as_a_whole_word_only() {
        let mut named = visual(VisualKind::Stat, vec![query(Metric::CompletedTss, vec![1])]);
        named.title = "Ana's weekly TSS".to_string();
        let mut anaerobic = visual(VisualKind::Stat, vec![query(Metric::CompletedTss, vec![1])]);
        anaerobic.title = "Anaerobic capacity".to_string();
        let spec = athlete_dashboard(
            vec![named, anaerobic],
            selected(2, "Luis Ortega"),
            &roster(),
        )
        .unwrap();
        let ArtifactSpec::AthleteDashboard { visuals, .. } = &spec else {
            panic!("expected athlete dashboard");
        };
        assert_eq!(visuals[0].title, "{{athlete}}'s weekly TSS");
        assert_eq!(visuals[1].title, "Anaerobic capacity");
        let bound = bound_visuals(&spec);
        assert_eq!(bound[0].title, "Luis Ortega's weekly TSS");
        assert_eq!(bound[1].title, "Anaerobic capacity");
    }

    #[test]
    fn athlete_dashboard_refuses_visuals_tied_to_athletes_or_workouts() {
        let compare = visual(
            VisualKind::Scatter,
            vec![
                query(Metric::CompletedTss, vec![1]),
                query(Metric::CompletedTss, vec![2]),
            ],
        );
        let error =
            athlete_dashboard(vec![compare], selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(
            error.to_string().contains("compares two athletes"),
            "{error}"
        );

        let mut two_names = visual(
            VisualKind::Line,
            vec![query(Metric::CompletedTss, vec![1, 2])],
        );
        two_names.title = "Ana Prado vs Luis Ortega".to_string();
        let error =
            athlete_dashboard(vec![two_names], selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(error.to_string().contains("several athletes"), "{error}");

        let pinned_workout = data_visual(Vec::new(), vec![42]);
        let error = athlete_dashboard(vec![pinned_workout], selected(1, "Ana Prado"), &roster())
            .unwrap_err();
        assert!(error.to_string().contains("specific workouts"), "{error}");

        let pinned_filter = data_visual(
            vec![Step::Filter {
                column: "athlete_id".to_string(),
                op: FilterOp::Eq,
                value: serde_json::json!(1),
            }],
            Vec::new(),
        );
        let error = athlete_dashboard(vec![pinned_filter], selected(1, "Ana Prado"), &roster())
            .unwrap_err();
        assert!(error.to_string().contains("specific workouts"), "{error}");

        let dfrc = data_visual(
            vec![Step::FrcBalance {
                power: "power_w".to_string(),
                time: "t_s".to_string(),
                cp_w: 280.0,
                frc_kj: 20.0,
                output: "dfrc_kj".to_string(),
            }],
            Vec::new(),
        );
        let error = athlete_dashboard(vec![dfrc], selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(error.to_string().contains("CP and FRC"), "{error}");
    }

    #[test]
    fn athlete_dashboard_keeps_discipline_filters_and_drops_fixed_reference_lines() {
        use crate::dataset::{Axis, ReferenceLine};
        let mut trace = data_visual(
            vec![Step::Filter {
                column: "discipline".to_string(),
                op: FilterOp::Eq,
                value: serde_json::json!("bike"),
            }],
            Vec::new(),
        );
        trace.encoding.as_mut().unwrap().reference_lines = vec![ReferenceLine {
            axis: Axis::Y,
            value: 250.0,
            label: "FTP".to_string(),
        }];
        let spec = athlete_dashboard(vec![trace], selected(2, "Luis Ortega"), &roster()).unwrap();
        let bound = bound_visuals(&spec);
        assert!(
            bound[0]
                .encoding
                .as_ref()
                .unwrap()
                .reference_lines
                .is_empty()
        );
        let steps = &bound[0].data.as_ref().unwrap().steps;
        assert!(matches!(&steps[0], Step::Filter { column, .. } if column == "discipline"));
        assert_eq!(bound[0].data.as_ref().unwrap().athlete_ids, vec![2]);
    }

    #[test]
    fn athlete_dashboard_requires_one_to_six_visuals() {
        let empty = athlete_dashboard(Vec::new(), selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(empty.to_string().contains("1 to 6"), "{empty}");
        let many = vec![
            visual(VisualKind::Line, vec![query(Metric::CompletedTss, vec![1])],);
            MAX_DASHBOARD_VISUALS + 1
        ];
        let error = athlete_dashboard(many, selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(error.to_string().contains("1 to 6"), "{error}");
    }

    #[test]
    fn athlete_dashboard_export_names_the_athlete_and_rendered_titles() {
        let resolved = vec![ResolvedVisual {
            title: "Luis Ortega · Weekly TSS".to_string(),
            view: VisualKind::Bar,
            results: vec![result(
                Metric::CompletedTss,
                MetricUnit::Tss,
                "athlete",
                &[(day(2026, 1, 1), Some(42.0))],
            )],
            table: None,
            encoding: None,
            error: None,
        }];
        let spec = athlete_dashboard(
            vec![{
                let mut v = visual(VisualKind::Bar, vec![query(Metric::CompletedTss, vec![1])]);
                v.title = "Ana Prado · Weekly TSS".to_string();
                v
            }],
            selected(2, "Luis Ortega"),
            &roster(),
        )
        .unwrap();
        let dashboard = artifact("Load", spec, resolved);
        let (name, markdown) = export_text(&dashboard);
        assert_eq!(name, "Load.md");
        assert!(markdown.contains("Athlete: Luis Ortega"), "{markdown}");
        assert!(
            markdown.contains("### Luis Ortega · Weekly TSS"),
            "{markdown}"
        );
        assert!(!markdown.contains("{{athlete}}"), "{markdown}");
        assert!(!markdown.contains("Ana Prado"), "{markdown}");
    }

    #[test]
    fn compose_blocker_names_the_first_blocked_visual_and_refusals_are_input_errors() {
        let plain = visual(VisualKind::Line, vec![query(Metric::CompletedTss, vec![1])]);
        assert_eq!(
            compose_blocker(&ArtifactSpec::Chart {
                visual: Box::new(plain.clone())
            }),
            None
        );

        let pinned = ArtifactSpec::Chart {
            visual: Box::new(data_visual(Vec::new(), vec![42])),
        };
        assert_eq!(
            compose_blocker(&pinned).as_deref(),
            Some("it is tied to specific workouts or athletes")
        );

        let dfrc = ArtifactSpec::Chart {
            visual: Box::new(data_visual(
                vec![Step::FrcBalance {
                    power: "power_w".to_string(),
                    time: "t_s".to_string(),
                    cp_w: 280.0,
                    frc_kj: 20.0,
                    output: "dfrc_kj".to_string(),
                }],
                Vec::new(),
            )),
        };
        assert_eq!(
            compose_blocker(&dfrc).as_deref(),
            Some("its dFRC uses one athlete's CP and FRC")
        );

        let compare = ArtifactSpec::Chart {
            visual: Box::new(visual(
                VisualKind::Scatter,
                vec![
                    query(Metric::CompletedTss, vec![1]),
                    query(Metric::CompletedTss, vec![2]),
                ],
            )),
        };
        assert_eq!(
            compose_blocker(&compare).as_deref(),
            Some("it compares two athletes")
        );

        let dashboard = ArtifactSpec::Dashboard {
            visuals: vec![
                plain,
                data_visual(
                    vec![Step::FrcBalance {
                        power: "power_w".to_string(),
                        time: "t_s".to_string(),
                        cp_w: 280.0,
                        frc_kj: 20.0,
                        output: "dfrc_kj".to_string(),
                    }],
                    Vec::new(),
                ),
            ],
        };
        assert_eq!(
            compose_blocker(&dashboard).as_deref(),
            Some("its dFRC uses one athlete's CP and FRC")
        );

        let error = athlete_dashboard(
            vec![data_visual(Vec::new(), vec![42])],
            selected(1, "Ana Prado"),
            &roster(),
        )
        .unwrap_err();
        assert!(matches!(error, CoreError::Input(_)), "{error:?}");
        let error = athlete_dashboard(Vec::new(), selected(1, "Ana Prado"), &roster()).unwrap_err();
        assert!(matches!(error, CoreError::Input(_)), "{error:?}");
    }

    #[test]
    fn partial_totals_export_with_at_least_mark_and_period_note() {
        let weekly = MetricResult {
            metric: Metric::CompletedTss,
            unit: MetricUnit::Tss,
            bucket: Bucket::Week,
            start: day(2026, 12, 14),
            end: day(2026, 12, 27),
            today: None,
            series: vec![MetricSeries {
                key: "1".to_string(),
                label: "Ana Prado".to_string(),
                points: vec![
                    MetricPoint {
                        start: day(2026, 12, 14),
                        value: Some(142.0),
                        sessions: 3,
                        missing: 2,
                        missed: 0,
                    },
                    MetricPoint {
                        start: day(2026, 12, 21),
                        value: Some(100.0),
                        sessions: 4,
                        missing: 0,
                        missed: 0,
                    },
                ],
            }],
            notes: Vec::new(),
        };
        let resolved = vec![ResolvedVisual {
            title: "Weekly TSS".to_string(),
            view: VisualKind::Bar,
            results: vec![weekly],
            table: None,
            encoding: None,
            error: None,
        }];

        let chart = artifact(
            "Weekly TSS",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Bar, Vec::new())),
            },
            resolved.clone(),
        );
        let (_, csv) = export_text(&chart);
        let note = "≥ marks totals where some sessions had no data (Completed TSS · Ana Prado: Dec 14 week: 2 sessions).";
        assert!(csv.contains("2026-12-14,≥ 142.0\n"), "{csv}");
        assert!(csv.contains("2026-12-21,100.0\n"), "{csv}");
        assert!(csv.contains(note), "{csv}");

        let dashboard = artifact(
            "Load",
            ArtifactSpec::Dashboard {
                visuals: Vec::new(),
            },
            resolved,
        );
        let (_, markdown) = export_text(&dashboard);
        assert!(markdown.contains("| 2026-12-14 | ≥ 142.0 |"), "{markdown}");
        assert!(markdown.contains("| 2026-12-21 | 100.0 |"), "{markdown}");
        assert!(markdown.contains(note), "{markdown}");

        let stat_result = MetricResult {
            metric: Metric::CompletedTss,
            unit: MetricUnit::Tss,
            bucket: Bucket::Day,
            start: day(2026, 12, 14),
            end: day(2026, 12, 14),
            today: None,
            series: vec![MetricSeries {
                key: "1".to_string(),
                label: "Ana Prado".to_string(),
                points: vec![MetricPoint {
                    start: day(2026, 12, 14),
                    value: Some(42.0),
                    sessions: 1,
                    missing: 1,
                    missed: 0,
                }],
            }],
            notes: Vec::new(),
        };
        let stat = artifact(
            "Today",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Stat, Vec::new())),
            },
            vec![ResolvedVisual {
                title: "Today".to_string(),
                view: VisualKind::Stat,
                results: vec![stat_result],
                table: None,
                encoding: None,
                error: None,
            }],
        );
        let (_, stat_markdown) = export_text(&artifact(
            "Today",
            ArtifactSpec::Dashboard {
                visuals: Vec::new(),
            },
            stat.resolved.clone(),
        ));
        assert!(stat_markdown.contains("≥ 42.0"), "{stat_markdown}");
        assert!(
            stat_markdown.contains(
                "≥ marks totals where some sessions had no data (Completed TSS · Ana Prado: Dec 14: 1 session)."
            ),
            "{stat_markdown}"
        );
        let (_, stat_csv) = export_text(&stat);
        assert!(stat_csv.contains("≥ 42.0"), "{stat_csv}");
        assert!(
            stat_csv.contains("(Completed TSS · Ana Prado: Dec 14: 1 session)"),
            "{stat_csv}"
        );
    }
    #[test]
    fn missed_sessions_and_compliance_export_without_at_least_mark() {
        let weekly = MetricResult {
            metric: Metric::CompletedTss,
            unit: MetricUnit::Tss,
            bucket: Bucket::Week,
            start: day(2026, 12, 14),
            end: day(2026, 12, 20),
            today: None,
            series: vec![MetricSeries {
                key: "bike".to_string(),
                label: "Bike".to_string(),
                points: vec![MetricPoint {
                    start: day(2026, 12, 14),
                    value: Some(80.0),
                    sessions: 2,
                    missing: 0,
                    missed: 1,
                }],
            }],
            notes: Vec::new(),
        };
        let compliance = MetricResult {
            metric: Metric::DurationCompliance,
            unit: MetricUnit::Percent,
            bucket: Bucket::Week,
            start: day(2026, 12, 14),
            end: day(2026, 12, 20),
            today: None,
            series: vec![MetricSeries {
                key: "bike".to_string(),
                label: "Bike".to_string(),
                points: vec![MetricPoint {
                    start: day(2026, 12, 14),
                    value: Some(62.5),
                    sessions: 3,
                    missing: 1,
                    missed: 0,
                }],
            }],
            notes: Vec::new(),
        };
        let resolved = vec![ResolvedVisual {
            title: "Weekly".to_string(),
            view: VisualKind::Bar,
            results: vec![weekly, compliance],
            table: None,
            encoding: None,
            error: None,
        }];
        let chart = artifact(
            "Weekly",
            ArtifactSpec::Chart {
                visual: Box::new(visual(VisualKind::Bar, Vec::new())),
            },
            resolved.clone(),
        );
        let (_, csv) = export_text(&chart);
        assert!(csv.contains("2026-12-14,80.0,62.5\n"), "{csv}");
        assert!(
            csv.contains(
                "Planned sessions missed: Completed TSS · Bike: Dec 14 week: 1 planned session missed."
            ),
            "{csv}"
        );
        assert!(
            csv.contains(
                "Completed sessions lacking duration: Duration compliance · Bike: Dec 14 week: 1 session."
            ),
            "{csv}"
        );
        assert!(!csv.contains("≥ 62.5"), "{csv}");
        assert!(!csv.contains("≥ 80.0"), "{csv}");

        let dashboard = artifact(
            "Weekly",
            ArtifactSpec::Dashboard {
                visuals: Vec::new(),
            },
            resolved,
        );
        let (_, markdown) = export_text(&dashboard);
        assert!(
            markdown.contains("| 2026-12-14 | 80.0 | 62.5% |"),
            "{markdown}"
        );
        assert!(markdown.contains("1 planned session missed"), "{markdown}");
        assert!(markdown.contains("Completed TSS · Bike"), "{markdown}");
        assert!(
            markdown.contains("Duration compliance · Bike"),
            "{markdown}"
        );
        assert!(!markdown.contains("≥"), "{markdown}");
    }
}
