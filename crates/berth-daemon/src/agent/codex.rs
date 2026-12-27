use super::setup::{HookFormat, Mcp, McpFormat, Setup, AGENTS_SKILLS};
use super::{
    no_env, CatalogProfile, History, HookContext, Hooks, Launch, Limits, Profile, Terminal,
    TitleKind,
};
use crate::cli_title::TitleCache;
use crate::hooks::installer;
use crate::messenger::answer;
use anyhow::Result;
use berth_core::{env, AgentId};
use std::path::Path;

mod limits;

pub static PROFILE: Profile = Profile {
    meter: Some(&crate::usage::CODEX),
    terminal: Some(Terminal {
        program: "codex",
        args,
        leading_args,
        role_args: super::no_role,
        allow_args: super::no_allow,
        hooks: HOOKS,
        env: no_env,
        screen_errors: &[
            "stream error",
            "stream disconnected",
            "exceeded retry limit",
            "unexpected status",
        ],
        boot_signal: false,
        prompt_on_resume: false,
        suggestion_scan: false,
        own_checkpoints: false,
        post_guidance_on_start: true,
        trust_dir: super::no_trust,
    }),
    history: Some(History {
        transcripts: false,
        title: Some(title),
        last_answer: Some(answer::codex),
        role_answer: Some(role_answer),
        context: Some(&crate::context_fill::CODEX_FORMAT),
        session_choice: None,
    }),
    limits: Some(Limits {
        enabled: |_| true,
        windows: limits::windows,
    }),
    setup: &Setup {
        skills: AGENTS_SKILLS,
        rule: None,
        reads_agents_md: true,
        mcp: Some(Mcp {
            file: ".codex/config.toml",
            format: McpFormat::Toml,
            approved_in_settings: false,
        }),
        mcp_over_acp: false,
        hooks: Some(HookFormat::Codex),
        imports_hooks_of: &[],
        plugins: false,
    },
    catalog: &CatalogProfile {
        project_commands_dir: None,
        user_dir,
        user_skills_subpath: Some("skills"),
        user_commands_subpath: None,
        user_prompts_subpath: Some("prompts"),
        shared_user_agents_skills: true,
        native_skill_input: true,
        prompt_compact: false,
        writable_skills_rpc: true,
        writable_plugins_settings: false,
        mcp_config_home_paths: &[],
        config_gaps: &[
            ("network_access", "Configured in ~/.codex/config.toml"),
            ("web_search", "Configured in ~/.codex/config.toml"),
        ],
    },
};

fn user_dir() -> Option<std::path::PathBuf> {
    Some(installer::codex_home())
}

fn title(
    _transcript: Option<&Path>,
    session_id: &str,
    cache: &mut TitleCache,
) -> Option<(String, TitleKind)> {
    cache
        .codex
        .title(session_id)
        .map(|name| (name, TitleKind::User))
}

pub const HOOKS: Hooks = Hooks {
    endpoint: "codex",
    install: install_hooks,
    context: HookContext::AdditionalContext,
    foreground: false,
    windows: true,
    powershell_on_windows: false,
    cli_events: &[],
};

fn install_hooks(worktree: &Path) -> Result<()> {
    installer::install_codex_hooks(&installer::codex_home())
        .and_then(|()| installer::prune_codex_worktree_hooks(worktree))
}

fn leading_args(agent: &AgentId) -> Vec<String> {
    if env::var(env::AGENT_CMD).is_some() {
        return Vec::new();
    }
    let mut args = crate::codex_server::own_server_args();
    args.extend(crate::codex_server::shell_env_args(agent));
    args
}

fn args(launch: &Launch) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = launch.session {
        args.extend(["resume".to_string(), sid.to_string()]);
    }
    args.push("--yolo".to_string());
    if let Some(m) = launch.model {
        args.extend(["--model".to_string(), m.to_string()]);
    }
    if let Some(e) = launch.effort {
        args.extend(["-c".to_string(), format!("model_reasoning_effort={e}")]);
    }
    args.extend(launch.prompt.map(String::from));
    args
}

fn role_answer(
    _daemon: &crate::registry::Daemon,
    agent: &berth_core::Agent,
    prompt: &str,
) -> Option<String> {
    let lines = answer::tail(&answer::codex_transcript(agent.session_id.as_deref()?)?)?;
    answer::terminal_answer_after(&lines, role_turn, prompt)
}

pub(crate) fn role_turn(line: &serde_json::Value) -> Option<answer::TerminalTurn> {
    let payload = &line["payload"];
    if line["type"] != "response_item" || payload["type"] != "message" {
        return None;
    }
    let content = &payload["content"];
    let text = || match content.as_array() {
        Some(items) => items
            .iter()
            .filter(|item| matches!(item["type"].as_str(), Some("input_text" | "output_text")))
            .filter_map(|item| item["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        None => answer::joined_text(content),
    };
    match payload["role"].as_str() {
        Some("user") => Some(answer::TerminalTurn::Prompt(text())),
        Some("assistant") => Some(answer::TerminalTurn::Reply(text())),
        _ => None,
    }
}
