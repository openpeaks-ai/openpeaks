use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use openpeaks_core::CoreError;
use openpeaks_core::artifact::{ArtifactSpec, ResolvedVisual, Visual, VisualKind};
use openpeaks_core::model::ModelProvider;
use openpeaks_core::model::chat::{ChatRole, ContentBlock};
use openpeaks_core::schedule::{Recurrence, Schedule};
use openpeaks_core::store::{
    ApprovalStatus, ProjectAthlete, ProjectInput, RunStatus, SearchKind, Store, TaskInput,
    UploadOutcome, WorkoutProposal,
};
use openpeaks_core::trainingpeaks::UploadReceipt;
use openpeaks_core::workout::{LengthMetric, Sport, WorkoutDraft};
use serde_json::json;

fn at(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .expect("valid timestamp")
        .with_timezone(&Utc)
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

fn schedule(recurrence: Recurrence, hour: u32, minute: u32) -> Schedule {
    Schedule {
        recurrence,
        time: NaiveTime::from_hms_opt(hour, minute, 0).expect("valid time"),
        time_zone: "UTC".parse().expect("UTC"),
    }
}

fn daily(hour: u32, minute: u32) -> Schedule {
    schedule(Recurrence::Daily, hour, minute)
}

fn once(date: NaiveDate, hour: u32, minute: u32) -> Schedule {
    schedule(Recurrence::Once { date }, hour, minute)
}

fn project_input(name: &str, instructions: &str) -> ProjectInput {
    ProjectInput {
        name: name.to_owned(),
        instructions: instructions.to_owned(),
        athletes: Vec::new(),
    }
}

fn athlete(id: u64, name: &str) -> ProjectAthlete {
    ProjectAthlete {
        athlete_id: id,
        display_name: name.to_owned(),
    }
}

fn task_input(schedule: Schedule, enabled: bool) -> TaskInput {
    TaskInput {
        project_id: None,
        title: "Morning check-in".to_owned(),
        prompt: "Summarize training".to_owned(),
        provider: ModelProvider::Anthropic,
        model: "claude-opus-5-5".into(),
        schedule,
        enabled,
        athlete_ids: Vec::new(),
    }
}

fn visual(title: &str) -> Visual {
    Visual {
        title: title.to_owned(),
        view: VisualKind::Stat,
        queries: Vec::new(),
        data: None,
        encoding: None,
    }
}

fn resolved(title: &str) -> ResolvedVisual {
    ResolvedVisual {
        title: title.to_owned(),
        view: VisualKind::Stat,
        results: Vec::new(),
        table: None,
        encoding: None,
        error: None,
    }
}

fn chart_spec(title: &str) -> ArtifactSpec {
    ArtifactSpec::Chart {
        visual: Box::new(visual(title)),
    }
}

fn report_spec(title: &str) -> ArtifactSpec {
    ArtifactSpec::Report {
        markdown: "report".to_owned(),
        visuals: vec![visual(title)],
    }
}

fn proposal() -> WorkoutProposal {
    WorkoutProposal {
        athlete_id: 42,
        athlete_name: "Ada".to_owned(),
        day: day(2026, 2, 3),
        start_time: Some("07:30".to_owned()),
        draft: WorkoutDraft {
            title: "Tempo".to_owned(),
            sport: Some(Sport::Bike),
            description: None,
            primary_length: LengthMetric::Duration,
            primary_intensity: None,
            blocks: Vec::new(),
        },
    }
}

fn receipt(workout_id: u64) -> UploadReceipt {
    UploadReceipt {
        workout_id,
        athlete_id: 42,
        day: day(2026, 2, 3),
        start_time: Some("07:30".to_owned()),
        title: "Tempo".to_owned(),
        expanded_step_count: 1,
    }
}

fn all_blocks() -> Vec<ContentBlock> {
    vec![
        ContentBlock::Text {
            text: "hello".to_owned(),
        },
        ContentBlock::ToolCall {
            id: "call_1".to_owned(),
            name: "search".to_owned(),
            input: json!({ "query": "marathon", "nested": [1, 2, 3] }),
        },
        ContentBlock::ToolResult {
            call_id: "call_1".to_owned(),
            content: "result text".to_owned(),
            is_error: false,
        },
        ContentBlock::Opaque {
            provider: ModelProvider::OpenAiCodex,
            model: "gpt-6.2-sol".into(),
            value: json!({ "encrypted": "abc", "items": [true, null] }),
        },
    ]
}

#[test]
fn open_reopen_and_migration_are_idempotent() {
    let root = std::env::temp_dir().join(format!(
        "openpeaks-store-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let data_dir = root.join("nested").join("data");
    let path = data_dir.join("coach.sqlite3");

    let created = {
        let store = Store::open(&path).expect("open creates database");
        store
            .create_project(&project_input("Alpha", "instructions"))
            .expect("create project")
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir_mode = std::fs::metadata(&data_dir)
            .expect("data dir metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_mode = std::fs::metadata(&path)
            .expect("db metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600);
    }

    {
        let store = Store::open(&path).expect("reopen existing database");
        let project = store.get_project(&created.id).expect("project survives");
        assert_eq!(project, created);
        store
            .create_project(&project_input("Beta", "more"))
            .expect("create after reopen");
    }

    // Opening an existing database must not re-run the migration or lose data.
    let store = Store::open(&path).expect("second reopen");
    let projects = store.list_projects().expect("list projects");
    assert_eq!(projects.len(), 2);
    drop(store);

    // Inspect the raw schema version with a separate connection.
    let raw = rusqlite::Connection::open(&path).expect("raw connection");
    let version: i64 = raw
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version");
    assert_eq!(version, 3);
    let table_count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'approvals'",
            [],
            |row| row.get(0),
        )
        .expect("schema query");
    assert_eq!(table_count, 1);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn project_and_athlete_crud_validation_and_ordering() {
    let store = Store::open_in_memory().expect("memory store");

    let empty = ProjectInput {
        name: "   ".to_owned(),
        instructions: String::new(),
        athletes: Vec::new(),
    };
    assert!(matches!(
        store.create_project(&empty),
        Err(CoreError::Config(_))
    ));

    let too_long = project_input(&"x".repeat(201), "");
    assert!(matches!(
        store.create_project(&too_long),
        Err(CoreError::Config(_))
    ));

    let input = ProjectInput {
        name: "  Endurance  ".to_owned(),
        instructions: "Keep it steady".to_owned(),
        athletes: vec![
            athlete(20, "Second id"),
            athlete(10, "First id"),
            athlete(20, "Duplicate ignored"),
        ],
    };
    let first = store.create_project(&input).expect("create first");
    assert_eq!(first.name, "Endurance");
    assert_eq!(
        first.athletes,
        vec![athlete(20, "Second id"), athlete(10, "First id")]
    );
    assert_eq!(store.get_project(&first.id).expect("get"), first);

    let second = store
        .create_project(&project_input("Recovery", "Easy days"))
        .expect("create second");
    let listed = store.list_projects().expect("list");
    assert_eq!(
        listed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str()]
    );

    let updated_input = ProjectInput {
        name: "Updated".to_owned(),
        instructions: "New instructions".to_owned(),
        athletes: vec![athlete(5, "Only")],
    };
    let updated = store
        .update_project(&first.id, &updated_input)
        .expect("update");
    assert_eq!(updated.name, "Updated");
    assert_eq!(updated.athletes, vec![athlete(5, "Only")]);
    assert!(updated.updated_at > first.updated_at);
    let listed = store.list_projects().expect("list after update");
    assert_eq!(listed[0].id, first.id);
    assert_eq!(listed[1].id, second.id);

    assert!(matches!(
        store.update_project("missing", &updated_input),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_project("missing"),
        Err(CoreError::NotFound(_))
    ));
    store.delete_project(&second.id).expect("delete");
    assert!(matches!(
        store.delete_project(&second.id),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(store.list_projects().expect("list").len(), 1);
}

#[test]
fn delete_project_cascades_owned_data_and_keeps_conversations_and_others() {
    let store = Store::open_in_memory().expect("memory store");
    let doomed = store
        .create_project(&project_input("Doomed", ""))
        .expect("project");
    let survivor = store
        .create_project(&project_input("Survivor", ""))
        .expect("project");

    let conversation = store
        .create_conversation(Some(&doomed.id), None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    store
        .append_message(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "remember me".to_owned(),
            }],
        )
        .expect("message");

    let artifact = store
        .create_artifact(
            Some(&doomed.id),
            Some(&conversation.id),
            "Chart",
            &chart_spec("v1"),
            &[resolved("v1")],
            at("2026-01-01T00:00:00Z"),
        )
        .expect("artifact");
    let task = store
        .create_task(
            &TaskInput {
                project_id: Some(doomed.id.clone()),
                ..task_input(daily(9, 0), true)
            },
            at("2026-01-01T00:00:00Z"),
        )
        .expect("task");
    store
        .start_task_run_now(&task.id, at("2026-01-01T01:00:00Z"))
        .expect("run");

    let survivor_project = store
        .create_project(&project_input("Other", ""))
        .expect("other");
    let survivor_artifact = store
        .create_artifact(
            Some(&survivor.id),
            None,
            "Keep",
            &chart_spec("v1"),
            &[resolved("v1")],
            at("2026-01-01T00:00:00Z"),
        )
        .expect("artifact");

    store.delete_project(&doomed.id).expect("delete project");

    assert!(matches!(
        store.get_project(&doomed.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_artifact(&artifact.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_artifact_version(&artifact.id, 1),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_task(&task.id),
        Err(CoreError::NotFound(_))
    ));

    let kept = store
        .get_conversation(&conversation.id)
        .expect("conversation survives");
    assert_eq!(kept.project_id, None);
    let messages = store
        .list_messages(&conversation.id)
        .expect("messages survive");
    assert_eq!(messages.len(), 1);

    assert_eq!(store.get_project(&survivor.id).expect("other"), survivor);
    assert_eq!(
        store.get_project(&survivor_project.id).expect("other2"),
        survivor_project
    );
    assert_eq!(
        store.get_artifact(&survivor_artifact.id).expect("artifact"),
        survivor_artifact
    );

    // A conversation created with a task id loses that link too.
    let task_chat = {
        let task = store
            .create_task(
                &TaskInput {
                    project_id: Some(survivor.id.clone()),
                    ..task_input(daily(8, 0), true)
                },
                at("2026-01-01T00:00:00Z"),
            )
            .expect("task");
        let chat = store
            .create_conversation(
                Some(&survivor.id),
                Some(&task.id),
                ModelProvider::Anthropic,
                "Task chat",
            )
            .expect("chat");
        (task, chat)
    };
    assert!(task_chat.1.task_id.is_some());
    store.delete_task(&task_chat.0.id).expect("delete task");
    let chat_after = store
        .get_conversation(&task_chat.1.id)
        .expect("chat survives task deletion");
    assert_eq!(chat_after.task_id, None);
}

#[test]
fn append_message_assigns_sequence_and_round_trips_all_block_kinds() {
    let store = Store::open_in_memory().expect("memory store");
    let conversation = store
        .create_conversation(None, None, ModelProvider::Anthropic, "New chat")
        .expect("conversation");

    let blocks = all_blocks();
    let first = store
        .append_message(&conversation.id, ChatRole::User, &blocks)
        .expect("first message");
    assert_eq!(first.seq, 1);
    assert_eq!(first.blocks, blocks);

    let second = store
        .append_message(
            &conversation.id,
            ChatRole::Assistant,
            &[ContentBlock::Text {
                text: "reply".to_owned(),
            }],
        )
        .expect("second message");
    assert_eq!(second.seq, 2);

    let listed = store.list_messages(&conversation.id).expect("list");
    assert_eq!(listed, vec![first.clone(), second.clone()]);
    assert_eq!(listed[0].role, ChatRole::User);
    assert_eq!(listed[1].role, ChatRole::Assistant);
    assert!(listed[0].created_at <= listed[1].created_at);

    let conversation_after = store
        .get_conversation(&conversation.id)
        .expect("conversation");
    assert!(conversation_after.updated_at >= second.created_at);
    assert!(matches!(
        store.list_messages("missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.append_message("missing", ChatRole::User, &[]),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn conversation_athletes_come_from_first_user_message() {
    let store = Store::open_in_memory().expect("memory store");
    let conversation = store
        .create_conversation(None, None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    assert!(conversation.athletes.is_empty());
    store
        .append_message(
            &conversation.id,
            ChatRole::Assistant,
            &[ContentBlock::Text {
                text: "hello".to_owned(),
            }],
        )
        .expect("assistant message");
    assert!(
        store
            .get_conversation(&conversation.id)
            .expect("get")
            .athletes
            .is_empty()
    );
    let attached = vec![athlete(7, "Ana Silva"), athlete(8, "Omar Don")];
    store
        .append_message_with_athletes(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "first".to_owned(),
            }],
            &attached,
        )
        .expect("first user message");
    store
        .append_message_with_athletes(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "second".to_owned(),
            }],
            &[athlete(9, "Different")],
        )
        .expect("second user message");
    assert_eq!(
        store
            .get_conversation(&conversation.id)
            .expect("get")
            .athletes,
        attached
    );
    let listed = store.list_conversations(None).expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|item| item.id == conversation.id)
            .expect("conversation")
            .athletes,
        attached
    );
}

#[test]
fn conversation_lifecycle_filtering_and_delete_effects() {
    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let other = store
        .create_project(&project_input("Other", ""))
        .expect("other project");

    let empty_title = store
        .create_conversation(Some(&project.id), None, ModelProvider::Anthropic, "   ")
        .expect("default title");
    assert_eq!(empty_title.title, "New chat");
    assert_eq!(empty_title.provider, ModelProvider::Anthropic);
    assert!(!empty_title.unread);

    let long_title = "a".repeat(250);
    let second = store
        .create_conversation(
            Some(&project.id),
            None,
            ModelProvider::OpenAiCodex,
            &format!("  {long_title}  "),
        )
        .expect("truncated title");
    assert_eq!(second.title.chars().count(), 200);
    assert_eq!(second.provider, ModelProvider::OpenAiCodex);
    assert_eq!(
        store.get_conversation(&second.id).expect("get").provider,
        ModelProvider::OpenAiCodex
    );

    let third = store
        .create_conversation(Some(&other.id), None, ModelProvider::Anthropic, "Third")
        .expect("third");
    let all = store.list_conversations(None).expect("list all");
    assert_eq!(
        all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec![
            third.id.as_str(),
            second.id.as_str(),
            empty_title.id.as_str()
        ]
    );
    let filtered = store.list_conversations(Some(&project.id)).expect("filter");
    assert_eq!(filtered.len(), 2);
    assert!(
        filtered
            .iter()
            .all(|c| c.project_id.as_deref() == Some(&project.id))
    );
    assert!(matches!(
        store.list_conversations(Some("missing")),
        Err(CoreError::NotFound(_))
    ));

    // Renaming bumps updated_at and moves the conversation to the top.
    let renamed = store
        .rename_conversation(&empty_title.id, "  Renamed  ")
        .expect("rename");
    assert_eq!(renamed.title, "Renamed");
    let all = store.list_conversations(None).expect("list after rename");
    assert_eq!(all[0].id, empty_title.id);
    let renamed_long = store
        .rename_conversation(&empty_title.id, &"z".repeat(300))
        .expect("truncate rename");
    assert_eq!(renamed_long.title.chars().count(), 200);
    let blank = store
        .rename_conversation(&empty_title.id, "  ")
        .expect("blank rename defaults");
    assert_eq!(blank.title, "New chat");

    let moved = store
        .move_conversation(&empty_title.id, Some(&other.id))
        .expect("move to project");
    assert_eq!(moved.project_id.as_deref(), Some(other.id.as_str()));
    let moved_out = store
        .move_conversation(&empty_title.id, None)
        .expect("move out");
    assert_eq!(moved_out.project_id, None);
    assert!(matches!(
        store.move_conversation(&empty_title.id, Some("missing")),
        Err(CoreError::NotFound(_))
    ));

    let unread = store
        .set_conversation_unread(&second.id, true)
        .expect("mark unread");
    assert!(unread.unread);
    assert!(store.get_conversation(&second.id).expect("get").unread);
    let read = store
        .set_conversation_unread(&second.id, false)
        .expect("mark read");
    assert!(!read.unread);

    // Delete keeps artifacts, drops approvals/messages, and detaches task runs.
    let artifact = store
        .create_artifact(
            Some(&project.id),
            Some(&second.id),
            "Survives",
            &chart_spec("v1"),
            &[resolved("v1")],
            at("2026-01-01T00:00:00Z"),
        )
        .expect("artifact");
    let approval = store
        .create_approval(
            &second.id,
            "call_1",
            &proposal(),
            at("2026-01-01T00:00:00Z"),
        )
        .expect("approval");
    let task = store
        .create_task(&task_input(daily(9, 0), true), at("2026-01-01T00:00:00Z"))
        .expect("task");
    let run = store
        .start_task_run_now(&task.id, at("2026-01-01T01:00:00Z"))
        .expect("run");
    store
        .finish_task_run(
            &run.id,
            RunStatus::Succeeded,
            Some(&second.id),
            None,
            at("2026-01-01T01:01:00Z"),
        )
        .expect("finish with conversation");
    store
        .append_message(
            &second.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "bye".to_owned(),
            }],
        )
        .expect("message");

    store.delete_conversation(&second.id).expect("delete");
    assert!(matches!(
        store.get_conversation(&second.id),
        Err(CoreError::NotFound(_))
    ));
    let kept_artifact = store.get_artifact(&artifact.id).expect("artifact kept");
    assert_eq!(kept_artifact.conversation_id, None);
    assert_eq!(
        kept_artifact.project_id.as_deref(),
        Some(project.id.as_str())
    );
    assert!(matches!(
        store.get_approval(&approval.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.list_messages(&second.id),
        Err(CoreError::NotFound(_))
    ));
    let runs = store.list_task_runs(&task.id, 10).expect("runs remain");
    assert_eq!(runs[0].conversation_id, None);
    assert_eq!(runs[0].status, RunStatus::Succeeded);
    assert!(matches!(
        store.delete_conversation("missing"),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn artifact_versioning_resolution_and_listing() {
    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let other = store
        .create_project(&project_input("Other", ""))
        .expect("other");
    let conversation = store
        .create_conversation(Some(&project.id), None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");

    let created_at = at("2026-01-01T10:00:00.123Z");
    let artifact = store
        .create_artifact(
            Some(&project.id),
            Some(&conversation.id),
            "  Power  ",
            &chart_spec("v1"),
            &[resolved("v1")],
            created_at,
        )
        .expect("create");
    assert_eq!(artifact.title, "Power");
    assert_eq!(artifact.version, 1);
    assert_eq!(artifact.resolved, vec![resolved("v1")]);
    assert_eq!(artifact.created_at, created_at);
    assert_eq!(artifact.resolved_at, created_at);
    assert_eq!(store.get_artifact(&artifact.id).expect("get"), artifact);

    let updated_at = at("2026-01-02T10:00:00Z");
    let updated = store
        .update_artifact(
            &artifact.id,
            "Power v2",
            &report_spec("v2"),
            &[resolved("v2")],
            updated_at,
        )
        .expect("update");
    assert_eq!(updated.version, 2);
    assert_eq!(updated.title, "Power v2");
    assert_eq!(updated.spec, report_spec("v2"));
    assert_eq!(updated.resolved, vec![resolved("v2")]);
    assert_eq!(updated.resolved_at, updated_at);
    assert_eq!(updated.created_at, created_at);
    assert_eq!(updated.updated_at, updated_at);

    let v1 = store
        .get_artifact_version(&artifact.id, 1)
        .expect("version 1");
    assert_eq!(v1.version, 1);
    assert_eq!(v1.title, "Power");
    assert_eq!(v1.spec, chart_spec("v1"));
    assert_eq!(v1.resolved, vec![resolved("v1")]);
    assert_eq!(v1.resolved_at, created_at);
    assert_eq!(v1.created_at, created_at);
    assert_eq!(v1.project_id.as_deref(), Some(project.id.as_str()));
    assert_eq!(
        v1.conversation_id.as_deref(),
        Some(conversation.id.as_str())
    );

    let v2 = store
        .get_artifact_version(&artifact.id, 2)
        .expect("version 2");
    assert_eq!(v2.title, "Power v2");
    assert_eq!(v2.spec, report_spec("v2"));
    assert!(matches!(
        store.get_artifact_version(&artifact.id, 3),
        Err(CoreError::NotFound(_))
    ));

    let refreshed_at = at("2026-01-03T12:00:00Z");
    let refreshed = store
        .set_artifact_resolved(&artifact.id, &[resolved("fresh")], refreshed_at)
        .expect("refresh");
    assert_eq!(refreshed.version, 2);
    assert_eq!(refreshed.title, "Power v2");
    assert_eq!(refreshed.resolved, vec![resolved("fresh")]);
    assert_eq!(refreshed.resolved_at, refreshed_at);
    assert_eq!(refreshed.updated_at, refreshed_at);
    let v2_refreshed = store
        .get_artifact_version(&artifact.id, 2)
        .expect("v2 refreshed");
    assert_eq!(v2_refreshed.resolved, vec![resolved("fresh")]);
    assert_eq!(v2_refreshed.resolved_at, refreshed_at);
    let v1_unchanged = store
        .get_artifact_version(&artifact.id, 1)
        .expect("v1 unchanged");
    assert_eq!(v1_unchanged.resolved, vec![resolved("v1")]);

    let other_artifact = store
        .create_artifact(
            Some(&other.id),
            None,
            "Other",
            &chart_spec("other"),
            &[resolved("other")],
            at("2026-01-04T00:00:00Z"),
        )
        .expect("other artifact");
    let unowned = store
        .create_artifact(
            None,
            None,
            "",
            &chart_spec("none"),
            &[resolved("none")],
            at("2026-01-05T00:00:00Z"),
        )
        .expect("unowned");
    assert_eq!(unowned.title, "New chat");

    let all = store.list_artifacts(None).expect("all artifacts");
    assert_eq!(
        all.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![
            unowned.id.as_str(),
            other_artifact.id.as_str(),
            artifact.id.as_str()
        ]
    );
    let project_artifacts = store
        .list_artifacts(Some(&project.id))
        .expect("project artifacts");
    assert_eq!(
        project_artifacts
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        vec![artifact.id.as_str()]
    );
    let conversation_artifacts = store
        .list_conversation_artifacts(&conversation.id)
        .expect("conversation artifacts");
    assert_eq!(
        conversation_artifacts
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        vec![artifact.id.as_str()]
    );

    store.delete_artifact(&artifact.id).expect("delete");
    assert!(matches!(
        store.get_artifact(&artifact.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_artifact_version(&artifact.id, 1),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.delete_artifact(&artifact.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.update_artifact(&artifact.id, "x", &chart_spec("x"), &[], updated_at),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn task_crud_validation_next_run_and_listing() {
    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");

    let now = at("2026-01-01T08:00:00Z");
    let mut input = TaskInput {
        project_id: Some(project.id.clone()),
        title: "Zeta".to_owned(),
        prompt: "Prompt".to_owned(),
        provider: ModelProvider::OpenAiCodex,
        model: "gpt-6.2-sol".into(),
        schedule: daily(9, 0),
        enabled: true,
        athlete_ids: vec![1000, 2000],
    };
    let created = store.create_task(&input, now).expect("create task");
    assert_eq!(created.next_run_at, Some(at("2026-01-01T09:00:00Z")));
    assert_eq!(created.last_run, None);
    assert_eq!(created.input.title, "Zeta");
    assert_eq!(created.input.provider, ModelProvider::OpenAiCodex);
    assert_eq!(created.input.athlete_ids, vec![1000, 2000]);
    assert_eq!(store.get_task(&created.id).expect("get"), created);

    // Disabled tasks have no next run.
    let disabled = store
        .create_task(
            &TaskInput {
                title: "Alpha".to_owned(),
                enabled: false,
                ..input.clone()
            },
            now,
        )
        .expect("disabled task");
    assert_eq!(disabled.next_run_at, None);

    // A past one-off is rejected instead of being saved enabled with no next run.
    let past_once = TaskInput {
        title: "Past".to_owned(),
        schedule: once(day(2025, 12, 31), 9, 0),
        ..input.clone()
    };
    let err = store
        .create_task(&past_once, now)
        .expect_err("past one-off rejected on create");
    assert!(matches!(err, CoreError::Input(_)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "That time has already passed. Pick a future date and time."
    );
    assert!(matches!(
        store.update_task(&created.id, &past_once, now),
        Err(CoreError::Input(_))
    ));
    // The same instant as `now` is not in the future.
    assert!(matches!(
        store.create_task(
            &TaskInput {
                schedule: once(day(2026, 1, 1), 8, 0),
                ..input.clone()
            },
            now
        ),
        Err(CoreError::Input(_))
    ));

    let future_once = store
        .create_task(
            &TaskInput {
                title: "Future".to_owned(),
                schedule: once(day(2026, 1, 2), 7, 0),
                ..input.clone()
            },
            now,
        )
        .expect("future one-off");
    assert_eq!(future_once.next_run_at, Some(at("2026-01-02T07:00:00Z")));
    // Updating to a future one-off is accepted; recurring schedules are unaffected.
    let updated_future = store
        .update_task(
            &created.id,
            &TaskInput {
                schedule: once(day(2026, 1, 3), 8, 0),
                ..input.clone()
            },
            now,
        )
        .expect("update to future one-off");
    assert_eq!(updated_future.next_run_at, Some(at("2026-01-03T08:00:00Z")));
    let restored = store
        .update_task(&created.id, &input, now)
        .expect("restore daily schedule");
    assert_eq!(restored.next_run_at, Some(at("2026-01-01T09:00:00Z")));
    let weekly = store
        .create_task(
            &TaskInput {
                title: "Weekly".to_owned(),
                schedule: schedule(
                    Recurrence::Weekly {
                        days: vec![chrono::Weekday::Mon],
                    },
                    7,
                    0,
                ),
                ..input.clone()
            },
            now,
        )
        .expect("weekly task");
    assert_eq!(weekly.next_run_at, Some(at("2026-01-05T07:00:00Z")));
    store.delete_task(&weekly.id).expect("delete weekly");

    let earlier_daily = store
        .create_task(
            &TaskInput {
                title: "Beta".to_owned(),
                schedule: daily(8, 30),
                ..input.clone()
            },
            now,
        )
        .expect("earlier daily");
    assert_eq!(earlier_daily.next_run_at, Some(at("2026-01-01T08:30:00Z")));

    for invalid in [
        schedule(Recurrence::Weekly { days: Vec::new() }, 9, 0),
        schedule(Recurrence::Monthly { day: 0 }, 9, 0),
    ] {
        let bad = TaskInput {
            schedule: invalid.clone(),
            ..input.clone()
        };
        assert!(matches!(
            store.create_task(&bad, now),
            Err(CoreError::Config(_))
        ));
        assert!(matches!(
            store.update_task(&created.id, &bad, now),
            Err(CoreError::Config(_))
        ));
        assert!(matches!(
            store.update_task("missing", &bad, now),
            Err(CoreError::Config(_))
        ));
    }

    // Non-null next runs sort ascending by next_run_at, then nulls by title.
    let listed = store.list_tasks().expect("list tasks");
    assert_eq!(
        listed
            .iter()
            .map(|t| t.input.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Beta", "Zeta", "Future", "Alpha"]
    );

    let later = at("2026-01-01T10:00:00Z");
    input.title = "Renamed".to_owned();
    input.schedule = daily(11, 0);
    input.enabled = true;
    input.athlete_ids = vec![3000];
    let updated = store
        .update_task(&created.id, &input, later)
        .expect("update task");
    assert_eq!(updated.input.title, "Renamed");
    assert_eq!(updated.input.athlete_ids, vec![3000]);
    assert_eq!(updated.next_run_at, Some(at("2026-01-01T11:00:00Z")));
    assert_eq!(updated.created_at, created.created_at);
    assert!(updated.updated_at > created.updated_at);

    let disabled_update = store
        .update_task(
            &created.id,
            &TaskInput {
                enabled: false,
                ..input.clone()
            },
            later,
        )
        .expect("disable task");
    assert_eq!(disabled_update.next_run_at, None);

    assert!(matches!(
        store.update_task("missing", &input, later),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.get_task("missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.create_task(
            &TaskInput {
                project_id: Some("missing".to_owned()),
                ..input.clone()
            },
            later
        ),
        Err(CoreError::NotFound(_))
    ));

    store.delete_task(&created.id).expect("delete task");
    assert!(matches!(
        store.get_task(&created.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.delete_task(&created.id),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn start_due_runs_is_atomic_advances_and_respects_enabled() {
    let store = Store::open_in_memory().expect("memory store");

    // Created before 08:00 so they are scheduled at 08:00, 08:30 and 09:00.
    let created_at = at("2026-01-01T07:00:00Z");
    let once_task = store
        .create_task(
            &TaskInput {
                title: "Once".to_owned(),
                schedule: once(day(2026, 1, 1), 8, 0),
                ..task_input(daily(8, 0), true)
            },
            created_at,
        )
        .expect("once task");
    let daily_task = store
        .create_task(
            &TaskInput {
                title: "Daily".to_owned(),
                schedule: daily(8, 30),
                ..task_input(daily(8, 30), true)
            },
            created_at,
        )
        .expect("daily task");
    let later_task = store
        .create_task(
            &TaskInput {
                title: "Later".to_owned(),
                schedule: daily(9, 0),
                ..task_input(daily(9, 0), true)
            },
            created_at,
        )
        .expect("later task");
    let disabled_task = store
        .create_task(
            &TaskInput {
                enabled: false,
                title: "Disabled".to_owned(),
                ..task_input(daily(8, 0), false)
            },
            created_at,
        )
        .expect("disabled task");

    let now = at("2026-01-01T08:45:00Z");
    let started = store.start_due_runs(now).expect("start due");
    assert_eq!(started.len(), 2);
    assert_eq!(
        started
            .iter()
            .map(|(task, run)| (task.input.title.as_str(), run.scheduled_for))
            .collect::<Vec<_>>(),
        vec![
            ("Once", at("2026-01-01T08:00:00Z")),
            ("Daily", at("2026-01-01T08:30:00Z")),
        ]
    );
    for (task, run) in &started {
        assert_eq!(run.status, RunStatus::Running);
        assert_eq!(run.started_at, now);
        assert_eq!(run.finished_at, None);
        assert_eq!(run.conversation_id, None);
        assert_eq!(run.task_id, task.id);
        assert_eq!(task.last_run.as_ref(), Some(run));
    }

    let once_returned = &started[0].0;
    assert_eq!(once_returned.next_run_at, None);
    let stored_once = store.get_task(&once_task.id).expect("once task");
    assert_eq!(stored_once.next_run_at, None);
    assert_eq!(
        stored_once.last_run.as_ref().map(|r| r.id.as_str()),
        Some(started[0].1.id.as_str())
    );

    let daily_returned = &started[1].0;
    assert_eq!(daily_returned.next_run_at, Some(at("2026-01-02T08:30:00Z")));
    let stored_daily = store.get_task(&daily_task.id).expect("daily task");
    assert_eq!(stored_daily.next_run_at, Some(at("2026-01-02T08:30:00Z")));

    // Same instant again: no duplicate starts.
    let again = store.start_due_runs(now).expect("second start");
    assert!(again.is_empty());
    assert_eq!(
        store
            .list_task_runs(&daily_task.id, 10)
            .expect("runs")
            .len(),
        1
    );

    // Not yet due and disabled tasks were untouched.
    let later = store.get_task(&later_task.id).expect("later");
    assert_eq!(later.next_run_at, Some(at("2026-01-01T09:00:00Z")));
    assert_eq!(later.last_run, None);
    let disabled = store.get_task(&disabled_task.id).expect("disabled");
    assert_eq!(disabled.next_run_at, None);
    assert_eq!(disabled.last_run, None);

    // Advancing past the next day starts the daily task once more. Later's
    // overdue run (Jan 1 09:00) has an earlier scheduled_for than Daily's next
    // occurrence (Jan 2 08:30), so runs are ordered by scheduled_for.
    let next_day = at("2026-01-02T09:00:00Z");
    let started_next = store.start_due_runs(next_day).expect("next day");
    assert_eq!(
        started_next
            .iter()
            .map(|(task, _)| task.input.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Later", "Daily"]
    );
    assert_eq!(
        store.get_task(&daily_task.id).expect("daily").next_run_at,
        Some(at("2026-01-03T08:30:00Z"))
    );
}

#[test]
fn run_now_finish_interrupt_and_listing() {
    let store = Store::open_in_memory().expect("memory store");
    let task = store
        .create_task(&task_input(daily(9, 0), true), at("2026-01-01T07:00:00Z"))
        .expect("task");
    let scheduled_before = task.next_run_at;
    assert_eq!(scheduled_before, Some(at("2026-01-01T09:00:00Z")));

    let now = at("2026-01-01T08:00:00Z");
    let manual = store.start_task_run_now(&task.id, now).expect("run now");
    assert_eq!(manual.status, RunStatus::Running);
    assert_eq!(manual.scheduled_for, now);
    assert_eq!(manual.started_at, now);
    let after_manual = store.get_task(&task.id).expect("task");
    assert_eq!(after_manual.next_run_at, scheduled_before);
    assert_eq!(
        after_manual.last_run.as_ref().map(|r| r.id.as_str()),
        Some(manual.id.as_str())
    );

    // Disabled tasks can still be run manually.
    let disabled_task = store
        .create_task(
            &TaskInput {
                enabled: false,
                title: "Disabled".to_owned(),
                ..task_input(daily(9, 0), false)
            },
            at("2026-01-01T07:00:00Z"),
        )
        .expect("disabled");
    let disabled_run = store
        .start_task_run_now(&disabled_task.id, now)
        .expect("manual disabled run");
    assert_eq!(disabled_run.status, RunStatus::Running);
    assert_eq!(
        store
            .get_task(&disabled_task.id)
            .expect("disabled")
            .next_run_at,
        None
    );
    assert!(matches!(
        store.start_task_run_now("missing", now),
        Err(CoreError::NotFound(_))
    ));

    let finish_at = at("2026-01-01T08:05:00Z");
    let finished = store
        .finish_task_run(&manual.id, RunStatus::Succeeded, None, None, finish_at)
        .expect("finish");
    assert_eq!(finished.status, RunStatus::Succeeded);
    assert_eq!(finished.finished_at, Some(finish_at));

    let failed = store
        .finish_task_run(
            &disabled_run.id,
            RunStatus::Failed,
            None,
            Some("boom"),
            finish_at,
        )
        .expect("finish failed");
    assert_eq!(failed.status, RunStatus::Failed);
    assert_eq!(failed.error.as_deref(), Some("boom"));

    let missing_conversation = store
        .start_task_run_now(&task.id, at("2026-01-01T08:06:00Z"))
        .expect("third run");
    assert!(matches!(
        store.finish_task_run(
            &missing_conversation.id,
            RunStatus::Succeeded,
            Some("missing"),
            None,
            finish_at
        ),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.finish_task_run("missing", RunStatus::Succeeded, None, None, finish_at),
        Err(CoreError::NotFound(_))
    ));

    // Three more running runs, then interrupt only running ones.
    let run_a = store
        .start_task_run_now(&task.id, at("2026-01-01T08:07:00Z"))
        .expect("run a");
    let run_b = store
        .start_task_run_now(&task.id, at("2026-01-01T08:08:00Z"))
        .expect("run b");
    let interrupted_at = at("2026-01-01T08:10:00Z");
    let count = store
        .interrupt_running_runs(interrupted_at)
        .expect("interrupt");
    assert_eq!(count, 3);
    assert_eq!(
        store.interrupt_running_runs(interrupted_at).expect("again"),
        0
    );
    let runs = store.list_task_runs(&task.id, 200).expect("runs");
    assert_eq!(runs.len(), 4);
    let by_id: std::collections::HashMap<_, _> = runs.iter().map(|r| (r.id.as_str(), r)).collect();
    for id in [
        missing_conversation.id.as_str(),
        run_a.id.as_str(),
        run_b.id.as_str(),
    ] {
        assert_eq!(by_id[id].status, RunStatus::Interrupted);
        assert_eq!(by_id[id].finished_at, Some(interrupted_at));
    }
    assert_eq!(by_id[manual.id.as_str()].status, RunStatus::Succeeded);

    // Latest first; limit clamps to at least 1 and at most 200.
    assert_eq!(
        runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec![
            run_b.id.as_str(),
            run_a.id.as_str(),
            missing_conversation.id.as_str(),
            manual.id.as_str(),
            // disabled_run belongs to another task, so not here.
        ]
        .into_iter()
        .take(4)
        .collect::<Vec<_>>()
    );
    let only_latest = store.list_task_runs(&task.id, 0).expect("limit zero");
    assert_eq!(only_latest.len(), 1);
    assert_eq!(only_latest[0].id, run_b.id);
    let all = store.list_task_runs(&task.id, 1000).expect("limit high");
    assert_eq!(all.len(), 4);
    assert!(matches!(
        store.list_task_runs("missing", 10),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn approval_state_machine_and_outcomes() {
    let store = Store::open_in_memory().expect("memory store");
    let conversation = store
        .create_conversation(None, None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    let proposal = proposal();
    let created_at = at("2026-01-01T10:00:00Z");

    let pending = store
        .create_approval(&conversation.id, "call_1", &proposal, created_at)
        .expect("create approval");
    assert_eq!(pending.status, ApprovalStatus::Pending);
    assert_eq!(pending.proposal, proposal);
    assert_eq!(pending.receipt, None);
    assert_eq!(pending.error, None);
    assert_eq!(store.get_approval(&pending.id).expect("get"), pending);

    let second = store
        .create_approval(
            &conversation.id,
            "call_2",
            &proposal,
            at("2026-01-01T10:01:00Z"),
        )
        .expect("second approval");
    let listed = store.list_approvals(&conversation.id).expect("list");
    assert_eq!(
        listed.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![pending.id.as_str(), second.id.as_str()]
    );

    // Pending -> Uploading; a second begin conflicts.
    let uploading = store
        .begin_approval(&pending.id, at("2026-01-01T10:02:00Z"))
        .expect("begin");
    assert_eq!(uploading.status, ApprovalStatus::Uploading);
    assert!(matches!(
        store.begin_approval(&pending.id, at("2026-01-01T10:03:00Z")),
        Err(CoreError::Conflict(_))
    ));

    // Uploading -> Failed for Validation, then retry begins again.
    let validation_error = CoreError::Validation(Vec::new());
    let failed = store
        .finish_approval(
            &pending.id,
            &Err(validation_error.clone()),
            at("2026-01-01T10:04:00Z"),
        )
        .expect("finish failed");
    assert_eq!(failed.status, ApprovalStatus::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some(validation_error.to_string().as_str())
    );
    assert_eq!(failed.receipt, None);
    assert!(matches!(
        store.finish_approval(&pending.id, &Ok(receipt(1)), at("2026-01-01T10:04:30Z")),
        Err(CoreError::Conflict(_))
    ));

    let retried = store
        .begin_approval(&pending.id, at("2026-01-01T10:05:00Z"))
        .expect("begin from failed");
    assert_eq!(retried.status, ApprovalStatus::Uploading);
    assert_eq!(retried.error, None);

    // Uploading -> Uploaded with receipt.
    let receipt_value = receipt(7);
    let uploaded = store
        .finish_approval(
            &pending.id,
            &Ok(receipt_value.clone()),
            at("2026-01-01T10:06:00Z"),
        )
        .expect("finish uploaded");
    assert_eq!(uploaded.status, ApprovalStatus::Uploaded);
    assert_eq!(uploaded.receipt, Some(receipt_value));
    assert_eq!(uploaded.error, None);
    assert!(matches!(
        store.begin_approval(&pending.id, at("2026-01-01T10:07:00Z")),
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        store.finish_approval(&pending.id, &Ok(receipt(8)), at("2026-01-01T10:07:00Z")),
        Err(CoreError::Conflict(_))
    ));

    // finish requires Uploading (Pending is not enough).
    assert!(matches!(
        store.finish_approval(&second.id, &Ok(receipt(9)), at("2026-01-01T10:08:00Z")),
        Err(CoreError::Conflict(_))
    ));

    // Pending -> Rejected, and only Pending can be rejected.
    let rejected = store
        .reject_approval(&second.id, at("2026-01-01T10:09:00Z"))
        .expect("reject");
    assert_eq!(rejected.status, ApprovalStatus::Rejected);
    assert!(matches!(
        store.reject_approval(&second.id, at("2026-01-01T10:10:00Z")),
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        store.begin_approval(&second.id, at("2026-01-01T10:11:00Z")),
        Err(CoreError::Conflict(_))
    ));

    // Classification of upload errors: unknown vs failed.
    let unknown_errors = vec![
        CoreError::Transport {
            endpoint: "trainingpeaks".to_owned(),
            reason: "timeout".to_owned(),
        },
        CoreError::ReadbackMismatch {
            workout_id: 12,
            differences: vec!["duration".to_owned()],
        },
        CoreError::CreatedUnverified {
            workout_id: None,
            reason: "no id".to_owned(),
        },
    ];
    for (index, error) in unknown_errors.into_iter().enumerate() {
        let call_id = format!("unknown_{index}");
        let approval = store
            .create_approval(
                &conversation.id,
                &call_id,
                &proposal,
                at("2026-01-01T11:00:00Z"),
            )
            .expect("create");
        store
            .begin_approval(&approval.id, at("2026-01-01T11:01:00Z"))
            .expect("begin");
        let text = error.to_string();
        let finished = store
            .finish_approval(&approval.id, &Err(error), at("2026-01-01T11:02:00Z"))
            .expect("finish unknown");
        assert_eq!(finished.status, ApprovalStatus::Unknown);
        assert_eq!(finished.error.as_deref(), Some(text.as_str()));
        assert_eq!(finished.receipt, None);
        assert!(matches!(
            store.begin_approval(&approval.id, at("2026-01-01T11:03:00Z")),
            Err(CoreError::Conflict(_))
        ));
    }

    let failed_errors = vec![
        CoreError::Validation(Vec::new()),
        CoreError::RateLimited {
            retry_after_seconds: Some(3),
        },
    ];
    for (index, error) in failed_errors.into_iter().enumerate() {
        let call_id = format!("failed_{index}");
        let approval = store
            .create_approval(
                &conversation.id,
                &call_id,
                &proposal,
                at("2026-01-01T12:00:00Z"),
            )
            .expect("create");
        store
            .begin_approval(&approval.id, at("2026-01-01T12:01:00Z"))
            .expect("begin");
        let text = error.to_string();
        let finished = store
            .finish_approval(&approval.id, &Err(error), at("2026-01-01T12:02:00Z"))
            .expect("finish failed");
        assert_eq!(finished.status, ApprovalStatus::Failed);
        assert_eq!(finished.error.as_deref(), Some(text.as_str()));
        // A failed upload can be retried.
        let retried = store
            .begin_approval(&approval.id, at("2026-01-01T12:03:00Z"))
            .expect("retry failed");
        assert_eq!(retried.status, ApprovalStatus::Uploading);
    }

    assert!(matches!(
        store.get_approval("missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.begin_approval("missing", created_at),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.finish_approval("missing", &Ok(receipt(1)), created_at),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.reject_approval("missing", created_at),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.create_approval("missing", "call_x", &proposal, created_at),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.list_approvals("missing"),
        Err(CoreError::NotFound(_))
    ));
    let _: UploadOutcome = Ok(receipt(1));
}

#[test]
fn search_matches_fields_escapes_wildcards_and_orders_hits() {
    let store = Store::open_in_memory().expect("memory store");

    let project = store
        .create_project(&ProjectInput {
            name: "Marathon block".to_owned(),
            instructions: "Focus on threshold".to_owned(),
            athletes: Vec::new(),
        })
        .expect("project");

    let conversation = store
        .create_conversation(
            Some(&project.id),
            None,
            ModelProvider::Anthropic,
            "Marathon plan",
        )
        .expect("conversation");
    store
        .append_message(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "Let us plan the marathon buildup".to_owned(),
            }],
        )
        .expect("text message");
    store
        .append_message(
            &conversation.id,
            ChatRole::Assistant,
            &[ContentBlock::ToolCall {
                id: "c1".to_owned(),
                name: "marathon".to_owned(),
                input: json!({ "query": "marathon" }),
            }],
        )
        .expect("tool call only");

    let artifact = store
        .create_artifact(
            Some(&project.id),
            Some(&conversation.id),
            "Marathon dashboard",
            &chart_spec("marathon"),
            &[resolved("marathon")],
            at("2026-01-04T00:00:00Z"),
        )
        .expect("artifact");
    let task = store
        .create_task(
            &TaskInput {
                project_id: Some(project.id.clone()),
                title: "Weekly marathon review".to_owned(),
                prompt: "Ask about marathon".to_owned(),
                provider: ModelProvider::Anthropic,
                model: "claude-opus-5-5".into(),
                schedule: daily(9, 0),
                enabled: true,
                athlete_ids: Vec::new(),
            },
            at("2026-01-03T00:00:00Z"),
        )
        .expect("task");

    let hits = store.search("  MARATHON  ", 50).expect("search");
    let mut keys: Vec<(String, &str)> = hits
        .iter()
        .map(|hit| (format!("{:?}", hit.kind), hit.id.as_str()))
        .collect();
    keys.sort();
    let mut expected = vec![
        ("Artifact".to_owned(), artifact.id.as_str()),
        ("Conversation".to_owned(), conversation.id.as_str()),
        ("Task".to_owned(), task.id.as_str()),
        ("Project".to_owned(), project.id.as_str()),
    ];
    expected.sort();
    assert_eq!(keys, expected);
    for window in hits.windows(2) {
        assert!(window[0].updated_at >= window[1].updated_at);
    }
    let conversation_hit = hits
        .iter()
        .find(|h| h.kind == SearchKind::Conversation)
        .expect("conversation hit");
    assert_eq!(conversation_hit.id, conversation.id);
    assert_eq!(conversation_hit.title, "Marathon plan");
    assert_eq!(
        conversation_hit.project_id.as_deref(),
        Some(project.id.as_str())
    );
    assert!(
        conversation_hit
            .snippet
            .to_ascii_lowercase()
            .contains("marathon")
    );
    assert_ne!(conversation_hit.snippet, conversation_hit.title);
    assert_eq!(conversation_hit.context, "Marathon block");
    // The conversation appears once even though both its title and message match.
    assert_eq!(
        hits.iter()
            .filter(|h| h.kind == SearchKind::Conversation && h.id == conversation.id)
            .count(),
        1
    );
    let project_hit = hits
        .iter()
        .find(|h| h.kind == SearchKind::Project)
        .expect("project hit");
    assert_eq!(project_hit.title, "Marathon block");
    assert_eq!(project_hit.project_id.as_deref(), Some(project.id.as_str()));
    // The title was the only match, so no snippet repeats it.
    assert_eq!(project_hit.snippet, "");
    assert_eq!(project_hit.context, "");
    let artifact_hit = hits
        .iter()
        .find(|h| h.kind == SearchKind::Artifact)
        .expect("artifact hit");
    assert_eq!(artifact_hit.context, "Chart");
    assert_ne!(artifact_hit.snippet, artifact_hit.title);
    let task_hit = hits
        .iter()
        .find(|h| h.kind == SearchKind::Task)
        .expect("task hit");
    assert_eq!(task_hit.project_id.as_deref(), Some(project.id.as_str()));
    assert_eq!(task_hit.snippet, "Ask about marathon");
    assert_eq!(task_hit.context, "daily at 09:00 UTC");

    // Tool-call arguments/names are not message text.
    let tool_only = store.search("c1", 10).expect("search tool");
    assert!(
        !tool_only
            .iter()
            .any(|h| h.kind == SearchKind::Conversation && h.id == conversation.id)
    );

    // Empty or whitespace query returns nothing.
    assert!(store.search("", 10).expect("empty").is_empty());
    assert!(store.search("   \n\t ", 10).expect("blank").is_empty());

    // Percent and underscore are literal.
    let pct = store
        .create_project(&project_input("100% effort", ""))
        .expect("percent project");
    let under = store
        .create_project(&project_input("a_b plan", ""))
        .expect("underscore project");
    let axb = store
        .create_project(&project_input("axb plan", ""))
        .expect("axb project");
    let pct_hits = store.search("100%", 20).expect("percent search");
    assert!(pct_hits.iter().any(|h| h.id == pct.id));
    assert!(pct_hits.iter().all(|h| h.id != axb.id));
    let percent_only = store.search("%", 20).expect("literal percent");
    assert!(
        percent_only
            .iter()
            .any(|h| h.kind == SearchKind::Project && h.id == pct.id)
    );
    let underscore_hits = store.search("a_b", 20).expect("underscore search");
    assert!(
        underscore_hits
            .iter()
            .any(|h| h.kind == SearchKind::Project && h.id == under.id)
    );
    assert!(underscore_hits.iter().all(|h| h.id != axb.id));

    // Snippet is single-line and at most 120 characters.
    let long_project = store
        .create_project(&ProjectInput {
            name: "Long".to_owned(),
            instructions: format!("{} needle {}", "word ".repeat(40), "tail ".repeat(40)),
            athletes: Vec::new(),
        })
        .expect("long project");
    let long_hits = store.search("needle", 20).expect("long search");
    let long_hit = long_hits
        .iter()
        .find(|h| h.id == long_project.id)
        .expect("long project hit");
    assert!(long_hit.snippet.chars().count() <= 120);
    assert!(!long_hit.snippet.contains('\n'));
    assert!(long_hit.snippet.to_ascii_lowercase().contains("needle"));

    // Limit clamps: 0 behaves as 1.
    let one = store.search("plan", 0).expect("limit 0");
    assert_eq!(one.len(), 1);
    let limited = store.search("plan", 1000).expect("limit high");
    assert!(limited.len() <= 100);
    let _: HashSet<String> = limited.iter().map(|h| h.id.clone()).collect();
    let _created = project.created_at;
}

#[test]
fn timestamps_preserve_milliseconds_and_order_updates() {
    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Timestamps", ""))
        .expect("project");

    let exact = at("2026-03-04T05:06:07.890Z");
    let first = store
        .create_artifact(
            Some(&project.id),
            None,
            "First",
            &chart_spec("a"),
            &[],
            exact,
        )
        .expect("first artifact");
    assert_eq!(first.created_at, exact);
    assert_eq!(first.updated_at, exact);
    assert_eq!(
        store.get_artifact(&first.id).expect("get").created_at,
        exact
    );

    let later = at("2026-03-04T05:06:08.890Z");
    let second = store
        .create_artifact(
            Some(&project.id),
            None,
            "Second",
            &chart_spec("b"),
            &[],
            later,
        )
        .expect("second artifact");
    let listed = store.list_artifacts(Some(&project.id)).expect("list");
    assert_eq!(
        listed.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str()]
    );

    // Updating the older artifact brings it to the top.
    let newest = at("2026-03-04T05:06:09.890Z");
    store
        .set_artifact_resolved(&first.id, &[resolved("c")], newest)
        .expect("refresh");
    let listed = store.list_artifacts(Some(&project.id)).expect("list2");
    assert_eq!(
        listed.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        vec![first.id.as_str(), second.id.as_str()]
    );

    // Conversation timestamps move forward with messages.
    let conversation = store
        .create_conversation(None, None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    let before = conversation.updated_at;
    let message = store
        .append_message(&conversation.id, ChatRole::User, &[])
        .expect("message");
    let after = store
        .get_conversation(&conversation.id)
        .expect("conversation")
        .updated_at;
    assert!(message.created_at > before);
    assert_eq!(after, message.created_at);
}

#[test]
fn reopened_store_marks_stranded_uploads_unknown_without_retry() {
    let root = std::env::temp_dir().join(format!(
        "openpeaks-store-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let path = root.join("coach.sqlite3");
    let (stranded_id, pending_id) = {
        let store = Store::open(&path).expect("open database");
        let conversation = store
            .create_conversation(None, None, ModelProvider::Anthropic, "Chat")
            .expect("conversation");
        let stranded = store
            .create_approval(
                &conversation.id,
                "call_1",
                &proposal(),
                at("2026-02-01T10:00:00Z"),
            )
            .expect("stranded approval");
        let pending = store
            .create_approval(
                &conversation.id,
                "call_2",
                &proposal(),
                at("2026-02-01T10:00:01Z"),
            )
            .expect("pending approval");
        // The app starts the upload and quits before recording its outcome.
        let uploading = store
            .begin_approval(&stranded.id, at("2026-02-01T10:01:00Z"))
            .expect("begin upload");
        assert_eq!(uploading.status, ApprovalStatus::Uploading);
        (stranded.id, pending.id)
    };

    // Reopen the same SQLite file, as the next launch does.
    let store = Store::open(&path).expect("reopen database");
    let recovered_at = at("2026-02-01T11:00:00Z");
    assert_eq!(
        store
            .interrupt_uploading_approvals(recovered_at)
            .expect("recover stranded uploads"),
        1
    );
    let stranded = store.get_approval(&stranded_id).expect("get stranded");
    assert_eq!(stranded.status, ApprovalStatus::Unknown);
    assert_eq!(stranded.updated_at, recovered_at);
    assert_eq!(stranded.receipt, None);
    assert!(
        stranded
            .error
            .as_deref()
            .unwrap_or("")
            .contains("app closed while the upload was in progress")
    );
    // Unknown is terminal: the stranded upload can never be resent or rejected.
    assert!(matches!(
        store.begin_approval(&stranded_id, recovered_at),
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        store.reject_approval(&stranded_id, recovered_at),
        Err(CoreError::Conflict(_))
    ));
    // A still-pending proposal is untouched, and recovery is a no-op afterwards.
    assert_eq!(
        store.get_approval(&pending_id).expect("get pending").status,
        ApprovalStatus::Pending
    );
    assert_eq!(
        store
            .interrupt_uploading_approvals(recovered_at)
            .expect("second recovery"),
        0
    );
    drop(store);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn migrates_v1_database_to_v2_preserving_rows() {
    let root = std::env::temp_dir().join(format!(
        "openpeaks-store-v1-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("openpeaks.db");
    {
        let conn = rusqlite::Connection::open(&path).expect("raw open");
        conn.execute_batch(
            r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    instructions TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE tasks (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    prompt TEXT NOT NULL,
    provider TEXT NOT NULL,
    schedule TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    next_run_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE conversations (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    provider TEXT NOT NULL,
    unread INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    role TEXT NOT NULL,
    blocks TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (conversation_id, seq)
);
CREATE TABLE project_athletes (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    athlete_id INTEGER NOT NULL,
    display_name TEXT NOT NULL,
    PRIMARY KEY (project_id, athlete_id)
);
CREATE TABLE artifacts (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    version INTEGER NOT NULL,
    spec TEXT NOT NULL,
    resolved TEXT NOT NULL,
    resolved_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE artifact_versions (
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    title TEXT NOT NULL,
    spec TEXT NOT NULL,
    resolved TEXT NOT NULL,
    resolved_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, version)
);
CREATE TABLE task_runs (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
    scheduled_for INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    status TEXT NOT NULL,
    error TEXT
);
CREATE TABLE approvals (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    call_id TEXT NOT NULL,
    proposal TEXT NOT NULL,
    status TEXT NOT NULL,
    receipt TEXT,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (conversation_id, call_id)
);
PRAGMA user_version = 1;
"#,
        )
        .expect("v1 schema");
        conn.execute(
            "INSERT INTO tasks (id, project_id, title, prompt, provider, schedule, enabled,
                                next_run_at, created_at, updated_at)
             VALUES ('old-task', NULL, 'Old task', 'Old prompt', 'anthropic',
                     '{\"recurrence\":{\"type\":\"daily\"},\"time\":\"09:00\",\"time_zone\":\"UTC\"}',
                     1, NULL, 1000, 1000)",
            [],
        )
        .expect("seed old task");
    }

    let store = Store::open(&path).expect("open v1 and migrate");
    let tasks = store.list_tasks().expect("list tasks");
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, "old-task");
    assert!(tasks[0].input.athlete_ids.is_empty());
    assert_eq!(tasks[0].input.model, "claude-opus-5-5");

    let created = store
        .create_task(
            &TaskInput {
                project_id: None,
                title: "New task".to_owned(),
                prompt: "Prompt".to_owned(),
                provider: ModelProvider::Anthropic,
                model: "claude-opus-5-5".into(),
                schedule: daily(9, 0),
                enabled: true,
                athlete_ids: vec![7, 8],
            },
            at("2026-01-01T00:00:00Z"),
        )
        .expect("create task after migration");
    assert_eq!(created.input.athlete_ids, vec![7, 8]);
    assert_eq!(
        store.get_task(&created.id).expect("get").input.athlete_ids,
        vec![7, 8]
    );

    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let conversation = store
        .create_conversation(Some(&project.id), None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    let message = store
        .append_message_with_athletes(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "hello".to_owned(),
            }],
            &[athlete(7, "Ana Silva")],
        )
        .expect("message");
    assert_eq!(message.athletes, vec![athlete(7, "Ana Silva")]);
    let listed = store
        .list_messages(&conversation.id)
        .expect("list messages");
    assert_eq!(listed[0].athletes, vec![athlete(7, "Ana Silva")]);
    drop(store);

    let raw = rusqlite::Connection::open(&path).expect("raw reopen");
    let version: i64 = raw
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(version, 3);
    drop(raw);
    std::fs::remove_dir_all(&root).ok();
}

fn catalog(id: &str, label: &str) -> openpeaks_core::model::CatalogModel {
    openpeaks_core::model::CatalogModel {
        id: id.to_owned(),
        label: label.to_owned(),
    }
}

#[test]
fn models_start_with_the_two_seeded_models_and_choices_are_kept_across_refreshes() {
    use openpeaks_core::store::ModelOption;

    let store = Store::open_in_memory().expect("memory store");
    let seeded = store.list_models().expect("seeded");
    assert_eq!(
        seeded,
        vec![
            ModelOption {
                provider: ModelProvider::Anthropic,
                id: "claude-opus-5-5".into(),
                label: "Claude Opus 5.5".into(),
                enabled: true,
                listed: true,
            },
            ModelOption {
                provider: ModelProvider::OpenAiCodex,
                id: "gpt-6.2-sol".into(),
                label: "GPT-6.2 Sol".into(),
                enabled: true,
                listed: true,
            },
        ]
    );

    // A refresh lists one new model and drops the seeded one; the new one
    // starts off, and the seeded choice survives while it is still on.
    store
        .save_model_list(
            ModelProvider::Anthropic,
            &[
                catalog("claude-opus-5-6", "Claude Opus 5.6"),
                catalog("claude-haiku-5-5", "Claude Haiku 5.5"),
            ],
        )
        .expect("save list");
    let listed = store.list_models().expect("after refresh");
    let anthropic: Vec<&ModelOption> = listed
        .iter()
        .filter(|model| model.provider == ModelProvider::Anthropic)
        .collect();
    assert_eq!(
        anthropic
            .iter()
            .map(|model| (model.id.as_str(), model.enabled, model.listed))
            .collect::<Vec<_>>(),
        vec![
            ("claude-opus-5-6", false, true),
            ("claude-haiku-5-5", false, true),
            ("claude-opus-5-5", true, false),
        ]
    );

    // Turning the delisted model off removes it; turning on a listed one sticks.
    store
        .set_model_enabled(ModelProvider::Anthropic, "claude-opus-5-5", false)
        .expect("turn off");
    store
        .set_model_enabled(ModelProvider::Anthropic, "claude-haiku-5-5", true)
        .expect("turn on");
    let listed = store.list_models().expect("after toggle");
    let anthropic: Vec<&ModelOption> = listed
        .iter()
        .filter(|model| model.provider == ModelProvider::Anthropic)
        .collect();
    assert_eq!(
        anthropic
            .iter()
            .map(|model| (model.id.as_str(), model.enabled))
            .collect::<Vec<_>>(),
        vec![("claude-opus-5-6", false), ("claude-haiku-5-5", true),]
    );

    // A refresh with the same IDs keeps both choices and updates labels.
    store
        .save_model_list(
            ModelProvider::Anthropic,
            &[
                catalog("claude-opus-5-6", "Claude Opus 5.6 (new)"),
                catalog("claude-haiku-5-5", "Claude Haiku 5.5"),
            ],
        )
        .expect("re-save list");
    let listed = store.list_models().expect("after re-save");
    let haiku = listed
        .iter()
        .find(|model| model.id == "claude-haiku-5-5")
        .expect("haiku kept");
    assert!(haiku.enabled && haiku.listed);
    let opus = listed
        .iter()
        .find(|model| model.id == "claude-opus-5-6")
        .expect("opus listed");
    assert!(!opus.enabled);
    assert_eq!(opus.label, "Claude Opus 5.6 (new)");

    // Same model id under the other provider is a separate row.
    assert!(
        store
            .require_model_enabled(ModelProvider::OpenAiCodex, "gpt-6.2-sol")
            .is_ok()
    );
    assert!(
        store
            .require_model_enabled(ModelProvider::OpenAiCodex, "claude-haiku-5-5")
            .is_err()
    );
    assert!(
        store
            .require_model_enabled(ModelProvider::Anthropic, "claude-opus-5-6")
            .is_err()
    );
    assert_eq!(
        store
            .set_model_enabled(ModelProvider::Anthropic, "missing", true)
            .unwrap_err(),
        CoreError::NotFound("model".into())
    );
}

#[test]
fn v2_database_migrates_tasks_to_their_providers_model_and_ignores_a_new_provider() {
    let root = std::env::temp_dir().join(format!(
        "openpeaks-store-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let path = root.join("v2.db");
    {
        std::fs::create_dir_all(&root).expect("temp dir");
        let conn = rusqlite::Connection::open(&path).expect("v2 file");
        let v1_schema =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/store/mod.rs"))
                .expect("store source");
        let start = v1_schema
            .find("const SCHEMA_V1: &str = r#\"")
            .expect("v1 marker")
            + "const SCHEMA_V1: &str = r#\"".len();
        let end = v1_schema[start..].find("\"#;").expect("v1 end") + start;
        conn.execute_batch(&v1_schema[start..end])
            .expect("v1 schema");
        conn.execute_batch(
            "ALTER TABLE tasks ADD COLUMN athlete_ids TEXT NOT NULL DEFAULT '[]';
             ALTER TABLE messages ADD COLUMN athletes TEXT NOT NULL DEFAULT '[]';
             PRAGMA user_version = 2;",
        )
        .expect("v2 schema");
        conn.execute_batch(
            "INSERT INTO tasks (id, project_id, title, prompt, provider, schedule, enabled,
                                next_run_at, created_at, updated_at)
             VALUES
               ('a', NULL, 'A', 'P', 'anthropic',
                '{\"recurrence\":{\"type\":\"daily\"},\"time\":\"09:00\",\"time_zone\":\"UTC\"}',
                1, NULL, 1000, 1000),
               ('b', NULL, 'B', 'P', 'openai-codex',
                '{\"recurrence\":{\"type\":\"daily\"},\"time\":\"09:00\",\"time_zone\":\"UTC\"}',
                1, NULL, 1000, 1000);",
        )
        .expect("seed v2 tasks");
    }

    let store = Store::open(&path).expect("open v2 and migrate");
    let model_of = |id: &str| store.get_task(id).expect("task").input.model;
    assert_eq!(model_of("a"), "claude-opus-5-5");
    assert_eq!(model_of("b"), "gpt-6.2-sol");
    assert!(
        store
            .require_model_enabled(ModelProvider::Anthropic, "claude-opus-5-5")
            .is_ok()
    );
    assert!(
        store
            .require_model_enabled(ModelProvider::OpenAiCodex, "gpt-6.2-sol")
            .is_ok()
    );
    drop(store);

    let raw = rusqlite::Connection::open(&path).expect("raw reopen");
    let version: i64 = raw
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(version, 3);
    drop(raw);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn task_model_round_trips_through_save() {
    let store = Store::open_in_memory().expect("memory store");
    let mut input = task_input(daily(9, 0), true);
    input.provider = ModelProvider::OpenAiCodex;
    input.model = "gpt-6.2-mini".into();
    let task = store
        .create_task(&input, at("2026-01-01T00:00:00Z"))
        .expect("create");
    assert_eq!(
        store.get_task(&task.id).expect("get").input.model,
        "gpt-6.2-mini"
    );
    input.model = "gpt-6.2-sol".into();
    let updated = store
        .update_task(&task.id, &input, at("2026-01-02T00:00:00Z"))
        .expect("update");
    assert_eq!(updated.input.model, "gpt-6.2-sol");
}

#[test]
fn search_matches_artifact_kind_metrics_schedule_words_and_strips_markdown() {
    use openpeaks_core::analytics::{Bucket, DateRange, GroupBy, Metric, MetricQuery};
    use openpeaks_core::schedule::Recurrence;

    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let conversation = store
        .create_conversation(Some(&project.id), None, ModelProvider::Anthropic, "Chat")
        .expect("conversation");
    store
        .append_message(
            &conversation.id,
            ChatRole::User,
            &[ContentBlock::Text {
                text: "# Heading\n**Bold** and `code` plus [link text](https://example.com) tail"
                    .to_owned(),
            }],
        )
        .expect("message");

    let metric_query = |metric| MetricQuery {
        athlete_ids: vec![1],
        metric,
        range: DateRange::LastDays { days: 7 },
        bucket: Bucket::Day,
        group_by: GroupBy::None,
        disciplines: Vec::new(),
    };
    let dashboard = ArtifactSpec::Dashboard {
        visuals: vec![Visual {
            title: "Fitness trend".to_owned(),
            view: VisualKind::Line,
            queries: vec![
                metric_query(Metric::CompletedTss),
                metric_query(Metric::Fitness),
            ],
            data: None,
            encoding: None,
        }],
    };
    let artifact = store
        .create_artifact(
            Some(&project.id),
            Some(&conversation.id),
            "Weekly board",
            &dashboard,
            &[resolved("Weekly board")],
            at("2026-01-04T00:00:00Z"),
        )
        .expect("artifact");

    let daily_task = store
        .create_task(
            &TaskInput {
                title: "Morning check".to_owned(),
                prompt: "Summarize".to_owned(),
                provider: ModelProvider::Anthropic,
                model: "claude-opus-5-5".into(),
                schedule: daily(9, 0),
                enabled: true,
                athlete_ids: Vec::new(),
                project_id: Some(project.id.clone()),
            },
            at("2026-01-03T00:00:00Z"),
        )
        .expect("daily task");
    let weekly_task = store
        .create_task(
            &TaskInput {
                title: "Review".to_owned(),
                prompt: "Check the week".to_owned(),
                provider: ModelProvider::Anthropic,
                model: "claude-opus-5-5".into(),
                schedule: schedule(
                    Recurrence::Weekly {
                        days: vec![chrono::Weekday::Mon, chrono::Weekday::Wed],
                    },
                    7,
                    30,
                ),
                enabled: true,
                athlete_ids: Vec::new(),
                project_id: Some(project.id.clone()),
            },
            at("2026-01-02T00:00:00Z"),
        )
        .expect("weekly task");

    for (query, expected_artifact) in [
        ("tss", true),
        ("completed tss", true),
        ("fitness", true),
        ("dashboard", true),
        ("chart", false),
    ] {
        let hits = store.search(query, 20).expect("artifact search");
        assert_eq!(
            hits.iter()
                .any(|hit| hit.kind == SearchKind::Artifact && hit.id == artifact.id),
            expected_artifact,
            "query {query}"
        );
        if expected_artifact {
            let hit = hits
                .iter()
                .find(|hit| hit.id == artifact.id)
                .expect("artifact hit");
            assert!(!hit.snippet.is_empty(), "query {query}");
        }
    }

    let hits = store.search("monday", 20).expect("weekday search");
    assert!(
        hits.iter()
            .any(|hit| hit.kind == SearchKind::Task && hit.id == weekly_task.id)
    );
    let hits = store.search("wed", 20).expect("short weekday search");
    assert!(
        hits.iter()
            .any(|hit| hit.kind == SearchKind::Task && hit.id == weekly_task.id)
    );
    let hits = store.search("daily", 20).expect("daily search");
    assert!(
        hits.iter()
            .any(|hit| hit.kind == SearchKind::Task && hit.id == daily_task.id)
    );
    let hits = store.search("weekly", 20).expect("weekly search");
    assert!(
        hits.iter()
            .any(|hit| hit.kind == SearchKind::Task && hit.id == weekly_task.id)
    );

    for query in ["heading", "bold", "code", "link text"] {
        let hits = store.search(query, 20).expect("markdown search");
        let hit = hits
            .iter()
            .find(|hit| hit.kind == SearchKind::Conversation && hit.id == conversation.id)
            .unwrap_or_else(|| panic!("conversation hit for {query}"));
        assert!(!hit.snippet.contains("**"), "{query}: {}", hit.snippet);
        assert!(!hit.snippet.contains('#'), "{query}: {}", hit.snippet);
        assert!(!hit.snippet.contains('`'), "{query}: {}", hit.snippet);
        assert!(
            !hit.snippet.contains("https://"),
            "{query}: {}",
            hit.snippet
        );
    }
}

#[test]
fn replace_artifact_data_writes_athlete_dashboard_spec_and_resolved_together() {
    use openpeaks_core::artifact::athlete_dashboard;
    use openpeaks_core::trainingpeaks::Athlete;

    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let created = at("2026-01-04T00:00:00Z");
    let artifact = store
        .create_artifact(
            Some(&project.id),
            None,
            "Athlete board",
            &chart_spec("source"),
            &[resolved("source")],
            created,
        )
        .expect("artifact");

    let roster = vec![
        Athlete {
            id: 42,
            display_name: "Ada".to_owned(),
        },
        Athlete {
            id: 7,
            display_name: "Grace".to_owned(),
        },
    ];
    let spec = athlete_dashboard(
        vec![visual("{{athlete}} Power trend")],
        athlete(7, "Grace"),
        &roster,
    )
    .expect("athlete dashboard");
    let data = vec![resolved("Grace Power trend")];
    let replaced_at = at("2026-01-05T12:00:00Z");
    let updated = store
        .replace_artifact_data(&artifact, &spec, &data, replaced_at)
        .expect("replace data");

    assert_eq!(updated.id, artifact.id);
    assert_eq!(updated.title, "Athlete board");
    assert_eq!(updated.version, artifact.version);
    assert_eq!(updated.spec, spec);
    assert_eq!(updated.resolved, data);
    assert_eq!(updated.resolved_at, replaced_at);
    assert_eq!(updated.updated_at, replaced_at);
    assert_eq!(updated.created_at, created);

    let fetched = store.get_artifact(&artifact.id).expect("get");
    assert_eq!(fetched, updated);
    assert_eq!(
        fetched.spec,
        ArtifactSpec::AthleteDashboard {
            athlete: athlete(7, "Grace"),
            visuals: vec![visual("{{athlete}} Power trend")],
        }
    );
    assert_eq!(fetched.resolved, data);

    let version = store
        .get_artifact_version(&artifact.id, artifact.version)
        .expect("version");
    assert_eq!(version.spec, spec);
    assert_eq!(version.resolved, data);
    assert_eq!(version.resolved_at, replaced_at);
}

#[test]
fn replace_artifact_data_rejects_stale_base_without_writing() {
    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let created = at("2026-01-04T00:00:00Z");
    let artifact = store
        .create_artifact(
            Some(&project.id),
            None,
            "Board",
            &chart_spec("v1"),
            &[resolved("v1")],
            created,
        )
        .expect("artifact");

    // Stale version: the artifact was updated after `base` was read.
    let stale_version = store
        .update_artifact(
            &artifact.id,
            "Board",
            &chart_spec("v2"),
            &[resolved("v2")],
            at("2026-01-05T00:00:00Z"),
        )
        .expect("update");
    let err = store
        .replace_artifact_data(
            &artifact,
            &artifact.spec,
            &[resolved("stale")],
            at("2026-01-06T00:00:00Z"),
        )
        .expect_err("stale version must conflict");
    assert!(matches!(err, CoreError::Conflict(_)), "{err:?}");
    let unchanged = store
        .get_artifact(&artifact.id)
        .expect("get after version conflict");
    assert_eq!(unchanged, stale_version);

    // Stale spec at the same version.
    let mut stale_spec = stale_version.clone();
    stale_spec.spec = chart_spec("other");
    let err = store
        .replace_artifact_data(
            &stale_spec,
            &stale_spec.spec,
            &[resolved("stale")],
            at("2026-01-07T00:00:00Z"),
        )
        .expect_err("stale spec must conflict");
    assert!(matches!(err, CoreError::Conflict(_)), "{err:?}");
    let unchanged = store
        .get_artifact(&artifact.id)
        .expect("get after spec conflict");
    assert_eq!(unchanged, stale_version);
}

#[test]
fn athlete_dashboard_round_trips_and_old_dashboard_json_still_parses() {
    use openpeaks_core::artifact::athlete_dashboard;
    use openpeaks_core::trainingpeaks::Athlete;

    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let roster = vec![Athlete {
        id: 42,
        display_name: "Ada".to_owned(),
    }];
    let spec = athlete_dashboard(
        vec![visual("{{athlete}} Load")],
        athlete(42, "Ada"),
        &roster,
    )
    .expect("athlete dashboard");
    let data = vec![resolved("Ada Load")];
    let created = at("2026-01-04T00:00:00Z");
    let artifact = store
        .create_artifact(Some(&project.id), None, "Ada board", &spec, &data, created)
        .expect("create");

    let fetched = store.get_artifact(&artifact.id).expect("get");
    assert_eq!(fetched.spec, spec);
    assert_eq!(fetched.resolved, data);
    assert!(matches!(
        fetched.spec,
        ArtifactSpec::AthleteDashboard { .. }
    ));

    let listed = store.list_artifacts(Some(&project.id)).expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, artifact.id);
    assert_eq!(listed[0].spec, spec);
    assert_eq!(listed[0].resolved, data);

    let json = serde_json::to_value(&spec).expect("serialize");
    assert_eq!(json["kind"], "athlete_dashboard");
    let round_trip: ArtifactSpec = serde_json::from_value(json).expect("deserialize");
    assert_eq!(round_trip, spec);

    let old: ArtifactSpec = serde_json::from_str(
        r#"{"kind":"dashboard","visuals":[{"title":"Old board","view":"line"}]}"#,
    )
    .expect("old dashboard json");
    assert_eq!(
        old,
        ArtifactSpec::Dashboard {
            visuals: vec![Visual {
                title: "Old board".to_owned(),
                view: VisualKind::Line,
                queries: Vec::new(),
                data: None,
                encoding: None,
            }],
        }
    );
}

#[test]
fn search_finds_athlete_dashboard_by_bound_visual_title_without_placeholder() {
    use openpeaks_core::artifact::athlete_dashboard;
    use openpeaks_core::trainingpeaks::Athlete;

    let store = Store::open_in_memory().expect("memory store");
    let project = store
        .create_project(&project_input("Project", ""))
        .expect("project");
    let roster = vec![Athlete {
        id: 42,
        display_name: "Ada".to_owned(),
    }];
    let spec = athlete_dashboard(
        vec![visual("{{athlete}} Threshold Power")],
        athlete(42, "Ada"),
        &roster,
    )
    .expect("athlete dashboard");
    let artifact = store
        .create_artifact(
            Some(&project.id),
            None,
            "Season Review",
            &spec,
            &[resolved("Ada Threshold Power")],
            at("2026-01-04T00:00:00Z"),
        )
        .expect("artifact");

    let by_title = store.search("season", 20).expect("search title");
    let hit = by_title
        .iter()
        .find(|hit| hit.kind == SearchKind::Artifact && hit.id == artifact.id)
        .expect("hit by title");
    assert_eq!(hit.snippet, "");
    assert_eq!(hit.context, "Dashboard · Ada");

    let by_visual = store.search("threshold", 20).expect("search visual title");
    let hit = by_visual
        .iter()
        .find(|hit| hit.kind == SearchKind::Artifact && hit.id == artifact.id)
        .expect("hit by visual title");
    assert!(
        hit.snippet.contains("Ada Threshold Power"),
        "{}",
        hit.snippet
    );
    assert!(!hit.snippet.contains("{{athlete}}"), "{}", hit.snippet);

    let by_bound_athlete = store
        .search("ada threshold", 20)
        .expect("search bound title");
    let hit = by_bound_athlete
        .iter()
        .find(|hit| hit.kind == SearchKind::Artifact && hit.id == artifact.id)
        .expect("hit by bound title");
    assert!(!hit.snippet.contains("{{athlete}}"), "{}", hit.snippet);

    let placeholder = store.search("{{athlete}}", 20).expect("search placeholder");
    assert!(
        !placeholder
            .iter()
            .any(|hit| hit.kind == SearchKind::Artifact && hit.id == artifact.id)
    );
}
