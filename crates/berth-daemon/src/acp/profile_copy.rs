use super::providers;
use crate::{not_found, orphans, registry::Daemon};
use anyhow::{ensure, Context, Result};
use berth_core::acp::{AcpItem, AcpItemAt};
use berth_core::{claude_profiles, claude_store, host_text, paths, AgentId, EntityId, WorktreeId};
use berth_transcripts::transcript::{read_transcript_file, Harness, Role};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const PERSONAL: &str = "claude";

impl Daemon {
    pub async fn copy_claude_conversation(
        self: &Arc<Self>,
        worktree_id: &WorktreeId,
        session: &str,
        title: &str,
        target: &str,
    ) -> Result<EntityId> {
        ensure!(
            target == PERSONAL || claude_profiles::is_profile(target),
            host_text!("daemon.claudeCopyProfilesOnly", "choose a Claude profile")
        );
        let config = crate::config::Config::load();
        let provider = providers::resolve_enabled(&config.providers, target)?;
        ensure!(
            provider.driver == PERSONAL,
            host_text!("daemon.claudeCopyProfilesOnly", "choose a Claude profile")
        );
        let worktree = self
            .store
            .get_worktree(worktree_id)?
            .with_context(not_found::worktree)?;
        let mut source = None;
        for id in self.store.agent_ids_by_session_id(session)? {
            if let Some(agent) = self.store.get_agent(&id)? {
                if agent.kind.has_claude_project_history() {
                    source = Some(agent);
                    break;
                }
            }
        }
        let (source_profile, destination, mut history) = if let Some(source) = source {
            let origin = self
                .store
                .get_worktree(&source.worktree_id)?
                .with_context(not_found::worktree)?;
            ensure!(
                origin.project_id == worktree.project_id && source.work_item.is_none(),
                host_text!(
                    "daemon.claudeCopySameProject",
                    "copy a local conversation inside its project"
                )
            );
            ensure!(
                !self
                    .acp
                    .get(&source.id)
                    .is_some_and(|live| live.turn_open.load(Ordering::SeqCst))
                    && !matches!(
                        source.status,
                        berth_core::AgentStatus::Running | berth_core::AgentStatus::NeedsFeedback
                    ),
                host_text!("daemon.waitForTurnEnd", "wait for the turn to end")
            );
            let profile = source.acp_provider.unwrap_or_else(|| PERSONAL.into());
            (profile, origin, self.acp_transcript(&source.id, 0)?)
        } else {
            let (project, worktrees) = self.project_with_worktrees(&worktree.project_id)?;
            let found = orphans::list(&self.store, &project, &worktrees, true)?
                .into_iter()
                .find(|row| row.session_id == session && row.kind.has_claude_project_history())
                .context(host_text!(
                    "daemon.claudeCopyHistoryMissing",
                    "no Claude history found to copy"
                ))?;
            let origin = worktrees
                .into_iter()
                .find(|row| row.path == found.worktree_path)
                .unwrap_or(worktree);
            let (profile, _) = orphans::origin(Some(&found), found.kind, session);
            let profile = profile.unwrap_or_else(|| PERSONAL.into());
            (profile, origin, self.orphaned_history(session)?)
        };
        ensure!(
            source_profile != target
                && (source_profile == PERSONAL || claude_profiles::is_profile(&source_profile)),
            host_text!(
                "daemon.claudeCopyOtherProfile",
                "choose a different Claude profile"
            )
        );
        providers::ensure_git_scope(&config.providers, target, &destination.path)?;
        if let Some(dir) = claude_profiles::config_dir(target) {
            claude_profiles::gateway_settings(&dir).context(host_text!(
                "daemon.claudeCopyConfigure",
                "configure the target Claude profile first"
            ))?;
        }
        let history_missing = || {
            host_text!(
                "daemon.claudeCopyHistoryMissing",
                "no Claude history found to copy"
            )
        };
        let source_root =
            orphans::projects_dir(Some(&source_profile)).with_context(history_missing)?;
        let target_root = orphans::projects_dir(Some(target)).with_context(history_missing)?;
        let cwd = crate::workspace_worktree::launch_dir(&self.store, &destination);
        let copied_session = claude_store::new_session_id();
        let from = session.to_owned();
        let next = copied_session.clone();
        let copied = tokio::task::spawn_blocking(move || {
            copy_history(&source_root, &target_root, &cwd, &from, &next)
        })
        .await??;

        if history.is_empty() {
            history = legacy_history(&copied);
        }
        let name = crate::registry::sanitize_title(title);
        let name = if name.is_empty() {
            provider.name
        } else {
            format!("{name} · {}", provider.name)
        };
        self.open_chat_on(
            &destination.id,
            &name,
            target,
            &copied_session,
            history,
            Some(berth_core::SessionCreationSource::Manual),
        )
        .map(EntityId::Agent)
        .inspect_err(|_| {
            let _ = fs::remove_file(copied);
        })
    }

    pub(crate) fn orphaned_history(&self, session: &str) -> Result<Vec<AcpItemAt>> {
        self.store
            .orphaned_acp_items(session)?
            .into_iter()
            .map(|(seq, item)| {
                Ok(AcpItemAt {
                    seq,
                    item: serde_json::from_str(&item)?,
                })
            })
            .collect()
    }

    pub(crate) fn open_chat_on(
        self: &Arc<Self>,
        worktree: &WorktreeId,
        name: &str,
        provider: &str,
        session: &str,
        history: Vec<AcpItemAt>,
        creation_source: Option<berth_core::SessionCreationSource>,
    ) -> Result<AgentId> {
        let id = AgentId::generate();
        let result = (|| {
            self.store.insert_acp_agent(
                &id,
                worktree,
                name,
                provider,
                false,
                Some(crate::store::AgentOrigin {
                    definition: None,
                    creation_source,
                }),
            )?;
            self.store.set_agent_session_id(&id, Some(session))?;
            for mut row in history {
                if let AcpItem::User {
                    rewind: Some(point),
                    ..
                } = &mut row.item
                {
                    point.checkpoint = None;
                }
                self.store.put_acp_item(
                    &id,
                    row.seq,
                    &serde_json::to_string(&row.item)?,
                    u64::MAX,
                )?;
            }
            self.restore_acp_agent(&id)
        })();
        self.rollback_agent_on_spawn_error(&id, result)?;
        Ok(id)
    }
}

pub(crate) fn legacy_history(path: &Path) -> Vec<AcpItemAt> {
    read_transcript_file(Harness::Claude, path, Some(u32::MAX), None)
        .unwrap_or_default()
        .into_iter()
        .filter(|message| message.tool.is_none() && !message.text.is_empty())
        .enumerate()
        .map(|(index, message)| AcpItemAt {
            seq: index as u64 + 1,
            item: match message.role {
                Role::User => AcpItem::User {
                    text: message.text,
                    attachments: Vec::new(),
                    rewind: None,
                },
                Role::Assistant => AcpItem::Assistant { text: message.text },
            },
        })
        .collect()
}

fn copy_history(
    source_root: &Path,
    target_root: &Path,
    cwd: &Path,
    source: &str,
    target: &str,
) -> Result<PathBuf> {
    let src = orphans::find_transcript_under(source_root, source).context(host_text!(
        "daemon.claudeCopyHistoryMissing",
        "no Claude history found to copy"
    ))?;
    let canonical_source = source_root.canonicalize()?;
    let src = src.canonicalize()?;
    ensure!(
        src.starts_with(&canonical_source),
        host_text!(
            "daemon.claudeCopyHistoryMissing",
            "no Claude history found to copy"
        )
    );
    let parent = target_root.join(claude_store::slug(&paths::canonical_or_raw(cwd)));
    claude_profiles::create_config_dir(&parent)?;
    let canonical_target = target_root.canonicalize()?;
    ensure!(
        canonical_target != canonical_source,
        host_text!(
            "daemon.claudeCopyOtherProfile",
            "choose a different Claude profile"
        )
    );
    let parent = parent.canonicalize()?;
    ensure!(
        parent.parent() == Some(canonical_target.as_path()),
        host_text!(
            "daemon.claudeCopyHistoryMissing",
            "no Claude history found to copy"
        )
    );
    let destination = parent.join(format!("{target}.jsonl"));
    let mut temporary = tempfile::NamedTempFile::new_in(&parent)?;
    rewrite_session(
        BufReader::new(File::open(&src)?),
        &mut temporary,
        source,
        target,
    )?;
    temporary.persist_noclobber(&destination)?;
    Ok(destination)
}

fn rewrite_session(
    input: impl BufRead,
    mut output: impl Write,
    source: &str,
    target: &str,
) -> Result<()> {
    let mut copied = false;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let mut entry: Value = serde_json::from_str(&line)?;
        if let Some(field) = entry.get_mut("sessionId") {
            if field.as_str() == Some(source) {
                *field = Value::String(target.to_owned());
                copied = true;
            }
        }
        serde_json::to_writer(&mut output, &entry)?;
        output.write_all(b"\n")?;
    }
    ensure!(
        copied,
        host_text!(
            "daemon.claudeCopyHistoryMissing",
            "no Claude history found to copy"
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn profile_copy_writes_a_new_file_without_overwriting_either_history() {
        let dir = tempfile::tempdir().unwrap();
        let source_root = dir.path().join("source");
        let source_project = source_root.join("project");
        let target_root = dir.path().join("target");
        fs::create_dir_all(&source_project).unwrap();
        let source = source_project.join("old.jsonl");
        let content = br#"{"sessionId":"old","type":"user","message":{"content":"marker"}}"#;
        fs::write(&source, content).unwrap();
        let copy = copy_history(&source_root, &target_root, dir.path(), "old", "new").unwrap();
        let prior = fs::read(&copy).unwrap();
        assert!(copy.starts_with(target_root.canonicalize().unwrap()));
        assert!(copy_history(&source_root, &target_root, dir.path(), "old", "new").is_err());
        assert!(copy_history(&source_root, &source_root, dir.path(), "old", "other").is_err());
        assert_eq!(fs::read(&source).unwrap(), content);
        assert_eq!(fs::read(&copy).unwrap(), prior);
    }

    #[test]
    fn copy_changes_session_metadata_without_changing_content_or_parent_chain() {
        let source =
            br#"{"sessionId":"old","type":"user","uuid":"first","message":{"content":"old"}}
{"sessionId":"old","type":"assistant","parentUuid":"first","uuid":"second"}
"#;
        let mut copied = Vec::new();
        rewrite_session(Cursor::new(source), &mut copied, "old", "new").unwrap();
        let lines: Vec<Value> = BufReader::new(copied.as_slice())
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        assert_eq!(lines[0]["sessionId"], "new");
        assert_eq!(lines[0]["message"]["content"], "old");
        assert_eq!(lines[1]["parentUuid"], "first");
        assert_eq!(lines[1]["uuid"], "second");
        assert!(rewrite_session(Cursor::new(source), Vec::new(), "not-the-source", "new").is_err());
    }
}
