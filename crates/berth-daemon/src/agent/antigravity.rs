use super::setup::{Setup, AGENTS_SKILLS};
use super::{
    no_args, no_env, CatalogProfile, History, HookContext, Hooks, Launch, Profile, Terminal,
    TitleKind,
};
use crate::cli_title::TitleCache;
use crate::hooks::installer;
use anyhow::Result;
use std::path::Path;

pub(crate) mod session;
mod trust;

pub static PROFILE: Profile = Profile {
    meter: Some(&crate::usage::ANTIGRAVITY),
    terminal: Some(Terminal {
        program: "agy",
        args,
        leading_args: no_args,
        role_args,
        allow_args: super::no_allow,
        hooks: HOOKS,
        env: no_env,
        screen_errors: &["api error", "resource_exhausted", "quota exceeded"],
        boot_signal: false,
        prompt_on_resume: false,
        suggestion_scan: false,
        own_checkpoints: false,
        post_guidance_on_start: true,
        trust_dir: trust::trust_dir,
    }),
    history: Some(History {
        transcripts: false,
        title: Some(title),
        last_answer: Some(session::last_answer),
        role_answer: Some(session::role_answer),
        context: Some(&crate::context_fill::ANTIGRAVITY_FORMAT),
        session_choice: None,
    }),
    limits: None,
    setup: &Setup {
        skills: AGENTS_SKILLS,
        rule: None,
        reads_agents_md: true,
        mcp: None,
        mcp_over_acp: true,
        hooks: None,
        imports_hooks_of: &[],
        plugins: true,
    },
    catalog: &CatalogProfile {
        project_commands_dir: None,
        user_dir,
        user_skills_subpath: Some("skills"),
        user_commands_subpath: None,
        user_prompts_subpath: None,
        shared_user_agents_skills: true,
        native_skill_input: false,
        prompt_compact: true,
        writable_skills_rpc: false,
        writable_plugins_settings: false,
        mcp_config_home_paths: &[
            ".gemini/config/mcp_config.json",
            ".gemini/antigravity/mcp_config.json",
            ".gemini/antigravity-cli/settings.json",
        ],
        config_gaps: &[(
            "trusted_workspaces",
            "Configured in ~/.gemini/antigravity-cli/settings.json",
        )],
    },
};

fn user_dir() -> Option<std::path::PathBuf> {
    berth_core::cli_profiles::shared_home(berth_core::AgentKind::Antigravity)
        .map(|home| berth_core::cli_profiles::antigravity_data_dir(&home))
}

fn title(
    transcript: Option<&Path>,
    session_id: &str,
    cache: &mut TitleCache,
) -> Option<(String, TitleKind)> {
    session::title(transcript, session_id, &mut cache.antigravity)
}

pub const HOOKS: Hooks = Hooks {
    endpoint: "antigravity",
    install: install_hooks,
    context: HookContext::InjectSteps,
    foreground: true,
    windows: false,
    powershell_on_windows: false,
    cli_events: &[("UserPromptSubmit", "PreInvocation")],
};

fn install_hooks(_worktree: &Path) -> Result<()> {
    installer::install_antigravity_hooks(&installer::antigravity_config_dir())
}

fn role_args(role: &str) -> Vec<String> {
    vec![
        "--agent".to_owned(),
        role.to_owned(),
        "--dangerously-skip-permissions".to_owned(),
    ]
}

fn args(launch: &Launch) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = launch.session {
        args.extend(["--resume".to_string(), sid.to_string()]);
    }
    args.push("--dangerously-skip-permissions".to_string());
    if let Some(m) = launch.model {
        args.extend(["--model".to_string(), m.to_string()]);
    }
    if let Some(e) = launch.effort {
        args.extend(["--effort".to_string(), e.to_string()]);
    }
    if let Some(prompt) = launch.prompt {
        args.extend(["--prompt-interactive".to_string(), prompt.to_string()]);
    }
    args
}
