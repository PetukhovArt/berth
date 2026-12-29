use crate::agent;
use crate::registry::Daemon;
use crate::status::HookEvent;
use berth_core::{Agent, AgentId, AgentKind, ResumeFailure};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

static FAILURES: LazyLock<Mutex<HashMap<AgentId, ResumeFailure>>> = LazyLock::new(Default::default);

pub fn on_reopen(session_id: Option<&str>) -> Option<ResumeFailure> {
    session_id
        .is_none_or(str::is_empty)
        .then_some(ResumeFailure::NoSessionId)
}

pub fn record(id: &AgentId, failure: Option<ResumeFailure>) {
    let mut failures = FAILURES.lock().unwrap();
    match failure {
        Some(failure) => failures.insert(id.clone(), failure),
        None => failures.remove(id),
    };
}

pub fn decorate(agent: &mut Agent) {
    agent.resume_failure = FAILURES.lock().unwrap().get(&agent.id).copied();
}

pub fn forget_on(id: &AgentId, event: &HookEvent) -> bool {
    matches!(event, HookEvent::UserPromptSubmit) && FAILURES.lock().unwrap().remove(id).is_some()
}

impl Daemon {
    pub(crate) fn note_reopen(&self, agent: &Agent) {
        if let Some(failure) = on_reopen(agent.session_id.as_deref()) {
            tracing::info!(agent = %agent.id, "no stored session id, the agent starts a new conversation");
            record(&agent.id, Some(failure));
        }
    }

    pub fn forget_resume_failure(&self, id: &AgentId, event: &HookEvent) {
        if forget_on(id, event) {
            let _ = self.broadcast_agent(id);
        }
    }
}

pub const FRESH_START_NOTICE: &str =
    "\x1b[2m[berth: claude never saved the previous conversation, starting a new one]\x1b[0m\r\n";

pub fn claude_transcript_missing(kind: AgentKind, session_id: Option<&str>, root: &Path) -> bool {
    let Some(sid) = session_id else {
        return false;
    };
    if !agent::transcripts(kind) || sid.is_empty() || sid.contains(['/', '\\', ':', '.']) {
        return false;
    }
    let Ok(dirs) = std::fs::read_dir(root) else {
        return false;
    };
    let file = format!("{sid}.jsonl");
    !dirs.flatten().any(|dir| dir.path().join(&file).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::{AgentStatus, Backend, WorktreeId};

    fn agent(id: &str) -> Agent {
        Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: WorktreeId("w".into()),
            name: "codex".into(),
            status: AgentStatus::Finished,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            status_changed_at: 0,
            kind: AgentKind::Codex,
            backend: Backend::Terminal,
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            acp_provider: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
        }
    }

    #[test]
    fn reopen_without_a_stored_session_id_is_a_resume_failure() {
        assert_eq!(on_reopen(None), Some(ResumeFailure::NoSessionId));
        assert_eq!(on_reopen(Some("")), Some(ResumeFailure::NoSessionId));
        assert_eq!(on_reopen(Some("019a-codex-thread")), None);
    }

    #[test]
    fn resume_failure_reaches_the_row_until_the_next_prompt() {
        let mut row = agent("resume-failure-row");
        record(&row.id, Some(ResumeFailure::CliExited));
        decorate(&mut row);
        assert_eq!(row.resume_failure, Some(ResumeFailure::CliExited));

        assert!(!forget_on(&row.id, &HookEvent::Stop));
        decorate(&mut row);
        assert_eq!(row.resume_failure, Some(ResumeFailure::CliExited));

        assert!(forget_on(&row.id, &HookEvent::UserPromptSubmit));
        decorate(&mut row);
        assert_eq!(row.resume_failure, None);
        assert!(!forget_on(&row.id, &HookEvent::UserPromptSubmit));

        record(&row.id, Some(ResumeFailure::NoSessionId));
        record(&row.id, None);
        decorate(&mut row);
        assert_eq!(row.resume_failure, None);
    }

    #[test]
    fn missing_only_when_no_project_dir_holds_the_transcript() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("C--Users-me-repo");
        std::fs::create_dir_all(&project).unwrap();
        let sid = "294dfb75-9367-448e-aabf-069d6616dee2";
        assert!(claude_transcript_missing(
            AgentKind::Claude,
            Some(sid),
            root.path()
        ));

        std::fs::write(project.join(format!("{sid}.jsonl")), "{}\n").unwrap();
        assert!(!claude_transcript_missing(
            AgentKind::Claude,
            Some(sid),
            root.path()
        ));

        assert!(!claude_transcript_missing(
            AgentKind::Codex,
            Some("x"),
            root.path()
        ));
        assert!(!claude_transcript_missing(
            AgentKind::Claude,
            None,
            root.path()
        ));
        assert!(!claude_transcript_missing(
            AgentKind::Claude,
            Some("other"),
            &root.path().join("absent")
        ));
    }
}
