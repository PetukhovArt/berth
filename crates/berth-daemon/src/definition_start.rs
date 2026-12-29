use std::fmt;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use berth_core::definitions::{self, Definition, Scope, ACP_PREFIX};
use berth_core::{host_text, AgentKind, EntityId, Project, Worktree, WorktreeId};

use crate::acp::providers::{self, ProvidersConfig};
use crate::acp::ChatLaunch;
use crate::config::Config;
use crate::embedded_hub;
use crate::hub_store_clone::{fetch_before_start, Clones};
use crate::not_found;
use crate::registry::{cli_missing_message, CreateAgentSpec, Daemon};
use crate::shared_setup::{hold_checkouts, StartSetup};
use crate::store::Store;

pub(crate) struct FromDefinition {
    pub creation_source: Option<berth_core::SessionCreationSource>,
    pub worktree: WorktreeId,
    pub name: String,
    pub definition: String,
    pub prompt: Option<String>,
    pub auto_title: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefinitionRef {
    pub scope: Scope,
    pub name: String,
}

impl fmt::Display for DefinitionRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.scope, self.name)
    }
}

impl DefinitionRef {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let wrong = || {
            anyhow!(host_text!(
                "daemon.definitionRef",
                "`{definition}` names no Definition: write `<scope>/<name>`, such as `personal/reviewer` or `org/fixer`",
                definition = text
            ))
        };
        let (scope, name) = text.rsplit_once('/').ok_or_else(wrong)?;
        let scope: Scope = serde_json::from_value(serde_json::Value::String(scope.to_owned()))
            .map_err(|_| wrong())?;
        let plain_name = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !plain_name {
            return Err(wrong());
        }
        Ok(Self {
            scope,
            name: name.to_owned(),
        })
    }

    fn hub(&self, team: Option<&str>) -> Result<String> {
        if self.scope == Scope::Personal {
            return Ok(embedded_hub::KEY.to_owned());
        }
        team.map(str::to_owned).ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.definitionNeedsTeamHub",
                "a {scope} Definition lives on the team hub: sign in to one with `berth hub` first",
                scope = self.scope
            ))
        })
    }

    fn hub_here(&self) -> Result<String> {
        if self.scope == Scope::Personal {
            return self.hub(None);
        }
        let team = embedded_hub::team(&Config::load()).map(|team| team.url);
        self.hub(team.as_deref())
    }
}

pub(crate) struct Resolved {
    pub definition: Definition,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Launch {
    Chat(String),
    Native(AgentKind),
}

fn hub_label(hub: &str) -> &str {
    if hub == embedded_hub::KEY {
        "this machine"
    } else {
        hub
    }
}

fn path_in(clones: &Clones, hub: &str, reference: &DefinitionRef) -> Option<String> {
    let file = format!("definitions/{}.yaml", reference.name);
    match &reference.scope {
        Scope::Org => Some(format!("org/{file}")),
        Scope::Workspace(id) => Some(format!("workspaces/{id}/{file}")),
        Scope::Personal => {
            let tail = format!("/{file}");
            clones.tree(hub).into_iter().find(|path| {
                path.starts_with("members/")
                    && path.split('/').count() == 4
                    && path.ends_with(&tail)
            })
        }
    }
}

fn unreadable(reference: &DefinitionRef, reason: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.definitionUnreadable",
        "the Definition `{definition}` cannot be read: {reason}",
        definition = reference,
        reason = reason
    ))
}

pub(crate) fn resolve(clones: &Clones, hub: &str, reference: &DefinitionRef) -> Result<Resolved> {
    let missing = || {
        anyhow!(host_text!(
            "daemon.definitionNotFetched",
            "no Definition `{definition}` in the Hub Store of {hub} as this machine last fetched it",
            definition = reference,
            hub = hub_label(hub)
        ))
    };
    let path = path_in(clones, hub, reference).ok_or_else(missing)?;
    let text = clones.read(hub, &path).map_err(|_| missing())?;
    let definition =
        definitions::parse_definition(&text, Some(&reference.name)).map_err(|errors| {
            let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
            unreadable(reference, &reasons.join("; "))
        })?;
    if definition.scope != reference.scope {
        return Err(unreadable(
            reference,
            &format!(
                "scope `{}` does not match its folder, which takes `{}`",
                definition.scope, reference.scope
            ),
        ));
    }
    let id = format!(
        "{reference}@{}",
        definitions::definition_version(&definition)
    );
    Ok(Resolved { definition, id })
}

pub(crate) fn recorded_setup(clones: &Clones, recorded: &str) -> Option<(String, Scope, String)> {
    let reference = recorded.rsplit_once('@').map_or(recorded, |(at, _)| at);
    let reference = DefinitionRef::parse(reference).ok()?;
    let hub = reference.hub_here().ok()?;
    let resolved = match resolve(clones, &hub, &reference) {
        Ok(resolved) => resolved,
        Err(e) => {
            tracing::debug!(definition = %reference, error = %format!("{e:#}"), "the Definition of an Agent is gone from the Hub Store: its Setup Bundle is not laid");
            return None;
        }
    };
    let bundle = resolved.definition.setup?;
    Some((hub, resolved.definition.scope, bundle))
}

fn launch_of(definition: &Definition) -> Option<Launch> {
    if let Some(provider) = definition.harness.strip_prefix(ACP_PREFIX) {
        return Some(Launch::Chat(provider.to_owned()));
    }
    let kind = AgentKind::parse(&definition.harness)?;
    Some(match kind.program() {
        Some(_) => Launch::Native(kind),
        None => Launch::Chat(kind.as_str().to_owned()),
    })
}

fn cannot_run(reference: &DefinitionRef, harness: &str, reason: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.definitionHarness",
        "the Definition `{definition}` names the harness `{harness}`, which this machine cannot run: {reason}",
        definition = reference,
        harness = harness,
        reason = reason
    ))
}

fn framed(definition: &Definition, prompt: Option<&str>) -> Option<String> {
    let instructions = definition.instructions.as_ref();
    let text = [
        instructions.and_then(|i| i.before.as_deref()),
        prompt,
        instructions.and_then(|i| i.after.as_deref()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    (!text.is_empty()).then_some(text)
}

pub(crate) fn missing_bundle(reference: &DefinitionRef, bundle: &str, hub: &str) -> String {
    host_text!(
        "daemon.definitionNoBundle",
        "the Definition `{definition}` names the Setup Bundle `{bundle}`, which the Hub Store of {hub} does not hold",
        definition = reference,
        bundle = bundle,
        hub = hub_label(hub)
    )
}

fn lay_bundle(
    setup: &StartSetup,
    store: &Store,
    project: &Project,
    worktree: &Worktree,
    hub: &str,
    reference: &DefinitionRef,
    definition: &Definition,
) -> Result<bool> {
    let Some(name) = &definition.setup else {
        return Ok(false);
    };
    let failed = |e: anyhow::Error| {
        anyhow!(host_text!(
            "daemon.definitionBundleFailed",
            "the Setup Bundle `{bundle}` of the Definition `{definition}` could not be laid: {reason}",
            bundle = name,
            definition = reference,
            reason = format!("{e:#}")
        ))
    };
    let bundle = setup
        .find_bundle(project, hub, &definition.scope, name)
        .map_err(failed)?
        .ok_or_else(|| anyhow!(missing_bundle(reference, name, hub)))?;
    setup
        .lay(store, project, worktree, Some(bundle))
        .map_err(failed)?;
    Ok(true)
}

impl Daemon {
    pub(crate) async fn create_agent_from_definition(
        self: &Arc<Self>,
        request: FromDefinition,
    ) -> Result<EntityId> {
        let reference = DefinitionRef::parse(&request.definition)?;
        let hub = reference.hub_here()?;
        fetch_before_start(&hub).await;
        let setup = StartSetup::here();
        let providers = Config::load().providers;
        let worktree = self
            .store
            .get_worktree(&request.worktree)?
            .with_context(not_found::worktree)?;
        let project = self
            .store
            .get_project(&worktree.project_id)?
            .with_context(not_found::project)?;
        let resolved = resolve(setup.clones(), &hub, &reference)?;
        let definition = &resolved.definition;
        let launch = launch_of(definition).ok_or_else(|| {
            cannot_run(
                &reference,
                &definition.harness,
                "it is not an Agent Kind this berth knows",
            )
        })?;
        self.check_runnable(&launch, &providers)
            .await
            .map_err(|reason| cannot_run(&reference, &definition.harness, &reason))?;
        let access = match &definition.model_access {
            Some(preference) => {
                let agent_kind = match &launch {
                    Launch::Chat(provider) => AgentKind::of_provider(provider),
                    Launch::Native(kind) => *kind,
                };
                crate::model_access::preferred(
                    &self.store,
                    &request.worktree,
                    agent_kind,
                    preference,
                )
                .await?
            }
            None => None,
        };
        let _laying = hold_checkouts().await;
        if lay_bundle(
            &setup,
            &self.store,
            &project,
            &worktree,
            &hub,
            &reference,
            definition,
        )? {
            self.kill_prewarmed_in(std::slice::from_ref(&worktree.id));
        }
        let prompt = framed(definition, request.prompt.as_deref());
        let created = match launch {
            Launch::Chat(provider) => {
                let launch = ChatLaunch {
                    creation_source: request.creation_source,
                    model: definition.model.clone(),
                    effort: definition.effort.clone(),
                    prompt,
                    definition: Some(resolved.id.clone()),
                    access,
                    role: None,
                };
                self.create_acp_agent(
                    request.worktree,
                    request.name,
                    &provider,
                    request.auto_title,
                    launch,
                )
                .await?
            }
            Launch::Native(kind) => {
                self.create_agent_by_default(CreateAgentSpec {
                    creation_source: request.creation_source,
                    worktree: request.worktree,
                    name: request.name,
                    kind,
                    model: definition.model.clone(),
                    effort: definition.effort.clone(),
                    auto_title: request.auto_title,
                    starting_prompt: prompt,
                    definition: Some(resolved.id.clone()),
                    access,
                    role: None,
                })
                .await?
            }
        };
        Ok(created)
    }

    async fn check_runnable(
        &self,
        launch: &Launch,
        providers: &ProvidersConfig,
    ) -> std::result::Result<(), String> {
        match launch {
            Launch::Chat(provider) => providers::resolve_enabled(providers, provider)
                .map(|_| ())
                .map_err(|e| format!("{e:#}")),
            Launch::Native(kind) => {
                providers::ensure_native_enabled(providers, *kind).map_err(|e| format!("{e:#}"))?;
                let in_chat = providers::default_chat(providers, *kind).is_some();
                if !in_chat && !self.cli_available_for_create(*kind).await {
                    return Err(cli_missing_message(*kind));
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use berth_core::{AgentId, ProjectId, WorktreeId};

    use super::*;
    use crate::registry::tests::{seed_worktree, test_daemon};

    const REVIEW_BUNDLE: &str = "[[set]]\nkinds = [\"claude\"]\nskills = [\"review\"]\n";

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn git(repo: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {:?}", out.stderr);
    }

    #[test]
    fn a_definition_lays_its_bundle_before_the_spawn_and_the_row_records_it() {
        let tmp = tempfile::tempdir().unwrap();
        let base = berth_core::paths::canonical_or_raw(tmp.path());
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        write(&repo.join("README.md"), "repo\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-m", "init"]);

        let clones = Clones::at(base.join("clones"));
        let hub = clones.dir(embedded_hub::KEY);
        std::fs::create_dir_all(hub.join(".git")).unwrap();
        write(
            &hub.join("members/m-1/definitions/fixer.yaml"),
            "v: 1\nname: fixer\nscope: personal\nharness: claude\nmodel: opus\ninstructions:\n  before: You fix pipelines.\nsetup: review-tools\n",
        );
        write(
            &hub.join("members/m-1/definitions/lost.yaml"),
            "v: 1\nname: lost\nscope: personal\nharness: claude\nsetup: no-such-bundle\n",
        );
        write(
            &hub.join("org/setup/review-tools/berth-setup.toml"),
            REVIEW_BUNDLE,
        );
        write(
            &hub.join("org/setup/review-tools/skills/review/SKILL.md"),
            "review",
        );
        let codex_home = base.join("codex-home");
        std::fs::create_dir_all(&codex_home).unwrap();
        let setup = StartSetup::at(clones, codex_home);

        let daemon = test_daemon();
        daemon
            .store
            .insert_project(&Project {
                workspace_id: Default::default(),
                id: ProjectId("p".into()),
                name: "repo".into(),
                repo_path: repo.clone(),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
        seed_worktree(&daemon, "p", "w", repo.to_str().unwrap(), true);
        let worktree = daemon
            .store
            .get_worktree(&WorktreeId("w".into()))
            .unwrap()
            .unwrap();
        let project = daemon
            .store
            .get_project(&ProjectId("p".into()))
            .unwrap()
            .unwrap();

        let reference = DefinitionRef::parse("personal/fixer").unwrap();
        let resolved = resolve(setup.clones(), embedded_hub::KEY, &reference).unwrap();
        assert_eq!(
            launch_of(&resolved.definition),
            Some(Launch::Native(AgentKind::Claude))
        );
        assert_eq!(resolved.definition.model.as_deref(), Some("opus"));
        assert_eq!(
            framed(&resolved.definition, Some("fix the build")).as_deref(),
            Some("You fix pipelines.\n\nfix the build")
        );

        let skill = repo.join(".claude/skills/review/SKILL.md");
        assert!(!skill.exists());
        let laid = lay_bundle(
            &setup,
            &daemon.store,
            &project,
            &worktree,
            embedded_hub::KEY,
            &reference,
            &resolved.definition,
        )
        .unwrap();
        assert!(laid);
        assert_eq!(std::fs::read_to_string(&skill).unwrap(), "review");

        daemon
            .store
            .insert_acp_agent(
                &AgentId("a1".into()),
                &worktree.id,
                "a1",
                "claude",
                false,
                Some(crate::store::AgentOrigin {
                    definition: Some(&resolved.id),
                    creation_source: Some(berth_core::SessionCreationSource::Manual),
                }),
            )
            .unwrap();
        let stored: String = daemon
            .store
            .conn()
            .query_row("SELECT definition FROM agents WHERE id = 'a1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            stored,
            format!(
                "personal/fixer@{}",
                definitions::definition_version(&resolved.definition)
            )
        );
        setup.lay(&daemon.store, &project, &worktree, None).unwrap();
        assert!(skill.exists(), "a later sync keeps the Agent's bundle");

        let lost = DefinitionRef::parse("personal/lost").unwrap();
        let lost_definition = resolve(setup.clones(), embedded_hub::KEY, &lost)
            .unwrap()
            .definition;
        let refused = lay_bundle(
            &setup,
            &daemon.store,
            &project,
            &worktree,
            embedded_hub::KEY,
            &lost,
            &lost_definition,
        )
        .unwrap_err();
        assert!(
            berth_core::host_text::plain(&refused.to_string()).contains("no-such-bundle"),
            "{refused}"
        );
        assert!(DefinitionRef::parse("fixer").is_err());
    }
}
