//! Local SQLite store for projects, conversations, artifacts and tasks.
//!
//! One file in the app data directory. Every mutation is a transaction; every
//! read-back is typed. Callers never see SQL or rusqlite types.

mod types;

pub use types::*;

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc, Weekday};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use crate::artifact::{ArtifactSpec, ResolvedVisual, bound_visuals};
use crate::error::CoreError;
use crate::model::chat::{ChatRole, ContentBlock};
use crate::model::{CatalogModel, ModelProvider};
use crate::schedule::Schedule;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const SCHEMA_V1: &str = r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    instructions TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE project_athletes (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    athlete_id INTEGER NOT NULL,
    display_name TEXT NOT NULL,
    PRIMARY KEY (project_id, athlete_id)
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

CREATE INDEX idx_conversations_project ON conversations(project_id);
CREATE INDEX idx_artifacts_project ON artifacts(project_id);
CREATE INDEX idx_artifacts_conversation ON artifacts(conversation_id);
CREATE INDEX idx_tasks_project ON tasks(project_id);
CREATE INDEX idx_task_runs_task ON task_runs(task_id, started_at);
CREATE INDEX idx_approvals_conversation ON approvals(conversation_id, created_at);

PRAGMA user_version = 1;
"#;

const SCHEMA_V2: &str = r#"
ALTER TABLE tasks ADD COLUMN athlete_ids TEXT NOT NULL DEFAULT '[]';
ALTER TABLE messages ADD COLUMN athletes TEXT NOT NULL DEFAULT '[]';
PRAGMA user_version = 2;
"#;

/// `models.position` is the provider's order; NULL when its latest list no
/// longer has the model. The two seeded models are the ones the app used
/// before models were selectable, so existing tasks ran on them.
const SCHEMA_V3: &str = r#"
CREATE TABLE models (
    provider TEXT NOT NULL,
    id TEXT NOT NULL,
    label TEXT NOT NULL,
    position INTEGER,
    enabled INTEGER NOT NULL,
    PRIMARY KEY (provider, id)
);
INSERT INTO models (provider, id, label, position, enabled) VALUES
    ('anthropic', 'claude-opus-5-5', 'Claude Opus 5.5', 0, 1),
    ('openai-codex', 'gpt-6.2-sol', 'GPT-6.2 Sol', 0, 1);
ALTER TABLE tasks ADD COLUMN model TEXT NOT NULL DEFAULT '';
UPDATE tasks SET model =
    CASE provider WHEN 'anthropic' THEN 'claude-opus-5-5' ELSE 'gpt-6.2-sol' END;
PRAGMA user_version = 3;
"#;

/// Handle to the open database. Cheap to share behind an `Arc`.
pub struct Store {
    conn: Mutex<Connection>,
    last_ms: Mutex<i64>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (creating if needed) the database at `path`, with its directory
    /// private to the user, and applies pending migrations.
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            create_private_dir(parent)?;
        }
        create_private_file(path)?;
        let mut conn = Connection::open(path).map_err(map_db)?;
        secure_file_permissions(path)?;
        configure(&conn)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            last_ms: Mutex::new(0),
        })
    }

    /// A private in-memory database (tests).
    pub fn open_in_memory() -> Result<Self, CoreError> {
        let mut conn = Connection::open_in_memory().map_err(map_db)?;
        configure(&conn)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            last_ms: Mutex::new(0),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, CoreError> {
        self.conn
            .lock()
            .map_err(|_| CoreError::Storage("store lock poisoned".into()))
    }

    /// Current wall-clock milliseconds, bumped to stay monotonic for methods
    /// that do not take an explicit timestamp.
    fn tick(&self) -> Result<DateTime<Utc>, CoreError> {
        let mut last = self
            .last_ms
            .lock()
            .map_err(|_| CoreError::Storage("store clock lock poisoned".into()))?;
        let now = Utc::now().timestamp_millis();
        let next = if now > *last { now } else { *last + 1 };
        *last = next;
        dt_from_ms(next)
    }

    // ----- models -----

    /// Every known model, by provider and then in the provider's own order.
    pub fn list_models(&self) -> Result<Vec<ModelOption>, CoreError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT provider, id, label, enabled, position IS NOT NULL
                 FROM models
                 ORDER BY provider, position IS NULL, position, label",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query([]).map_err(map_db)?;
        let mut models = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            let provider: String = row.get(0).map_err(map_db)?;
            models.push(ModelOption {
                provider: provider_from_db(&provider)?,
                id: row.get(1).map_err(map_db)?,
                label: row.get(2).map_err(map_db)?,
                enabled: row.get(3).map_err(map_db)?,
                listed: row.get(4).map_err(map_db)?,
            });
        }
        Ok(models)
    }

    /// Replaces `provider`'s list. On/off choices are kept, new models start
    /// off, and a missing model stays only while it is on.
    pub fn save_model_list(
        &self,
        provider: ModelProvider,
        models: &[CatalogModel],
    ) -> Result<(), CoreError> {
        let provider = provider_to_db(provider);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        tx.execute(
            "UPDATE models SET position = NULL WHERE provider = ?1",
            params![provider],
        )
        .map_err(map_db)?;
        for (position, model) in models.iter().enumerate() {
            tx.execute(
                "INSERT INTO models (provider, id, label, position, enabled)
                 VALUES (?1, ?2, ?3, ?4, 0)
                 ON CONFLICT (provider, id)
                 DO UPDATE SET label = excluded.label, position = excluded.position",
                params![provider, model.id, model.label, position as i64],
            )
            .map_err(map_db)?;
        }
        tx.execute(
            "DELETE FROM models WHERE provider = ?1 AND position IS NULL AND enabled = 0",
            params![provider],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)
    }

    pub fn set_model_enabled(
        &self,
        provider: ModelProvider,
        id: &str,
        enabled: bool,
    ) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE models SET enabled = ?1 WHERE provider = ?2 AND id = ?3",
                params![enabled, provider_to_db(provider), id],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("model".into()));
        }
        if !enabled {
            conn.execute(
                "DELETE FROM models
                 WHERE provider = ?1 AND id = ?2 AND position IS NULL",
                params![provider_to_db(provider), id],
            )
            .map_err(map_db)?;
        }
        Ok(())
    }

    /// Fails with `CoreError::Conflict` unless the coach has this model on.
    pub fn require_model_enabled(
        &self,
        provider: ModelProvider,
        id: &str,
    ) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let enabled: Option<bool> = conn
            .query_row(
                "SELECT enabled FROM models WHERE provider = ?1 AND id = ?2",
                params![provider_to_db(provider), id],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db)?;
        if enabled == Some(true) {
            Ok(())
        } else {
            Err(CoreError::Conflict(format!(
                "the model {id} is turned off in Settings"
            )))
        }
    }

    // ----- projects -----

    pub fn create_project(&self, input: &ProjectInput) -> Result<Project, CoreError> {
        let (name, instructions, athletes) = validate_project_input(input)?;
        let now = self.tick()?;
        let now_ms = ms(now);
        let id = new_id();
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        tx.execute(
            "INSERT INTO projects (id, name, instructions, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, instructions, now_ms, now_ms],
        )
        .map_err(map_db)?;
        insert_athletes(&tx, &id, &athletes)?;
        tx.commit().map_err(map_db)?;
        Ok(Project {
            id,
            name,
            instructions,
            athletes,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update_project(&self, id: &str, input: &ProjectInput) -> Result<Project, CoreError> {
        let (name, instructions, athletes) = validate_project_input(input)?;
        let now = self.tick()?;
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        let created_ms: Option<i64> = tx
            .query_row(
                "SELECT created_at FROM projects WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db)?;
        let created_ms = created_ms.ok_or_else(|| CoreError::NotFound("project".into()))?;
        tx.execute(
            "UPDATE projects SET name = ?1, instructions = ?2, updated_at = ?3 WHERE id = ?4",
            params![name, instructions, now_ms, id],
        )
        .map_err(map_db)?;
        tx.execute(
            "DELETE FROM project_athletes WHERE project_id = ?1",
            params![id],
        )
        .map_err(map_db)?;
        insert_athletes(&tx, id, &athletes)?;
        tx.commit().map_err(map_db)?;
        Ok(Project {
            id: id.to_owned(),
            name,
            instructions,
            athletes,
            created_at: dt_from_ms(created_ms)?,
            updated_at: now,
        })
    }

    pub fn delete_project(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("project".into()));
        }
        Ok(())
    }

    pub fn get_project(&self, id: &str) -> Result<Project, CoreError> {
        let conn = self.lock()?;
        fetch_project(&conn, id)?.ok_or_else(|| CoreError::NotFound("project".into()))
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, CoreError> {
        let conn = self.lock()?;
        let mut projects = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, instructions, created_at, updated_at
                     FROM projects
                     ORDER BY updated_at DESC, created_at DESC, rowid DESC",
                )
                .map_err(map_db)?;
            let mut rows = stmt.query([]).map_err(map_db)?;
            let mut projects = Vec::new();
            while let Some(row) = rows.next().map_err(map_db)? {
                projects.push(parse_project_row(row)?);
            }
            projects
        };
        for project in &mut projects {
            project.athletes = load_athletes(&conn, &project.id)?;
        }
        Ok(projects)
    }

    // ----- conversations -----

    /// `title` is stored as given; callers pass "New chat" or a derived title.
    pub fn create_conversation(
        &self,
        project_id: Option<&str>,
        task_id: Option<&str>,
        provider: ModelProvider,
        title: &str,
    ) -> Result<Conversation, CoreError> {
        let title = normalize_title(title);
        let now = self.tick()?;
        let now_ms = ms(now);
        let id = new_id();
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        if let Some(project_id) = project_id {
            require_exists(&tx, Entity::Project, project_id)?;
        }
        if let Some(task_id) = task_id {
            require_exists(&tx, Entity::Task, task_id)?;
        }
        tx.execute(
            "INSERT INTO conversations
                (id, project_id, task_id, title, provider, unread, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
            params![
                id,
                project_id,
                task_id,
                title,
                provider_to_db(provider),
                now_ms,
                now_ms
            ],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(Conversation {
            id,
            project_id: project_id.map(str::to_owned),
            task_id: task_id.map(str::to_owned),
            title,
            provider,
            unread: false,
            athletes: Vec::new(),
            created_at: now,
            updated_at: now,
        })
    }

    pub fn get_conversation(&self, id: &str) -> Result<Conversation, CoreError> {
        let conn = self.lock()?;
        fetch_conversation(&conn, id)?.ok_or_else(|| CoreError::NotFound("conversation".into()))
    }

    /// Most recently updated first. `Some(project_id)` lists that project only.
    pub fn list_conversations(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<Conversation>, CoreError> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        match project_id {
            Some(project_id) => {
                require_exists(&conn, Entity::Project, project_id)?;
                let mut stmt = conn
                    .prepare(
                        "SELECT id, project_id, task_id, title, provider, unread, created_at, updated_at
                         FROM conversations
                         WHERE project_id = ?1
                         ORDER BY updated_at DESC, rowid DESC",
                    )
                    .map_err(map_db)?;
                let mut rows = stmt.query(params![project_id]).map_err(map_db)?;
                while let Some(row) = rows.next().map_err(map_db)? {
                    out.push(parse_conversation_row(row)?);
                }
            }
            None => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, project_id, task_id, title, provider, unread, created_at, updated_at
                         FROM conversations
                         ORDER BY updated_at DESC, rowid DESC",
                    )
                    .map_err(map_db)?;
                let mut rows = stmt.query([]).map_err(map_db)?;
                while let Some(row) = rows.next().map_err(map_db)? {
                    out.push(parse_conversation_row(row)?);
                }
            }
        }
        for conversation in &mut out {
            conversation.athletes = load_first_message_athletes(&conn, &conversation.id)?;
        }
        Ok(out)
    }

    pub fn rename_conversation(&self, id: &str, title: &str) -> Result<Conversation, CoreError> {
        let title = normalize_title(title);
        let now = self.tick()?;
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE id = ?3",
                params![title, ms(now), id],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("conversation".into()));
        }
        fetch_conversation(&conn, id)?.ok_or_else(|| CoreError::NotFound("conversation".into()))
    }

    pub fn move_conversation(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> Result<Conversation, CoreError> {
        let now = self.tick()?;
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Conversation, id)?;
        if let Some(project_id) = project_id {
            require_exists(&tx, Entity::Project, project_id)?;
        }
        tx.execute(
            "UPDATE conversations SET project_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![project_id, ms(now), id],
        )
        .map_err(map_db)?;
        let conversation = fetch_conversation(&tx, id)?
            .ok_or_else(|| CoreError::NotFound("conversation".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(conversation)
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute("DELETE FROM conversations WHERE id = ?1", params![id])
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("conversation".into()));
        }
        Ok(())
    }

    pub fn set_conversation_unread(
        &self,
        id: &str,
        unread: bool,
    ) -> Result<Conversation, CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE conversations SET unread = ?1 WHERE id = ?2",
                params![unread as i64, id],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("conversation".into()));
        }
        fetch_conversation(&conn, id)?.ok_or_else(|| CoreError::NotFound("conversation".into()))
    }

    // ----- messages -----

    pub fn append_message(
        &self,
        conversation_id: &str,
        role: ChatRole,
        blocks: &[ContentBlock],
    ) -> Result<StoredMessage, CoreError> {
        self.append_message_with_athletes(conversation_id, role, blocks, &[])
    }

    pub fn append_message_with_athletes(
        &self,
        conversation_id: &str,
        role: ChatRole,
        blocks: &[ContentBlock],
        athletes: &[ProjectAthlete],
    ) -> Result<StoredMessage, CoreError> {
        let now = self.tick()?;
        let now_ms = ms(now);
        let blocks_json = to_json(blocks)?;
        let stored_blocks: Vec<ContentBlock> = from_json(&blocks_json)?;
        let athletes_json = to_json(athletes)?;
        let id = new_id();
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Conversation, conversation_id)?;
        let seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE conversation_id = ?1",
                params![conversation_id],
                |row| row.get(0),
            )
            .map_err(map_db)?;
        tx.execute(
            "INSERT INTO messages (id, conversation_id, seq, role, blocks, athletes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                conversation_id,
                seq,
                role_to_db(role),
                blocks_json,
                athletes_json,
                now_ms
            ],
        )
        .map_err(map_db)?;
        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now_ms, conversation_id],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(StoredMessage {
            id,
            conversation_id: conversation_id.to_owned(),
            seq,
            role,
            blocks: stored_blocks,
            athletes: athletes.to_vec(),
            created_at: now,
        })
    }

    pub fn list_messages(&self, conversation_id: &str) -> Result<Vec<StoredMessage>, CoreError> {
        let conn = self.lock()?;
        require_exists(&conn, Entity::Conversation, conversation_id)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, conversation_id, seq, role, blocks, created_at, athletes
                 FROM messages
                 WHERE conversation_id = ?1
                 ORDER BY seq ASC",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![conversation_id]).map_err(map_db)?;
        let mut messages = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            messages.push(parse_message_row(row)?);
        }
        Ok(messages)
    }

    // ----- artifacts -----

    pub fn create_artifact(
        &self,
        project_id: Option<&str>,
        conversation_id: Option<&str>,
        title: &str,
        spec: &ArtifactSpec,
        resolved: &[ResolvedVisual],
        now: DateTime<Utc>,
    ) -> Result<Artifact, CoreError> {
        let title = normalize_title(title);
        let spec_json = to_json(spec)?;
        let resolved_json = to_json(resolved)?;
        let now_ms = ms(now);
        let id = new_id();
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        if let Some(project_id) = project_id {
            require_exists(&tx, Entity::Project, project_id)?;
        }
        if let Some(conversation_id) = conversation_id {
            require_exists(&tx, Entity::Conversation, conversation_id)?;
        }
        tx.execute(
            "INSERT INTO artifacts
                (id, project_id, conversation_id, title, version, spec, resolved, resolved_at,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?7, ?7)",
            params![
                id,
                project_id,
                conversation_id,
                title,
                spec_json,
                resolved_json,
                now_ms
            ],
        )
        .map_err(map_db)?;
        tx.execute(
            "INSERT INTO artifact_versions
                (artifact_id, version, title, spec, resolved, resolved_at, created_at)
             VALUES (?1, 1, ?2, ?3, ?4, ?5, ?5)",
            params![id, title, spec_json, resolved_json, now_ms],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(Artifact {
            id,
            project_id: project_id.map(str::to_owned),
            conversation_id: conversation_id.map(str::to_owned),
            title,
            version: 1,
            spec: spec.clone(),
            resolved: resolved.to_vec(),
            resolved_at: now,
            created_at: now,
            updated_at: now,
        })
    }

    /// Stores a new version (version + 1) with its resolved data.
    pub fn update_artifact(
        &self,
        id: &str,
        title: &str,
        spec: &ArtifactSpec,
        resolved: &[ResolvedVisual],
        now: DateTime<Utc>,
    ) -> Result<Artifact, CoreError> {
        let title = normalize_title(title);
        let spec_json = to_json(spec)?;
        let resolved_json = to_json(resolved)?;
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        let current =
            fetch_artifact(&tx, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))?;
        let next_version = current.version + 1;
        tx.execute(
            "UPDATE artifacts
             SET title = ?1, version = ?2, spec = ?3, resolved = ?4, resolved_at = ?5,
                 updated_at = ?5
             WHERE id = ?6",
            params![title, next_version, spec_json, resolved_json, now_ms, id],
        )
        .map_err(map_db)?;
        tx.execute(
            "INSERT INTO artifact_versions
                (artifact_id, version, title, spec, resolved, resolved_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, next_version, title, spec_json, resolved_json, now_ms],
        )
        .map_err(map_db)?;
        let updated =
            fetch_artifact(&tx, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(updated)
    }

    /// Replaces the resolved data of the current version.
    pub fn set_artifact_resolved(
        &self,
        id: &str,
        resolved: &[ResolvedVisual],
        now: DateTime<Utc>,
    ) -> Result<Artifact, CoreError> {
        let base = self.get_artifact(id)?;
        self.replace_artifact_data(&base, &base.spec, resolved, now)
    }

    /// Replaces the spec and resolved data of the current version together
    /// (refresh, athlete switch). `base` is the artifact the data was computed
    /// from: if its version or spec changed since, nothing is written, so data
    /// never ends up under a spec it does not belong to.
    pub fn replace_artifact_data(
        &self,
        base: &Artifact,
        spec: &ArtifactSpec,
        resolved: &[ResolvedVisual],
        now: DateTime<Utc>,
    ) -> Result<Artifact, CoreError> {
        let id = base.id.as_str();
        let spec_json = to_json(spec)?;
        let resolved_json = to_json(resolved)?;
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        let current =
            fetch_artifact(&tx, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))?;
        if current.version != base.version || current.spec != base.spec {
            return Err(CoreError::Conflict(
                "the artifact changed while its data was loading".into(),
            ));
        }
        tx.execute(
            "UPDATE artifacts
             SET spec = ?1, resolved = ?2, resolved_at = ?3, updated_at = ?3
             WHERE id = ?4",
            params![spec_json, resolved_json, now_ms, id],
        )
        .map_err(map_db)?;
        tx.execute(
            "UPDATE artifact_versions
             SET spec = ?1, resolved = ?2, resolved_at = ?3
             WHERE artifact_id = ?4 AND version = ?5",
            params![spec_json, resolved_json, now_ms, id, current.version],
        )
        .map_err(map_db)?;
        let updated =
            fetch_artifact(&tx, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(updated)
    }

    pub fn get_artifact(&self, id: &str) -> Result<Artifact, CoreError> {
        let conn = self.lock()?;
        fetch_artifact(&conn, id)?.ok_or_else(|| CoreError::NotFound("artifact".into()))
    }

    pub fn get_artifact_version(&self, id: &str, version: u32) -> Result<Artifact, CoreError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.project_id, a.conversation_id, v.title, v.version, v.spec,
                        v.resolved, v.resolved_at, v.created_at
                 FROM artifact_versions v
                 JOIN artifacts a ON a.id = v.artifact_id
                 WHERE v.artifact_id = ?1 AND v.version = ?2",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![id, version]).map_err(map_db)?;
        match rows.next().map_err(map_db)? {
            Some(row) => {
                let artifact_id: String = row.get(0).map_err(map_db)?;
                let project_id: Option<String> = row.get(1).map_err(map_db)?;
                let conversation_id: Option<String> = row.get(2).map_err(map_db)?;
                let title: String = row.get(3).map_err(map_db)?;
                let version_i: i64 = row.get(4).map_err(map_db)?;
                let spec_json: String = row.get(5).map_err(map_db)?;
                let resolved_json: String = row.get(6).map_err(map_db)?;
                let resolved_at: i64 = row.get(7).map_err(map_db)?;
                let created_at: i64 = row.get(8).map_err(map_db)?;
                let version = u32::try_from(version_i)
                    .map_err(|_| CoreError::Storage("invalid stored version".into()))?;
                let resolved_at = dt_from_ms(resolved_at)?;
                let created_at = dt_from_ms(created_at)?;
                Ok(Artifact {
                    id: artifact_id,
                    project_id,
                    conversation_id,
                    title,
                    version,
                    spec: from_json(&spec_json)?,
                    resolved: from_json(&resolved_json)?,
                    resolved_at,
                    created_at,
                    updated_at: created_at,
                })
            }
            None => Err(CoreError::NotFound("artifact".into())),
        }
    }

    /// Most recently updated first. `Some(project_id)` lists that project only.
    pub fn list_artifacts(&self, project_id: Option<&str>) -> Result<Vec<Artifact>, CoreError> {
        let conn = self.lock()?;
        let mut out = Vec::new();
        match project_id {
            Some(project_id) => {
                require_exists(&conn, Entity::Project, project_id)?;
                let mut stmt = conn
                    .prepare(
                        "SELECT id, project_id, conversation_id, title, version, spec, resolved,
                                resolved_at, created_at, updated_at
                         FROM artifacts
                         WHERE project_id = ?1
                         ORDER BY updated_at DESC, rowid DESC",
                    )
                    .map_err(map_db)?;
                let mut rows = stmt.query(params![project_id]).map_err(map_db)?;
                while let Some(row) = rows.next().map_err(map_db)? {
                    out.push(parse_artifact_row(row)?);
                }
            }
            None => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, project_id, conversation_id, title, version, spec, resolved,
                                resolved_at, created_at, updated_at
                         FROM artifacts
                         ORDER BY updated_at DESC, rowid DESC",
                    )
                    .map_err(map_db)?;
                let mut rows = stmt.query([]).map_err(map_db)?;
                while let Some(row) = rows.next().map_err(map_db)? {
                    out.push(parse_artifact_row(row)?);
                }
            }
        }
        Ok(out)
    }

    pub fn list_conversation_artifacts(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<Artifact>, CoreError> {
        let conn = self.lock()?;
        require_exists(&conn, Entity::Conversation, conversation_id)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, project_id, conversation_id, title, version, spec, resolved,
                        resolved_at, created_at, updated_at
                 FROM artifacts
                 WHERE conversation_id = ?1
                 ORDER BY updated_at DESC, rowid DESC",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![conversation_id]).map_err(map_db)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            out.push(parse_artifact_row(row)?);
        }
        Ok(out)
    }

    pub fn delete_artifact(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute("DELETE FROM artifacts WHERE id = ?1", params![id])
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("artifact".into()));
        }
        Ok(())
    }

    // ----- tasks -----

    /// Validates the schedule and computes `next_run_at` from `now`.
    pub fn create_task(&self, input: &TaskInput, now: DateTime<Utc>) -> Result<Task, CoreError> {
        crate::schedule::validate_at(&input.schedule, now)?;
        let next_run_at = next_run_for(input, now);
        let id = new_id();
        let schedule_json = to_json(&input.schedule)?;
        let athlete_ids_json = to_json(&input.athlete_ids)?;
        let now_ms = ms(now);
        let next_ms = next_run_at.map(ms);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        if let Some(project_id) = &input.project_id {
            require_exists(&tx, Entity::Project, project_id)?;
        }
        tx.execute(
            "INSERT INTO tasks
                (id, project_id, title, prompt, provider, schedule, enabled, next_run_at,
                 created_at, updated_at, athlete_ids, model)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11)",
            params![
                id,
                input.project_id,
                input.title,
                input.prompt,
                provider_to_db(input.provider),
                schedule_json,
                input.enabled as i64,
                next_ms,
                now_ms,
                athlete_ids_json,
                input.model
            ],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(Task {
            id,
            input: input.clone(),
            next_run_at,
            last_run: None,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update_task(
        &self,
        id: &str,
        input: &TaskInput,
        now: DateTime<Utc>,
    ) -> Result<Task, CoreError> {
        crate::schedule::validate_at(&input.schedule, now)?;
        let next_run_at = next_run_for(input, now);
        let schedule_json = to_json(&input.schedule)?;
        let athlete_ids_json = to_json(&input.athlete_ids)?;
        let now_ms = ms(now);
        let next_ms = next_run_at.map(ms);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Task, id)?;
        if let Some(project_id) = &input.project_id {
            require_exists(&tx, Entity::Project, project_id)?;
        }
        tx.execute(
            "UPDATE tasks
             SET project_id = ?1, title = ?2, prompt = ?3, provider = ?4, schedule = ?5,
                 enabled = ?6, next_run_at = ?7, updated_at = ?8, athlete_ids = ?9,
                 model = ?10
             WHERE id = ?11",
            params![
                input.project_id,
                input.title,
                input.prompt,
                provider_to_db(input.provider),
                schedule_json,
                input.enabled as i64,
                next_ms,
                now_ms,
                athlete_ids_json,
                input.model,
                id
            ],
        )
        .map_err(map_db)?;
        let task = fetch_task(&tx, id)?.ok_or_else(|| CoreError::NotFound("task".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(task)
    }

    pub fn delete_task(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::NotFound("task".into()));
        }
        Ok(())
    }

    pub fn get_task(&self, id: &str) -> Result<Task, CoreError> {
        let conn = self.lock()?;
        fetch_task(&conn, id)?.ok_or_else(|| CoreError::NotFound("task".into()))
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>, CoreError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, project_id, title, prompt, provider, schedule, enabled,
                        next_run_at, created_at, updated_at, athlete_ids, model
                 FROM tasks
                 ORDER BY next_run_at IS NULL, next_run_at ASC, title ASC",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query([]).map_err(map_db)?;
        let mut tasks = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            let mut task = parse_task_row(row)?;
            task.last_run = latest_run(&conn, &task.id)?;
            tasks.push(task);
        }
        Ok(tasks)
    }

    /// Atomically starts a run for every enabled task whose `next_run_at` is
    /// due at `now`: creates the run as `Running`, advances `next_run_at` to
    /// the next occurrence strictly after `now` (`None` for a finished
    /// one-off), and returns `(task, run)` pairs to execute.
    pub fn start_due_runs(&self, now: DateTime<Utc>) -> Result<Vec<(Task, TaskRun)>, CoreError> {
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        let due = {
            let mut stmt = tx
                .prepare(
                    "SELECT id, project_id, title, prompt, provider, schedule, enabled,
                            next_run_at, created_at, updated_at, athlete_ids, model
                     FROM tasks
                     WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1
                     ORDER BY next_run_at ASC, title ASC, rowid ASC",
                )
                .map_err(map_db)?;
            let mut rows = stmt.query(params![now_ms]).map_err(map_db)?;
            let mut tasks = Vec::new();
            while let Some(row) = rows.next().map_err(map_db)? {
                tasks.push(parse_task_row(row)?);
            }
            tasks
        };
        let mut out = Vec::with_capacity(due.len());
        for mut task in due {
            let scheduled_for = task
                .next_run_at
                .ok_or_else(|| CoreError::Storage("due task is missing next_run_at".into()))?;
            let run = TaskRun {
                id: new_id(),
                task_id: task.id.clone(),
                conversation_id: None,
                scheduled_for,
                started_at: now,
                finished_at: None,
                status: RunStatus::Running,
                error: None,
            };
            tx.execute(
                "INSERT INTO task_runs
                    (id, task_id, conversation_id, scheduled_for, started_at, finished_at,
                     status, error)
                 VALUES (?1, ?2, NULL, ?3, ?4, NULL, ?5, NULL)",
                params![
                    run.id,
                    run.task_id,
                    ms(run.scheduled_for),
                    ms(run.started_at),
                    run_status_to_db(run.status)
                ],
            )
            .map_err(map_db)?;
            let next_run_at = crate::schedule::next_after(&task.input.schedule, now);
            tx.execute(
                "UPDATE tasks SET next_run_at = ?1, updated_at = ?2 WHERE id = ?3",
                params![next_run_at.map(ms), now_ms, task.id],
            )
            .map_err(map_db)?;
            task.next_run_at = next_run_at;
            task.updated_at = now;
            task.last_run = Some(run.clone());
            out.push((task, run));
        }
        tx.commit().map_err(map_db)?;
        Ok(out)
    }

    /// Starts a run for one task immediately, without changing `next_run_at`.
    pub fn start_task_run_now(
        &self,
        task_id: &str,
        now: DateTime<Utc>,
    ) -> Result<TaskRun, CoreError> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Task, task_id)?;
        let run = TaskRun {
            id: new_id(),
            task_id: task_id.to_owned(),
            conversation_id: None,
            scheduled_for: now,
            started_at: now,
            finished_at: None,
            status: RunStatus::Running,
            error: None,
        };
        tx.execute(
            "INSERT INTO task_runs
                (id, task_id, conversation_id, scheduled_for, started_at, finished_at,
                 status, error)
             VALUES (?1, ?2, NULL, ?3, ?4, NULL, ?5, NULL)",
            params![
                run.id,
                run.task_id,
                ms(run.scheduled_for),
                ms(run.started_at),
                run_status_to_db(run.status)
            ],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(run)
    }

    pub fn finish_task_run(
        &self,
        run_id: &str,
        status: RunStatus,
        conversation_id: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<TaskRun, CoreError> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::TaskRun, run_id)?;
        if let Some(conversation_id) = conversation_id {
            require_exists(&tx, Entity::Conversation, conversation_id)?;
        }
        tx.execute(
            "UPDATE task_runs
             SET finished_at = ?1, status = ?2, conversation_id = ?3, error = ?4
             WHERE id = ?5",
            params![
                ms(now),
                run_status_to_db(status),
                conversation_id,
                error,
                run_id
            ],
        )
        .map_err(map_db)?;
        let run =
            fetch_task_run(&tx, run_id)?.ok_or_else(|| CoreError::NotFound("task run".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(run)
    }

    /// Marks every run left `Running` as `Interrupted` (app startup after a quit
    /// or crash mid-run). Returns how many were marked.
    pub fn interrupt_running_runs(&self, now: DateTime<Utc>) -> Result<u32, CoreError> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE task_runs SET status = ?1, finished_at = ?2 WHERE status = ?3",
                params![
                    run_status_to_db(RunStatus::Interrupted),
                    ms(now),
                    run_status_to_db(RunStatus::Running)
                ],
            )
            .map_err(map_db)?;
        Ok(changed as u32)
    }

    /// Marks every approval left `Uploading` as `Unknown` (app startup after a
    /// quit or crash between starting an upload and recording its outcome).
    /// The upload may have reached TrainingPeaks, so it is never resent.
    /// Returns how many were marked.
    pub fn interrupt_uploading_approvals(&self, now: DateTime<Utc>) -> Result<u32, CoreError> {
        const ERROR: &str = "the app closed while the upload was in progress; check TrainingPeaks before uploading again";
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE approvals
                 SET status = ?1, error = ?2, updated_at = ?3
                 WHERE status = ?4",
                params![
                    approval_status_to_db(ApprovalStatus::Unknown),
                    ERROR,
                    ms(now),
                    approval_status_to_db(ApprovalStatus::Uploading)
                ],
            )
            .map_err(map_db)?;
        Ok(changed as u32)
    }

    /// Most recent first.
    pub fn list_task_runs(&self, task_id: &str, limit: u32) -> Result<Vec<TaskRun>, CoreError> {
        let conn = self.lock()?;
        require_exists(&conn, Entity::Task, task_id)?;
        let limit = limit.clamp(1, 200) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, task_id, conversation_id, scheduled_for, started_at, finished_at,
                        status, error
                 FROM task_runs
                 WHERE task_id = ?1
                 ORDER BY started_at DESC, rowid DESC
                 LIMIT ?2",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![task_id, limit]).map_err(map_db)?;
        let mut runs = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            runs.push(parse_task_run_row(row)?);
        }
        Ok(runs)
    }

    // ----- workout approvals -----

    pub fn create_approval(
        &self,
        conversation_id: &str,
        call_id: &str,
        proposal: &WorkoutProposal,
        now: DateTime<Utc>,
    ) -> Result<Approval, CoreError> {
        let proposal_json = to_json(proposal)?;
        let now_ms = ms(now);
        let id = new_id();
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Conversation, conversation_id)?;
        tx.execute(
            "INSERT INTO approvals
                (id, conversation_id, call_id, proposal, status, receipt, error, created_at,
                 updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6, ?6)",
            params![
                id,
                conversation_id,
                call_id,
                proposal_json,
                approval_status_to_db(ApprovalStatus::Pending),
                now_ms
            ],
        )
        .map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        Ok(Approval {
            id,
            conversation_id: conversation_id.to_owned(),
            call_id: call_id.to_owned(),
            proposal: proposal.clone(),
            status: ApprovalStatus::Pending,
            receipt: None,
            error: None,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn get_approval(&self, id: &str) -> Result<Approval, CoreError> {
        let conn = self.lock()?;
        fetch_approval(&conn, id)?.ok_or_else(|| CoreError::NotFound("approval".into()))
    }

    pub fn list_approvals(&self, conversation_id: &str) -> Result<Vec<Approval>, CoreError> {
        let conn = self.lock()?;
        require_exists(&conn, Entity::Conversation, conversation_id)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, conversation_id, call_id, proposal, status, receipt, error,
                        created_at, updated_at
                 FROM approvals
                 WHERE conversation_id = ?1
                 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![conversation_id]).map_err(map_db)?;
        let mut approvals = Vec::new();
        while let Some(row) = rows.next().map_err(map_db)? {
            approvals.push(parse_approval_row(row)?);
        }
        Ok(approvals)
    }

    /// Atomically moves a `Pending` or `Failed` approval to `Uploading`.
    /// Any other state fails with `CoreError::Conflict`; a second concurrent
    /// call cannot also begin.
    pub fn begin_approval(&self, id: &str, now: DateTime<Utc>) -> Result<Approval, CoreError> {
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Approval, id)?;
        let changed = tx
            .execute(
                "UPDATE approvals
                 SET status = ?1, error = NULL, updated_at = ?2
                 WHERE id = ?3 AND status IN (?4, ?5)",
                params![
                    approval_status_to_db(ApprovalStatus::Uploading),
                    now_ms,
                    id,
                    approval_status_to_db(ApprovalStatus::Pending),
                    approval_status_to_db(ApprovalStatus::Failed)
                ],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::Conflict(
                "the proposal can no longer be uploaded".into(),
            ));
        }
        let approval =
            fetch_approval(&tx, id)?.ok_or_else(|| CoreError::NotFound("approval".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(approval)
    }

    /// Stores the upload outcome: `Ok` -> `Uploaded` with receipt;
    /// `ReadbackMismatch`/`CreatedUnverified`/`Transport` -> `Unknown` (may
    /// have reached TrainingPeaks; never resend); any other error -> `Failed`.
    pub fn finish_approval(
        &self,
        id: &str,
        outcome: &UploadOutcome,
        now: DateTime<Utc>,
    ) -> Result<Approval, CoreError> {
        let now_ms = ms(now);
        let (status, receipt_json, error_text) = match outcome {
            Ok(receipt) => (ApprovalStatus::Uploaded, Some(to_json(receipt)?), None),
            Err(err) => {
                let unknown = matches!(
                    err,
                    CoreError::ReadbackMismatch { .. }
                        | CoreError::CreatedUnverified { .. }
                        | CoreError::Transport { .. }
                );
                (
                    if unknown {
                        ApprovalStatus::Unknown
                    } else {
                        ApprovalStatus::Failed
                    },
                    None,
                    Some(err.to_string()),
                )
            }
        };
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Approval, id)?;
        let changed = tx
            .execute(
                "UPDATE approvals
                 SET status = ?1, receipt = ?2, error = ?3, updated_at = ?4
                 WHERE id = ?5 AND status = ?6",
                params![
                    approval_status_to_db(status),
                    receipt_json,
                    error_text,
                    now_ms,
                    id,
                    approval_status_to_db(ApprovalStatus::Uploading)
                ],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::Conflict("the proposal is not uploading".into()));
        }
        let approval =
            fetch_approval(&tx, id)?.ok_or_else(|| CoreError::NotFound("approval".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(approval)
    }

    /// `Pending` -> `Rejected`; other states fail with `Conflict`.
    pub fn reject_approval(&self, id: &str, now: DateTime<Utc>) -> Result<Approval, CoreError> {
        let now_ms = ms(now);
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        require_exists(&tx, Entity::Approval, id)?;
        let changed = tx
            .execute(
                "UPDATE approvals
                 SET status = ?1, updated_at = ?2
                 WHERE id = ?3 AND status = ?4",
                params![
                    approval_status_to_db(ApprovalStatus::Rejected),
                    now_ms,
                    id,
                    approval_status_to_db(ApprovalStatus::Pending)
                ],
            )
            .map_err(map_db)?;
        if changed == 0 {
            return Err(CoreError::Conflict(
                "only a pending proposal can be rejected".into(),
            ));
        }
        let approval =
            fetch_approval(&tx, id)?.ok_or_else(|| CoreError::NotFound("approval".into()))?;
        tx.commit().map_err(map_db)?;
        Ok(approval)
    }

    // ----- search -----

    /// Case-insensitive substring search over projects, conversations (title
    /// and message text), artifacts and tasks. `%` and `_` are literal.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, CoreError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, 100) as usize;
        let pattern = format!("%{}%", escape_like(query));
        let needle = query.to_ascii_lowercase();
        let conn = self.lock()?;
        let mut hits = Vec::new();
        let mut seen: HashSet<(u8, String)> = HashSet::new();

        // Projects: name and instructions.
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, instructions, updated_at
                     FROM projects
                     WHERE name LIKE ?1 ESCAPE '\\' OR instructions LIKE ?1 ESCAPE '\\'
                     ORDER BY updated_at DESC, rowid DESC",
                )
                .map_err(map_db)?;
            let mut rows = stmt.query(params![pattern]).map_err(map_db)?;
            while let Some(row) = rows.next().map_err(map_db)? {
                let id: String = row.get(0).map_err(map_db)?;
                let name: String = row.get(1).map_err(map_db)?;
                let instructions: String = row.get(2).map_err(map_db)?;
                let updated_at: i64 = row.get(3).map_err(map_db)?;
                let snippet = if contains_ignore_case(&instructions, &needle) {
                    excerpt(&instructions, query)
                } else {
                    String::new()
                };
                if seen.insert((0, id.clone())) {
                    hits.push(SearchHit {
                        kind: SearchKind::Project,
                        id: id.clone(),
                        title: name,
                        snippet,
                        context: String::new(),
                        project_id: Some(id),
                        updated_at: dt_from_ms(updated_at)?,
                    });
                }
            }
        }

        // Conversations: title, or a text block in one of its messages.
        {
            let candidates = {
                let mut stmt = conn
                    .prepare(
                        "SELECT c.id, c.project_id, c.title, c.updated_at, p.name
                         FROM conversations c
                         LEFT JOIN projects p ON p.id = c.project_id
                         ORDER BY c.updated_at DESC, c.rowid DESC",
                    )
                    .map_err(map_db)?;
                let mut rows = stmt.query([]).map_err(map_db)?;
                let mut candidates = Vec::new();
                while let Some(row) = rows.next().map_err(map_db)? {
                    let id: String = row.get(0).map_err(map_db)?;
                    let project_id: Option<String> = row.get(1).map_err(map_db)?;
                    let title: String = row.get(2).map_err(map_db)?;
                    let updated_at: i64 = row.get(3).map_err(map_db)?;
                    let project_name: Option<String> = row.get(4).map_err(map_db)?;
                    candidates.push((id, project_id, title, updated_at, project_name));
                }
                candidates
            };
            for (id, project_id, title, updated_at, project_name) in candidates {
                let title_matched = contains_ignore_case(&title, &needle);
                let mut matching_text: Option<String> = None;
                {
                    let mut msg_stmt = conn
                        .prepare(
                            "SELECT blocks FROM messages
                             WHERE conversation_id = ?1
                             ORDER BY seq ASC",
                        )
                        .map_err(map_db)?;
                    let mut msg_rows = msg_stmt.query(params![id]).map_err(map_db)?;
                    while let Some(row) = msg_rows.next().map_err(map_db)? {
                        let blocks_json: String = row.get(0).map_err(map_db)?;
                        let blocks: Vec<ContentBlock> = from_json(&blocks_json)?;
                        for block in blocks {
                            if let ContentBlock::Text { text } = block
                                && contains_ignore_case(&text, &needle)
                            {
                                matching_text = Some(text);
                                break;
                            }
                        }
                        if matching_text.is_some() {
                            break;
                        }
                    }
                }
                if !title_matched && matching_text.is_none() {
                    continue;
                }
                if seen.insert((1, id.clone())) {
                    let snippet = matching_text
                        .as_deref()
                        .map(|text| excerpt(text, query))
                        .unwrap_or_default();
                    hits.push(SearchHit {
                        kind: SearchKind::Conversation,
                        id: id.clone(),
                        title: title.clone(),
                        snippet,
                        context: project_name.unwrap_or_default(),
                        project_id,
                        updated_at: dt_from_ms(updated_at)?,
                    });
                }
            }
        }

        // Artifacts: title, kind word, metric names and report markdown.
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, spec, updated_at
                     FROM artifacts
                     ORDER BY updated_at DESC, rowid DESC",
                )
                .map_err(map_db)?;
            let mut rows = stmt.query([]).map_err(map_db)?;
            while let Some(row) = rows.next().map_err(map_db)? {
                let id: String = row.get(0).map_err(map_db)?;
                let project_id: Option<String> = row.get(1).map_err(map_db)?;
                let title: String = row.get(2).map_err(map_db)?;
                let spec_json: String = row.get(3).map_err(map_db)?;
                let updated_at: i64 = row.get(4).map_err(map_db)?;
                let spec: ArtifactSpec = from_json(&spec_json)?;
                let (kind, markdown, context) = match &spec {
                    ArtifactSpec::Chart { .. } => ("chart", None, "Chart".to_owned()),
                    ArtifactSpec::Dashboard { .. } => ("dashboard", None, "Dashboard".to_owned()),
                    ArtifactSpec::AthleteDashboard { athlete, .. } => {
                        let name = athlete.display_name.trim();
                        let context = if name.is_empty() {
                            "Dashboard".to_owned()
                        } else {
                            format!("Dashboard · {name}")
                        };
                        ("dashboard", None, context)
                    }
                    ArtifactSpec::Report { markdown, .. } => {
                        ("report", Some(markdown.as_str()), "Report".to_owned())
                    }
                };
                let visuals = bound_visuals(&spec);
                let mut visual_titles = Vec::new();
                let mut metrics: Vec<String> = Vec::new();
                for visual in visuals.iter() {
                    if !visual.title.trim().is_empty() {
                        visual_titles.push(visual.title.clone());
                    }
                    for query in &visual.queries {
                        if let Ok(serde_json::Value::String(name)) =
                            serde_json::to_value(query.metric)
                            && !metrics.contains(&name)
                        {
                            metrics.push(name);
                        }
                    }
                }
                let markdown_plain = markdown.map(strip_markdown);
                let mut searchable = format!(
                    "{title} {kind} {} {}",
                    visual_titles.join(" "),
                    metrics
                        .iter()
                        .map(|name| format!("{name} {}", name.replace('_', " ")))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                if let Some(plain) = &markdown_plain {
                    searchable.push(' ');
                    searchable.push_str(plain);
                }
                if !contains_ignore_case(&searchable, &needle) {
                    continue;
                }
                let matched_metrics: Vec<String> = metrics
                    .iter()
                    .filter(|name| {
                        contains_ignore_case(name, &needle)
                            || contains_ignore_case(&name.replace('_', " "), &needle)
                    })
                    .map(|name| name.replace('_', " "))
                    .collect();
                let snippet = if let Some(plain) = &markdown_plain
                    && contains_ignore_case(plain, &needle)
                {
                    excerpt(plain, query)
                } else if let Some(visual_title) = visual_titles
                    .iter()
                    .find(|title| contains_ignore_case(title, &needle))
                {
                    excerpt(visual_title, query)
                } else if contains_ignore_case(kind, &needle) || !matched_metrics.is_empty() {
                    let mut parts = vec![kind.to_string()];
                    if !matched_metrics.is_empty() {
                        parts.push(matched_metrics.join(", "));
                    } else if !metrics.is_empty() {
                        parts.push(
                            metrics
                                .iter()
                                .map(|name| name.replace('_', " "))
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                    }
                    excerpt(&parts.join(" · "), query)
                } else {
                    String::new()
                };
                if seen.insert((2, id.clone())) {
                    hits.push(SearchHit {
                        kind: SearchKind::Artifact,
                        id: id.clone(),
                        title: title.clone(),
                        snippet,
                        context,
                        project_id,
                        updated_at: dt_from_ms(updated_at)?,
                    });
                }
            }
        }

        // Tasks: title, prompt and schedule description words.
        {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, prompt, schedule, updated_at
                     FROM tasks
                     ORDER BY updated_at DESC, rowid DESC",
                )
                .map_err(map_db)?;
            let mut rows = stmt.query([]).map_err(map_db)?;
            while let Some(row) = rows.next().map_err(map_db)? {
                let id: String = row.get(0).map_err(map_db)?;
                let project_id: Option<String> = row.get(1).map_err(map_db)?;
                let title: String = row.get(2).map_err(map_db)?;
                let prompt: String = row.get(3).map_err(map_db)?;
                let schedule_json: String = row.get(4).map_err(map_db)?;
                let updated_at: i64 = row.get(5).map_err(map_db)?;
                let schedule: Schedule = from_json(&schedule_json)?;
                let schedule_text = schedule_description(&schedule);
                let searchable = format!("{title} {prompt} {schedule_text}");
                if !contains_ignore_case(&searchable, &needle) {
                    continue;
                }
                let snippet = if contains_ignore_case(&prompt, &needle) {
                    excerpt(&prompt, query)
                } else if contains_ignore_case(&schedule_text, &needle) {
                    excerpt(&schedule_text, query)
                } else {
                    String::new()
                };
                if seen.insert((3, id.clone())) {
                    hits.push(SearchHit {
                        kind: SearchKind::Task,
                        id: id.clone(),
                        title: title.clone(),
                        snippet,
                        context: schedule_text,
                        project_id,
                        updated_at: dt_from_ms(updated_at)?,
                    });
                }
            }
        }

        for hit in &mut hits {
            if hit.snippet == hit.title {
                hit.snippet.clear();
            }
        }
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.updated_at));
        hits.truncate(limit);
        Ok(hits)
    }
}

// ----- filesystem and connection setup -----

fn create_private_dir(path: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(path)
            .map_err(|_| CoreError::Storage("failed to create data directory".into()))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
            .map_err(|_| CoreError::Storage("failed to create data directory".into()))
    }
}

fn create_private_file(path: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
        {
            Ok(_) => Ok(()),
            Err(_) => Err(CoreError::Storage("failed to create database file".into())),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn secure_file_permissions(path: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|_| CoreError::Storage("failed to set database permissions".into()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn configure(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(map_db)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(map_db)?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<(), CoreError> {
    let mut version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(map_db)?;
    if version < 1 {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        tx.execute_batch(SCHEMA_V1).map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        version = 1;
    }
    if version < 2 {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        tx.execute_batch(SCHEMA_V2).map_err(map_db)?;
        tx.commit().map_err(map_db)?;
        version = 2;
    }
    if version < 3 {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_db)?;
        tx.execute_batch(SCHEMA_V3).map_err(map_db)?;
        tx.commit().map_err(map_db)?;
    }
    Ok(())
}

// ----- error and encoding helpers -----

fn map_db(err: rusqlite::Error) -> CoreError {
    let detail = match err {
        rusqlite::Error::SqliteFailure(failure, _) => {
            format!("sqlite error {}", failure.extended_code)
        }
        rusqlite::Error::InvalidQuery => "invalid query".to_owned(),
        rusqlite::Error::ExecuteReturnedResults => "unexpected rows".to_owned(),
        _ => "database error".to_owned(),
    };
    CoreError::Storage(detail)
}

fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, CoreError> {
    serde_json::to_string(value)
        .map_err(|_| CoreError::Storage("failed to encode stored record".into()))
}

fn from_json<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, CoreError> {
    serde_json::from_str(value).map_err(|_| CoreError::Storage("invalid stored record".into()))
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn ms(value: DateTime<Utc>) -> i64 {
    value.timestamp_millis()
}

fn dt_from_ms(value: i64) -> Result<DateTime<Utc>, CoreError> {
    DateTime::from_timestamp_millis(value)
        .ok_or_else(|| CoreError::Storage("invalid timestamp in store".into()))
}

fn opt_dt_from_ms(value: Option<i64>) -> Result<Option<DateTime<Utc>>, CoreError> {
    value.map(dt_from_ms).transpose()
}

fn provider_to_db(provider: ModelProvider) -> &'static str {
    match provider {
        ModelProvider::Anthropic => "anthropic",
        ModelProvider::OpenAiCodex => "openai-codex",
    }
}

fn provider_from_db(value: &str) -> Result<ModelProvider, CoreError> {
    match value {
        "anthropic" => Ok(ModelProvider::Anthropic),
        "openai-codex" => Ok(ModelProvider::OpenAiCodex),
        _ => Err(CoreError::Storage("invalid stored provider".into())),
    }
}

fn role_to_db(role: ChatRole) -> &'static str {
    match role {
        ChatRole::User => "user",
        ChatRole::Assistant => "assistant",
    }
}

fn role_from_db(value: &str) -> Result<ChatRole, CoreError> {
    match value {
        "user" => Ok(ChatRole::User),
        "assistant" => Ok(ChatRole::Assistant),
        _ => Err(CoreError::Storage("invalid stored role".into())),
    }
}

fn run_status_to_db(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::Succeeded => "succeeded",
        RunStatus::Failed => "failed",
        RunStatus::Interrupted => "interrupted",
    }
}

fn run_status_from_db(value: &str) -> Result<RunStatus, CoreError> {
    match value {
        "running" => Ok(RunStatus::Running),
        "succeeded" => Ok(RunStatus::Succeeded),
        "failed" => Ok(RunStatus::Failed),
        "interrupted" => Ok(RunStatus::Interrupted),
        _ => Err(CoreError::Storage("invalid stored run status".into())),
    }
}

fn approval_status_to_db(status: ApprovalStatus) -> &'static str {
    match status {
        ApprovalStatus::Pending => "pending",
        ApprovalStatus::Uploading => "uploading",
        ApprovalStatus::Uploaded => "uploaded",
        ApprovalStatus::Rejected => "rejected",
        ApprovalStatus::Failed => "failed",
        ApprovalStatus::Unknown => "unknown",
    }
}

fn approval_status_from_db(value: &str) -> Result<ApprovalStatus, CoreError> {
    match value {
        "pending" => Ok(ApprovalStatus::Pending),
        "uploading" => Ok(ApprovalStatus::Uploading),
        "uploaded" => Ok(ApprovalStatus::Uploaded),
        "rejected" => Ok(ApprovalStatus::Rejected),
        "failed" => Ok(ApprovalStatus::Failed),
        "unknown" => Ok(ApprovalStatus::Unknown),
        _ => Err(CoreError::Storage("invalid stored approval status".into())),
    }
}

fn normalize_title(title: &str) -> String {
    let trimmed = title.trim();
    let title = if trimmed.is_empty() {
        "New chat"
    } else {
        trimmed
    };
    title.chars().take(200).collect()
}

fn validate_project_input(
    input: &ProjectInput,
) -> Result<(String, String, Vec<ProjectAthlete>), CoreError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CoreError::Config("project name cannot be empty".into()));
    }
    if name.chars().count() > 200 {
        return Err(CoreError::Config(
            "project name cannot exceed 200 characters".into(),
        ));
    }
    let mut seen = HashSet::new();
    let mut athletes = Vec::with_capacity(input.athletes.len());
    for athlete in &input.athletes {
        if seen.insert(athlete.athlete_id) {
            athletes.push(athlete.clone());
        }
    }
    Ok((name.to_owned(), input.instructions.clone(), athletes))
}

fn next_run_for(input: &TaskInput, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if input.enabled {
        crate::schedule::next_after(&input.schedule, now)
    } else {
        None
    }
}

// ----- existence and row helpers -----

#[derive(Clone, Copy)]
enum Entity {
    Project,
    Conversation,
    Task,
    TaskRun,
    Approval,
}

impl Entity {
    fn table(self) -> &'static str {
        match self {
            Entity::Project => "projects",
            Entity::Conversation => "conversations",
            Entity::Task => "tasks",
            Entity::TaskRun => "task_runs",
            Entity::Approval => "approvals",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Entity::Project => "project",
            Entity::Conversation => "conversation",
            Entity::Task => "task",
            Entity::TaskRun => "task run",
            Entity::Approval => "approval",
        }
    }
}

fn require_exists(conn: &Connection, entity: Entity, id: &str) -> Result<(), CoreError> {
    let sql = format!("SELECT 1 FROM {} WHERE id = ?1", entity.table());
    let found: Option<i64> = conn
        .query_row(&sql, params![id], |row| row.get(0))
        .optional()
        .map_err(map_db)?;
    if found.is_some() {
        Ok(())
    } else {
        Err(CoreError::NotFound(entity.kind().into()))
    }
}

fn insert_athletes(
    conn: &Connection,
    project_id: &str,
    athletes: &[ProjectAthlete],
) -> Result<(), CoreError> {
    let mut stmt = conn
        .prepare(
            "INSERT INTO project_athletes (project_id, athlete_id, display_name)
             VALUES (?1, ?2, ?3)",
        )
        .map_err(map_db)?;
    for athlete in athletes {
        stmt.execute(params![
            project_id,
            athlete.athlete_id as i64,
            athlete.display_name
        ])
        .map_err(map_db)?;
    }
    Ok(())
}

fn load_athletes(conn: &Connection, project_id: &str) -> Result<Vec<ProjectAthlete>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT athlete_id, display_name
             FROM project_athletes
             WHERE project_id = ?1
             ORDER BY rowid ASC",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![project_id]).map_err(map_db)?;
    let mut athletes = Vec::new();
    while let Some(row) = rows.next().map_err(map_db)? {
        let athlete_id: i64 = row.get(0).map_err(map_db)?;
        let display_name: String = row.get(1).map_err(map_db)?;
        let athlete_id = u64::try_from(athlete_id)
            .map_err(|_| CoreError::Storage("invalid stored athlete id".into()))?;
        athletes.push(ProjectAthlete {
            athlete_id,
            display_name,
        });
    }
    Ok(athletes)
}

fn parse_project_row(row: &Row<'_>) -> Result<Project, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let name: String = row.get(1).map_err(map_db)?;
    let instructions: String = row.get(2).map_err(map_db)?;
    let created_at = dt_from_ms(row.get(3).map_err(map_db)?)?;
    let updated_at = dt_from_ms(row.get(4).map_err(map_db)?)?;
    Ok(Project {
        id,
        name,
        instructions,
        athletes: Vec::new(),
        created_at,
        updated_at,
    })
}

fn fetch_project(conn: &Connection, id: &str) -> Result<Option<Project>, CoreError> {
    let project = {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, instructions, created_at, updated_at
                 FROM projects WHERE id = ?1",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![id]).map_err(map_db)?;
        match rows.next().map_err(map_db)? {
            Some(row) => Some(parse_project_row(row)?),
            None => None,
        }
    };
    match project {
        Some(mut project) => {
            project.athletes = load_athletes(conn, &project.id)?;
            Ok(Some(project))
        }
        None => Ok(None),
    }
}

fn parse_conversation_row(row: &Row<'_>) -> Result<Conversation, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let project_id: Option<String> = row.get(1).map_err(map_db)?;
    let task_id: Option<String> = row.get(2).map_err(map_db)?;
    let title: String = row.get(3).map_err(map_db)?;
    let provider_raw: String = row.get(4).map_err(map_db)?;
    let provider = provider_from_db(&provider_raw)?;
    let unread: i64 = row.get(5).map_err(map_db)?;
    let created_at = dt_from_ms(row.get(6).map_err(map_db)?)?;
    let updated_at = dt_from_ms(row.get(7).map_err(map_db)?)?;
    Ok(Conversation {
        id,
        project_id,
        task_id,
        title,
        provider,
        unread: unread != 0,
        athletes: Vec::new(),
        created_at,
        updated_at,
    })
}

/// Athletes attached to a conversation's first user message.
fn load_first_message_athletes(
    conn: &Connection,
    conversation_id: &str,
) -> Result<Vec<ProjectAthlete>, CoreError> {
    let athletes_json: Option<String> = conn
        .query_row(
            "SELECT athletes FROM messages
             WHERE conversation_id = ?1 AND role = 'user'
             ORDER BY seq ASC LIMIT 1",
            params![conversation_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_db)?;
    match athletes_json {
        Some(json) => from_json(&json),
        None => Ok(Vec::new()),
    }
}

fn fetch_conversation(conn: &Connection, id: &str) -> Result<Option<Conversation>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, project_id, task_id, title, provider, unread, created_at, updated_at
             FROM conversations WHERE id = ?1",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![id]).map_err(map_db)?;
    match rows.next().map_err(map_db)? {
        Some(row) => {
            let mut conversation = parse_conversation_row(row)?;
            conversation.athletes = load_first_message_athletes(conn, id)?;
            Ok(Some(conversation))
        }
        None => Ok(None),
    }
}

fn parse_message_row(row: &Row<'_>) -> Result<StoredMessage, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let conversation_id: String = row.get(1).map_err(map_db)?;
    let seq: i64 = row.get(2).map_err(map_db)?;
    let role_raw: String = row.get(3).map_err(map_db)?;
    let role = role_from_db(&role_raw)?;
    let blocks_json: String = row.get(4).map_err(map_db)?;
    let blocks: Vec<ContentBlock> = from_json(&blocks_json)?;
    let created_at = dt_from_ms(row.get(5).map_err(map_db)?)?;
    let athletes_json: String = row.get(6).map_err(map_db)?;
    let athletes: Vec<ProjectAthlete> = from_json(&athletes_json)?;
    Ok(StoredMessage {
        id,
        conversation_id,
        seq,
        role,
        blocks,
        athletes,
        created_at,
    })
}

fn parse_artifact_row(row: &Row<'_>) -> Result<Artifact, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let project_id: Option<String> = row.get(1).map_err(map_db)?;
    let conversation_id: Option<String> = row.get(2).map_err(map_db)?;
    let title: String = row.get(3).map_err(map_db)?;
    let version_raw: i64 = row.get(4).map_err(map_db)?;
    let version = u32::try_from(version_raw)
        .map_err(|_| CoreError::Storage("invalid stored version".into()))?;
    let spec_json: String = row.get(5).map_err(map_db)?;
    let resolved_json: String = row.get(6).map_err(map_db)?;
    let resolved_at = dt_from_ms(row.get(7).map_err(map_db)?)?;
    let created_at = dt_from_ms(row.get(8).map_err(map_db)?)?;
    let updated_at = dt_from_ms(row.get(9).map_err(map_db)?)?;
    Ok(Artifact {
        id,
        project_id,
        conversation_id,
        title,
        version,
        spec: from_json(&spec_json)?,
        resolved: from_json(&resolved_json)?,
        resolved_at,
        created_at,
        updated_at,
    })
}

fn fetch_artifact(conn: &Connection, id: &str) -> Result<Option<Artifact>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, project_id, conversation_id, title, version, spec, resolved,
                    resolved_at, created_at, updated_at
             FROM artifacts WHERE id = ?1",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![id]).map_err(map_db)?;
    match rows.next().map_err(map_db)? {
        Some(row) => Ok(Some(parse_artifact_row(row)?)),
        None => Ok(None),
    }
}

fn parse_task_row(row: &Row<'_>) -> Result<Task, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let project_id: Option<String> = row.get(1).map_err(map_db)?;
    let title: String = row.get(2).map_err(map_db)?;
    let prompt: String = row.get(3).map_err(map_db)?;
    let provider_raw: String = row.get(4).map_err(map_db)?;
    let provider = provider_from_db(&provider_raw)?;
    let schedule_json: String = row.get(5).map_err(map_db)?;
    let schedule: Schedule = from_json(&schedule_json)?;
    let enabled: i64 = row.get(6).map_err(map_db)?;
    let next_run_raw: Option<i64> = row.get(7).map_err(map_db)?;
    let next_run_at = opt_dt_from_ms(next_run_raw)?;
    let created_at = dt_from_ms(row.get(8).map_err(map_db)?)?;
    let updated_at = dt_from_ms(row.get(9).map_err(map_db)?)?;
    let athlete_ids_json: String = row.get(10).map_err(map_db)?;
    let athlete_ids: Vec<u64> = from_json(&athlete_ids_json)?;
    let model: String = row.get(11).map_err(map_db)?;
    Ok(Task {
        id,
        input: TaskInput {
            project_id,
            title,
            prompt,
            provider,
            model,
            schedule,
            enabled: enabled != 0,
            athlete_ids,
        },
        next_run_at,
        last_run: None,
        created_at,
        updated_at,
    })
}

fn fetch_task(conn: &Connection, id: &str) -> Result<Option<Task>, CoreError> {
    let task = {
        let mut stmt = conn
            .prepare(
                "SELECT id, project_id, title, prompt, provider, schedule, enabled,
                        next_run_at, created_at, updated_at, athlete_ids, model
                 FROM tasks WHERE id = ?1",
            )
            .map_err(map_db)?;
        let mut rows = stmt.query(params![id]).map_err(map_db)?;
        match rows.next().map_err(map_db)? {
            Some(row) => Some(parse_task_row(row)?),
            None => None,
        }
    };
    match task {
        Some(mut task) => {
            task.last_run = latest_run(conn, &task.id)?;
            Ok(Some(task))
        }
        None => Ok(None),
    }
}

fn parse_task_run_row(row: &Row<'_>) -> Result<TaskRun, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let task_id: String = row.get(1).map_err(map_db)?;
    let conversation_id: Option<String> = row.get(2).map_err(map_db)?;
    let scheduled_for = dt_from_ms(row.get(3).map_err(map_db)?)?;
    let started_at = dt_from_ms(row.get(4).map_err(map_db)?)?;
    let finished_raw: Option<i64> = row.get(5).map_err(map_db)?;
    let finished_at = opt_dt_from_ms(finished_raw)?;
    let status_raw: String = row.get(6).map_err(map_db)?;
    let status = run_status_from_db(&status_raw)?;
    let error: Option<String> = row.get(7).map_err(map_db)?;
    Ok(TaskRun {
        id,
        task_id,
        conversation_id,
        scheduled_for,
        started_at,
        finished_at,
        status,
        error,
    })
}

fn latest_run(conn: &Connection, task_id: &str) -> Result<Option<TaskRun>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, conversation_id, scheduled_for, started_at, finished_at,
                    status, error
             FROM task_runs
             WHERE task_id = ?1
             ORDER BY started_at DESC, rowid DESC
             LIMIT 1",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![task_id]).map_err(map_db)?;
    match rows.next().map_err(map_db)? {
        Some(row) => Ok(Some(parse_task_run_row(row)?)),
        None => Ok(None),
    }
}

fn fetch_task_run(conn: &Connection, id: &str) -> Result<Option<TaskRun>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, conversation_id, scheduled_for, started_at, finished_at,
                    status, error
             FROM task_runs WHERE id = ?1",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![id]).map_err(map_db)?;
    match rows.next().map_err(map_db)? {
        Some(row) => Ok(Some(parse_task_run_row(row)?)),
        None => Ok(None),
    }
}

fn parse_approval_row(row: &Row<'_>) -> Result<Approval, CoreError> {
    let id: String = row.get(0).map_err(map_db)?;
    let conversation_id: String = row.get(1).map_err(map_db)?;
    let call_id: String = row.get(2).map_err(map_db)?;
    let proposal_json: String = row.get(3).map_err(map_db)?;
    let status_raw: String = row.get(4).map_err(map_db)?;
    let status = approval_status_from_db(&status_raw)?;
    let receipt_json: Option<String> = row.get(5).map_err(map_db)?;
    let receipt = match receipt_json {
        Some(value) => Some(from_json(&value)?),
        None => None,
    };
    let error: Option<String> = row.get(6).map_err(map_db)?;
    let created_at = dt_from_ms(row.get(7).map_err(map_db)?)?;
    let updated_at = dt_from_ms(row.get(8).map_err(map_db)?)?;
    Ok(Approval {
        id,
        conversation_id,
        call_id,
        proposal: from_json(&proposal_json)?,
        status,
        receipt,
        error,
        created_at,
        updated_at,
    })
}

fn fetch_approval(conn: &Connection, id: &str) -> Result<Option<Approval>, CoreError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, conversation_id, call_id, proposal, status, receipt, error,
                    created_at, updated_at
             FROM approvals WHERE id = ?1",
        )
        .map_err(map_db)?;
    let mut rows = stmt.query(params![id]).map_err(map_db)?;
    match rows.next().map_err(map_db)? {
        Some(row) => Ok(Some(parse_approval_row(row)?)),
        None => Ok(None),
    }
}

// ----- search helpers -----

fn escape_like(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for ch in query.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_ascii_lowercase().contains(needle_lower)
}

fn schedule_description(schedule: &Schedule) -> String {
    let recurrence = match &schedule.recurrence {
        crate::schedule::Recurrence::Once { date } => format!("once on {date}"),
        crate::schedule::Recurrence::Daily => "daily".to_owned(),
        crate::schedule::Recurrence::Weekdays => "weekdays Monday to Friday".to_owned(),
        crate::schedule::Recurrence::Weekly { days } => {
            let names: Vec<&str> = days.iter().map(|day| weekday_name(*day)).collect();
            format!("weekly on {}", names.join(", "))
        }
        crate::schedule::Recurrence::Monthly { day } => format!("monthly on day {day}"),
    };
    format!(
        "{recurrence} at {} {}",
        schedule.time.format("%H:%M"),
        schedule.time_zone
    )
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn strip_markdown(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let without_heading = trimmed.trim_start_matches('#');
        let content = if without_heading.len() != trimmed.len() {
            without_heading.trim_start()
        } else {
            line
        };
        lines.push(content);
    }
    let joined = lines.join(" ");
    let chars: Vec<char> = joined.chars().collect();
    let mut linked = String::with_capacity(joined.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '!'
            && index + 1 < chars.len()
            && chars[index + 1] == '['
            && let Some((label, next)) = link_label(&chars, index + 1)
        {
            linked.push_str(&label);
            index = next;
            continue;
        }
        if chars[index] == '['
            && let Some((label, next)) = link_label(&chars, index)
        {
            linked.push_str(&label);
            index = next;
            continue;
        }
        linked.push(chars[index]);
        index += 1;
    }
    let stripped = linked.replace("**", "").replace("__", "");
    stripped.replace('`', "")
}

fn link_label(chars: &[char], open: usize) -> Option<(String, usize)> {
    let mut close = open + 1;
    while close < chars.len() && chars[close] != ']' {
        close += 1;
    }
    if close + 1 >= chars.len() || chars[close] != ']' || chars[close + 1] != '(' {
        return None;
    }
    let mut paren = close + 2;
    while paren < chars.len() && chars[paren] != ')' {
        paren += 1;
    }
    if paren >= chars.len() {
        return None;
    }
    let label: String = chars[open + 1..close].iter().collect();
    Some((label, paren + 1))
}

fn excerpt(text: &str, query: &str) -> String {
    const LIMIT: usize = 120;
    let plain = strip_markdown(text);
    let flat = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.len() <= LIMIT {
        return flat;
    }
    let lower = flat.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    let match_char = lower
        .find(&needle)
        .map(|byte_idx| flat[..byte_idx].chars().count())
        .unwrap_or(0);
    let match_len = needle.chars().count().clamp(1, LIMIT);
    let mut start = match_char.saturating_sub(LIMIT.saturating_sub(match_len) / 2);
    if start + LIMIT > chars.len() {
        start = chars.len() - LIMIT;
    }
    let end = start + LIMIT;
    let has_prefix = start > 0;
    let has_suffix = end < chars.len();
    let content_start = if has_prefix { start + 1 } else { start };
    let content_end = if has_suffix { end - 1 } else { end };
    let mut out = String::new();
    if has_prefix {
        out.push('…');
    }
    out.extend(&chars[content_start..content_end]);
    if has_suffix {
        out.push('…');
    }
    out
}
