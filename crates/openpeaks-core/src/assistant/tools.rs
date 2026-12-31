//! Tool registry for the coaching assistant.

use std::collections::HashMap;
use std::future::Future;

use chrono::{NaiveDate, Utc};
use futures_util::StreamExt;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    DataResolveCache, Emit, SIGN_IN_EXPIRED_TOOL_ERROR, UnavailableAthlete, display_name_for,
    fetch_calendar_range, is_sign_in_expired, local_today, project_for, query_data_with_tp,
    resolve_athlete_dashboard, resolve_visuals_with_tp, roster_athlete, unavailable_athlete,
};
use crate::analytics::{
    AthleteSessions, DateRange, Metric, MetricQuery, resolve_query, resolve_range,
};
use crate::artifact::{
    Artifact, ArtifactSpec, MAX_DASHBOARD_VISUALS, ResolvedVisual, Visual, athlete_dashboard,
    bound_visuals, visuals as spec_visuals,
};
use crate::dataset::{DataQuery, MAX_WORKOUTS, build_workouts};
use crate::error::CoreError;
use crate::model::chat::ToolSpec;
use crate::model::{ModelProvider, WorkoutModel, prompt_with_athlete_data};
use crate::schedule::Schedule;
use crate::store::{Conversation, Store, TaskInput, WorkoutProposal};
use crate::trainingpeaks::{Athlete, AthleteContext, CalendarSession, TrainingPeaksClient};
use crate::workout::{
    Block, IntensityMetric, LengthUnit, Step, TargetRange, TargetlessDefaultTarget, WorkoutDraft,
    targetless_default_targets,
};

const MAX_TOOL_RESULT_CHARS: usize = 30_000;
const MAX_WORKOUT_DETAIL_CHARS: usize = 20_000;
const QUERY_CONCURRENCY: usize = 6;
const CANCELLED_TOOL: &str = "Cancelled by the coach.";

/// Mutable caches shared by all tool calls in one run.
#[derive(Default)]
pub(crate) struct ToolState {
    athletes: HashMap<u64, CachedAthlete>,
    roster: Option<Vec<Athlete>>,
    data: DataResolveCache,
}

struct CachedAthlete {
    context: AthleteContext,
    window: Option<CachedWindow>,
}

#[derive(Clone)]
struct CachedWindow {
    start: NaiveDate,
    end: NaiveDate,
    sessions: Vec<CalendarSession>,
}

pub(crate) struct ToolContext<'a> {
    pub store: &'a Store,
    pub tp: &'a TrainingPeaksClient,
    pub workouts: &'a dyn WorkoutModel,
    pub conversation: &'a Conversation,
    pub provider: ModelProvider,
    pub model: &'a str,
    pub scheduled: bool,
    pub run_id: &'a str,
    pub emit: &'a Emit,
    pub cancel: &'a CancellationToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AthleteArgs {
    athlete_id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetWorkoutsArgs {
    athlete_id: u64,
    start: NaiveDate,
    end: NaiveDate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetWorkoutArgs {
    athlete_id: u64,
    workout_id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryMetricsArgs {
    query: MetricQuery,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryDataArgs {
    query: DataQuery,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DescribeDataArgs {
    #[serde(default)]
    athlete_ids: Vec<u64>,
    range: DateRange,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateChartArgs {
    title: String,
    visual: Visual,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDashboardArgs {
    title: String,
    #[serde(default)]
    visuals: Vec<Visual>,
    #[serde(default)]
    artifact_ids: Vec<String>,
    #[serde(default)]
    athlete_id: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateReportArgs {
    title: String,
    markdown: String,
    visuals: Vec<Visual>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateArtifactArgs {
    artifact_id: String,
    #[serde(default)]
    title: Option<String>,
    spec: ArtifactSpec,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateTaskArgs {
    title: String,
    prompt: String,
    schedule: Schedule,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    athlete_ids: Vec<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposeWorkoutArgs {
    athlete_id: u64,
    day: NaiveDate,
    #[serde(default)]
    start_time: Option<String>,
    prompt: String,
}

pub(crate) fn specs(scheduled: bool) -> Vec<ToolSpec> {
    let mut tools = vec![
        ToolSpec {
            name: "list_athletes".into(),
            description: "List the athletes on the signed-in TrainingPeaks roster, with a flag for project membership.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }),
        },
        ToolSpec {
            name: "get_athlete_zones".into(),
            description: "Read one athlete's TrainingPeaks time zone, FTP and configured zones.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["athlete_id"],
                "properties": {
                    "athlete_id": {"type": "integer", "minimum": 0}
                }
            }),
        },
        ToolSpec {
            name: "get_workouts".into(),
            description: "Read calendar sessions for one athlete over an inclusive YYYY-MM-DD date range (at most 120 days).".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["athlete_id", "start", "end"],
                "properties": {
                    "athlete_id": {"type": "integer", "minimum": 0},
                    "start": {"type": "string", "format": "date", "description": "YYYY-MM-DD"},
                    "end": {"type": "string", "format": "date", "description": "YYYY-MM-DD"}
                }
            }),
        },
        ToolSpec {
            name: "get_workout".into(),
            description: "Read the extended TrainingPeaks details of one workout.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["athlete_id", "workout_id"],
                "properties": {
                    "athlete_id": {"type": "integer", "minimum": 0},
                    "workout_id": {"type": "integer", "minimum": 0}
                }
            }),
        },
        ToolSpec {
            name: "query_metrics".into(),
            description: "Compute deterministic TrainingPeaks training metrics from a metric query. Use this for every numeric training-data claim.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": metric_query_schema()
                }
            }),
        },
        ToolSpec {
            name: "describe_data".into(),
            description: "List the workout-data sources (workouts, peaks, zones, laps, samples) with their exact column names, kinds and units, and count completed workouts per athlete for a date range. Call this before building any data chart so you use real column names.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["athlete_ids", "range"],
                "properties": {
                    "athlete_ids": {"type": "array", "items": {"type": "integer", "minimum": 0}},
                    "range": date_range_schema()
                }
            }),
        },
        ToolSpec {
            name: "query_data".into(),
            description: "Run a deterministic data query over workout records (workouts, peaks, zones, laps, samples) and return its table as JSON. Use this for numeric claims about workout-level data such as peak power or critical-power parameters.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": data_query_schema()
                }
            }),
        },
        ToolSpec {
            name: "create_chart".into(),
            description: "Create a chart artifact from one declarative visual: either queries (calendar metric queries) or data + encoding (any workout data). Specs hold queries, never numbers or markup. Columns created by steps that a chart encodes need a readable label and, when numeric, a unit.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["title", "visual"],
                "properties": {
                    "title": {"type": "string"},
                    "visual": visual_schema()
                }
            }),
        },
        ToolSpec {
            name: "create_dashboard".into(),
            description: "Create a dashboard artifact from 1 to 6 visuals. Give either inline `visuals` (for a plain dashboard) OR `artifact_ids` from list_artifacts to compose saved visuals; the two are mutually exclusive. Set `athlete_id` (required with artifact_ids) to make a selectable athlete dashboard: every visual follows that athlete, titles may hold `{{athlete}}`, and source athlete names in titles become `{{athlete}}`. Fixed reference lines are dropped and visuals pinned to workouts or athletes are refused.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["title"],
                "properties": {
                    "title": {"type": "string"},
                    "visuals": {"type": "array", "minItems": 1, "maxItems": 6, "items": visual_schema(), "description": "Inline visuals (1 to 6). Mutually exclusive with artifact_ids."},
                    "artifact_ids": {"type": "array", "minItems": 1, "maxItems": 6, "items": {"type": "string"}, "description": "Saved artifact ids from list_artifacts; their visuals compose this dashboard. Mutually exclusive with visuals; requires athlete_id."},
                    "athlete_id": {"type": ["integer", "null"], "minimum": 0, "description": "TrainingPeaks roster athlete the dashboard follows; required with artifact_ids."}
                }
            }),
        },
        ToolSpec {
            name: "create_report".into(),
            description: "Create a report artifact from markdown and 1 to 6 visuals; place visuals with lines containing {{visual:N}} (zero-based).".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["title", "markdown", "visuals"],
                "properties": {
                    "title": {"type": "string"},
                    "markdown": {"type": "string"},
                    "visuals": {"type": "array", "maxItems": 6, "items": visual_schema()}
                }
            }),
        },
        ToolSpec {
            name: "update_artifact".into(),
            description: "Update an existing artifact in this conversation or project with a new title and spec, resolving its visuals fresh.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["artifact_id", "spec"],
                "properties": {
                    "artifact_id": {"type": "string"},
                    "title": {"type": ["string", "null"]},
                    "spec": artifact_spec_schema()
                }
            }),
        },
        ToolSpec {
            name: "list_artifacts".into(),
            description: "List artifacts available to this conversation and its project (if it belongs to one) as compact summaries; use these ids with create_dashboard.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }),
        },
        ToolSpec {
            name: "list_tasks".into(),
            description: "List scheduled tasks as compact summaries.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }),
        },
    ];
    if !scheduled {
        tools.push(ToolSpec {
            name: "create_task".into(),
            description: "Create a recurring scheduled task. It runs while the app is open; the prompt must be self-contained.".into(),
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["title", "prompt", "schedule"],
                "properties": {
                    "title": {"type": "string"},
                    "prompt": {"type": "string"},
                    "schedule": schedule_schema(),
                    "project_id": {"type": ["string", "null"]},
                    "enabled": {"type": "boolean", "default": true},
                    "athlete_ids": {
                        "type": "array",
                        "items": {"type": "integer", "minimum": 0},
                        "description": "Athletes the task query includes; empty uses the project's athletes."
                    }
                }
            }),
        });
    }
    tools.push(ToolSpec {
        name: "propose_workout".into(),
        description: "Draft a structured workout for one athlete and day and create a pending approval card. Never uploads; the coach must click Approve upload.".into(),
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["athlete_id", "day", "prompt"],
            "properties": {
                "athlete_id": {"type": "integer", "minimum": 0},
                "day": {"type": "string", "format": "date", "description": "YYYY-MM-DD"},
                "start_time": {"type": ["string", "null"], "description": "HH:MM athlete-local"},
                "prompt": {"type": "string"}
            }
        }),
    });
    tools
}

fn metric_query_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["athlete_ids", "metric", "range", "bucket", "group_by"],
        "properties": {
            "athlete_ids": {
                "type": "array",
                "items": {"type": "integer", "minimum": 0}
            },
            "metric": {
                "type": "string",
                "enum": [
                    "planned_duration",
                    "completed_duration",
                    "planned_distance",
                    "completed_distance",
                    "planned_tss",
                    "completed_tss",
                    "planned_sessions",
                    "completed_sessions",
                    "duration_compliance",
                    "fitness",
                    "fatigue",
                    "form"
                ]
            },
            "range": date_range_schema(),
            "bucket": {"type": "string", "enum": ["day", "week", "month", "total"]},
            "group_by": {"type": "string", "enum": ["none", "discipline", "athlete"]},
            "disciplines": {
                "type": "array",
                "items": {
                    "type": "string",
                    "enum": ["swim", "bike", "run", "brick", "strength", "other", "day_off"]
                },
                "description": "Empty means every discipline."
            }
        }
    })
}

fn date_range_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "start", "end"],
                "properties": {
                    "type": {"const": "fixed"},
                    "start": {"type": "string", "format": "date"},
                    "end": {"type": "string", "format": "date"}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "days"],
                "properties": {
                    "type": {"const": "last_days"},
                    "days": {"type": "integer", "minimum": 1}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "days"],
                "properties": {
                    "type": {"const": "next_days"},
                    "days": {"type": "integer", "minimum": 1}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "weeks"],
                "properties": {
                    "type": {"const": "last_weeks"},
                    "weeks": {"type": "integer", "minimum": 1}
                }
            }
        ]
    })
}

fn disciplines_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "string",
            "enum": ["swim", "bike", "run", "brick", "strength", "other", "day_off"]
        }
    })
}

fn step_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "column", "op"],
                "properties": {
                    "type": {"const": "filter"},
                    "column": {"type": "string"},
                    "op": {"type": "string", "enum": ["eq", "ne", "gt", "gte", "lt", "lte", "in", "not_in", "is_null", "not_null"]},
                    "value": {}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "name", "expr"],
                "properties": {
                    "type": {"const": "derive"},
                    "name": {"type": "string"},
                    "expr": {"type": "string", "description": "Expression over columns, e.g. \"power_w / heart_rate_bpm\" or \"if(duration_s > 3600, 1, 0)\"; functions: abs, sqrt, ln, log10, exp, round, floor, ceil, min, max, clamp, if, coalesce, isnull"},
                    "label": {"type": ["string", "null"], "description": "Readable label for a chart or export; required and must differ from `name` when the column is encoded in a chart."},
                    "unit": {"type": ["string", "null"], "description": "Unit for a numeric column; required when the column is encoded in a chart."}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "description": "Group rows and aggregate columns. Aggregated columns used in a chart need a readable `label` (different from the output name) and a `unit` unless the function is count.",
                "required": ["type", "by", "values"],
                "properties": {
                    "type": {"const": "aggregate"},
                    "by": {"type": "array", "items": {"type": "string"}},
                    "values": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["func"],
                            "properties": {
                                "func": {"type": "string", "enum": ["count", "sum", "mean", "min", "max", "median", "p90", "p95", "p99", "first", "last"]},
                                "column": {"type": ["string", "null"]},
                                "output": {"type": ["string", "null"], "description": "Output column name; defaults to \"<column>_<func>\" or \"count\"."},
                                "label": {"type": ["string", "null"], "description": "Readable label for a chart or export (e.g. \"Power\"); required and must differ from the output name when the column is encoded in a chart."},
                                "unit": {"type": ["string", "null"], "description": "Unit of the aggregated values (e.g. \"W\"); defaults to the source column's unit, none for count."}
                            }
                        }
                    }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "description": "Differential W' balance (dFRC) from power and time samples. Must run before aggregate or limit; cp_w and frc_kj come from a critical_power fit or the coach.",
                "required": ["type", "power", "time", "cp_w", "frc_kj", "output"],
                "properties": {
                    "type": {"const": "frc_balance"},
                    "power": {"type": "string"},
                    "time": {"type": "string"},
                    "cp_w": {"type": "number", "exclusiveMinimum": 0},
                    "frc_kj": {"type": "number", "exclusiveMinimum": 0},
                    "output": {"type": "string"}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "column", "window", "func", "output"],
                "properties": {
                    "type": {"const": "rolling"},
                    "column": {"type": "string"},
                    "window": {"type": "integer", "minimum": 1},
                    "func": {"type": "string", "enum": ["mean", "sum", "min", "max", "median"]},
                    "output": {"type": "string"},
                    "label": {"type": ["string", "null"], "description": "Readable label for a chart or export; required and must differ from `output` when the column is encoded in a chart."},
                    "unit": {"type": ["string", "null"], "description": "Unit of the rolled values; defaults to the source column's unit."}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "column", "bin_size"],
                "properties": {
                    "type": {"const": "histogram"},
                    "column": {"type": "string"},
                    "bin_size": {"type": "number", "exclusiveMinimum": 0},
                    "label": {"type": ["string", "null"]}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "kind", "x", "y", "output"],
                "properties": {
                    "type": {"const": "fit"},
                    "kind": {"type": "string", "enum": ["linear", "critical_power"]},
                    "x": {"type": "string"},
                    "y": {"type": "string"},
                    "output": {"type": "string", "description": "New column holding the fitted value at each row's x"},
                    "label": {"type": ["string", "null"], "description": "Readable label for a chart or export; required and must differ from `output` when the column is encoded in a chart."},
                    "unit": {"type": ["string", "null"], "description": "Unit of the fitted values; defaults to the y column's unit (set it when the source column has no unit, e.g. peaks value by channel)."},
                    "x_min": {"type": ["number", "null"]},
                    "x_max": {"type": ["number", "null"]}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "column"],
                "properties": {
                    "type": {"const": "sort"},
                    "column": {"type": "string"},
                    "descending": {"type": "boolean", "default": false}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "rows"],
                "properties": {
                    "type": {"const": "limit"},
                    "rows": {"type": "integer", "minimum": 1}
                }
            }
        ]
    })
}

fn data_query_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["source", "athlete_ids", "range"],
        "properties": {
            "source": {
                "type": "string",
                "enum": ["workouts", "peaks", "zones", "laps", "samples"],
                "description": "workouts: completed calendar rows; peaks: best value per workout, channel and interval (channel power/heart_rate/speed/cadence, interval_s, value); zones: time in zones (channel, zone, minimum, maximum, seconds); laps: lap statistics; samples: recorded trace (t_s, power_w, heart_rate_bpm, cadence_rpm, speed_mps, elevation_m, distance_m, lat, lon)"
            },
            "athlete_ids": {"type": "array", "items": {"type": "integer", "minimum": 0}},
            "range": date_range_schema(),
            "workout_ids": {"type": "array", "items": {"type": "integer", "minimum": 0}, "description": "Restrict to these workouts (needed for per-workout traces)."},
            "disciplines": disciplines_schema(),
            "max_workouts": {"type": "integer", "minimum": 1, "maximum": MAX_WORKOUTS, "description": "Maximum completed workouts covered (default 200); larger scopes are an error, never a silent cut."},
            "steps": {"type": "array", "items": step_schema(), "description": "Pipeline steps. Columns created by derive, aggregate, rolling or fit steps that are encoded in a chart need a readable label (different from the column name) and, when numeric, a unit; aggregate count outputs need no unit but still need a label."}
        }
    })
}

fn encoding_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["x", "y"],
        "properties": {
            "x": {"type": "string", "description": "Column for the x axis (number, date or category)."},
            "y": {"type": "array", "minItems": 1, "items": {"type": "string"}, "description": "Numeric columns to plot. Columns with different units share one plot, each unit on its own axis."},
            "series": {"type": ["string", "null"], "description": "Column whose distinct values split into separate series (e.g. athlete, channel, discipline)."},
            "x_scale": {"type": "string", "enum": ["linear", "log"], "default": "linear"},
            "y_scale": {"type": "string", "enum": ["linear", "log"], "default": "linear"},
            "reverse_y": {"type": "boolean", "default": false},
            "reference_lines": {
                "type": "array",
                "description": "y lines use the axis of the first y column.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["axis", "value", "label"],
                    "properties": {
                        "axis": {"type": "string", "enum": ["x", "y"]},
                        "value": {"type": "number"},
                        "label": {"type": "string"}
                    }
                }
            }
        }
    })
}

fn visual_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["title", "view"],
        "properties": {
            "title": {"type": "string"},
            "view": {
                "type": "string",
                "enum": ["line", "bar", "stacked_bar", "area", "scatter", "stat", "table"]
            },
            "queries": {
                "type": "array",
                "items": metric_query_schema(),
                "description": "Calendar metric queries (original charts). Mutually exclusive with data."
            },
            "data": {
                "oneOf": [data_query_schema(), {"type": "null"}],
                "description": "Workout-data query. Mutually exclusive with queries; requires encoding."
            },
            "encoding": {
                "oneOf": [encoding_schema(), {"type": "null"}],
                "description": "How to draw a data visual. Encoded columns created by steps must carry a readable label (different from the column name) and, when numeric, a unit."
            }
        }
    })
}

fn artifact_spec_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["kind", "visual"],
                "properties": {
                    "kind": {"const": "chart"},
                    "visual": visual_schema()
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "description": "A plain dashboard. Athlete dashboards are created or kept with create_dashboard (artifact_ids + athlete_id).",
                "required": ["kind", "visuals"],
                "properties": {
                    "kind": {"const": "dashboard"},
                    "visuals": {"type": "array", "minItems": 1, "maxItems": 6, "items": visual_schema()}
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["kind", "markdown", "visuals"],
                "properties": {
                    "kind": {"const": "report"},
                    "markdown": {"type": "string"},
                    "visuals": {"type": "array", "maxItems": 6, "items": visual_schema()}
                }
            }
        ]
    })
}

fn schedule_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["recurrence", "time", "time_zone"],
        "properties": {
            "recurrence": {
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["type", "date"],
                        "properties": {
                            "type": {"const": "once"},
                            "date": {"type": "string", "format": "date"}
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["type"],
                        "properties": {"type": {"const": "daily"}}
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["type"],
                        "properties": {"type": {"const": "weekdays"}}
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["type", "days"],
                        "properties": {
                            "type": {"const": "weekly"},
                            "days": {
                                "type": "array",
                                "items": {
                                    "type": "string",
                                    "enum": ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                                }
                            }
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["type", "day"],
                        "properties": {
                            "type": {"const": "monthly"},
                            "day": {"type": "integer", "minimum": 1, "maximum": 31}
                        }
                    }
                ]
            },
            "time": {
                "type": "string",
                "pattern": "^([01][0-9]|2[0-3]):[0-5][0-9]$",
                "description": "HH:MM"
            },
            "time_zone": {
                "type": "string",
                "description": "IANA time zone, for example Europe/Madrid"
            }
        }
    })
}

pub(crate) fn event_summary(name: &str, input: &Value) -> String {
    match name {
        "list_athletes" => "Listing TrainingPeaks athletes".into(),
        "get_athlete_zones" => "Reading athlete zones".into(),
        "get_workouts" => "Reading the TrainingPeaks calendar".into(),
        "get_workout" => "Reading workout details".into(),
        "query_metrics" => {
            let metric = input
                .pointer("/query/metric")
                .and_then(Value::as_str)
                .unwrap_or("metrics");
            format!("Querying {}", metric_label(metric))
        }
        "describe_data" => "Checking available workout data".into(),
        "query_data" => "Computing workout data".into(),
        "create_chart" => "Creating a chart".into(),
        "create_dashboard" => "Creating a dashboard".into(),
        "create_report" => "Creating a report".into(),
        "update_artifact" => "Updating an artifact".into(),
        "list_artifacts" => "Listing artifacts".into(),
        "list_tasks" => "Listing scheduled tasks".into(),
        "create_task" => "Creating a scheduled task".into(),
        "propose_workout" => "Proposing a workout".into(),
        _ => format!("Running {name}"),
    }
}

fn metric_label(metric: &str) -> String {
    metric
        .split('_')
        .map(|part| match part {
            "tss" => "TSS",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn cap_result(content: String) -> String {
    if content.chars().count() <= MAX_TOOL_RESULT_CHARS {
        content
    } else {
        let mut truncated: String = content.chars().take(MAX_TOOL_RESULT_CHARS).collect();
        truncated.push_str("\n(truncated)");
        truncated
    }
}

fn decode<T: DeserializeOwned>(name: &str, value: Value) -> Result<T, String> {
    serde_json::from_value::<T>(value)
        .map_err(|error| format!("invalid arguments for {name}: {error}"))
}

fn to_json(value: Value) -> Result<String, String> {
    serde_json::to_string(&value).map_err(|error| format!("failed to encode result: {error}"))
}

async fn roster_cached(
    tp: &TrainingPeaksClient,
    state: &mut ToolState,
) -> Result<Vec<Athlete>, String> {
    if let Some(roster) = &state.roster {
        return Ok(roster.clone());
    }
    let roster = tp.roster().await.map_err(tool_tp_error)?;
    state.roster = Some(roster.clone());
    Ok(roster)
}

async fn athlete_context_cached(
    tp: &TrainingPeaksClient,
    state: &mut ToolState,
    athlete_id: u64,
) -> Result<AthleteContext, String> {
    if let Some(entry) = state.athletes.get(&athlete_id) {
        return Ok(entry.context.clone());
    }
    let context = tp
        .athlete_context(athlete_id)
        .await
        .map_err(tool_tp_error)?;
    state.athletes.insert(
        athlete_id,
        CachedAthlete {
            context: context.clone(),
            window: None,
        },
    );
    Ok(context)
}

async fn until_cancel<T>(
    ctx: &ToolContext<'_>,
    future: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(CANCELLED_TOOL.to_owned()),
        result = future => result,
    }
}

fn tool_tp_error(error: CoreError) -> String {
    if is_sign_in_expired(&error) {
        SIGN_IN_EXPIRED_TOOL_ERROR.to_owned()
    } else {
        error.to_string()
    }
}

async fn resolve_spec_visuals(
    ctx: &ToolContext<'_>,
    spec: &ArtifactSpec,
) -> Result<Vec<ResolvedVisual>, String> {
    let resolved = until_cancel(ctx, async {
        resolve_visuals_with_tp(ctx.tp, &bound_visuals(spec))
            .await
            .map_err(tool_tp_error)
    })
    .await?;
    Ok(resolved)
}

fn artifact_result(artifact: &Artifact, resolved: &[ResolvedVisual]) -> Result<String, String> {
    let errors: Vec<String> = resolved
        .iter()
        .filter_map(|visual| visual.error.clone())
        .collect();
    let summary: Vec<Value> = resolved
        .iter()
        .map(|visual| {
            if let Some(table) = &visual.table {
                let columns: Vec<Value> = table
                    .columns
                    .iter()
                    .map(|column| {
                        json!({"name": column.name, "label": column.label, "unit": column.unit})
                    })
                    .collect();
                json!({
                    "title": visual.title,
                    "rows": table.rows.len(),
                    "columns": columns,
                    "fitted": table.fitted,
                    "notes": table.notes,
                    "coverage": table.coverage,
                    "error": visual.error
                })
            } else {
                let notes: Vec<String> = visual
                    .results
                    .iter()
                    .flat_map(|result| result.notes.iter().cloned())
                    .collect();
                json!({
                    "title": visual.title,
                    "metrics": visual.results.len(),
                    "notes": notes,
                    "error": visual.error
                })
            }
        })
        .collect();
    let mut result = json!({
        "artifact_id": artifact.id,
        "title": artifact.title,
        "version": artifact.version,
        "errors": errors,
        "visuals": summary
    });
    if let ArtifactSpec::AthleteDashboard { athlete, .. } = &artifact.spec {
        result["kind"] = json!("athlete_dashboard");
        result["athlete_id"] = json!(athlete.athlete_id);
        result["athlete"] = json!(athlete.display_name);
    }
    to_json(result)
}

fn spec_kind(spec: &ArtifactSpec) -> &'static str {
    match spec {
        ArtifactSpec::Chart { .. } => "chart",
        ArtifactSpec::Dashboard { .. } => "dashboard",
        ArtifactSpec::AthleteDashboard { .. } => "athlete_dashboard",
        ArtifactSpec::Report { .. } => "report",
    }
}

fn check_report_placeholders(markdown: &str, visual_count: usize) -> Result<(), String> {
    let mut rest = markdown;
    while let Some(position) = rest.find("{{visual:") {
        let after = &rest[position + "{{visual:".len()..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let token = &after[..end];
        if let Ok(index) = token.parse::<usize>()
            && index >= visual_count
        {
            return Err(format!(
                "report markdown references {{{{visual:{index}}}}} but only {visual_count} visual(s) were provided; every {{{{visual:N}}}} must be < visuals.len()"
            ));
        }
        rest = &after[end + 2..];
    }
    Ok(())
}

/// Artifacts a conversation's tools may list and compose: those created in the
/// conversation plus its project's artifacts when it belongs to one, deduped
/// by id. An unprojected conversation never sees project artifacts.
fn scoped_artifacts(
    store: &Store,
    conversation: &Conversation,
) -> Result<Vec<Artifact>, CoreError> {
    let mut artifacts = store.list_conversation_artifacts(&conversation.id)?;
    if let Some(project_id) = conversation.project_id.as_deref() {
        for artifact in store.list_artifacts(Some(project_id))? {
            if !artifacts.iter().any(|existing| existing.id == artifact.id) {
                artifacts.push(artifact);
            }
        }
    }
    Ok(artifacts)
}

pub(crate) async fn execute(
    ctx: &ToolContext<'_>,
    state: &mut ToolState,
    call_id: &str,
    name: &str,
    args: Value,
) -> Result<String, String> {
    if ctx.cancel.is_cancelled() {
        return Err(CANCELLED_TOOL.to_owned());
    }
    match name {
        "list_athletes" => {
            let _: EmptyArgs = decode(name, args)?;
            let roster = until_cancel(ctx, roster_cached(ctx.tp, state)).await?;
            let project = project_for(ctx.store, ctx.conversation);
            let athletes: Vec<Value> = roster
                .into_iter()
                .map(|athlete| {
                    let in_project = project.as_ref().is_some_and(|project| {
                        project
                            .athletes
                            .iter()
                            .any(|member| member.athlete_id == athlete.id)
                    });
                    json!({
                        "id": athlete.id,
                        "display_name": athlete.display_name,
                        "in_project": in_project
                    })
                })
                .collect();
            to_json(Value::Array(athletes))
        }
        "get_athlete_zones" => {
            let args: AthleteArgs = decode(name, args)?;
            let context =
                until_cancel(ctx, athlete_context_cached(ctx.tp, state, args.athlete_id)).await?;
            to_json(json!({
                "athlete_id": context.athlete_id,
                "time_zone": context.time_zone,
                "ftp_watts": context.ftp_watts,
                "zones": context.zones
            }))
        }
        "get_workouts" => {
            let args: GetWorkoutsArgs = decode(name, args)?;
            if args.end < args.start {
                return Err("get_workouts start must be on or before end".into());
            }
            if (args.end - args.start).num_days() + 1 > 120 {
                return Err("get_workouts date range must be at most 120 days".into());
            }
            let context =
                until_cancel(ctx, athlete_context_cached(ctx.tp, state, args.athlete_id)).await?;
            let tp = ctx.tp;
            let sessions = until_cancel(ctx, async move {
                tp.calendar_sessions(args.athlete_id, args.start, args.end, &context.zones)
                    .await
                    .map_err(tool_tp_error)
            })
            .await?;
            to_json(serde_json::to_value(sessions).map_err(|error| error.to_string())?)
        }
        "get_workout" => {
            let args: GetWorkoutArgs = decode(name, args)?;
            let tp = ctx.tp;
            let details = until_cancel(ctx, async move {
                tp.workout_details(args.athlete_id, args.workout_id)
                    .await
                    .map_err(tool_tp_error)
            })
            .await?;
            let mut text = serde_json::to_string(&details).map_err(|error| error.to_string())?;
            if text.chars().count() > MAX_WORKOUT_DETAIL_CHARS {
                text = text.chars().take(MAX_WORKOUT_DETAIL_CHARS).collect();
                text.push_str("(truncated)");
            }
            Ok(text)
        }
        "query_metrics" => {
            let args: QueryMetricsArgs = decode(name, args)?;
            let query = args.query;
            if query.athlete_ids.is_empty() {
                return Err(
                    "invalid configuration: query.athlete_ids must contain at least one athlete"
                        .into(),
                );
            }
            let project = project_for(ctx.store, ctx.conversation);
            let mut roster = state.roster.clone();
            if roster.is_none() {
                let tp = ctx.tp;
                match until_cancel(ctx, async move { tp.roster().await.map_err(tool_tp_error) })
                    .await
                {
                    Ok(fetched) => {
                        state.roster = Some(fetched.clone());
                        roster = Some(fetched);
                    }
                    Err(error) if ctx.cancel.is_cancelled() => return Err(error),
                    Err(_) => {}
                }
            }
            let roster = roster.unwrap_or_default();
            let mut unique_ids: Vec<u64> = Vec::new();
            for athlete_id in &query.athlete_ids {
                if !unique_ids.contains(athlete_id) {
                    unique_ids.push(*athlete_id);
                }
            }
            let total = unique_ids.len();
            let name_for =
                |athlete_id: u64| display_name_for(athlete_id, &roster, project.as_ref());
            let mut contexts: HashMap<u64, AthleteContext> = HashMap::new();
            let mut unavailable: Vec<UnavailableAthlete> = Vec::new();
            let mut missing: Vec<u64> = Vec::new();
            for athlete_id in &unique_ids {
                if let Some(entry) = state.athletes.get(athlete_id) {
                    contexts.insert(*athlete_id, entry.context.clone());
                } else {
                    missing.push(*athlete_id);
                }
            }
            let mut settings_done = total - missing.len();
            for chunk in missing.chunks(QUERY_CONCURRENCY) {
                if ctx.cancel.is_cancelled() {
                    return Err(format!(
                        "Stopped after 0 of {total} athletes; no values were read."
                    ));
                }
                let futures = chunk.iter().map(|&athlete_id| {
                    let tp = ctx.tp;
                    async move { (athlete_id, tp.athlete_context(athlete_id).await) }
                });
                let results = {
                    let batch = futures_util::future::join_all(futures);
                    tokio::pin!(batch);
                    tokio::select! {
                        biased;
                        _ = ctx.cancel.cancelled() => {
                            return Err(format!(
                                "Stopped after 0 of {total} athletes; no values were read."
                            ));
                        }
                        results = &mut batch => results,
                    }
                };
                for (athlete_id, result) in results {
                    match result {
                        Ok(context) => {
                            match state.athletes.get_mut(&athlete_id) {
                                Some(entry) => entry.context = context.clone(),
                                None => {
                                    state.athletes.insert(
                                        athlete_id,
                                        CachedAthlete {
                                            context: context.clone(),
                                            window: None,
                                        },
                                    );
                                }
                            }
                            contexts.insert(athlete_id, context);
                        }
                        Err(error) => {
                            match unavailable_athlete(athlete_id, name_for(athlete_id), &error) {
                                Ok(entry) => unavailable.push(entry),
                                Err(expired) => return Err(tool_tp_error(expired)),
                            }
                        }
                    }
                }
                settings_done += chunk.len();
                (ctx.emit)(crate::events::AssistantEvent::ToolProgress {
                    conversation_id: ctx.conversation.id.clone(),
                    run_id: ctx.run_id.to_owned(),
                    call_id: call_id.to_owned(),
                    summary: format!("Reading athlete settings · {settings_done} of {total}"),
                });
            }
            let Some(first_context) = unique_ids
                .iter()
                .find_map(|athlete_id| contexts.get(athlete_id).cloned())
            else {
                let detail: Vec<String> = unavailable
                    .iter()
                    .map(|athlete| format!("{} ({})", athlete.display_name, athlete.reason))
                    .collect();
                return Err(format!(
                    "No athlete data available for this query: {}",
                    detail.join("; ")
                ));
            };
            let today = local_today(&first_context).map_err(|error| error.to_string())?;
            let (start, end) = resolve_range(query.range, today);
            let ewma_metric = matches!(
                query.metric,
                Metric::Fitness | Metric::Fatigue | Metric::Form
            );
            let fetch_start = if ewma_metric {
                start - chrono::Duration::days(180)
            } else {
                start
            };
            let fetch_end = std::cmp::max(end, today);
            let accessible_ids: Vec<u64> = unique_ids
                .iter()
                .copied()
                .filter(|athlete_id| contexts.contains_key(athlete_id))
                .collect();
            let cached_windows: Vec<Option<CachedWindow>> = accessible_ids
                .iter()
                .map(|athlete_id| {
                    state
                        .athletes
                        .get(athlete_id)
                        .and_then(|entry| entry.window.as_ref())
                        .filter(|window| window.start <= fetch_start && window.end >= fetch_end)
                        .cloned()
                })
                .collect();
            let mut athletes: Vec<AthleteSessions> = Vec::with_capacity(accessible_ids.len());
            let mut done = unavailable.len();
            let mut stopped = false;
            let mut fetch_futures = Vec::with_capacity(accessible_ids.len());
            for (index, &athlete_id) in accessible_ids.iter().enumerate() {
                let context = contexts
                    .get(&athlete_id)
                    .cloned()
                    .expect("accessible athlete has a context");
                let window = cached_windows.get(index).cloned().flatten();
                let tp = ctx.tp;
                fetch_futures.push(async move {
                    let result = if let Some(window) = window {
                        let sessions = window
                            .sessions
                            .iter()
                            .filter(|session| {
                                session.day >= fetch_start && session.day <= fetch_end
                            })
                            .cloned()
                            .collect();
                        Ok((sessions, None))
                    } else {
                        match fetch_calendar_range(
                            tp,
                            athlete_id,
                            &context.zones,
                            fetch_start,
                            fetch_end,
                        )
                        .await
                        {
                            Ok(sessions) => Ok((
                                sessions.clone(),
                                Some(CachedWindow {
                                    start: fetch_start,
                                    end: fetch_end,
                                    sessions,
                                }),
                            )),
                            Err(error) => Err(error),
                        }
                    };
                    (athlete_id, result)
                });
            }
            let mut stream =
                futures_util::stream::iter(fetch_futures).buffer_unordered(QUERY_CONCURRENCY);
            loop {
                if ctx.cancel.is_cancelled() {
                    stopped = true;
                    break;
                }
                let next = tokio::select! {
                    biased;
                    _ = ctx.cancel.cancelled() => {
                        stopped = true;
                        break;
                    }
                    next = stream.next() => next,
                };
                let Some((athlete_id, result)) = next else {
                    break;
                };
                match result {
                    Ok((sessions, window)) => {
                        if let Some(window) = window {
                            match state.athletes.get_mut(&athlete_id) {
                                Some(entry) => entry.window = Some(window),
                                None => {
                                    if let Some(context) = contexts.get(&athlete_id).cloned() {
                                        state.athletes.insert(
                                            athlete_id,
                                            CachedAthlete {
                                                context,
                                                window: Some(window),
                                            },
                                        );
                                    }
                                }
                            }
                        }
                        athletes.push(AthleteSessions {
                            athlete_id,
                            display_name: name_for(athlete_id),
                            sessions,
                        });
                    }
                    Err(error) => {
                        match unavailable_athlete(athlete_id, name_for(athlete_id), &error) {
                            Ok(entry) => unavailable.push(entry),
                            Err(expired) => return Err(tool_tp_error(expired)),
                        }
                    }
                }
                done += 1;
                if done.is_multiple_of(QUERY_CONCURRENCY) || done == total {
                    (ctx.emit)(crate::events::AssistantEvent::ToolProgress {
                        conversation_id: ctx.conversation.id.clone(),
                        run_id: ctx.run_id.to_owned(),
                        call_id: call_id.to_owned(),
                        summary: format!("{done} of {total} athletes"),
                    });
                }
                if done == total {
                    break;
                }
            }
            if athletes.is_empty() {
                if stopped {
                    return Err(format!(
                        "Stopped after 0 of {total} athletes; no values were read."
                    ));
                }
                let detail: Vec<String> = unavailable
                    .iter()
                    .map(|athlete| format!("{} ({})", athlete.display_name, athlete.reason))
                    .collect();
                return Err(format!(
                    "No athlete data available for this query: {}",
                    detail.join("; ")
                ));
            }
            let mut adjusted = query.clone();
            adjusted.athlete_ids.retain(|athlete_id| {
                athletes
                    .iter()
                    .any(|athlete| athlete.athlete_id == *athlete_id)
            });
            let mut result =
                resolve_query(&adjusted, &athletes, today).map_err(|error| error.to_string())?;
            for athlete in &unavailable {
                if query.athlete_ids.contains(&athlete.athlete_id) {
                    result.notes.push(athlete.kind.note(&athlete.display_name));
                }
            }
            if stopped {
                result.notes.push(format!(
                    "Stopped after {} of {total} athletes; values cover those athletes only.",
                    athletes.len()
                ));
            }
            let unavailable_json: Vec<Value> = unavailable
                .iter()
                .map(|athlete| {
                    json!({
                        "athlete_id": athlete.athlete_id,
                        "display_name": athlete.display_name,
                        "reason": athlete.reason
                    })
                })
                .collect();
            let mut value = serde_json::to_value(&result).map_err(|error| error.to_string())?;
            if let Value::Object(map) = &mut value {
                map.insert("unavailable".to_owned(), Value::Array(unavailable_json));
            }
            to_json(value)
        }
        "describe_data" => {
            let args: DescribeDataArgs = decode(name, args)?;
            let mut sources: Vec<Value> = Vec::new();
            for (name, description, table, needs_detail) in [
                (
                    "workouts",
                    "Completed calendar rows: one row per workout with TrainingPeaks summary values.",
                    build_workouts(&[]).map_err(|error| error.to_string())?,
                    false,
                ),
                (
                    "peaks",
                    "Best value per workout, channel and interval (mean-max peaks).",
                    crate::dataset::build_peaks(&[]).map_err(|error| error.to_string())?,
                    true,
                ),
                (
                    "zones",
                    "Time in zones per workout, channel and zone.",
                    crate::dataset::build_zones(&[]).map_err(|error| error.to_string())?,
                    true,
                ),
                (
                    "laps",
                    "Lap statistics per workout.",
                    crate::dataset::build_laps(&[]).map_err(|error| error.to_string())?,
                    true,
                ),
                (
                    "samples",
                    "Recorded samples per workout: time, distance and every recorded channel.",
                    crate::dataset::build_samples(&[]).map_err(|error| error.to_string())?,
                    true,
                ),
            ] {
                let columns: Vec<Value> = table
                    .columns
                    .iter()
                    .map(|column| {
                        json!({
                            "name": column.name,
                            "label": column.label,
                            "kind": match column.kind {
                                crate::dataset::ColumnKind::Number => "number",
                                crate::dataset::ColumnKind::Text => "text",
                                crate::dataset::ColumnKind::Date => "date",
                            },
                            "unit": column.unit
                        })
                    })
                    .collect();
                sources.push(json!({
                    "source": name,
                    "description": description,
                    "requires_workout_detail_data": needs_detail,
                    "columns": columns
                }));
            }
            let roster = until_cancel(ctx, roster_cached(ctx.tp, state)).await?;
            let mut athletes: Vec<Value> = Vec::new();
            for athlete_id in args.athlete_ids.iter().copied().take(20) {
                let context = match until_cancel(
                    ctx,
                    athlete_context_cached(ctx.tp, state, athlete_id),
                )
                .await
                {
                    Ok(context) => context,
                    Err(error) => {
                        athletes.push(json!({
                            "athlete_id": athlete_id,
                            "display_name": display_name_for(athlete_id, &roster, None),
                            "error": error
                        }));
                        continue;
                    }
                };
                let today = local_today(&context).map_err(|error| error.to_string())?;
                let (start, end) = resolve_range(args.range, today);
                let tp = ctx.tp;
                let sessions = until_cancel(ctx, async move {
                    fetch_calendar_range(tp, athlete_id, &context.zones, start, end)
                        .await
                        .map_err(tool_tp_error)
                })
                .await?;
                let completed = sessions
                    .iter()
                    .filter(|session| session.completed.is_some())
                    .count();
                athletes.push(json!({
                    "athlete_id": athlete_id,
                    "display_name": display_name_for(athlete_id, &roster, None),
                    "range_start": start,
                    "range_end": end,
                    "completed_workouts": completed
                }));
            }
            to_json(json!({
                "sources": sources,
                "athletes": athletes,
                "hints": [
                    "Critical power curve: source \"peaks\", steps [{filter channel eq \"power\"}, {fit kind \"critical_power\", x \"interval_s\", y \"value\", output \"fit_w\", label \"Fitted power\", unit \"W\"}]; view scatter; encoding x \"interval_s\", y [\"value\", \"fit_w\"], x_scale log, series \"athlete\" (or omit series for one athlete); reference_lines [{axis: \"y\", value: CP from fitted, label: \"CP\"}]. The tool result carries the fitted CP and W'. Do not put fitted numbers into the encoding.",
                    "Heart rate vs power: source \"samples\" (optionally one workout via workout_ids), x \"power_w\", y [\"heart_rate_bpm\"], view scatter.",
                    "Workout trace: source \"samples\", x \"t_s\", y [\"power_w\", \"heart_rate_bpm\"], view line; units may be mixed, each unit gets its own axis.",
                    "dFRC and power in one plot: first get CP and W' for the athlete with query_data (peaks, critical_power fit) unless the coach gives CP/FRC; then source \"samples\" with one workout_id, steps [{frc_balance power \"power_w\", time \"t_s\", cp_w, frc_kj, output \"dfrc_kj\"}, {derive name \"time_s\", expr \"floor(t_s / 5) * 5\", label \"Time\", unit \"s\"}, {aggregate by [\"time_s\"], values [{mean power_w output \"mean_power\", label \"Power\"}, {mean dfrc_kj output \"mean_dfrc\", label \"dFRC\"}]}]; view line; encoding x \"time_s\", y [\"mean_power\", \"mean_dfrc\"]. Results are capped at 5000 rows, so widen the 5 s bins for very long rides.",
                    "Time in zones: source \"zones\", steps [{aggregate by [\"channel\", \"zone\"], values [{func \"sum\", column \"seconds\", output \"seconds\", label \"Duration\"}]}]; view bar; encoding x \"zone\", y [\"seconds\"].",
                    "Every spec holds queries only; never write numeric values from a result into a visual, except frc_balance cp_w and frc_kj (from a critical_power fit or the coach); reference lines stay as they are."
                ]
            }))
        }
        "query_data" => {
            let args: QueryDataArgs = decode(name, args)?;
            if args.query.athlete_ids.is_empty() {
                return Err("query.athlete_ids must contain at least one athlete".into());
            }
            let tp = ctx.tp;
            let cache = &mut state.data;
            let query = args.query;
            let table = until_cancel(ctx, async move {
                query_data_with_tp(tp, cache, &query)
                    .await
                    .map_err(tool_tp_error)
            })
            .await?;
            let row_count = table.rows.len();
            let shown = row_count.min(300);
            let rows: Vec<&Vec<crate::dataset::Cell>> = table.rows.iter().take(shown).collect();
            to_json(json!({
                "columns": table.columns,
                "rows": rows,
                "row_count": row_count,
                "rows_shown": shown,
                "notes": table.notes,
                "coverage": table.coverage,
                "fitted": table.fitted
            }))
        }
        "create_chart" => {
            let args: CreateChartArgs = decode(name, args)?;
            let spec = ArtifactSpec::Chart {
                visual: Box::new(args.visual),
            };
            let resolved = resolve_spec_visuals(ctx, &spec).await?;
            let artifact = ctx
                .store
                .create_artifact(
                    ctx.conversation.project_id.as_deref(),
                    Some(&ctx.conversation.id),
                    &args.title,
                    &spec,
                    &resolved,
                    Utc::now(),
                )
                .map_err(|error| error.to_string())?;
            emit_artifact(ctx, &artifact);
            artifact_result(&artifact, &resolved)
        }
        "create_dashboard" => {
            let args: CreateDashboardArgs = decode(name, args)?;
            let has_visuals = !args.visuals.is_empty();
            let has_artifacts = !args.artifact_ids.is_empty();
            if has_visuals == has_artifacts {
                return Err("give either visuals or artifact_ids".into());
            }
            if has_visuals && !(1..=MAX_DASHBOARD_VISUALS).contains(&args.visuals.len()) {
                return Err("create_dashboard requires 1 to 6 visuals".into());
            }
            if has_artifacts && args.athlete_id.is_none() {
                return Err("athlete_id is required with artifact_ids".into());
            }
            let visuals = if has_visuals {
                args.visuals
            } else {
                let scoped =
                    scoped_artifacts(ctx.store, ctx.conversation).map_err(|e| e.to_string())?;
                let mut visuals = Vec::new();
                let mut seen_ids = Vec::new();
                for artifact_id in &args.artifact_ids {
                    if seen_ids.contains(artifact_id) {
                        continue;
                    }
                    seen_ids.push(artifact_id.clone());
                    let source = scoped
                        .iter()
                        .find(|artifact| &artifact.id == artifact_id)
                        .ok_or_else(|| {
                            "artifact does not belong to this conversation or project".to_string()
                        })?;
                    visuals.extend(spec_visuals(&source.spec).iter().cloned());
                }
                visuals
            };
            let spec = if let Some(athlete_id) = args.athlete_id {
                let roster = until_cancel(ctx, roster_cached(ctx.tp, state)).await?;
                let athlete =
                    roster_athlete(&roster, athlete_id).map_err(|error| error.to_string())?;
                athlete_dashboard(visuals, athlete, &roster).map_err(|error| error.to_string())?
            } else {
                ArtifactSpec::Dashboard { visuals }
            };
            let resolved = match &spec {
                ArtifactSpec::AthleteDashboard { .. } => {
                    until_cancel(ctx, async {
                        resolve_athlete_dashboard(ctx.tp, &spec)
                            .await
                            .map_err(tool_tp_error)
                    })
                    .await?
                }
                _ => resolve_spec_visuals(ctx, &spec).await?,
            };
            let artifact = ctx
                .store
                .create_artifact(
                    ctx.conversation.project_id.as_deref(),
                    Some(&ctx.conversation.id),
                    &args.title,
                    &spec,
                    &resolved,
                    Utc::now(),
                )
                .map_err(|error| error.to_string())?;
            emit_artifact(ctx, &artifact);
            artifact_result(&artifact, &resolved)
        }
        "create_report" => {
            let args: CreateReportArgs = decode(name, args)?;
            check_report_placeholders(&args.markdown, args.visuals.len())?;
            let spec = ArtifactSpec::Report {
                markdown: args.markdown,
                visuals: args.visuals,
            };
            let resolved = resolve_spec_visuals(ctx, &spec).await?;
            let artifact = ctx
                .store
                .create_artifact(
                    ctx.conversation.project_id.as_deref(),
                    Some(&ctx.conversation.id),
                    &args.title,
                    &spec,
                    &resolved,
                    Utc::now(),
                )
                .map_err(|error| error.to_string())?;
            emit_artifact(ctx, &artifact);
            let errors: Vec<String> = resolved
                .iter()
                .filter_map(|visual| visual.error.clone())
                .collect();
            to_json(json!({
                "artifact_id": artifact.id,
                "title": artifact.title,
                "version": artifact.version,
                "errors": errors,
                "hint": "every {{visual:N}} must be < visuals.len()"
            }))
        }
        "update_artifact" => {
            let args: UpdateArtifactArgs = decode(name, args)?;
            let existing = ctx
                .store
                .get_artifact(&args.artifact_id)
                .map_err(|error| error.to_string())?;
            let same_conversation =
                existing.conversation_id.as_deref() == Some(ctx.conversation.id.as_str());
            let same_project =
                existing.project_id.is_some() && existing.project_id == ctx.conversation.project_id;
            if !same_conversation && !same_project {
                return Err("artifact does not belong to this conversation or project".into());
            }
            if matches!(&args.spec, ArtifactSpec::AthleteDashboard { .. }) {
                return Err(
                    "use create_dashboard with artifact_ids and athlete_id to make an athlete dashboard"
                        .into(),
                );
            }
            let spec = match (args.spec, &existing.spec) {
                (
                    ArtifactSpec::Dashboard { visuals },
                    ArtifactSpec::AthleteDashboard { athlete, .. },
                ) => {
                    let roster = until_cancel(ctx, roster_cached(ctx.tp, state)).await?;
                    athlete_dashboard(visuals, athlete.clone(), &roster)
                        .map_err(|error| error.to_string())?
                }
                (spec, _) => spec,
            };
            let resolved = match &spec {
                ArtifactSpec::AthleteDashboard { .. } => {
                    until_cancel(ctx, async {
                        resolve_athlete_dashboard(ctx.tp, &spec)
                            .await
                            .map_err(tool_tp_error)
                    })
                    .await?
                }
                _ => resolve_spec_visuals(ctx, &spec).await?,
            };
            let title = args.title.unwrap_or_else(|| existing.title.clone());
            let artifact = ctx
                .store
                .update_artifact(&args.artifact_id, &title, &spec, &resolved, Utc::now())
                .map_err(|error| error.to_string())?;
            emit_artifact(ctx, &artifact);
            artifact_result(&artifact, &resolved)
        }
        "list_artifacts" => {
            let _: EmptyArgs = decode(name, args)?;
            let artifacts =
                scoped_artifacts(ctx.store, ctx.conversation).map_err(|e| e.to_string())?;
            let summaries: Vec<Value> = artifacts
                .into_iter()
                .map(|artifact| {
                    json!({
                        "id": artifact.id,
                        "title": artifact.title,
                        "kind": spec_kind(&artifact.spec),
                        "version": artifact.version,
                        "updated_at": artifact.updated_at
                    })
                })
                .collect();
            to_json(Value::Array(summaries))
        }
        "list_tasks" => {
            let _: EmptyArgs = decode(name, args)?;
            let tasks = ctx.store.list_tasks().map_err(|error| error.to_string())?;
            let summaries: Vec<Value> = tasks
                .into_iter()
                .map(|task| {
                    json!({
                        "id": task.id,
                        "title": task.input.title,
                        "project_id": task.input.project_id,
                        "enabled": task.input.enabled,
                        "next_run_at": task.next_run_at
                    })
                })
                .collect();
            to_json(Value::Array(summaries))
        }
        "create_task" => {
            if ctx.scheduled {
                return Err("create_task is not available during a scheduled run".into());
            }
            let args: CreateTaskArgs = decode(name, args)?;
            let input = TaskInput {
                project_id: args
                    .project_id
                    .or_else(|| ctx.conversation.project_id.clone()),
                title: args.title,
                prompt: args.prompt,
                provider: ctx.provider,
                model: ctx.model.to_owned(),
                schedule: args.schedule,
                enabled: args.enabled.unwrap_or(true),
                athlete_ids: args.athlete_ids,
            };
            let task = ctx
                .store
                .create_task(&input, Utc::now())
                .map_err(|error| error.to_string())?;
            to_json(json!({
                "task_id": task.id,
                "next_run_at": task.next_run_at
            }))
        }
        "propose_workout" => {
            let args: ProposeWorkoutArgs = decode(name, args)?;
            let context =
                until_cancel(ctx, athlete_context_cached(ctx.tp, state, args.athlete_id)).await?;
            let roster = until_cancel(ctx, roster_cached(ctx.tp, state)).await?;
            let Some(athlete) = roster
                .iter()
                .find(|athlete| athlete.id == args.athlete_id)
                .cloned()
            else {
                return Err(format!(
                    "athlete {} is not in the TrainingPeaks roster",
                    args.athlete_id
                ));
            };
            let enriched =
                prompt_with_athlete_data(&args.prompt, &context.zones, context.ftp_watts)
                    .map_err(|error| error.to_string())?;
            let workouts = ctx.workouts;
            let (provider, model) = (ctx.provider, ctx.model);
            let result = until_cancel(ctx, async move {
                workouts
                    .complete_workout(provider, model, &enriched)
                    .await
                    .map_err(|error| error.to_string())
            })
            .await?;
            let primary_intensity = result.draft.primary_intensity;
            let default_targets =
                targetless_default_targets(&result.draft, Some(&context.zones), context.ftp_watts);
            let default_target_map: HashMap<(usize, usize), Option<String>> = default_targets
                .iter()
                .map(|target| ((target.block, target.step), target.text.clone()))
                .collect();
            let steps = draft_steps_json(&result.draft, &default_target_map);
            let defaults_note = default_targets_note(&result.draft, &default_targets);
            let issues = result.draft.validate();
            if !issues.is_empty() {
                return to_json(json!({
                    "status": "invalid",
                    "issues": issues,
                    "primary_intensity": primary_intensity,
                    "steps": steps,
                    "default_targets_note": defaults_note
                }));
            }
            let proposal = WorkoutProposal {
                athlete_id: args.athlete_id,
                athlete_name: athlete.display_name,
                day: args.day,
                start_time: args.start_time,
                draft: result.draft,
            };
            let approval = ctx
                .store
                .create_approval(&ctx.conversation.id, call_id, &proposal, Utc::now())
                .map_err(|error| error.to_string())?;
            (ctx.emit)(crate::events::AssistantEvent::Approval {
                conversation_id: ctx.conversation.id.clone(),
                run_id: ctx.run_id.to_owned(),
                approval: approval.clone(),
            });
            to_json(json!({
                "status": "pending",
                "approval_id": approval.id,
                "primary_intensity": primary_intensity,
                "steps": steps,
                "default_targets_note": defaults_note
            }))
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn step_json(
    step: &Step,
    target_unit: Option<IntensityMetric>,
    repetitions: Option<u32>,
    default_target: Option<String>,
) -> Value {
    let range = |target: TargetRange| json!({"min": target.min, "max": target.max});
    json!({
        "name": step.name,
        "length_unit": match step.length_unit {
            LengthUnit::Second => "second",
            LengthUnit::Meter => "meter",
        },
        "length_value": step.length_value,
        "open_duration": step.open_duration,
        "target": step.target.map(range),
        "target_unit": target_unit,
        "default_target": default_target,
        "cadence": step.cadence.map(range),
        "is_default_recovery": step.is_default_recovery,
        "repetitions": repetitions,
    })
}

fn draft_steps_json(
    draft: &WorkoutDraft,
    default_targets: &HashMap<(usize, usize), Option<String>>,
) -> Vec<Value> {
    let mut steps = Vec::new();
    for (block_index, block) in draft.blocks.iter().enumerate() {
        match block {
            Block::Step(step) => {
                steps.push(step_json(
                    step,
                    draft.primary_intensity,
                    None,
                    default_targets.get(&(block_index, 0)).cloned().flatten(),
                ));
            }
            Block::Repeat {
                repetitions,
                steps: repeat_steps,
            } => {
                for (step_index, step) in repeat_steps.iter().enumerate() {
                    steps.push(step_json(
                        step,
                        draft.primary_intensity,
                        Some(*repetitions),
                        default_targets
                            .get(&(block_index, step_index))
                            .cloned()
                            .flatten(),
                    ));
                }
            }
        }
    }
    steps
}

fn default_targets_note(draft: &WorkoutDraft, targets: &[TargetlessDefaultTarget]) -> String {
    if targets.is_empty() {
        return "No warm-up, cool-down or rest steps rely on upload defaults.".to_owned();
    }
    let parts: Vec<String> = targets
        .iter()
        .map(|target| {
            let name = match draft.blocks.get(target.block) {
                Some(Block::Step(step)) => step.name.as_str(),
                Some(Block::Repeat { steps, .. }) => steps
                    .get(target.step)
                    .map(|step| step.name.as_str())
                    .unwrap_or("Step"),
                None => "Step",
            };
            match &target.text {
                Some(text) => format!("{name}: {text}"),
                None => format!("{name}: default unavailable"),
            }
        })
        .collect();
    format!(
        "Targetless warm-up, cool-down and rest steps upload with these defaults (tell the coach these values instead of saying they have no intensity): {}.",
        parts.join("; ")
    )
}

fn emit_artifact(ctx: &ToolContext<'_>, artifact: &Artifact) {
    (ctx.emit)(crate::events::AssistantEvent::Artifact {
        conversation_id: ctx.conversation.id.clone(),
        run_id: ctx.run_id.to_owned(),
        artifact: artifact.clone(),
    });
}
