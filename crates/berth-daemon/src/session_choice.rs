use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use berth_core::{Agent, AgentId, Backend};

use crate::registry::Daemon;
use crate::self_end::TRANSCRIPT_GRACE;
use crate::status::HookEvent;

const TAIL_BYTES: u64 = 4 * 1024 * 1024;

impl Daemon {
    pub fn keep_session_choice(self: &Arc<Self>, id: &AgentId, event: &HookEvent) {
        if !matches!(event, HookEvent::Stop) {
            return;
        }
        let Ok(Some(at_turn_end)) = self.store.get_agent(id) else {
            return;
        };
        let daemon = self.clone();
        let id = id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(TRANSCRIPT_GRACE).await;
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = daemon.adopt_session_choice(&id, at_turn_end.model.as_deref()) {
                    tracing::warn!(agent = %id, error = %e, "session model and effort not read");
                }
            })
            .await;
        });
    }

    pub(crate) fn adopt_session_choice(
        &self,
        id: &AgentId,
        model_at_turn_end: Option<&str>,
    ) -> Result<()> {
        let Some(agent) = self.store.get_agent(id)? else {
            return Ok(());
        };
        let switched_in_berth_since = agent.model.as_deref() != model_at_turn_end;
        if agent.backend != Backend::Terminal || switched_in_berth_since {
            return Ok(());
        }
        let Some(read) = crate::agent::history(agent.kind).and_then(|h| h.session_choice) else {
            return Ok(());
        };
        let Some(path) = self.session_transcript(&agent) else {
            return Ok(());
        };
        let choice = read(&tail(&path)?, agent.model.as_deref());
        let mut changed = false;
        if let Some(model) = choice.model.filter(|m| agent.model.as_deref() != Some(m)) {
            self.store.set_agent_model(id, Some(&model))?;
            changed = true;
        }
        if let Some(effort) = choice.effort.filter(|e| agent.effort.as_deref() != Some(e)) {
            self.store.set_agent_effort(id, Some(&effort))?;
            changed = true;
        }
        if changed {
            self.broadcast_agent(id)?;
        }
        Ok(())
    }

    fn session_transcript(&self, agent: &Agent) -> Option<PathBuf> {
        let sid = agent.session_id.as_deref()?;
        self.transcript_path(&agent.id)
            .filter(|p| p.file_stem().is_some_and(|s| s == sid) && p.is_file())
            .or_else(|| crate::orphans::find_transcript(sid))
    }
}

fn tail(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{self, Launch};
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
    use berth_core::AgentKind;

    const SID: &str = "0f1e2d3c-aaaa-bbbb-cccc-000000000001";

    fn transcript() -> String {
        [
            r#"{"type":"assistant","message":{"model":"claude-opus-4-7","usage":{"input_tokens":5}}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set effort level to low (saved as your default for new sessions): quick answers</local-command-stdout>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Sonnet 4.6` and saved as your default for new sessions</local-command-stdout>"}}"#,
            r#"{"type":"assistant","message":{"model":"claude-sonnet-4-6","usage":{"input_tokens":9}}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-4-5","usage":{"input_tokens":3}}}"#,
            "",
        ]
        .join("\n")
    }

    #[test]
    fn a_turn_end_keeps_the_model_and_effort_chosen_inside_claude_for_the_next_spawn() {
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "root", "/berth-test/p", true);
        seed_agent(&daemon, "a1", "root", Some(SID));
        let id = AgentId("a1".into());
        daemon.store.set_agent_model(&id, Some("opus")).unwrap();
        daemon.store.set_agent_effort(&id, Some("high")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{SID}.jsonl"));
        std::fs::write(&path, transcript()).unwrap();
        daemon.note_transcript_path(&id, path.to_str().unwrap());

        daemon.adopt_session_choice(&id, Some("opus")).unwrap();

        let row = daemon.store.get_agent(&id).unwrap().unwrap();
        let launch = Launch {
            session: row.session_id.as_deref(),
            model: row.model.as_deref(),
            effort: row.effort.as_deref(),
            prompt: None,
            system_prompt: None,
        };
        let (_, args, _) = agent::terminal(AgentKind::Claude)
            .unwrap()
            .command(&launch, None);
        assert_eq!(
            args[..6],
            [
                "--resume",
                SID,
                "--model",
                "claude-sonnet-4-6",
                "--effort",
                "low"
            ]
        );
    }
}
