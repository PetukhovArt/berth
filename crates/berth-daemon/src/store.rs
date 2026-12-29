//! SQLite persistence. Write volume is trivial (entity CRUD + status
//! changes), so a mutex-guarded connection is sufficient — no ORM, no
//! connection pool.

use anyhow::{Context, Result};
use berth_core::{
    Agent, AgentId, AgentKind, AgentStatus, ArchivedExternalSession, AttentionState, Backend,
    ContextFill, OrphanedSession, Project, ProjectId, PromptTrigger, StatusChange, TerminalId,
    TerminalTab, TriggerId, TriggerTarget, TriggerWhen, Workspace, WorkspaceId, Worktree,
    WorktreeId, DEFAULT_WORKSPACE_ID,
};
use rusqlite::OptionalExtension;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, Default)]
pub struct AgentOrigin<'a> {
    pub definition: Option<&'a str>,
    pub creation_source: Option<berth_core::SessionCreationSource>,
}

const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    "
    CREATE TABLE projects (
      id          TEXT PRIMARY KEY,
      name        TEXT NOT NULL,
      repo_path   TEXT NOT NULL UNIQUE,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL
    );
    CREATE TABLE worktrees (
      id          TEXT PRIMARY KEY,
      project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
      path        TEXT NOT NULL,
      branch      TEXT NOT NULL,
      is_main     INTEGER NOT NULL DEFAULT 0,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL,
      UNIQUE (project_id, path)
    );
    CREATE TABLE agents (
      id                TEXT PRIMARY KEY,
      worktree_id       TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
      name              TEXT NOT NULL,
      status            TEXT NOT NULL DEFAULT 'fresh',
      archived          INTEGER NOT NULL DEFAULT 0,
      claude_session_id TEXT,
      sort_order        INTEGER NOT NULL DEFAULT 0,
      created_at        INTEGER NOT NULL,
      status_changed_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE terminals (
      id          TEXT PRIMARY KEY,
      worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
      name        TEXT NOT NULL DEFAULT 'shell',
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL
    );
    CREATE TABLE ui_state (
      id    INTEGER PRIMARY KEY CHECK (id = 1),
      json  TEXT NOT NULL
    );
    ",
    // 2: project group dividers
    "
    ALTER TABLE projects ADD COLUMN divider_after INTEGER NOT NULL DEFAULT 0;
    ",
    // 3: divider labels
    "
    ALTER TABLE projects ADD COLUMN divider_label TEXT;
    ",
    // 4: agent kind (claude | codex); claude_session_id doubles as the
    // resume id for whichever kind the agent runs.
    "
    ALTER TABLE agents ADD COLUMN kind TEXT NOT NULL DEFAULT 'claude';
    ",
    // 5: pinned agents — the PIN feature was removed on 2026-08-28; the
    //    column stays (unread) rather than costing a table rebuild
    "
    ALTER TABLE agents ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
    ",
    // 6: pinned worktrees (same story as 5)
    "
    ALTER TABLE worktrees ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
    ",
    // 7: the leading divider — drawn above the whole list, owned by the
    // first project
    "
    ALTER TABLE projects ADD COLUMN divider_before INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE projects ADD COLUMN divider_before_label TEXT;
    ",
    // 8: per-worktree todo notes
    "
    CREATE TABLE todos (
      id          TEXT PRIMARY KEY,
      worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
      text        TEXT NOT NULL,
      done        INTEGER NOT NULL DEFAULT 0,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL
    );
    ",
    // 9: per-agent model/effort launch options (NULL = CLI default)
    "
    ALTER TABLE agents ADD COLUMN model TEXT;
    ALTER TABLE agents ADD COLUMN effort TEXT;
    ",
    // 10: todos gain a project scope — exactly one of project_id /
    // worktree_id is set. Table rebuild: SQLite can't relax the old
    // NOT NULL worktree_id in place. Existing rows stay worktree-owned.
    "
    CREATE TABLE todos_new (
      id          TEXT PRIMARY KEY,
      project_id  TEXT REFERENCES projects(id) ON DELETE CASCADE,
      worktree_id TEXT REFERENCES worktrees(id) ON DELETE CASCADE,
      text        TEXT NOT NULL,
      done        INTEGER NOT NULL DEFAULT 0,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL,
      CHECK ((project_id IS NULL) <> (worktree_id IS NULL))
    );
    INSERT INTO todos_new (id, worktree_id, text, done, sort_order, created_at)
      SELECT id, worktree_id, text, done, sort_order, created_at FROM todos;
    DROP TABLE todos;
    ALTER TABLE todos_new RENAME TO todos;
    ",
    // 11: when the agent was archived (orders the ARCHIVED group
    // newest-first; 0 for rows archived before this migration)
    "
    ALTER TABLE agents ADD COLUMN archived_at INTEGER NOT NULL DEFAULT 0;
    ",
    // 12: sessions created with the generated default name await one
    // agent-driven auto-title (`berth rename` from inside the CLI);
    // cleared by the first rename, user- or agent-made. Daemon-internal —
    // never leaves the store, so pre-existing rows defaulting to 0 simply
    // keep their names.
    "
    ALTER TABLE agents ADD COLUMN auto_title_pending INTEGER NOT NULL DEFAULT 0;
    ",
    // 13: workspaces — named project groups, exactly one open (`active`) at
    // a time. Every install gets the built-in 'default' workspace and all
    // pre-existing projects move into it. The new projects column stays
    // nullable (SQLite forbids a non-NULL default on an added REFERENCES
    // column); reads COALESCE to 'default'.
    "
    CREATE TABLE workspaces (
      id          TEXT PRIMARY KEY,
      name        TEXT NOT NULL UNIQUE,
      active      INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL
    );
    INSERT INTO workspaces (id, name, active, created_at) VALUES ('default', 'default', 1, 0);
    ALTER TABLE projects ADD COLUMN workspace_id TEXT REFERENCES workspaces(id);
    UPDATE projects SET workspace_id = 'default';
    ",
    // 14: workspaces are free-form groupings, so the same repo may be added
    // to any number of them — uniqueness moves from a global repo_path
    // constraint to (workspace, repo_path). Table rebuild: SQLite can't
    // drop the inline UNIQUE. Runs with foreign keys off (see migrate())
    // so the DROP doesn't cascade into worktrees/agents/terminals/todos.
    "
    CREATE TABLE projects_new (
      id          TEXT PRIMARY KEY,
      name        TEXT NOT NULL,
      repo_path   TEXT NOT NULL,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL,
      divider_after INTEGER NOT NULL DEFAULT 0,
      divider_label TEXT,
      divider_before INTEGER NOT NULL DEFAULT 0,
      divider_before_label TEXT,
      workspace_id TEXT REFERENCES workspaces(id)
    );
    INSERT INTO projects_new (id, name, repo_path, sort_order, created_at, divider_after, divider_label, divider_before, divider_before_label, workspace_id)
      SELECT id, name, repo_path, sort_order, created_at, divider_after, divider_label, divider_before, divider_before_label, workspace_id FROM projects;
    DROP TABLE projects;
    ALTER TABLE projects_new RENAME TO projects;
    CREATE UNIQUE INDEX projects_workspace_repo ON projects (COALESCE(workspace_id, 'default'), repo_path);
    ",
    // 15: todos are now "notes" everywhere — rename the table to match.
    "
    ALTER TABLE todos RENAME TO notes;
    ",
    // 16: per-worktree links — pull requests, tickets, docs. Worktree-only
    // (unlike notes): a link describes the branch's work, and a project's
    // links would be the same for every checkout.
    "
    CREATE TABLE links (
      id          TEXT PRIMARY KEY,
      worktree_id TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
      url         TEXT NOT NULL,
      sort_order  INTEGER NOT NULL DEFAULT 0,
      created_at  INTEGER NOT NULL
    );
    ",
    // 17: how far the user has read into a pull request's conversation.
    // Keyed by URL rather than worktree — the PR is the thing that grows
    // comments, it outlives the checkout, and the same one can be pinned to
    // more than one of them.
    "
    CREATE TABLE pr_seen (
      url      TEXT PRIMARY KEY,
      marker   TEXT NOT NULL,
      seen_at  INTEGER NOT NULL
    );
    ",
    // 18: project group dividers are gone (migrations 2, 3 and 7 added
    // them; 14 carried them through the table rebuild). Plain columns with
    // no index or constraint, so DROP COLUMN is enough.
    "
    ALTER TABLE projects DROP COLUMN divider_after;
    ALTER TABLE projects DROP COLUMN divider_label;
    ALTER TABLE projects DROP COLUMN divider_before;
    ALTER TABLE projects DROP COLUMN divider_before_label;
    ",
    // 19: a turn finished while nobody was looking (see `Agent::unseen`).
    // Set by `set_agent_status` on a live → finished flip, cleared by
    // `mark_agent_seen`, by leaving `finished`, and by archiving.
    "
    ALTER TABLE agents ADD COLUMN unseen INTEGER NOT NULL DEFAULT 0;
    ",
    // 20: the Claude Cloud session a row launched (`Agent::cloud_session_id`),
    // read off the `claude --cloud` spawn's output. Drives the attach /
    // teleport restart path; NULL for every local row.
    "
    ALTER TABLE agents ADD COLUMN cloud_session_id TEXT;
    ",
    // 21: notes are gone (migration 8 created them as `todos`, 10 gave them
    // a project scope, 15 renamed the table). Nothing else references the
    // table, so a plain DROP retires the feature and its rows.
    "
    DROP TABLE IF EXISTS notes;
    ",
    // 22: the PR URL that scopes a Claude AGENT created from an OPEN PRS
    // row. Nullable and request-driven: every existing AGENT remains an
    // ordinary session, while a PR-created one can rebuild its appended
    // system prompt after a daemon restart or RESUME.
    "
    ALTER TABLE agents ADD COLUMN pr_url TEXT;
    ",
    // 23: ORPHANED SESSIONS. Deleting a worktree cascades its agents away,
    // and the CLI session id went with them — the one key to a conversation
    // whose transcript the agent CLI still holds. Rows are copied here just
    // before that cascade. Keyed by the session id (that is what a resume
    // needs, and what the CLI's own transcript agrees on) and hung off the
    // project, not the worktree: the worktree is exactly the thing that
    // just stopped existing.
    "
    CREATE TABLE orphaned_sessions (
      session_id    TEXT PRIMARY KEY,
      project_id    TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
      kind          TEXT NOT NULL,
      name          TEXT NOT NULL,
      branch        TEXT NOT NULL,
      worktree_path TEXT NOT NULL,
      created_at    INTEGER NOT NULL,
      orphaned_at   INTEGER NOT NULL,
      resumed_at    INTEGER NOT NULL DEFAULT 0
    );
    ",
    // 24: archive marks on EXTERNAL SESSIONS, the conversations berth did
    // not start. Nothing else about them is stored: the transcript stays
    // the agent CLI's, and the key is the CLI and its own session id.
    "
    CREATE TABLE archived_external_sessions (
      kind        TEXT NOT NULL,
      session_id  TEXT NOT NULL,
      archived_at INTEGER NOT NULL,
      PRIMARY KEY (kind, session_id)
    );
    ",
    // 25: the last name the agent CLI itself gave the conversation (Claude
    // and Codex `/rename`). Only a change of it is a rename, so a name set
    // in berth afterwards survives the CLI repeating the old one.
    "
    ALTER TABLE agents ADD COLUMN cli_title TEXT;
    ",
    // 26: the same for a terminal, for the agent CLI a user started in it
    // by hand.
    "
    ALTER TABLE terminals ADD COLUMN cli_title TEXT;
    ",
    // 27: the conversation of the last Claude Code started in a terminal,
    // so a client can tie that conversation to the terminal after both exit.
    "
    ALTER TABLE terminals ADD COLUMN session_id TEXT;
    ",
    // 28: a pinned project's rank, lower first; NULL while not pinned.
    "
    ALTER TABLE projects ADD COLUMN pin_order INTEGER;
    ",
    "
    CREATE TABLE task_notes (
      worktree_id TEXT PRIMARY KEY REFERENCES worktrees(id) ON DELETE CASCADE,
      text        TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE project_setup (
      project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
      command    TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE prompt_triggers (
      id              TEXT PRIMARY KEY,
      name            TEXT NOT NULL,
      run_at          INTEGER,
      repeat_secs     INTEGER,
      webhook_secret  TEXT,
      target_agent    TEXT REFERENCES agents(id) ON DELETE CASCADE,
      target_worktree TEXT REFERENCES worktrees(id) ON DELETE CASCADE,
      agent_kind      TEXT,
      prompt          TEXT NOT NULL,
      last_fired_at   INTEGER,
      created_at      INTEGER NOT NULL
    );
    ",
    "
    ALTER TABLE agents ADD COLUMN acp_provider TEXT;
    CREATE TABLE acp_items (
      agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
      seq      INTEGER NOT NULL,
      item     TEXT NOT NULL,
      PRIMARY KEY (agent_id, seq)
    );
    ",
    "
    CREATE TABLE agent_routes (
      agent_id    TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      routed_from TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE hub_mention_cursor (
      hub_url TEXT PRIMARY KEY,
      seq     INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE channel_grants (
      channel     TEXT NOT NULL,
      agent_id    TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
      member      TEXT NOT NULL,
      member_name TEXT NOT NULL,
      PRIMARY KEY (channel, agent_id, member)
    );
    ",
    "
    CREATE TABLE hub_mention_pending (
      hub_url  TEXT NOT NULL,
      seq      INTEGER NOT NULL,
      member   TEXT NOT NULL,
      mention  TEXT NOT NULL,
      promoted INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (hub_url, seq, member)
    );
    CREATE TABLE channel_requests_posted (
      agent_id TEXT PRIMARY KEY,
      hub_url  TEXT NOT NULL,
      channel  TEXT NOT NULL,
      seq      INTEGER NOT NULL,
      member   TEXT NOT NULL,
      request  TEXT NOT NULL
    );
    ",
    "
    ALTER TABLE agents ADD COLUMN ended_at INTEGER NOT NULL DEFAULT 0;
    ",
    "
    ALTER TABLE agents ADD COLUMN backend TEXT;
    ",
    "
    CREATE TABLE embedded_hub_owner (
      id    INTEGER PRIMARY KEY CHECK (id = 1),
      token TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE channel_posts_pending (
      hub_url  TEXT NOT NULL,
      channel  TEXT NOT NULL,
      seq      INTEGER NOT NULL,
      agent_id TEXT NOT NULL,
      member   TEXT NOT NULL,
      title    TEXT NOT NULL,
      options  TEXT NOT NULL,
      PRIMARY KEY (hub_url, channel, seq)
    );
    ",
    "
    ALTER TABLE agents ADD COLUMN permission_mode TEXT;
    ",
    "
    CREATE TABLE limit_stops (
      agent_id     TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      since_ms     INTEGER NOT NULL,
      resets_at_ms INTEGER NOT NULL,
      message      TEXT NOT NULL,
      chat_seq     INTEGER
    );
    ",
    "
    CREATE TABLE hub_session (
      hub_url        TEXT PRIMARY KEY,
      session        TEXT NOT NULL,
      member         TEXT NOT NULL,
      pending        INTEGER NOT NULL,
      access_token   TEXT NOT NULL,
      access_expires INTEGER NOT NULL,
      refresh_token  TEXT NOT NULL,
      refreshed_at   INTEGER NOT NULL,
      created_at     INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE hub_projects (
      project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
      hub_key     TEXT NOT NULL,
      hub_project TEXT NOT NULL,
      PRIMARY KEY (project_id, hub_key)
    );
    ",
    "
    CREATE TABLE rule_dispatch_taken (
      hub_key  TEXT NOT NULL,
      key      TEXT NOT NULL,
      outcome  TEXT,
      taken_at INTEGER NOT NULL,
      PRIMARY KEY (hub_key, key)
    );
    ",
    "
    CREATE TABLE trigger_rules (
      trigger TEXT PRIMARY KEY,
      rule    TEXT NOT NULL,
      secret  TEXT
    );
    ",
    "
    CREATE TABLE rule_outbox (
      id        TEXT PRIMARY KEY,
      event     TEXT NOT NULL,
      queued_at INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE rule_outbox_by_hub (
      hub_key   TEXT NOT NULL,
      id        TEXT NOT NULL,
      event     TEXT NOT NULL,
      project   TEXT,
      queued_at INTEGER NOT NULL,
      PRIMARY KEY (hub_key, id)
    );
    INSERT INTO rule_outbox_by_hub (hub_key, id, event, queued_at)
      SELECT 'embedded', id, event, queued_at FROM rule_outbox;
    DROP TABLE rule_outbox;
    ALTER TABLE rule_outbox_by_hub RENAME TO rule_outbox;
    ",
    "
    CREATE TABLE hub_workspaces (
      workspace_id  TEXT NOT NULL,
      hub_key       TEXT NOT NULL,
      hub_workspace TEXT NOT NULL,
      PRIMARY KEY (workspace_id, hub_key)
    );
    ",
    "
    ALTER TABLE agents ADD COLUMN definition TEXT;
    ",
    "
    CREATE TABLE model_access_cache (
      hub_key    TEXT PRIMARY KEY,
      view       TEXT NOT NULL,
      fetched_at INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE agent_model_access (
      agent_id TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      hub_key  TEXT NOT NULL,
      account  TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE workspace_worktrees (
      id           TEXT PRIMARY KEY,
      workspace_id TEXT NOT NULL,
      branch       TEXT NOT NULL,
      dir          TEXT NOT NULL UNIQUE,
      created_at   INTEGER NOT NULL,
      UNIQUE (workspace_id, branch)
    );
    CREATE TABLE workspace_worktree_entries (
      workspace_worktree TEXT NOT NULL REFERENCES workspace_worktrees(id) ON DELETE CASCADE,
      project_id         TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
      name               TEXT NOT NULL,
      mode               TEXT NOT NULL,
      worktree_id        TEXT REFERENCES worktrees(id) ON DELETE CASCADE,
      position           INTEGER NOT NULL,
      PRIMARY KEY (workspace_worktree, project_id),
      UNIQUE (workspace_worktree, name)
    );
    CREATE UNIQUE INDEX workspace_worktree_entry_worktree
      ON workspace_worktree_entries (worktree_id) WHERE worktree_id IS NOT NULL;
    ",
    "
    CREATE TABLE machine_identity (
      id      INTEGER PRIMARY KEY CHECK (id = 1),
      machine TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE agent_usage (
      agent_id       TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
      session        TEXT NOT NULL,
      model          TEXT NOT NULL,
      input          INTEGER NOT NULL DEFAULT 0,
      output         INTEGER NOT NULL DEFAULT 0,
      cache_read     INTEGER NOT NULL DEFAULT 0,
      cache_write_5m INTEGER NOT NULL DEFAULT 0,
      cache_write_1h INTEGER NOT NULL DEFAULT 0,
      lease          TEXT,
      updated_at     INTEGER NOT NULL,
      reported_at    INTEGER,
      PRIMARY KEY (agent_id, session, model)
    );
    ",
    "
    CREATE TABLE machine_work_taken (
      hub_key  TEXT NOT NULL,
      id       TEXT NOT NULL,
      taken_at INTEGER NOT NULL,
      outcome  TEXT,
      PRIMARY KEY (hub_key, id)
    );
    ",
    "
    CREATE TABLE agent_placements (
      agent_id       TEXT PRIMARY KEY,
      hub_key        TEXT NOT NULL,
      work           TEXT NOT NULL,
      requester      TEXT NOT NULL,
      requester_name TEXT NOT NULL,
      isolation      TEXT NOT NULL
    );
    ",
    "ALTER TABLE agent_placements ADD COLUMN unattended INTEGER NOT NULL DEFAULT 0",
    "
    CREATE TABLE workspace_trackers (
      workspace_id TEXT PRIMARY KEY REFERENCES workspaces(id) ON DELETE CASCADE,
      binding      TEXT NOT NULL,
      updated_at   INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE agent_roles (
      agent_id TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      hub_key  TEXT NOT NULL,
      work     TEXT NOT NULL,
      role     TEXT NOT NULL,
      stage    TEXT,
      task     TEXT,
      report   TEXT,
      error    TEXT
    );
    CREATE INDEX agent_roles_work ON agent_roles (hub_key, work);
    ",
    "
    CREATE TABLE tracker_issues (
      workspace_id TEXT NOT NULL,
      key          TEXT NOT NULL,
      taken        INTEGER NOT NULL,
      state        TEXT NOT NULL,
      labeled      INTEGER NOT NULL,
      body_hash    TEXT NOT NULL,
      comments     INTEGER NOT NULL,
      updated_at   TEXT NOT NULL,
      PRIMARY KEY (workspace_id, key)
    );
    CREATE TABLE tracker_polls (
      workspace_id TEXT PRIMARY KEY,
      since        TEXT NOT NULL
    );
    ",
    "
    CREATE TABLE forge_merge_requests (
      key     TEXT PRIMARY KEY,
      project TEXT NOT NULL,
      number  INTEGER NOT NULL,
      memory  TEXT NOT NULL
    );
    CREATE TABLE forge_review_asks (
      key  TEXT NOT NULL,
      head TEXT NOT NULL,
      PRIMARY KEY (key, head)
    );
    ",
    "
    CREATE TABLE tracker_writes (
      workspace_id TEXT NOT NULL,
      key          TEXT NOT NULL,
      kind         TEXT NOT NULL,
      id           TEXT NOT NULL,
      at           INTEGER NOT NULL
    );
    CREATE INDEX tracker_writes_key ON tracker_writes (workspace_id, key, kind);
    CREATE TABLE tracker_mirror (
      workspace_id TEXT NOT NULL,
      key          TEXT NOT NULL,
      shown        TEXT NOT NULL,
      PRIMARY KEY (workspace_id, key)
    );
    ",
    "
    CREATE TABLE front_door_cursors (
      hub_key TEXT NOT NULL,
      channel TEXT NOT NULL,
      seq     INTEGER NOT NULL,
      PRIMARY KEY (hub_key, channel)
    );
    CREATE TABLE front_door_cards (
      hub_key      TEXT NOT NULL,
      channel      TEXT NOT NULL,
      seq          INTEGER NOT NULL,
      workspace_id TEXT NOT NULL,
      text         TEXT NOT NULL,
      project      TEXT,
      poster       TEXT NOT NULL,
      options      TEXT NOT NULL,
      PRIMARY KEY (hub_key, channel, seq)
    );
    CREATE TABLE foremen (
      workspace_id TEXT PRIMARY KEY,
      agent_id     TEXT NOT NULL,
      channel      TEXT NOT NULL,
      last_at      INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE messenger_topics (
      project TEXT PRIMARY KEY,
      thread  INTEGER
    );
    CREATE TABLE messenger_cards (
      id         INTEGER PRIMARY KEY,
      channel    TEXT NOT NULL,
      seq        INTEGER NOT NULL,
      project    TEXT NOT NULL,
      message_id INTEGER,
      answered   TEXT,
      UNIQUE (channel, seq)
    );
    ",
    "
    CREATE TABLE coordinators (
      agent_id   TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      hub_key    TEXT NOT NULL,
      work_item  TEXT NOT NULL,
      prompt     TEXT NOT NULL,
      updated_at INTEGER NOT NULL
    );
    CREATE INDEX coordinators_work_item ON coordinators (work_item);
    ",
    "ALTER TABLE agent_roles ADD COLUMN brief TEXT",
    "
    CREATE TABLE agent_role_dispatch (
      agent_id   TEXT PRIMARY KEY REFERENCES agent_roles(agent_id) ON DELETE CASCADE,
      prompt     TEXT NOT NULL,
      created_at INTEGER NOT NULL,
      epoch      TEXT,
      claimed_at INTEGER,
      fence_epoch TEXT,
      before_seq INTEGER,
      submitted  INTEGER NOT NULL DEFAULT 0
    );
    ",
    "
    CREATE TABLE project_trackers (
      workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
      project_name TEXT NOT NULL,
      binding      TEXT NOT NULL,
      updated_at   INTEGER NOT NULL,
      PRIMARY KEY (workspace_id, project_name)
    );
    CREATE TABLE tracker_binding_polls (
      workspace_id TEXT NOT NULL,
      tracker_key  TEXT NOT NULL,
      since        TEXT NOT NULL,
      PRIMARY KEY (workspace_id, tracker_key)
    );
    ",
    "
    CREATE TABLE acp_context (
      agent_id   TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
      provider   TEXT NOT NULL,
      session_id TEXT NOT NULL,
      model      TEXT NOT NULL,
      fill       TEXT NOT NULL
    );
    CREATE TRIGGER acp_context_owner_changed
      AFTER UPDATE OF acp_provider, claude_session_id, model, backend ON agents
      WHEN OLD.acp_provider IS NOT NEW.acp_provider
        OR OLD.claude_session_id IS NOT NEW.claude_session_id
        OR OLD.model IS NOT NEW.model
        OR OLD.backend IS NOT NEW.backend
      BEGIN
        DELETE FROM acp_context WHERE agent_id = NEW.id;
      END;
    ",
    "
    ALTER TABLE orphaned_sessions ADD COLUMN acp_provider TEXT;
    ALTER TABLE orphaned_sessions ADD COLUMN backend TEXT;
    CREATE TABLE orphaned_acp_items (
      session_id TEXT NOT NULL REFERENCES orphaned_sessions(session_id) ON DELETE CASCADE,
      seq        INTEGER NOT NULL,
      item       TEXT NOT NULL,
      PRIMARY KEY (session_id, seq)
    );
    ",
    "
    CREATE TABLE usage_cursors (
      source TEXT PRIMARY KEY,
      hub TEXT NOT NULL,
      member TEXT NOT NULL,
      workspace TEXT NOT NULL,
      revision TEXT NOT NULL,
      cursor TEXT NOT NULL,
      partial INTEGER NOT NULL,
      updated_at INTEGER NOT NULL
    );
    CREATE INDEX usage_cursors_age ON usage_cursors(updated_at);
    CREATE INDEX usage_cursors_scope ON usage_cursors(hub,member,source);
    CREATE TABLE usage_outbox (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      source TEXT NOT NULL REFERENCES usage_cursors(source),
      payload TEXT NOT NULL,
      events INTEGER NOT NULL,
      oldest_ms INTEGER NOT NULL,
      ready_ms INTEGER NOT NULL,
      attempts INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX usage_outbox_source ON usage_outbox(source,events);
    CREATE INDEX usage_outbox_ready ON usage_outbox(ready_ms);
    CREATE INDEX usage_outbox_age ON usage_outbox(oldest_ms);
    ",
    "
    CREATE TABLE usage_identities (
      personal INTEGER PRIMARY KEY CHECK (personal IN (0,1)),
      hub TEXT NOT NULL,
      member TEXT NOT NULL CHECK (length(member)=14 AND member LIKE 'm-%'),
      machine TEXT CHECK (length(machine)<=64 AND machine LIKE 'mc-%')
    );
    CREATE TABLE usage_owners (
      agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
      from_ms INTEGER NOT NULL,
      until_ms INTEGER,
      hub TEXT NOT NULL,
      member TEXT NOT NULL,
      workspace TEXT NOT NULL,
      project TEXT NOT NULL,
      parent TEXT,
      agent_kind TEXT NOT NULL,
      provider TEXT,
      machine TEXT,
      lease TEXT CHECK (length(lease)=19 AND lease LIKE 'ml-%'
                        AND substr(lease,4) NOT GLOB '*[^0-9a-f]*'),
      PRIMARY KEY (agent_id, from_ms),
      CHECK ((machine IS NULL) = (lease IS NULL))
    );
    CREATE INDEX usage_owners_age ON usage_owners(until_ms);
    ",
    "
    ALTER TABLE usage_cursors ADD COLUMN message_origins INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE usage_message_origins (
      source TEXT NOT NULL REFERENCES usage_cursors(source) ON DELETE CASCADE,
      fingerprint BLOB NOT NULL CHECK(length(fingerprint) = 32),
      at_ms INTEGER NOT NULL,
      PRIMARY KEY (source, fingerprint)
    );
    CREATE INDEX usage_message_age ON usage_message_origins(at_ms);
    CREATE TRIGGER usage_message_add AFTER INSERT ON usage_message_origins BEGIN
      UPDATE usage_cursors SET message_origins = message_origins + 1 WHERE source = NEW.source;
    END;
    CREATE TRIGGER usage_message_remove AFTER DELETE ON usage_message_origins BEGIN
      UPDATE usage_cursors SET message_origins = message_origins - 1 WHERE source = OLD.source;
    END;
    ",
    "
    ALTER TABLE agent_usage ADD COLUMN partial INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE agent_usage ADD COLUMN total_known INTEGER NOT NULL DEFAULT 1;
    UPDATE agent_usage SET partial = 1, total_known = 0;
    ",
    "
    ALTER TABLE agent_roles ADD COLUMN prompts_observed INTEGER;
    ALTER TABLE coordinators ADD COLUMN prompts_observed INTEGER;
    ",
    "
    ALTER TABLE coordinators ADD COLUMN work TEXT;
    ALTER TABLE agent_placements ADD COLUMN prompts_observed INTEGER;
    ",
    "
    ALTER TABLE agents ADD COLUMN creation_source TEXT;
    ALTER TABLE orphaned_sessions ADD COLUMN creation_source TEXT;
    ",
];

pub struct Store {
    conn: Mutex<Connection>,
    pub(crate) model_lists: crate::model_lists::ModelLists,
}

pub type TreeRows = (Vec<Project>, Vec<Worktree>, Vec<Agent>, Vec<TerminalTab>);

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self {
            conn: Mutex::new(conn),
            model_lists: crate::model_lists::ModelLists::at(&path.with_file_name("models.json")),
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self {
            conn: Mutex::new(conn),
            model_lists: Default::default(),
        };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // Rebuild-style migrations DROP a parent table (14 rebuilds
        // projects); with enforcement on, the DROP's implicit delete would
        // cascade into every child table. Standard SQLite rebuild procedure:
        // foreign keys off for the migration window, back on after. (On a
        // migration error the connection is abandoned with Store::open's
        // failure, so the early return never leaks a live FK-off handle.)
        conn.pragma_update(None, "foreign_keys", "OFF")?;
        for (i, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            conn.execute_batch(&format!(
                "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                i + 1
            ))
            .with_context(|| format!("migration {}", i + 1))?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(())
    }

    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap()
    }

    // ---- workspaces ----

    pub fn insert_workspace(&self, w: &Workspace) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO workspaces (id, name, active, created_at) VALUES (?1, ?2, 0, ?3)",
            params![w.id.as_str(), w.name, now_ms()],
        )?;
        Ok(())
    }

    pub fn rename_workspace(&self, id: &WorkspaceId, name: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE workspaces SET name = ?2 WHERE id = ?1",
            params![id.as_str(), name],
        )?;
        Ok(())
    }

    /// `DELETE FROM <table> WHERE id = ?1` — every entity delete is exactly
    /// this one statement, the schema's cascades taking the children with
    /// the row.
    fn delete_by_id(&self, table: &'static str, id: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
        Ok(())
    }

    pub fn delete_workspace(&self, id: &WorkspaceId) -> Result<()> {
        self.delete_by_id("workspaces", id.as_str())
    }

    /// Every workspace, oldest first (the 'default' one leads — it is
    /// created at time 0 by the migration).
    pub fn load_workspaces(&self) -> Result<Vec<Workspace>> {
        let conn = self.conn.lock().unwrap();
        let workspaces = conn
            .prepare(&format!(
                "SELECT {WORKSPACE_COLUMNS} FROM workspaces ORDER BY created_at, id"
            ))?
            .query_map([], row_to_workspace)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(workspaces)
    }

    pub fn get_workspace(&self, id: &WorkspaceId) -> Result<Option<Workspace>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?1"
        ))?;
        let mut rows = stmt.query(params![id.as_str()])?;
        Ok(rows.next()?.map(row_to_workspace).transpose()?)
    }

    pub fn workspace_by_name(&self, name: &str) -> Result<Option<WorkspaceId>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM workspaces WHERE name = ?1")?;
        let mut rows = stmt.query(params![name])?;
        Ok(rows
            .next()?
            .map(|r| r.get::<_, String>(0))
            .transpose()?
            .map(WorkspaceId))
    }

    /// The open workspace. Falls back to 'default' if no row is flagged
    /// (never expected — the migration flags it and switches keep exactly
    /// one flag set).
    pub fn active_workspace_id(&self) -> Result<WorkspaceId> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM workspaces WHERE active = 1 LIMIT 1")?;
        let mut rows = stmt.query([])?;
        Ok(rows
            .next()?
            .map(|r| r.get::<_, String>(0))
            .transpose()?
            .map(WorkspaceId)
            .unwrap_or_default())
    }

    pub fn set_active_workspace(&self, id: &WorkspaceId) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE workspaces SET active = (id = ?1)",
            params![id.as_str()],
        )?;
        Ok(())
    }

    pub fn count_workspace_projects(&self, id: &WorkspaceId) -> Result<i64> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM projects WHERE COALESCE(workspace_id, ?2) = ?1",
            params![id.as_str(), DEFAULT_WORKSPACE_ID],
            |r| r.get(0),
        )?)
    }

    pub fn count_workspaces(&self) -> Result<i64> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM workspaces", [], |r| r.get(0))?)
    }

    // ---- projects ----

    pub fn insert_project(&self, p: &Project) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO projects (id, name, workspace_id, repo_path, sort_order, created_at, pin_order) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![p.id.as_str(), p.name, p.workspace_id.as_str(), p.repo_path.to_string_lossy(), p.sort_order, now_ms(), p.pin_order],
        )?;
        Ok(())
    }

    /// Sort slot for a newly added project: after everything else.
    pub fn next_project_sort_order(&self) -> Result<i64> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM projects",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn rename_project(&self, id: &ProjectId, name: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE projects SET name = ?2 WHERE id = ?1",
            params![id.as_str(), name],
        )?;
        Ok(())
    }

    /// Rank the projects in `order` 0..n and unpin every other project, in
    /// one transaction so no reader sees half a reorder.
    pub fn set_project_pins(&self, order: &[ProjectId]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("UPDATE projects SET pin_order = NULL", [])?;
        for (rank, id) in order.iter().enumerate() {
            tx.execute(
                "UPDATE projects SET pin_order = ?2 WHERE id = ?1",
                params![id.as_str(), rank as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_project(&self, id: &ProjectId) -> Result<()> {
        self.delete_by_id("projects", id.as_str())
    }

    /// The project row for `path` within one workspace. Repo paths may
    /// repeat across workspaces (a workspace is just a grouping), so path
    /// lookups are always workspace-scoped.
    pub fn project_in_workspace(
        &self,
        path: &Path,
        workspace: &WorkspaceId,
    ) -> Result<Option<ProjectId>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id FROM projects WHERE repo_path = ?1 AND COALESCE(workspace_id, ?3) = ?2",
        )?;
        let mut rows = stmt.query(params![
            path.to_string_lossy(),
            workspace.as_str(),
            DEFAULT_WORKSPACE_ID
        ])?;
        Ok(rows
            .next()?
            .map(|r| r.get::<_, String>(0))
            .transpose()?
            .map(ProjectId))
    }

    // ---- worktrees ----

    pub fn insert_worktree(&self, w: &Worktree) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                w.id.as_str(),
                w.project_id.as_str(),
                w.path.to_string_lossy(),
                w.branch,
                w.is_main as i64,
                w.sort_order,
                now_ms()
            ],
        )?;
        Ok(())
    }

    pub fn task_note(&self, worktree: &WorktreeId) -> Result<String> {
        let text = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT text FROM task_notes WHERE worktree_id = ?1",
                params![worktree.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.unwrap_or_default())
    }

    pub fn project_setup(&self, project: &ProjectId) -> Result<String> {
        let command = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT command FROM project_setup WHERE project_id = ?1",
                params![project.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(command.unwrap_or_default())
    }

    pub fn set_project_setup(&self, project: &ProjectId, command: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if command.is_empty() {
            conn.execute(
                "DELETE FROM project_setup WHERE project_id = ?1",
                params![project.as_str()],
            )?;
        } else {
            conn.execute(
                "INSERT INTO project_setup (project_id, command) VALUES (?1, ?2)
                 ON CONFLICT(project_id) DO UPDATE SET command = excluded.command",
                params![project.as_str(), command],
            )?;
        }
        Ok(())
    }

    pub fn insert_trigger(&self, trigger: &PromptTrigger, secret: Option<&str>) -> Result<()> {
        let (run_at, repeat_secs) = match &trigger.when {
            TriggerWhen::At {
                run_at,
                repeat_secs,
            } => (Some(*run_at), repeat_secs.map(|s| s as i64)),
            TriggerWhen::Webhook => (None, None),
        };
        let (agent, worktree, kind) = match &trigger.target {
            TriggerTarget::Agent(id) => (Some(id.as_str().to_string()), None, None),
            TriggerTarget::NewAgent { worktree, kind } => (
                None,
                Some(worktree.as_str().to_string()),
                Some(kind.as_str()),
            ),
        };
        self.conn.lock().unwrap().execute(
            "INSERT INTO prompt_triggers (id, name, run_at, repeat_secs, webhook_secret, target_agent, target_worktree, agent_kind, prompt, last_fired_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                trigger.id.0,
                trigger.name,
                run_at,
                repeat_secs,
                secret,
                agent,
                worktree,
                kind,
                trigger.prompt,
                trigger.last_fired_at,
                now_ms()
            ],
        )?;
        Ok(())
    }

    pub fn list_triggers(&self) -> Result<Vec<PromptTrigger>> {
        self.query_triggers("1 = 1", params![])
    }

    pub fn due_triggers(&self, now: i64) -> Result<Vec<PromptTrigger>> {
        self.query_triggers(
            "run_at IS NOT NULL AND run_at <= ?1 AND id NOT IN (SELECT trigger FROM trigger_rules)",
            params![now],
        )
    }

    pub fn trigger_with_secret(&self, id: &TriggerId) -> Result<Option<(PromptTrigger, String)>> {
        let found = self.query_triggers("id = ?1 AND webhook_secret IS NOT NULL", params![id.0])?;
        let Some(trigger) = found.into_iter().next() else {
            return Ok(None);
        };
        let secret = self.conn.lock().unwrap().query_row(
            "SELECT webhook_secret FROM prompt_triggers WHERE id = ?1",
            params![id.0],
            |r| r.get(0),
        )?;
        Ok(Some((trigger, secret)))
    }

    pub fn delete_trigger(&self, id: &TriggerId) -> Result<bool> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM prompt_triggers WHERE id = ?1", params![id.0])?;
        Ok(n > 0)
    }

    pub fn claim_due_trigger(
        &self,
        id: &TriggerId,
        now: i64,
        next_run: Option<i64>,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let n = match next_run {
            Some(next) => conn.execute(
                "UPDATE prompt_triggers SET run_at = ?2, last_fired_at = ?3 WHERE id = ?1 AND run_at IS NOT NULL AND run_at <= ?3",
                params![id.0, next, now],
            )?,
            None => conn.execute(
                "DELETE FROM prompt_triggers WHERE id = ?1 AND run_at IS NOT NULL AND run_at <= ?2",
                params![id.0, now],
            )?,
        };
        Ok(n > 0)
    }

    pub fn mark_trigger_fired(&self, id: &TriggerId, now: i64) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE prompt_triggers SET last_fired_at = ?2 WHERE id = ?1",
            params![id.0, now],
        )?;
        Ok(())
    }

    fn query_triggers(
        &self,
        filter: &str,
        args: impl rusqlite::Params,
    ) -> Result<Vec<PromptTrigger>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT id, name, run_at, repeat_secs, webhook_secret IS NOT NULL, target_agent, target_worktree, agent_kind, prompt, last_fired_at
             FROM prompt_triggers WHERE {filter} ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(args, |r| {
            let run_at: Option<i64> = r.get(2)?;
            let repeat_secs: Option<i64> = r.get(3)?;
            let webhook: bool = r.get(4)?;
            let agent: Option<String> = r.get(5)?;
            let worktree: Option<String> = r.get(6)?;
            let kind: Option<String> = r.get(7)?;
            let when = match (webhook, run_at) {
                (false, Some(run_at)) => TriggerWhen::At {
                    run_at,
                    repeat_secs: repeat_secs.map(|s| s as u64),
                },
                _ => TriggerWhen::Webhook,
            };
            let target = match (agent, worktree) {
                (Some(agent), _) => TriggerTarget::Agent(AgentId(agent)),
                (None, Some(worktree)) => TriggerTarget::NewAgent {
                    worktree: WorktreeId(worktree),
                    kind: kind
                        .as_deref()
                        .and_then(AgentKind::parse)
                        .unwrap_or_default(),
                },
                (None, None) => TriggerTarget::NewAgent {
                    worktree: WorktreeId(String::new()),
                    kind: AgentKind::default(),
                },
            };
            Ok(PromptTrigger {
                id: TriggerId(r.get(0)?),
                name: r.get(1)?,
                when,
                target,
                prompt: r.get(8)?,
                last_fired_at: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn task_note_for_agent(&self, agent: &AgentId) -> Result<String> {
        let text = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT n.text FROM task_notes n JOIN agents a ON a.worktree_id = n.worktree_id WHERE a.id = ?1",
                params![agent.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.unwrap_or_default())
    }

    pub fn set_task_note(&self, worktree: &WorktreeId, text: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if text.is_empty() {
            conn.execute(
                "DELETE FROM task_notes WHERE worktree_id = ?1",
                params![worktree.as_str()],
            )?;
        } else {
            conn.execute(
                "INSERT INTO task_notes (worktree_id, text) VALUES (?1, ?2)
                 ON CONFLICT(worktree_id) DO UPDATE SET text = excluded.text",
                params![worktree.as_str(), text],
            )?;
        }
        Ok(())
    }

    pub fn mention_cursor(&self, hub_url: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT seq FROM hub_mention_cursor WHERE hub_url = ?1",
                params![hub_url],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_mention_cursor(&self, hub_url: &str, seq: i64) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO hub_mention_cursor (hub_url, seq) VALUES (?1, ?2)
             ON CONFLICT(hub_url) DO UPDATE SET seq = excluded.seq",
            params![hub_url, seq],
        )?;
        Ok(())
    }

    pub fn embedded_hub_owner(&self) -> Result<Option<String>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT token FROM embedded_hub_owner WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_embedded_hub_owner(&self, token: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO embedded_hub_owner (id, token) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET token = excluded.token",
            params![token],
        )?;
        Ok(())
    }

    pub fn delete_worktree(&self, id: &WorktreeId) -> Result<()> {
        self.delete_by_id("worktrees", id.as_str())
    }

    pub fn update_worktree_branch(&self, id: &WorktreeId, branch: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE worktrees SET branch = ?2 WHERE id = ?1",
            params![id.as_str(), branch],
        )?;
        Ok(())
    }

    /// Root-ness is derived from git's own checkout list on every reconcile
    /// rather than frozen at insert time, so it needs to be writable.
    pub fn set_worktree_main(&self, id: &WorktreeId, is_main: bool) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE worktrees SET is_main = ?2 WHERE id = ?1",
            params![id.as_str(), is_main as i64],
        )?;
        Ok(())
    }

    // ---- agents ----

    pub fn insert_agent(&self, a: &Agent) -> Result<()> {
        self.insert_agent_with_launch_context(a, false, None, None)
    }

    /// `auto_title` marks the row as awaiting one agent-driven title
    /// (`berth rename` from inside the CLI). The flag is store-internal:
    /// clients never see it, they only observe the eventual rename.
    pub fn insert_agent_with_auto_title(&self, a: &Agent, auto_title: bool) -> Result<()> {
        self.insert_agent_with_launch_context(a, auto_title, None, None)
    }

    /// Persist an AGENT plus the launch-only context that must be rebuilt
    /// on every process spawn. `pr_url` is intentionally not part of the
    /// shared Agent entity: it constrains Claude's launch, not row display.
    pub fn insert_agent_with_launch_context(
        &self,
        a: &Agent,
        auto_title: bool,
        pr_url: Option<&str>,
        definition: Option<&str>,
    ) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO agents (id, worktree_id, name, status, archived, archived_at, kind, claude_session_id, sort_order, created_at, status_changed_at, model, effort, auto_title_pending, unseen, pr_url, backend, definition, creation_source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                a.id.as_str(),
                a.worktree_id.as_str(),
                a.name,
                a.status.as_str(),
                a.archived as i64,
                a.archived_at,
                a.kind.as_str(),
                a.session_id,
                a.sort_order,
                now_ms(),
                a.status_changed_at,
                a.model,
                a.effort,
                auto_title as i64,
                a.unseen as i64,
                pr_url,
                a.backend.as_str(),
                definition,
                a.creation_source.map(berth_core::SessionCreationSource::as_str),
            ],
        )?;
        Ok(())
    }

    /// PR launch context for an AGENT, or None for an ordinary/pre-existing
    /// row. A missing row also returns None; the spawn path has already
    /// resolved the Agent itself before asking for this adjunct.
    pub fn agent_pr_url(&self, id: &AgentId) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT pr_url FROM agents WHERE id = ?1")?;
        let mut rows = stmt.query(params![id.as_str()])?;
        match rows.next()? {
            Some(row) => Ok(row.get(0)?),
            None => Ok(None),
        }
    }

    pub fn insert_acp_agent(
        &self,
        id: &AgentId,
        worktree: &WorktreeId,
        name: &str,
        provider: &str,
        auto_title: bool,
        origin: Option<AgentOrigin<'_>>,
    ) -> Result<()> {
        let origin = origin.unwrap_or_default();
        let kind = AgentKind::of_provider(provider);
        let now = now_ms();
        self.conn.lock().unwrap().execute(
            "INSERT INTO agents (id, worktree_id, name, status, archived, archived_at, kind, sort_order, created_at, status_changed_at, auto_title_pending, unseen, acp_provider, backend, definition, creation_source)
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, 0, ?6, ?6, ?7, 0, ?8, ?9, ?10, ?11)",
            params![
                id.as_str(),
                worktree.as_str(),
                name,
                AgentStatus::Fresh.as_str(),
                kind.as_str(),
                now,
                auto_title as i64,
                provider,
                Backend::Chat.as_str(),
                origin.definition,
                origin.creation_source.map(berth_core::SessionCreationSource::as_str),
            ],
        )?;
        Ok(())
    }

    pub fn set_agent_backend(
        &self,
        id: &AgentId,
        backend: Backend,
        provider: Option<&str>,
        unsaved_session: Option<&str>,
    ) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET backend = ?2, acp_provider = COALESCE(acp_provider, ?3), \
             claude_session_id = CASE WHEN status = 'fresh' AND claude_session_id = ?4 \
             THEN NULL ELSE claude_session_id END WHERE id = ?1",
            params![id.as_str(), backend.as_str(), provider, unsaved_session],
        )?;
        Ok(())
    }

    pub fn update_acp_provider(&self, id: &AgentId, provider: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET acp_provider = ?2 WHERE id = ?1 AND backend = ?3",
            params![id.as_str(), provider, Backend::Chat.as_str()],
        )?;
        Ok(())
    }

    pub fn agent_acp_provider(&self, id: &AgentId) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT acp_provider FROM agents WHERE id = ?1")?;
        let mut rows = stmt.query(params![id.as_str()])?;
        match rows.next()? {
            Some(row) => Ok(row.get(0)?),
            None => Ok(None),
        }
    }

    pub fn put_acp_item(&self, agent: &AgentId, seq: u64, item: &str, keep: u64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO acp_items (agent_id, seq, item) VALUES (?1, ?2, ?3)",
            params![agent.as_str(), seq as i64, item],
        )?;
        conn.execute(
            "DELETE FROM acp_items WHERE agent_id = ?1 AND seq < ?2",
            params![agent.as_str(), seq.saturating_sub(keep) as i64],
        )?;
        Ok(())
    }

    pub fn has_acp_conversation(&self, agent: &AgentId) -> Result<bool> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM acp_items WHERE agent_id = ?1 AND json_type(item, '$.Notice') IS NULL)",
            params![agent.as_str()],
            |row| row.get(0),
        )?)
    }

    pub fn acp_items_after(&self, agent: &AgentId, after: u64) -> Result<Vec<(u64, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT seq, item FROM acp_items WHERE agent_id = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![agent.as_str(), after as i64], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn visit_acp_rows(
        &self,
        agent: &AgentId,
        bound: i64,
        ascending: bool,
        mut visit: impl FnMut(u64, &str) -> Result<bool>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let sql = if ascending {
            "SELECT seq, item FROM acp_items WHERE agent_id = ?1 AND seq > ?2 ORDER BY seq"
        } else {
            "SELECT seq, item FROM acp_items WHERE agent_id = ?1 AND seq <= ?2 ORDER BY seq DESC"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params![agent.as_str(), bound])?;
        while let Some(row) = rows.next()? {
            if !visit(row.get::<_, i64>(0)? as u64, row.get_ref(1)?.as_str()?)? {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn first_acp_seq(&self, agent: &AgentId) -> Result<Option<u64>> {
        let seq: Option<i64> = self.conn.lock().unwrap().query_row(
            "SELECT MIN(seq) FROM acp_items WHERE agent_id = ?1",
            [agent.as_str()],
            |row| row.get(0),
        )?;
        Ok(seq.map(|seq| seq as u64))
    }

    pub(crate) fn acp_item(&self, agent: &AgentId, seq: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT item FROM acp_items WHERE agent_id = ?1 AND seq = ?2",
                params![agent.as_str(), seq],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn delete_acp_items_from(&self, agent: &AgentId, seq: u64) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "DELETE FROM acp_items WHERE agent_id = ?1 AND seq >= ?2",
            params![agent.as_str(), seq as i64],
        )?;
        Ok(())
    }

    pub fn last_acp_seq(&self, agent: &AgentId) -> Result<u64> {
        let seq: Option<i64> = self.conn.lock().unwrap().query_row(
            "SELECT MAX(seq) FROM acp_items WHERE agent_id = ?1",
            params![agent.as_str()],
            |r| r.get(0),
        )?;
        Ok(seq.unwrap_or(0) as u64)
    }

    /// User rename: always applies, and retires any pending auto-title so a
    /// late agent attempt can't clobber the user's choice.
    pub fn rename_agent(&self, id: &AgentId, name: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET name = ?2, auto_title_pending = 0 WHERE id = ?1",
            params![id.as_str(), name],
        )?;
        Ok(())
    }

    /// Agent rename: applies only while the auto-title is still pending
    /// (single atomic conditional update — concurrent attempts can't both
    /// win). Returns whether the rename was applied.
    pub fn rename_agent_if_auto_pending(&self, id: &AgentId, name: &str) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE agents SET name = ?2, auto_title_pending = 0 WHERE id = ?1 AND auto_title_pending = 1",
            params![id.as_str(), name],
        )?;
        Ok(changed == 1)
    }

    /// A name the agent CLI reports for the conversation. Applies only when
    /// it differs from the last one the CLI reported, so the newer side
    /// wins: a berth rename stands until the CLI renames again. Retires a
    /// pending auto-title like any user rename. Returns whether the row
    /// changed.
    pub fn adopt_cli_title(&self, id: &AgentId, title: &str) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE agents SET name = ?2, cli_title = ?2, auto_title_pending = 0 WHERE id = ?1 AND cli_title IS NOT ?2",
            params![id.as_str(), title],
        )?;
        Ok(changed == 1)
    }

    /// A name taken from a chat's first prompt. Unlike a CLI title it leaves
    /// the auto-title pending, so an agent rename still applies; the CLI title
    /// column only marks that the first prompt already named the chat.
    pub fn set_prompt_title(&self, id: &AgentId, title: &str) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE agents SET name = ?2, cli_title = ?2 WHERE id = ?1 AND auto_title_pending = 1 AND cli_title IS NULL",
            params![id.as_str(), title],
        )?;
        Ok(changed == 1)
    }

    /// Whether the session still awaits its agent-driven auto-title (drives
    /// the hook server's decision to inject the titling instruction).
    pub fn agent_auto_title_pending(&self, id: &AgentId) -> Result<bool> {
        let pending: Option<i64> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT auto_title_pending FROM agents WHERE id = ?1",
                params![id.as_str()],
                |r| r.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;
        Ok(pending == Some(1))
    }

    pub fn set_agent_worktree(&self, id: &AgentId, worktree_id: &WorktreeId) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET worktree_id = ?2 WHERE id = ?1",
            params![id.as_str(), worktree_id.as_str()],
        )?;
        Ok(())
    }

    pub fn set_agent_archived(&self, id: &AgentId, archived: bool) -> Result<()> {
        let db = self.conn();
        let archived_at = if archived { now_ms() } else { 0 };
        // An archived row is out of sight by definition: nothing left to
        // go and read, so its unseen-finish flag goes with it.
        db.execute(
            "UPDATE agents SET archived = ?2, archived_at = ?3,
                    unseen = CASE WHEN ?2 THEN 0 ELSE unseen END
             WHERE id = ?1",
            params![id.as_str(), archived as i64, archived_at],
        )?;
        crate::model_access::ownership::activity(&db, id, archived_at);
        Ok(())
    }

    pub fn set_agent_ended(&self, id: &AgentId, ended: bool) -> Result<()> {
        let db = self.conn();
        let ended_at = if ended { now_ms() } else { 0 };
        db.execute(
            "UPDATE agents SET ended_at = ?2,
                    unseen = CASE WHEN ?2 > 0 THEN 0 ELSE unseen END
             WHERE id = ?1",
            params![id.as_str(), ended_at],
        )?;
        crate::model_access::ownership::activity(&db, id, ended_at);
        Ok(())
    }

    /// Returns the epoch-ms stamp written to `status_changed_at` and the
    /// row's `unseen` flag after the change, so the caller can broadcast
    /// exactly what it persisted.
    pub fn set_agent_status(
        &self,
        id: &AgentId,
        status: AgentStatus,
    ) -> Result<(i64, StatusChange)> {
        let stamp = now_ms();
        let conn = self.conn.lock().unwrap();
        let before = conn
            .query_row(
                "SELECT status, unseen, archived, ended_at FROM agents WHERE id = ?1",
                params![id.as_str()],
                |r| {
                    let archived = r.get::<_, i64>(2)? != 0;
                    Ok(AttentionState {
                        status: AgentStatus::parse(&r.get::<_, String>(0)?)
                            .unwrap_or(AgentStatus::Fresh),
                        unseen: r.get::<_, i64>(1)? != 0,
                        archived,
                        ended: r.get::<_, i64>(3)? > 0 && !archived,
                    })
                },
            )
            .optional()?;
        let Some(before) = before else {
            let after = AttentionState {
                status,
                unseen: false,
                archived: false,
                ended: false,
            };
            return Ok((
                stamp,
                StatusChange {
                    after,
                    raised: None,
                },
            ));
        };
        let change = before.change(status);
        conn.execute(
            "UPDATE agents SET status = ?2, status_changed_at = ?3, unseen = ?4 WHERE id = ?1",
            params![
                id.as_str(),
                status.as_str(),
                stamp,
                change.after.unseen as i64
            ],
        )?;
        Ok((stamp, change))
    }

    /// The agent's session is on screen: drop its unseen-finish flag.
    /// Returns whether the flag was actually set, so the caller can skip
    /// broadcasting a row that didn't change.
    pub fn mark_agent_seen(&self, id: &AgentId) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE agents SET unseen = 0 WHERE id = ?1 AND unseen = 1",
            params![id.as_str()],
        )?;
        Ok(changed > 0)
    }

    pub fn set_agent_session_id(&self, id: &AgentId, session_id: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET claude_session_id = ?2 WHERE id = ?1",
            params![id.as_str(), session_id],
        )?;
        Ok(())
    }

    pub(crate) fn remember_acp_context(
        &self,
        id: &AgentId,
        provider: &str,
        session: &str,
        model: &str,
        fill: ContextFill,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO acp_context (agent_id, provider, session_id, model, fill)
             SELECT id, ?2, ?3, ?4, ?5 FROM agents
              WHERE id = ?1 AND backend = 'chat' AND acp_provider = ?2 AND claude_session_id = ?3
             ON CONFLICT(agent_id) DO UPDATE SET provider = excluded.provider,
               session_id = excluded.session_id, model = excluded.model, fill = excluded.fill
             WHERE provider != excluded.provider OR session_id != excluded.session_id
                OR model != excluded.model OR fill != excluded.fill",
            params![
                id.as_str(),
                provider,
                session,
                model,
                serde_json::to_string(&fill)?
            ],
        )?;
        Ok(())
    }

    pub(crate) fn acp_context(
        &self,
        id: &AgentId,
        provider: &str,
        session: &str,
        model: Option<&str>,
    ) -> Result<Option<ContextFill>> {
        let fill: Option<String> = self.conn().query_row(
            "SELECT fill FROM acp_context WHERE agent_id = ?1 AND provider = ?2 AND session_id = ?3
             AND (?4 IS NULL OR model = ?4)",
            params![id.as_str(), provider, session, model],
            |r| r.get(0),
        ).optional()?;
        Ok(fill.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub(crate) fn forget_acp_context(
        &self,
        id: &AgentId,
        provider: &str,
        session: &str,
    ) -> Result<()> {
        self.conn().execute(
            "DELETE FROM acp_context WHERE agent_id = ?1 AND provider = ?2 AND session_id = ?3",
            params![id.as_str(), provider, session],
        )?;
        Ok(())
    }

    pub fn set_routed_from(&self, id: &AgentId, from: &AgentId) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT OR REPLACE INTO agent_routes (agent_id, routed_from) VALUES (?1, ?2)",
            params![id.as_str(), from.as_str()],
        )?;
        Ok(())
    }

    pub fn routed_from(&self, id: &AgentId) -> Result<Option<AgentId>> {
        let from = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT routed_from FROM agent_routes WHERE agent_id = ?1",
                params![id.as_str()],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(from.map(AgentId))
    }

    pub fn was_routed_on(&self, id: &AgentId) -> Result<bool> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_routes WHERE routed_from = ?1)",
            params![id.as_str()],
            |r| r.get(0),
        )?)
    }

    pub fn set_agent_model(&self, id: &AgentId, model: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET model = ?2 WHERE id = ?1",
            params![id.as_str(), model],
        )?;
        Ok(())
    }

    pub fn set_agent_effort(&self, id: &AgentId, effort: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET effort = ?2 WHERE id = ?1",
            params![id.as_str(), effort],
        )?;
        Ok(())
    }

    pub fn set_agent_permission_mode(&self, id: &AgentId, mode: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE agents SET permission_mode = ?2 WHERE id = ?1",
            params![id.as_str(), mode],
        )?;
        Ok(())
    }

    pub fn agent_permission_mode(&self, id: &AgentId) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT permission_mode FROM agents WHERE id = ?1")?;
        let mut rows = stmt.query(params![id.as_str()])?;
        match rows.next()? {
            Some(row) => Ok(row.get(0)?),
            None => Ok(None),
        }
    }

    // ---- orphaned sessions ----

    /// Copy every resumable AGENT of `worktree_id` into `orphaned_sessions`.
    /// Call it *before* deleting the worktree: the FK cascade takes the
    /// agent rows, and with them the only record of their CLI session ids.
    ///
    /// Agents with no session id are skipped — a conversation the CLI never
    /// reported cannot be resumed, so a row for it would only be a tombstone
    /// the user could click and get nothing from. Returns how many were kept.
    pub fn orphan_sessions_in_worktree(&self, worktree_id: &WorktreeId) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let live_row_last = tx
            .prepare(
                "SELECT id FROM agents WHERE worktree_id = ?1 AND claude_session_id IS NOT NULL
                 ORDER BY archived DESC, status_changed_at",
            )?
            .query_map([worktree_id.as_str()], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &live_row_last {
            tx.execute(
                "INSERT OR REPLACE INTO orphaned_sessions
                   (session_id, project_id, kind, name, branch, worktree_path,
                    created_at, orphaned_at, resumed_at, acp_provider, backend, creation_source)
                 SELECT a.claude_session_id, w.project_id, a.kind, a.name, w.branch,
                        w.path, a.created_at, ?2, 0, a.acp_provider,
                        COALESCE(a.backend, CASE a.kind WHEN 'acp' THEN 'chat' ELSE 'terminal' END), a.creation_source
                 FROM agents a JOIN worktrees w ON w.id = a.worktree_id
                 WHERE a.id = ?1",
                params![id, now_ms()],
            )?;
            tx.execute(
                "INSERT INTO orphaned_acp_items (session_id, seq, item)
                 SELECT a.claude_session_id, i.seq, i.item
                 FROM acp_items i JOIN agents a ON a.id = i.agent_id
                 WHERE a.id = ?1",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(live_row_last.len())
    }

    pub fn orphaned_acp_items(&self, session_id: &str) -> Result<Vec<(u64, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT seq, item FROM orphaned_acp_items WHERE session_id = ?1 ORDER BY seq",
        )?;
        let rows = stmt.query_map([session_id], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The project's ORPHANED SESSIONS, newest first. `transcript_bytes` is
    /// left None: the store knows the conversation existed, not whether the
    /// CLI still holds its transcript — that is the disk scan's answer.
    pub fn load_orphaned_sessions(&self, project_id: &ProjectId) -> Result<Vec<OrphanedSession>> {
        let conn = self.conn.lock().unwrap();
        let rows = conn
            .prepare(&format!(
                "SELECT {ORPHAN_COLUMNS} FROM orphaned_sessions
                 WHERE project_id = ?1 ORDER BY orphaned_at DESC, session_id"
            ))?
            .query_map(params![project_id.as_str()], row_to_orphan)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_orphaned_session(&self, session_id: &str) -> Result<Option<OrphanedSession>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {ORPHAN_COLUMNS} FROM orphaned_sessions WHERE session_id = ?1"
        ))?;
        let mut rows = stmt.query(params![session_id])?;
        Ok(rows.next()?.map(row_to_orphan).transpose()?)
    }

    /// Stamp an ORPHANED SESSION as brought back. The row is kept, not
    /// deleted: `arm_resume_fallback` can still decide the CLI has dropped
    /// the conversation and fall back to a cold start, and a row already
    /// deleted by then would make that loss permanent and unrepeatable.
    pub fn set_orphan_resumed(&self, session_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE orphaned_sessions SET resumed_at = ?2 WHERE session_id = ?1",
            params![session_id, now_ms()],
        )?;
        conn.execute(
            "DELETE FROM orphaned_acp_items WHERE session_id = ?1",
            [session_id],
        )?;
        Ok(())
    }

    /// Every agent row carrying this CLI session id. More than one is
    /// possible: a resume inserts a new row with the old id.
    pub fn agent_ids_by_session_id(&self, session_id: &str) -> Result<Vec<AgentId>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM agents WHERE claude_session_id = ?1")?;
        let ids = stmt
            .query_map(params![session_id], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .map(AgentId)
            .collect();
        Ok(ids)
    }

    pub fn delete_agent(&self, id: &AgentId) -> Result<()> {
        self.delete_by_id("agents", id.as_str())
    }

    /// Boot sweep: agents whose PTYs died with the previous daemon.
    pub fn sweep_after_boot(
        &self,
        after_boot: impl Fn(AgentStatus) -> Option<AgentStatus>,
    ) -> Result<Vec<AgentId>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, status FROM agents")?;
        let moved: Vec<(AgentId, AgentStatus)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .filter_map(|r| r.ok())
            .filter_map(|(id, status)| {
                Some((AgentId(id), after_boot(AgentStatus::parse(&status)?)?))
            })
            .collect();
        drop(stmt);
        let stamp = now_ms();
        for (id, status) in &moved {
            conn.execute(
                "UPDATE agents SET status = ?2, status_changed_at = ?3 WHERE id = ?1",
                params![id.as_str(), status.as_str(), stamp],
            )?;
        }
        Ok(moved.into_iter().map(|(id, _)| id).collect())
    }

    // ---- terminals ----

    pub fn insert_terminal(&self, t: &TerminalTab) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO terminals (id, worktree_id, name, sort_order, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![t.id.as_str(), t.worktree_id.as_str(), t.name, t.sort_order, now_ms()],
        )?;
        Ok(())
    }

    pub fn rename_terminal(&self, id: &TerminalId, name: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE terminals SET name = ?2 WHERE id = ?1",
            params![id.as_str(), name],
        )?;
        Ok(())
    }

    /// [`Self::adopt_cli_title`] for a terminal running an agent CLI.
    pub fn adopt_terminal_cli_title(&self, id: &TerminalId, title: &str) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE terminals SET name = ?2, cli_title = ?2 WHERE id = ?1 AND cli_title IS NOT ?2",
            params![id.as_str(), title],
        )?;
        Ok(changed == 1)
    }

    /// Record the conversation a terminal runs; false when it already was
    /// the recorded one.
    pub fn record_terminal_session(&self, id: &TerminalId, session_id: &str) -> Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "UPDATE terminals SET session_id = ?2 WHERE id = ?1 AND session_id IS NOT ?2",
            params![id.as_str(), session_id],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_terminal(&self, id: &TerminalId) -> Result<()> {
        self.delete_by_id("terminals", id.as_str())
    }

    // ---- external session archive marks ----

    pub fn archive_external_session(
        &self,
        kind: AgentKind,
        session_id: &str,
    ) -> Result<ArchivedExternalSession> {
        let archived_at = now_ms();
        self.conn.lock().unwrap().execute(
            "INSERT INTO archived_external_sessions (kind, session_id, archived_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(kind, session_id) DO UPDATE SET archived_at = excluded.archived_at",
            params![kind.as_str(), session_id, archived_at],
        )?;
        Ok(ArchivedExternalSession {
            kind,
            session_id: session_id.to_string(),
            archived_at,
        })
    }

    pub fn unarchive_external_session(&self, kind: AgentKind, session_id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "DELETE FROM archived_external_sessions WHERE kind = ?1 AND session_id = ?2",
            params![kind.as_str(), session_id],
        )?;
        Ok(())
    }

    pub fn load_archived_external_sessions(&self) -> Result<Vec<ArchivedExternalSession>> {
        let conn = self.conn.lock().unwrap();
        let rows = conn
            .prepare(
                "SELECT kind, session_id, archived_at FROM archived_external_sessions
                 ORDER BY archived_at",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, session_id, archived_at)| {
                Some(ArchivedExternalSession {
                    kind: AgentKind::parse(&kind)?,
                    session_id,
                    archived_at,
                })
            })
            .collect())
    }

    // ---- point lookups ----

    pub fn get_project(&self, id: &ProjectId) -> Result<Option<Project>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"
        ))?;
        let mut rows = stmt.query(params![id.as_str()])?;
        Ok(rows.next()?.map(row_to_project).transpose()?)
    }

    pub fn get_worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKTREE_COLUMNS} FROM worktrees WHERE id = ?1"
        ))?;
        let mut rows = stmt.query(params![id.as_str()])?;
        Ok(rows.next()?.map(row_to_worktree).transpose()?)
    }

    pub fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare(&format!("SELECT {AGENT_COLUMNS} FROM agents WHERE id = ?1"))?;
        let mut rows = stmt.query(params![id.as_str()])?;
        Ok(rows.next()?.map(row_to_agent).transpose()?)
    }

    pub fn get_terminal(&self, id: &TerminalId) -> Result<Option<TerminalTab>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {TERMINAL_COLUMNS} FROM terminals WHERE id = ?1"
        ))?;
        let mut rows = stmt.query(params![id.as_str()])?;
        Ok(rows.next()?.map(row_to_terminal).transpose()?)
    }

    pub fn count_terminals(&self, worktree_id: &WorktreeId) -> Result<i64> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM terminals WHERE worktree_id = ?1",
            params![worktree_id.as_str()],
            |r| r.get(0),
        )?)
    }

    // ---- whole tree ----

    pub fn load_tree(&self) -> Result<TreeRows> {
        let conn = self.conn.lock().unwrap();

        let projects = conn
            .prepare(&format!(
                "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY sort_order, created_at"
            ))?
            .query_map([], row_to_project)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let worktrees = conn
            .prepare(&format!(
                "SELECT {WORKTREE_COLUMNS} FROM worktrees ORDER BY is_main DESC, sort_order, created_at"
            ))?
            .query_map([], row_to_worktree)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let agents = conn
            .prepare(&format!(
                "SELECT {AGENT_COLUMNS} FROM agents ORDER BY sort_order, created_at"
            ))?
            .query_map([], row_to_agent)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let terminals = conn
            .prepare(&format!(
                "SELECT {TERMINAL_COLUMNS} FROM terminals ORDER BY sort_order, created_at"
            ))?
            .query_map([], row_to_terminal)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok((projects, worktrees, agents, terminals))
    }
}

// ---- row shapes ----
//
// One column list and one row mapper per entity, shared by the point
// lookups and `load_tree`, so a row can never read differently depending
// on which path fetched it. The column order is the mapper's contract.

// Column orders the `row_to_*` mappers below read.
const WORKSPACE_COLUMNS: &str = "id, name";
/// `workspace_id` is NULL on rows that predate workspaces; `row_to_project`
/// fills in the default rather than a `COALESCE(.., ?1)` in the column list,
/// which would hide a positional bind every query had to remember.
const PROJECT_COLUMNS: &str = "id, name, repo_path, sort_order, workspace_id, pin_order";
const WORKTREE_COLUMNS: &str = "id, project_id, path, branch, is_main, sort_order";
const AGENT_COLUMNS: &str = "id, worktree_id, name, status, archived, kind, \
                             claude_session_id, sort_order, status_changed_at, model, effort, \
                             archived_at, unseen, acp_provider, ended_at, backend, \
                             definition, \
                             COALESCE((SELECT task FROM agent_roles WHERE agent_id = agents.id), \
                                      (SELECT work_item FROM coordinators WHERE agent_id = agents.id)), \
                             (SELECT stage FROM agent_roles WHERE agent_id = agents.id), creation_source";
const TERMINAL_COLUMNS: &str = "id, worktree_id, name, sort_order, session_id";
const ORPHAN_COLUMNS: &str =
    "session_id, project_id, kind, name, branch, worktree_path, created_at, orphaned_at, \
     acp_provider, backend, creation_source";

fn row_to_workspace(r: &rusqlite::Row) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: WorkspaceId(r.get(0)?),
        name: r.get(1)?,
    })
}

fn row_to_project(r: &rusqlite::Row) -> rusqlite::Result<Project> {
    Ok(Project {
        id: ProjectId(r.get(0)?),
        name: r.get(1)?,
        repo_path: PathBuf::from(r.get::<_, String>(2)?),
        sort_order: r.get(3)?,
        workspace_id: WorkspaceId(
            r.get::<_, Option<String>>(4)?
                .unwrap_or_else(|| DEFAULT_WORKSPACE_ID.to_string()),
        ),
        pin_order: r.get(5)?,
    })
}

fn row_to_worktree(r: &rusqlite::Row) -> rusqlite::Result<Worktree> {
    Ok(Worktree {
        id: WorktreeId(r.get(0)?),
        project_id: ProjectId(r.get(1)?),
        path: PathBuf::from(r.get::<_, String>(2)?),
        branch: r.get(3)?,
        is_main: r.get::<_, i64>(4)? != 0,
        sort_order: r.get(5)?,
    })
}

fn row_to_agent(r: &rusqlite::Row) -> rusqlite::Result<Agent> {
    let column_kind = AgentKind::parse(&r.get::<_, String>(5)?).unwrap_or_default();
    let acp_provider: Option<String> = r.get(13)?;
    Ok(Agent {
        creation_source: row_creation_source(r)?,
        id: AgentId(r.get(0)?),
        worktree_id: WorktreeId(r.get(1)?),
        name: r.get(2)?,
        status: AgentStatus::parse(&r.get::<_, String>(3)?).unwrap_or(AgentStatus::Fresh),
        archived: r.get::<_, i64>(4)? != 0,
        kind: column_kind.of_chat_row(acp_provider.as_deref()),
        backend: Backend::of(column_kind, r.get::<_, Option<String>>(15)?.as_deref()),
        session_id: r.get(6)?,
        sort_order: r.get(7)?,
        status_changed_at: r.get(8)?,
        model: r.get(9)?,
        effort: r.get(10)?,
        archived_at: r.get(11)?,
        ended_at: r.get(14)?,
        unseen: r.get::<_, i64>(12)? != 0,
        alive: false,
        suggested_prompt: None,
        provider_error: None,
        routed_from: None,
        route_suggestion: None,
        resume_failure: None,
        work_item: r.get(17)?,
        stage: r.get(18)?,
        definition: r.get(16)?,
        acp_provider,
    })
}

/// `alive` is daemon state, filled in by the registry like the agent's.
fn row_to_terminal(r: &rusqlite::Row) -> rusqlite::Result<TerminalTab> {
    Ok(TerminalTab {
        id: TerminalId(r.get(0)?),
        worktree_id: WorktreeId(r.get(1)?),
        name: r.get(2)?,
        sort_order: r.get(3)?,
        alive: false,
        session_id: r.get(4)?,
    })
}

/// `transcript_bytes` is not a column: whether the agent CLI still holds
/// the conversation is disk state, filled in by the orphan scan after the
/// read, the way the registry fills in an Agent's `alive`.
fn row_creation_source(
    r: &rusqlite::Row,
) -> rusqlite::Result<Option<berth_core::SessionCreationSource>> {
    Ok(r.get::<_, Option<String>>("creation_source")?
        .as_deref()
        .and_then(berth_core::SessionCreationSource::parse))
}

fn row_to_orphan(r: &rusqlite::Row) -> rusqlite::Result<OrphanedSession> {
    let column_kind = AgentKind::parse(&r.get::<_, String>(2)?).unwrap_or_default();
    let acp_provider: Option<String> = r.get(8)?;
    let backend: Option<String> = r.get(9)?;
    Ok(OrphanedSession {
        creation_source: row_creation_source(r)?,
        session_id: r.get(0)?,
        project_id: ProjectId(r.get(1)?),
        kind: column_kind.of_chat_row(acp_provider.as_deref()),
        name: r.get(3)?,
        branch: r.get(4)?,
        worktree_path: PathBuf::from(r.get::<_, String>(5)?),
        created_at: r.get(6)?,
        orphaned_at: r.get(7)?,
        transcript_bytes: None,
        live: false,
        from_transcript: false,
        acp_provider,
        backend: backend.as_deref().and_then(Backend::parse),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_tree() {
        let store = Store::open_in_memory().unwrap();
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "demo".into(),
            repo_path: "/tmp/demo".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let worktree = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/demo".into(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&worktree).unwrap();
        let agent = Agent {
            creation_source: Some(berth_core::SessionCreationSource::Agent),
            id: AgentId::generate(),
            worktree_id: worktree.id.clone(),
            name: "agent-1".into(),
            status: AgentStatus::Running,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Claude,
            model: Some("opus".into()),
            effort: Some("high".into()),
            session_id: Some("sess-123".into()),
            sort_order: 0,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        };
        let pr_url = "https://github.com/PetukhovArt/berth/pull/42";
        store
            .insert_agent_with_launch_context(
                &agent,
                false,
                Some(pr_url),
                Some("personal/reviewer@abc123"),
            )
            .unwrap();
        let codex_agent = Agent {
            creation_source: None,
            id: AgentId::generate(),
            worktree_id: worktree.id.clone(),
            name: "agent-2".into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Codex,
            model: None,
            effort: None,
            session_id: None,
            sort_order: 1,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        };
        store.insert_agent(&codex_agent).unwrap();
        let cursor_agent = Agent {
            creation_source: None,
            id: AgentId::generate(),
            worktree_id: worktree.id.clone(),
            name: "agent-3".into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Cursor,
            model: None,
            effort: None,
            session_id: None,
            sort_order: 2,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        };
        store.insert_agent(&cursor_agent).unwrap();

        let (projects, worktrees, agents, _terms) = store.load_tree().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(worktrees.len(), 1);
        assert_eq!(agents.len(), 3);
        assert_eq!(agents[0].status, AgentStatus::Running);
        assert_eq!(agents[0].kind, AgentKind::Claude);
        assert_eq!(agents[0].session_id.as_deref(), Some("sess-123"));
        assert_eq!(agents[0].model.as_deref(), Some("opus"));
        assert_eq!(agents[0].effort.as_deref(), Some("high"));
        assert_eq!(
            agents[0].definition.as_deref(),
            Some("personal/reviewer@abc123")
        );
        assert_eq!(agents[1].definition, None);
        assert_eq!(agents[0].creation_source, agent.creation_source);
        assert_eq!(agents[1].creation_source, None);
        assert_eq!(
            store.agent_pr_url(&agents[0].id).unwrap().as_deref(),
            Some(pr_url)
        );
        assert_eq!(store.agent_pr_url(&agents[1].id).unwrap(), None);
        assert_eq!(agents[1].kind, AgentKind::Codex);
        assert_eq!(agents[1].model, None);
        assert_eq!(agents[2].kind, AgentKind::Cursor);
    }

    #[test]
    fn external_session_archive_marks_survive_reopen_and_are_keyed_by_kind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        {
            let store = Store::open(&path).unwrap();
            let first = store
                .archive_external_session(AgentKind::Claude, "abc")
                .unwrap();
            assert_eq!(first.session_id, "abc");
            store
                .archive_external_session(AgentKind::Codex, "abc")
                .unwrap();
            let again = store
                .archive_external_session(AgentKind::Claude, "abc")
                .unwrap();
            assert!(again.archived_at >= first.archived_at);
        }
        let store = Store::open(&path).unwrap();
        let marks = store.load_archived_external_sessions().unwrap();
        assert_eq!(marks.len(), 2);
        assert!(marks
            .iter()
            .any(|m| m.kind == AgentKind::Claude && m.session_id == "abc"));

        store
            .unarchive_external_session(AgentKind::Claude, "abc")
            .unwrap();
        store
            .unarchive_external_session(AgentKind::Claude, "missing")
            .unwrap();
        let marks = store.load_archived_external_sessions().unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].kind, AgentKind::Codex);
    }

    /// Real upgrade path: a v9 database still carrying `todos` rows walks
    /// the whole chain — 10's rebuild, 15's rename, 21's DROP — and lands
    /// with the table retired rather than erroring partway.
    #[test]
    fn migration_21_retires_notes_from_a_v9_database() {
        let path = std::env::temp_dir().join(format!("berth-mig21-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().take(9).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at) VALUES ('p1', 'p', '/tmp/p', 0, 0);
                 INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at) VALUES ('w1', 'p1', '/tmp/p', 'main', 1, 0, 0);
                 INSERT INTO todos (id, worktree_id, text, done, sort_order, created_at) VALUES ('t1', 'w1', 'old note', 1, 3, 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        // The project survived the walk; neither the original table name nor
        // the renamed one is left behind.
        assert_eq!(store.load_tree().unwrap().0.len(), 1);
        let conn = store.conn.lock().unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('notes', 'todos')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
        drop(conn);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// A database already at v21 gains nullable PR launch context without
    /// rewriting or invalidating its existing AGENT rows.
    #[test]
    fn migration_22_adds_pr_context_without_backfill() {
        let path = std::env::temp_dir().join(format!("berth-mig22-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().take(21).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                   VALUES ('p1', 'p', '/tmp/p', 0, 0, 'default');
                 INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at, pinned)
                   VALUES ('w1', 'p1', '/tmp/p', 'main', 1, 0, 0, 0);
                 INSERT INTO agents (id, worktree_id, name, created_at)
                   VALUES ('a1', 'w1', 'existing', 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        assert_eq!(store.agent_pr_url(&AgentId("a1".into())).unwrap(), None);
        let version: i64 = store
            .conn
            .lock()
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        // "as far as the migrations go", not a literal — the assertion is
        // that opening an old database runs every one of them, and pinning
        // the number here would fail on the next migration instead.
        assert_eq!(version, MIGRATIONS.len() as i64);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[test]
    fn usage_owner_upgrade_retries_without_claiming_existing_agents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.db");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| sql.contains("CREATE TABLE usage_identities"))
            .unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO projects(id,name,repo_path,created_at,workspace_id)
             VALUES ('p','project','repo',0,'default');
             INSERT INTO worktrees(id,project_id,path,branch,created_at)
             VALUES ('w','p','tree','main',0);
             INSERT INTO agents(id,worktree_id,name,created_at) VALUES('a','w','existing',0);
             CREATE TABLE usage_owners (id TEXT);",
        )
        .unwrap();
        drop(conn);
        assert!(Store::open(&path).is_err());
        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE usage_owners")
            .unwrap();
        let store = Store::open(&path).unwrap();
        let id = AgentId("a".into());
        assert_eq!(store.get_agent(&id).unwrap().unwrap().name, "existing");
        let claimed: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM usage_owners", [], |row| row.get(0))
            .unwrap();
        assert_eq!(claimed, 0);
    }

    #[test]
    fn usage_upgrade_keeps_legacy_counts_unpriced_until_measured_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.db");
        let db = Connection::open(&path).unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| sql.contains("ADD COLUMN total_known"))
            .unwrap();
        db.pragma_update(None, "foreign_keys", "OFF").unwrap();
        for migration in &MIGRATIONS[..before] {
            db.execute_batch(migration).unwrap();
        }
        db.pragma_update(None, "user_version", before as i64)
            .unwrap();
        db.execute_batch(
            "INSERT INTO projects(id,name,repo_path,created_at,workspace_id) VALUES('p','project','repo',0,'default');
             INSERT INTO worktrees(id,project_id,path,branch,created_at) VALUES('w','p','tree','main',0);
             INSERT INTO agents(id,worktree_id,name,created_at) VALUES('a','w','existing',0);
             INSERT INTO agent_usage VALUES('a','session','model',10,20,3,4,5,'lease',7,6);",
        ).unwrap();
        drop(db);
        let store = Store::open(&path).unwrap();
        let rates = serde_json::from_str(r#"{"model":{"input":1,"output":2,"cache_read":1,"cache_write_5m":1,"cache_write_1h":1}}"#).unwrap();
        let usage = |store: &Store| {
            let data = crate::usage_store::get(store, None, &rates).unwrap();
            serde_json::from_str::<serde_json::Value>(&data).unwrap()["agents"][0].clone()
        };
        let old = usage(&store);
        assert_eq!(old["partial"], true);
        assert_eq!(old["total_known"], false);
        assert!(old["cost"].is_null());
        assert!(store.conn().query_row(
            "SELECT input=10 AND output=20 AND cache_read=3 AND cache_write_5m=4 AND cache_write_1h=5
                   AND lease='lease' AND updated_at=7 AND reported_at=6 FROM agent_usage", [], |r| r.get::<_, bool>(0)
        ).unwrap());
        let agent = AgentId("a".into());
        let mut tokens = berth_core::TokenUsage::default();
        tokens.add(
            "model",
            &berth_core::ModelTokens {
                input: 5,
                ..Default::default()
            },
        );
        let mut sweep = crate::usage::Sweep::default();
        sweep.sessions.insert(agent.clone(), "session".into());
        sweep.tokens.insert(agent, tokens);
        crate::usage_store::record(&store, &sweep).unwrap();
        drop(store);
        let current = usage(&Store::open(&path).unwrap());
        assert_eq!(current["partial"], false);
        assert_eq!(current["total_known"], true);
        assert!(current["cost"].is_number());
    }

    #[test]
    fn usage_messages_upgrade_preserves_cursors_and_retries_after_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.db");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| sql.contains("CREATE TABLE usage_message_origins"))
            .unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO usage_cursors(source,hub,member,workspace,revision,cursor,partial,updated_at)
             VALUES ('source','hub','member','workspace','revision','cursor',1,0);
             CREATE TABLE usage_message_origins (id TEXT);",
        ).unwrap();
        drop(conn);
        assert!(Store::open(&path).is_err());
        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE usage_message_origins")
            .unwrap();
        let store = Store::open(&path).unwrap();
        let db = store.conn();
        let saved: (String, i64, bool) = db
            .query_row(
                "SELECT cursor, message_origins, partial FROM usage_cursors WHERE source='source'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(saved, ("cursor".to_owned(), 0, true));
        db.execute_batch(
            "INSERT INTO usage_message_origins VALUES ('source', zeroblob(32), 0);
             DELETE FROM usage_cursors WHERE source='source';",
        )
        .unwrap();
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM usage_message_origins", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn migration_backend_reads_old_rows_by_kind() {
        let path =
            std::env::temp_dir().join(format!("berth-mig-backend-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().take(MIGRATIONS.len() - 1).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                   VALUES ('p1', 'p', '/tmp/p', 0, 0, 'default');
                 INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at, pinned)
                   VALUES ('w1', 'p1', '/tmp/p', 'main', 1, 0, 0, 0);
                 INSERT INTO agents (id, worktree_id, name, kind, created_at)
                   VALUES ('terminal', 'w1', 'a', 'claude', 0), ('chat', 'w1', 'b', 'acp', 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let backend = |id: &str| {
            store
                .get_agent(&AgentId(id.into()))
                .unwrap()
                .unwrap()
                .backend
        };
        assert_eq!(backend("terminal"), Backend::Terminal);
        assert_eq!(backend("chat"), Backend::Chat);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// Real upgrade path: a v12 database (pre-workspaces) gains the
    /// 'default' workspace, marked open, with every existing project in it.
    #[test]
    fn migration_13_moves_existing_projects_into_default_workspace() {
        let path = std::env::temp_dir().join(format!("berth-mig13-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().take(12).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at) VALUES ('p1', 'p', '/tmp/p', 0, 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let workspaces = store.load_workspaces().unwrap();
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].id.as_str(), DEFAULT_WORKSPACE_ID);
        assert_eq!(workspaces[0].name, "default");
        assert_eq!(
            store.active_workspace_id().unwrap().as_str(),
            DEFAULT_WORKSPACE_ID
        );
        let (projects, _, _, _) = store.load_tree().unwrap();
        assert_eq!(projects[0].workspace_id.as_str(), DEFAULT_WORKSPACE_ID);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[test]
    fn migration_hub_projects_keeps_projects_and_cascades_with_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().enumerate().take(MIGRATIONS.len() - 3) {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                   VALUES ('p1', 'p', '/tmp/p', 0, 0, 'default');",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let (projects, _, _, _) = store.load_tree().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id.as_str(), "p1");
        store
            .conn()
            .execute(
                "INSERT INTO hub_projects (project_id, hub_key, hub_project) VALUES ('p1', 'embedded', 'p-1')",
                [],
            )
            .unwrap();
        store.delete_project(&ProjectId("p1".into())).unwrap();
        let left: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM hub_projects", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// Real upgrade path: a v17 database still carries the project divider
    /// columns (with data in them). Migration 18 drops them and the
    /// projects underneath load untouched.
    #[test]
    fn migration_18_drops_the_divider_columns() {
        let path = std::env::temp_dir().join(format!("berth-mig18-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            for (i, migration) in MIGRATIONS.iter().take(17).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, divider_after, divider_label, divider_before, divider_before_label, workspace_id)
                   VALUES ('p1', 'one', '/tmp/one', 0, 0, 1, 'work', 1, 'top', 'default');
                 INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                   VALUES ('p2', 'two', '/tmp/two', 1, 0, 'default');",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let (projects, _, _, _) = store.load_tree().unwrap();
        assert_eq!(
            projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(projects[0].sort_order, 0);
        assert_eq!(projects[1].workspace_id.as_str(), DEFAULT_WORKSPACE_ID);
        let columns: Vec<String> = store
            .conn
            .lock()
            .unwrap()
            .prepare("PRAGMA table_info(projects)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            !columns.iter().any(|c| c.starts_with("divider")),
            "divider columns survived the migration: {columns:?}"
        );
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// Real upgrade path: a v13 database (global UNIQUE on repo_path) is
    /// rebuilt so the same repo can live in several workspaces. The rebuild
    /// drops the old projects table — child rows must survive it.
    #[test]
    fn migration_14_scopes_repo_uniqueness_to_workspace() {
        let path = std::env::temp_dir().join(format!("berth-mig14-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            for (i, migration) in MIGRATIONS.iter().take(13).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id) VALUES ('p1', 'p', '/tmp/p', 0, 0, 'default');
                 INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at) VALUES ('w1', 'p1', '/tmp/p', 'main', 1, 0, 0);
                 INSERT INTO agents (id, worktree_id, name, created_at) VALUES ('a1', 'w1', 'agent', 0);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let (projects, worktrees, agents, _) = store.load_tree().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(worktrees.len(), 1, "worktrees must survive the rebuild");
        assert_eq!(agents.len(), 1, "agents must survive the rebuild");

        // The same repo is now welcome in a second workspace…
        store
            .insert_workspace(&Workspace {
                id: WorkspaceId("w2".into()),
                name: "second".into(),
            })
            .unwrap();
        let dup = |id: &str, workspace: &str| Project {
            id: ProjectId(id.into()),
            name: "p".into(),
            workspace_id: WorkspaceId(workspace.into()),
            repo_path: PathBuf::from("/tmp/p"),
            sort_order: 1,
            pin_order: None,
        };
        store.insert_project(&dup("p2", "w2")).unwrap();
        // …but still refused twice in the same one.
        assert!(store.insert_project(&dup("p3", "default")).is_err());

        // Path lookups resolve per workspace.
        assert_eq!(
            store
                .project_in_workspace(Path::new("/tmp/p"), &WorkspaceId("w2".into()))
                .unwrap(),
            Some(ProjectId("p2".into()))
        );
        assert_eq!(
            store
                .project_in_workspace(Path::new("/tmp/p"), &WorkspaceId("empty".into()))
                .unwrap(),
            None
        );
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[test]
    fn workspace_crud_and_active_flag() {
        let store = Store::open_in_memory().unwrap();
        // The migration seeds the open 'default' workspace.
        let workspaces = store.load_workspaces().unwrap();
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].name, "default");
        assert_eq!(
            store.active_workspace_id().unwrap().as_str(),
            DEFAULT_WORKSPACE_ID
        );

        let client = Workspace {
            id: WorkspaceId("ws-client".into()),
            name: "client".into(),
        };
        store.insert_workspace(&client).unwrap();
        assert_eq!(store.count_workspaces().unwrap(), 2);
        assert_eq!(
            store.workspace_by_name("client").unwrap(),
            Some(client.id.clone())
        );
        // UNIQUE name: a duplicate insert errors.
        assert!(store
            .insert_workspace(&Workspace {
                id: WorkspaceId("ws-dup".into()),
                name: "client".into(),
            })
            .is_err());

        // Exactly one open workspace at a time.
        store.set_active_workspace(&client.id).unwrap();
        assert_eq!(store.active_workspace_id().unwrap(), client.id);
        store
            .set_active_workspace(&WorkspaceId(DEFAULT_WORKSPACE_ID.into()))
            .unwrap();
        assert_eq!(
            store.active_workspace_id().unwrap().as_str(),
            DEFAULT_WORKSPACE_ID
        );

        store.rename_workspace(&client.id, "acme").unwrap();
        assert_eq!(
            store.get_workspace(&client.id).unwrap().unwrap().name,
            "acme"
        );
        assert_eq!(store.workspace_by_name("client").unwrap(), None);

        // Projects count per workspace; inserts land where they say.
        let project = Project {
            workspace_id: client.id.clone(),
            id: ProjectId::generate(),
            name: "demo".into(),
            repo_path: "/tmp/demo".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        assert_eq!(store.count_workspace_projects(&client.id).unwrap(), 1);
        assert_eq!(
            store
                .count_workspace_projects(&WorkspaceId(DEFAULT_WORKSPACE_ID.into()))
                .unwrap(),
            0
        );
        let (projects, _, _, _) = store.load_tree().unwrap();
        assert_eq!(projects[0].workspace_id, client.id);

        // The FK keeps a populated workspace undeletable; empty it first.
        assert!(store.delete_workspace(&client.id).is_err());
        store.delete_project(&project.id).unwrap();
        store.delete_workspace(&client.id).unwrap();
        assert_eq!(store.count_workspaces().unwrap(), 1);
    }

    #[test]
    fn auto_title_pending_lifecycle() {
        let store = Store::open_in_memory().unwrap();
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "p".into(),
            repo_path: "/tmp/p".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let wt = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/p".into(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&wt).unwrap();
        let agent = |id: &str| Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: wt.id.clone(),
            name: "agent-1".into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Claude,
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        };

        // Default-named session: pending until the agent titles it, and the
        // conditional rename fires exactly once.
        store
            .insert_agent_with_auto_title(&agent("a1"), true)
            .unwrap();
        let id = AgentId("a1".into());
        assert!(store.agent_auto_title_pending(&id).unwrap());
        assert!(store
            .rename_agent_if_auto_pending(&id, "Fix Login Redirect")
            .unwrap());
        assert!(!store.agent_auto_title_pending(&id).unwrap());
        assert!(!store
            .rename_agent_if_auto_pending(&id, "Second Attempt")
            .unwrap());
        assert_eq!(
            store.get_agent(&id).unwrap().unwrap().name,
            "Fix Login Redirect"
        );

        // A user rename retires the pending flag so a late agent attempt
        // can't clobber the user's choice.
        store
            .insert_agent_with_auto_title(&agent("a2"), true)
            .unwrap();
        let id = AgentId("a2".into());
        store.rename_agent(&id, "my session").unwrap();
        assert!(!store.agent_auto_title_pending(&id).unwrap());
        assert!(!store.rename_agent_if_auto_pending(&id, "Nope").unwrap());
        assert_eq!(store.get_agent(&id).unwrap().unwrap().name, "my session");

        // Custom-named sessions (plain insert) never pend; unknown ids
        // report not-pending instead of erroring.
        store.insert_agent(&agent("a3")).unwrap();
        assert!(!store
            .agent_auto_title_pending(&AgentId("a3".into()))
            .unwrap());
        assert!(!store
            .agent_auto_title_pending(&AgentId("ghost".into()))
            .unwrap());

        // The newer rename wins whichever side made it. A CLI rename made
        // before the first prompt counts as titled, so the auto-title can't
        // replace it; a berth rename then stands while the CLI keeps
        // repeating its old name, until the CLI renames again.
        store
            .insert_agent_with_auto_title(&agent("a4"), true)
            .unwrap();
        let id = AgentId("a4".into());
        let name = |store: &Store| store.get_agent(&id).unwrap().unwrap().name;
        assert!(store.adopt_cli_title(&id, "review-angles").unwrap());
        assert!(!store.agent_auto_title_pending(&id).unwrap());
        assert!(!store
            .rename_agent_if_auto_pending(&id, "Review Test")
            .unwrap());
        assert_eq!(name(&store), "review-angles");
        assert!(!store.adopt_cli_title(&id, "review-angles").unwrap());
        store.rename_agent(&id, "from berth").unwrap();
        assert!(!store.adopt_cli_title(&id, "review-angles").unwrap());
        assert_eq!(name(&store), "from berth");
        assert!(store.adopt_cli_title(&id, "renamed again").unwrap());
        assert_eq!(name(&store), "renamed again");
    }

    #[test]
    fn cascade_delete_project_removes_children() {
        let store = Store::open_in_memory().unwrap();
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "demo".into(),
            repo_path: "/tmp/demo".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let worktree = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/demo".into(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&worktree).unwrap();
        store
            .insert_terminal(&TerminalTab {
                id: TerminalId::generate(),
                worktree_id: worktree.id.clone(),
                name: "shell".into(),
                sort_order: 0,
                alive: false,
                session_id: None,
            })
            .unwrap();

        store.delete_project(&project.id).unwrap();
        let (projects, worktrees, _agents, terminals) = store.load_tree().unwrap();
        assert!(projects.is_empty());
        assert!(worktrees.is_empty());
        assert!(terminals.is_empty());
    }

    #[test]
    fn sweep_disconnected_only_hits_live_statuses() {
        let store = Store::open_in_memory().unwrap();
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "p".into(),
            repo_path: "/tmp/p".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let wt = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/p".into(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&wt).unwrap();
        for (name, status) in [
            ("a", AgentStatus::Running),
            ("b", AgentStatus::Finished),
            ("c", AgentStatus::NeedsFeedback),
        ] {
            store
                .insert_agent(&Agent {
                    creation_source: None,
                    id: AgentId(format!("agent-{name}")),
                    worktree_id: wt.id.clone(),
                    name: name.into(),
                    status,
                    archived: false,
                    archived_at: 0,
                    ended_at: 0,
                    unseen: false,
                    kind: AgentKind::Claude,
                    model: None,
                    effort: None,
                    session_id: None,
                    sort_order: 0,
                    status_changed_at: 0,
                    alive: false,
                    suggested_prompt: None,
                    provider_error: None,
                    routed_from: None,
                    route_suggestion: None,
                    resume_failure: None,
                    work_item: None,
                    stage: None,
                    definition: None,
                    acp_provider: None,
                    backend: Backend::Terminal,
                })
                .unwrap();
        }
        let swept = store
            .sweep_after_boot(crate::status::after_daemon_boot)
            .unwrap();
        assert_eq!(swept.len(), 2);
        let (_, _, agents, _) = store.load_tree().unwrap();
        assert_eq!(
            agents
                .iter()
                .filter(|a| a.status == AgentStatus::Disconnected)
                .count(),
            2
        );
        assert_eq!(
            agents
                .iter()
                .filter(|a| a.status == AgentStatus::Finished)
                .count(),
            1
        );
    }

    /// `Agent::unseen` rides along with the status: a live turn landing on
    /// finished raises it, staying there keeps it, leaving drops it. Fresh
    /// and archived rows never raise it, archiving takes it away, and a
    /// daemon restart leaves finished rows — flag included — alone.
    /// `mark_agent_seen` reports whether it had anything to clear.
    #[test]
    fn unseen_follows_the_status_and_clears_on_seen() {
        let store = Store::open_in_memory().unwrap();
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "demo".into(),
            repo_path: "/tmp/demo".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let worktree = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/demo".into(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&worktree).unwrap();
        let seed = |name: &str, status: AgentStatus| {
            let agent = Agent {
                creation_source: None,
                id: AgentId::generate(),
                worktree_id: worktree.id.clone(),
                name: name.into(),
                status,
                archived: false,
                archived_at: 0,
                ended_at: 0,
                unseen: false,
                kind: AgentKind::Claude,
                model: None,
                effort: None,
                session_id: None,
                sort_order: 0,
                status_changed_at: 0,
                alive: false,
                suggested_prompt: None,
                provider_error: None,
                routed_from: None,
                route_suggestion: None,
                resume_failure: None,
                work_item: None,
                stage: None,
                definition: None,
                acp_provider: None,
                backend: Backend::Terminal,
            };
            store.insert_agent(&agent).unwrap();
            agent.id
        };
        let unseen = |id: &AgentId| store.get_agent(id).unwrap().unwrap().unseen;
        let flip = |id: &AgentId, status: AgentStatus| {
            store.set_agent_status(id, status).unwrap().1.after.unseen
        };

        let a = seed("a", AgentStatus::Running);
        assert!(!unseen(&a));
        assert!(flip(&a, AgentStatus::Finished), "yellow → green raises it");
        assert!(unseen(&a));
        assert!(flip(&a, AgentStatus::Finished), "staying finished keeps it");
        assert!(!flip(&a, AgentStatus::Running), "a new turn drops it");
        assert!(!unseen(&a));
        assert!(!flip(&a, AgentStatus::NeedsFeedback));
        assert!(
            flip(&a, AgentStatus::Finished),
            "red → green is a finish too"
        );
        assert!(
            store.mark_agent_seen(&a).unwrap(),
            "there was something to clear"
        );
        assert!(!unseen(&a));
        assert!(
            !store.mark_agent_seen(&a).unwrap(),
            "already clear: nothing to broadcast"
        );

        // The tree load carries it, same as the single-row read.
        flip(&a, AgentStatus::Running);
        flip(&a, AgentStatus::Finished);
        let (_, _, agents, _) = store.load_tree().unwrap();
        assert!(agents.iter().find(|x| x.id == a).unwrap().unseen);

        // Archiving takes it away, and an archived row never raises it.
        store.set_agent_archived(&a, true).unwrap();
        assert!(!unseen(&a));
        flip(&a, AgentStatus::Running);
        assert!(
            !flip(&a, AgentStatus::Finished),
            "archived rows are out of sight"
        );

        let d = seed("d", AgentStatus::Fresh);
        flip(&d, AgentStatus::Running);
        assert!(flip(&d, AgentStatus::Finished));
        store.set_agent_ended(&d, true).unwrap();
        assert!(!unseen(&d), "ending takes it away");
        assert!(store.get_agent(&d).unwrap().unwrap().is_ended());
        flip(&d, AgentStatus::Running);
        assert!(
            !flip(&d, AgentStatus::Finished),
            "ended rows are out of sight"
        );
        store.set_agent_ended(&d, false).unwrap();
        assert_eq!(store.get_agent(&d).unwrap().unwrap().ended_at, 0);

        // A Stop berth never saw the prompt for is not a yellow → green.
        let b = seed("b", AgentStatus::Fresh);
        assert!(!flip(&b, AgentStatus::Finished));

        // A daemon restart disconnects live rows and leaves finished ones alone.
        let c = seed("c", AgentStatus::Running);
        assert!(flip(&c, AgentStatus::Finished));
        store
            .sweep_after_boot(crate::status::after_daemon_boot)
            .unwrap();
        assert!(unseen(&c), "still waiting to be read after the restart");
    }

    #[test]
    fn notice_only_items_do_not_count_as_conversation_history() {
        let store = Store::open_in_memory().unwrap();
        let (_, _, agent) = project_with_agent(&store, None);
        store
            .put_acp_item(&agent, 1, r#"{"Notice":{"text":"Session status"}}"#, 10)
            .unwrap();
        assert!(!store.has_acp_conversation(&agent).unwrap());
        store
            .put_acp_item(&agent, 2, r#"{"User":{"text":"hello"}}"#, 10)
            .unwrap();
        assert!(store.has_acp_conversation(&agent).unwrap());
    }

    /// A worktree row and one agent in it, the setup every orphan test wants.
    fn project_with_agent(
        store: &Store,
        session_id: Option<&str>,
    ) -> (ProjectId, WorktreeId, AgentId) {
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId::generate(),
            name: "demo".into(),
            repo_path: "/tmp/demo".into(),
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        let worktree = Worktree {
            id: WorktreeId::generate(),
            project_id: project.id.clone(),
            path: "/tmp/demo-worktrees/feat".into(),
            branch: "feat".into(),
            is_main: false,
            sort_order: 0,
        };
        store.insert_worktree(&worktree).unwrap();
        let agent = Agent {
            creation_source: None,
            id: AgentId::generate(),
            worktree_id: worktree.id.clone(),
            name: "hook-status".into(),
            status: AgentStatus::Finished,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Codex,
            model: None,
            effort: None,
            session_id: session_id.map(str::to_string),
            sort_order: 0,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        };
        store.insert_agent(&agent).unwrap();
        (project.id, worktree.id, agent.id)
    }

    /// The whole point of the table: the agent row is cascade-deleted with
    /// its worktree, and the CLI session id survives that anyway, together
    /// with enough context to show a row the user can recognise.
    #[test]
    fn deleting_a_worktree_keeps_its_resumable_sessions() {
        let store = Store::open_in_memory().unwrap();
        let (project_id, worktree_id, _) = project_with_agent(&store, Some("sid-1"));

        store.orphan_sessions_in_worktree(&worktree_id).unwrap();
        store.delete_worktree(&worktree_id).unwrap();

        let (_, worktrees, agents, _) = store.load_tree().unwrap();
        assert!(worktrees.is_empty(), "the worktree is gone");
        assert!(agents.is_empty(), "the cascade took the agent row");

        let orphans = store.load_orphaned_sessions(&project_id).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].session_id, "sid-1");
        assert_eq!(orphans[0].branch, "feat");
        assert_eq!(orphans[0].name, "hook-status");
        assert_eq!(orphans[0].kind, AgentKind::Codex, "not a Claude-only table");
        assert_eq!(
            orphans[0].worktree_path,
            PathBuf::from("/tmp/demo-worktrees/feat")
        );
        assert!(orphans[0].orphaned_at > 0, "stamped when it was kept");
        assert!(
            orphans[0].transcript_bytes.is_none(),
            "whether a transcript survives is the disk scan's answer, not a column"
        );
    }

    /// An agent the CLI never reported a session for cannot be resumed, so
    /// keeping a row for it would only offer the user a dead end.
    #[test]
    fn a_session_with_no_cli_id_is_not_kept() {
        let store = Store::open_in_memory().unwrap();
        let (project_id, worktree_id, _) = project_with_agent(&store, None);

        assert_eq!(store.orphan_sessions_in_worktree(&worktree_id).unwrap(), 0);
        store.delete_worktree(&worktree_id).unwrap();
        assert!(store
            .load_orphaned_sessions(&project_id)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn migration_orphan_profile_keeps_old_rows_and_records_new_ones() {
        const PROFILE: &str = "claude-profile-01arz3ndektsv4rrffq69g5fav";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        {
            let conn = Connection::open(&path).unwrap();
            let before = MIGRATIONS
                .iter()
                .position(|m| m.contains("orphaned_acp_items"))
                .unwrap();
            for (i, migration) in MIGRATIONS.iter().take(before).enumerate() {
                conn.execute_batch(&format!(
                    "BEGIN; {migration}; PRAGMA user_version = {}; COMMIT;",
                    i + 1
                ))
                .unwrap();
            }
            conn.execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                   VALUES ('p1', 'p', '/tmp/p', 0, 0, 'default');
                 INSERT INTO worktrees (id, project_id, path, branch, is_main, sort_order, created_at, pinned)
                   VALUES ('w1', 'p1', '/tmp/p-worktrees/feat', 'feat', 0, 0, 0, 0);
                 INSERT INTO orphaned_sessions
                   (session_id, project_id, kind, name, branch, worktree_path, created_at, orphaned_at)
                   VALUES ('old', 'p1', 'claude', 'before', 'b', '/tmp/gone', 0, 1);",
            )
            .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let old = store.get_orphaned_session("old").unwrap().unwrap();
        assert_eq!((old.acp_provider, old.backend), (None, None));
        assert_eq!(old.creation_source, None);

        let (agent, worktree) = (AgentId("a1".into()), WorktreeId("w1".into()));
        store
            .insert_acp_agent(
                &agent,
                &worktree,
                "chat",
                PROFILE,
                false,
                Some(AgentOrigin {
                    definition: None,
                    creation_source: Some(berth_core::SessionCreationSource::Manual),
                }),
            )
            .unwrap();
        store.set_agent_session_id(&agent, Some("new")).unwrap();
        store.put_acp_item(&agent, 1, "\"first\"", 10).unwrap();
        store.orphan_sessions_in_worktree(&worktree).unwrap();
        store.put_acp_item(&agent, 2, "\"second\"", 10).unwrap();
        store.orphan_sessions_in_worktree(&worktree).unwrap();
        store.delete_worktree(&worktree).unwrap();

        let new = store.get_orphaned_session("new").unwrap().unwrap();
        assert_eq!(new.acp_provider.as_deref(), Some(PROFILE));
        assert_eq!(new.backend, Some(Backend::Chat));
        assert_eq!(
            new.creation_source,
            Some(berth_core::SessionCreationSource::Manual)
        );
        assert_eq!(
            store.orphaned_acp_items("new").unwrap(),
            [(1, "\"first\"".to_string()), (2, "\"second\"".to_string())]
        );
    }

    /// Resuming stamps the row instead of removing it: the spawn can still
    /// discover the CLI has dropped the conversation and fall back to a cold
    /// start, and a row deleted here would make that loss unrepeatable.
    #[test]
    fn resuming_an_orphan_keeps_the_row() {
        let store = Store::open_in_memory().unwrap();
        let (project_id, worktree_id, _) = project_with_agent(&store, Some("sid-1"));
        store.orphan_sessions_in_worktree(&worktree_id).unwrap();
        store.delete_worktree(&worktree_id).unwrap();

        store.set_orphan_resumed("sid-1").unwrap();

        assert_eq!(store.load_orphaned_sessions(&project_id).unwrap().len(), 1);
        assert!(store.get_orphaned_session("sid-1").unwrap().is_some());
    }

    /// The "already running" guard of a resume asks this, and a query that
    /// errors turns every Project sessions resume into a refusal.
    #[test]
    fn agents_are_found_by_their_cli_session_id() {
        let store = Store::open_in_memory().unwrap();
        let (_, _, agent_id) = project_with_agent(&store, Some("sid-1"));

        assert_eq!(
            store.agent_ids_by_session_id("sid-1").unwrap(),
            vec![agent_id]
        );
        assert!(store.agent_ids_by_session_id("sid-2").unwrap().is_empty());
    }

    /// The rows hang off the project, so removing the project takes them —
    /// nothing is left pointing at a repo berth no longer knows.
    #[test]
    fn orphaned_sessions_go_with_their_project() {
        let store = Store::open_in_memory().unwrap();
        let (project_id, worktree_id, _) = project_with_agent(&store, Some("sid-1"));
        store.orphan_sessions_in_worktree(&worktree_id).unwrap();

        store.delete_project(&project_id).unwrap();

        assert!(store.get_orphaned_session("sid-1").unwrap().is_none());
    }
}
