use anyhow::{bail, Result};
use berth_core::acp::{ACP_DRIVER, BUILT_IN_PROVIDERS as BUILT_IN, RETIRED_GEMINI_PROVIDER};
use berth_core::host_text;
use berth_core::AgentKind;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProvidersConfig {
    pub acp: BTreeMap<String, AcpProviderOverride>,
    pub claude_profiles: BTreeMap<String, String>,
    pub codex_profiles: BTreeMap<String, String>,
    pub claude_profile_git_hosts: BTreeMap<String, Vec<String>>,
    pub archived_subscription_profiles: std::collections::BTreeSet<String>,
    #[serde(flatten)]
    pub native: BTreeMap<String, serde_json::Value>,
}

pub fn native_enabled(config: &ProvidersConfig, kind: AgentKind) -> bool {
    kind.program().is_some()
        && config
            .native
            .get(kind.as_str())
            .and_then(|entry| entry.get("enabled"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
}

pub fn ensure_native_enabled(config: &ProvidersConfig, kind: AgentKind) -> Result<()> {
    if kind.program().is_none() {
        bail!(host_text!(
            "daemon.chatOnly",
            "{kind} runs only in the chat view",
            kind = kind.as_str()
        ));
    }
    if !native_enabled(config, kind) {
        bail!(host_text!(
            "daemon.providerOff",
            "{name} is turned off in Settings",
            name = kind.as_str()
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AcpProviderOverride {
    pub enabled: Option<bool>,
    pub name: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub driver: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpProvider {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub driver: String,
    pub enabled: bool,
}

pub(crate) fn requires_git_scope(config: &ProvidersConfig, id: &str) -> bool {
    berth_core::claude_profiles::is_profile(id) || config.claude_profile_git_hosts.contains_key(id)
}

pub(crate) fn ensure_agent_git_scope(
    agent: &berth_core::Agent,
    repo: &std::path::Path,
) -> Result<()> {
    if let Some(id) = agent
        .acp_provider
        .as_deref()
        .filter(|id| berth_core::claude_profiles::is_profile(id))
    {
        ensure_git_scope(&crate::config::Config::load().providers, id, repo)?;
    }
    Ok(())
}

pub fn ensure_git_scope(config: &ProvidersConfig, id: &str, repo: &std::path::Path) -> Result<()> {
    if berth_core::claude_profiles::is_profile(id) {
        anyhow::ensure!(
            config.claude_profiles.contains_key(id),
            host_text!(
                "daemon.unknownProvider",
                "unknown ACP provider `{id}`",
                id = id
            )
        );
    }
    let scopes = config.claude_profile_git_hosts.get(id).map(Vec::as_slice);
    let origin = scopes.and_then(|_| berth_core::git_remote::git_origin_scope(repo));
    anyhow::ensure!(
        berth_core::git_remote::git_scopes_allow(scopes, origin.as_ref()),
        host_text!(
            "daemon.claudeProfileGitScope",
            "this Claude profile is not available for the project's Git origin"
        )
    );
    Ok(())
}

pub fn resolve(config: &ProvidersConfig, id: &str) -> Option<AcpProvider> {
    if id == RETIRED_GEMINI_PROVIDER {
        return None;
    }
    let named_kind = AgentKind::is_named_profile(id).then(|| AgentKind::of_provider(id));
    if let Some(kind) = named_kind {
        let name = if berth_core::claude_profiles::is_profile(id) {
            config.claude_profiles.get(id).map(String::as_str)
        } else if berth_core::codex_profiles::is_profile(id) {
            config.codex_profiles.get(id).map(String::as_str)
        } else {
            config
                .native
                .get(berth_core::cli_profiles::config_key(kind))
                .and_then(|profiles| profiles.get(id))
                .and_then(serde_json::Value::as_str)
        }?;
        let base_id = kind.as_str();
        let base = BUILT_IN.iter().find(|provider| provider.id == base_id)?;
        return Some(AcpProvider {
            id: id.into(),
            name: name.into(),
            command: base.command.into(),
            args: base.args.iter().map(|arg| arg.to_string()).collect(),
            driver: base.driver.into(),
            enabled: true,
        });
    }
    let built_in = BUILT_IN.iter().find(|b| b.id == id);
    let custom = config.acp.get(id);
    let (name, command, args) = match (built_in, custom) {
        (Some(b), o) => (
            o.and_then(|o| o.name.clone())
                .unwrap_or_else(|| b.name.into()),
            o.and_then(|o| o.command.clone())
                .unwrap_or_else(|| b.command.into()),
            o.and_then(|o| o.args.clone())
                .unwrap_or_else(|| b.args.iter().map(|a| a.to_string()).collect()),
        ),
        (None, Some(o)) => (
            o.name.clone().unwrap_or_else(|| id.to_string()),
            o.command.clone()?,
            o.args.clone().unwrap_or_default(),
        ),
        (None, None) => return None,
    };
    let enabled_unless_said = built_in.is_none_or(|b| b.on_by_default);
    Some(AcpProvider {
        id: id.to_string(),
        name,
        command,
        args,
        driver: custom
            .and_then(|o| o.driver.clone())
            .or_else(|| built_in.map(|b| b.driver.to_string()))
            .unwrap_or_else(|| ACP_DRIVER.to_string()),
        enabled: custom
            .and_then(|o| o.enabled)
            .unwrap_or(enabled_unless_said),
    })
}

pub fn default_chat(config: &ProvidersConfig, kind: AgentKind) -> Option<AcpProvider> {
    BUILT_IN
        .iter()
        .find(|built_in| built_in.id == kind.as_str() && built_in.on_by_default)
        .and_then(|built_in| resolve(config, built_in.id))
        .filter(|provider| provider.enabled)
}

pub fn chat_profiles(config: &ProvidersConfig) -> impl Iterator<Item = AcpProvider> + '_ {
    let defaults = AgentKind::NATIVE
        .into_iter()
        .filter_map(|kind| default_chat(config, kind));
    let cli = berth_core::cli_profiles::FAMILIES
        .into_iter()
        .filter_map(|kind| {
            config
                .native
                .get(berth_core::cli_profiles::config_key(kind))?
                .as_object()
        })
        .flat_map(|profiles| profiles.keys());
    let named = config
        .claude_profiles
        .keys()
        .chain(config.codex_profiles.keys())
        .chain(cli)
        .filter(|id| {
            AgentKind::is_named_profile(id) && !config.archived_subscription_profiles.contains(*id)
        })
        .filter_map(|id| resolve_enabled(config, id).ok());
    defaults.chain(named)
}

pub fn resolve_enabled(config: &ProvidersConfig, id: &str) -> Result<AcpProvider> {
    let Some(provider) = resolve(config, id) else {
        bail!(host_text!(
            "daemon.unknownProvider",
            "unknown ACP provider `{id}`",
            id = id
        ));
    };
    if !provider.enabled {
        bail!(host_text!(
            "daemon.providerOff",
            "{name} is turned off in Settings",
            name = provider.name
        ));
    }
    Ok(provider)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: &str) -> ProvidersConfig {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn isolated_claude_profiles_never_fall_back_to_the_default_provider() {
        let id = berth_core::claude_profiles::new_id();
        let mut config = ProvidersConfig::default();
        assert!(resolve(&config, &id).is_none());
        config.claude_profiles.insert(id.clone(), "Work".into());
        let provider = resolve_enabled(&config, &id).unwrap();
        assert_eq!(provider.id, id);
        assert_eq!(provider.name, "Work");
        assert_eq!(provider.driver, resolve(&config, "claude").unwrap().driver);
        assert_eq!(AgentKind::of_provider(&id), AgentKind::Claude);
        assert_eq!(
            default_chat(&config, AgentKind::Claude).unwrap().id,
            "claude"
        );
    }

    #[test]
    fn scoped_claude_is_allowed_only_by_exact_origin_host() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "-q"]);
        let work = berth_core::claude_profiles::new_id();
        let mut cfg = ProvidersConfig::default();
        cfg.claude_profiles.insert(work.clone(), "Work".into());
        cfg.claude_profile_git_hosts
            .insert(work.clone(), vec!["git.acme.local".into()]);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_err());
        git(&[
            "remote",
            "add",
            "origin",
            "git@git.acme.local:group/repo.git",
        ]);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_ok());
        git(&[
            "remote",
            "set-url",
            "origin",
            "https://git.acme.local.evil.invalid/repo.git",
        ]);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_err());
        assert!(ensure_git_scope(&cfg, "claude", dir.path()).is_ok());
        git(&[
            "remote",
            "set-url",
            "origin",
            "https://git.acme.local:8443/group/repo.git",
        ]);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_ok());
    }

    #[test]
    fn malformed_or_empty_profile_rules_never_become_unrestricted() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "-q"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.com/Group/Repo.git",
        ]);
        let work = berth_core::claude_profiles::new_id();
        let mut cfg = ProvidersConfig::default();
        cfg.claude_profiles.insert(work.clone(), "Work".into());
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_ok());
        for scopes in [
            vec![],
            vec!["gitlab.example.com".into(), "bad scope".into()],
        ] {
            cfg.claude_profile_git_hosts.insert(work.clone(), scopes);
            assert!(ensure_git_scope(&cfg, &work, dir.path()).is_err());
        }
        cfg.claude_profile_git_hosts
            .insert(work.clone(), vec!["gitlab.example.com/Group/*".into()]);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_ok());
        cfg.claude_profiles.remove(&work);
        cfg.claude_profile_git_hosts.remove(&work);
        assert!(ensure_git_scope(&cfg, &work, dir.path()).is_err());
    }

    #[test]
    fn built_ins_are_off_until_enabled_and_keep_their_default_command() {
        let none = ProvidersConfig::default();
        let pi = resolve(&none, "pi").unwrap();
        assert!(!pi.enabled);
        assert_eq!(pi.command, "npx");
        assert_eq!(pi.args, ["-y", "pi-acp"]);
        assert!(resolve_enabled(&none, "cursor").is_err());
        let codex = resolve_enabled(&none, "codex").unwrap();
        assert_eq!(codex.name, "Codex");
        assert!(codex.enabled);

        let on = config(r#"{"acp": {"cursor": {"enabled": true}}}"#);
        let cursor = resolve_enabled(&on, "cursor").unwrap();
        assert_eq!(cursor.command, "cursor-agent");
        assert_eq!(cursor.args, ["acp"]);
    }

    #[test]
    fn retired_gemini_config_still_loads_but_no_longer_enables_a_provider() {
        let legacy =
            config(r#"{"acp":{"gemini":{"enabled":true,"command":"gemini","args":["--acp"]}}}"#);
        assert!(legacy.acp.contains_key(RETIRED_GEMINI_PROVIDER));
        assert!(resolve(&legacy, RETIRED_GEMINI_PROVIDER).is_none());
        assert!(resolve_enabled(&legacy, RETIRED_GEMINI_PROVIDER).is_err());
        assert_eq!(
            resolve_enabled(&legacy, "antigravity").unwrap().command,
            "agy"
        );
    }

    #[test]
    fn grok_is_on_over_acp_until_turned_off() {
        let none = ProvidersConfig::default();
        let grok = resolve_enabled(&none, "grok").unwrap();
        assert_eq!(grok.command, "grok");
        assert_eq!(grok.args, ["agent", "stdio"]);
        assert_eq!(grok.driver, ACP_DRIVER);
        let off = config(r#"{"acp": {"grok": {"enabled": false}}}"#);
        assert!(resolve_enabled(&off, "grok").is_err());
    }

    #[test]
    fn antigravity_is_on_over_acp_until_turned_off() {
        let none = ProvidersConfig::default();
        let agy = resolve_enabled(&none, "antigravity").unwrap();
        assert_eq!(agy.command, "agy");
        assert_eq!(agy.args, ["acp"]);
        assert_eq!(agy.driver, ACP_DRIVER);
        let off = config(r#"{"acp": {"antigravity": {"enabled": false}}}"#);
        assert!(resolve_enabled(&off, "antigravity").is_err());
    }

    #[test]
    fn claude_codex_grok_and_antigravity_open_in_the_chat_view_by_default() {
        let none = ProvidersConfig::default();
        assert_eq!(default_chat(&none, AgentKind::Claude).unwrap().id, "claude");
        assert_eq!(default_chat(&none, AgentKind::Codex).unwrap().id, "codex");
        assert_eq!(default_chat(&none, AgentKind::Grok).unwrap().id, "grok");
        assert_eq!(
            default_chat(&none, AgentKind::Antigravity).unwrap().id,
            "antigravity"
        );
        let off = config(r#"{"acp": {"claude": {"enabled": false}}}"#);
        assert!(default_chat(&off, AgentKind::Claude).is_none());
        let codex_off = config(r#"{"acp": {"codex": {"enabled": false}}}"#);
        assert!(default_chat(&codex_off, AgentKind::Codex).is_none());
        let agy_off = config(r#"{"acp": {"antigravity": {"enabled": false}}}"#);
        assert!(default_chat(&agy_off, AgentKind::Antigravity).is_none());
    }

    #[test]
    fn a_custom_entry_needs_a_command_and_is_on_unless_turned_off() {
        let c = config(
            r#"{"acp": {"mine": {"command": "my-agent", "args": ["--stdio"]}, "bare": {}}}"#,
        );
        let mine = resolve_enabled(&c, "mine").unwrap();
        assert_eq!(mine.name, "mine");
        assert_eq!(mine.args, ["--stdio"]);
        assert!(resolve(&c, "bare").is_none());
        assert!(resolve(&c, "nope").is_none());
    }

    #[test]
    fn cursor_and_opencode_have_no_terminal_even_when_a_config_turns_them_on() {
        let on = config(r#"{"cursor": {"enabled": true}, "opencode": {"enabled": true}}"#);
        assert!(native_enabled(&on, AgentKind::Claude));
        assert!(!native_enabled(&on, AgentKind::Cursor));
        assert!(ensure_native_enabled(&on, AgentKind::OpenCode).is_err());
    }
}
