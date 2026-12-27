use super::setup::{HookFormat, Mcp, McpFormat, Setup, AGENTS_SKILLS};
use super::{
    no_args, no_role, CatalogProfile, HookContext, Hooks, Launch, Limits, Profile, Terminal,
};
use crate::channel_posts::post_guidance;
use crate::hooks::{installer, AUTO_TITLE_INSTRUCTION};
use crate::launch;
use anyhow::Result;
use berth_core::AgentKind;
use std::path::Path;

mod limits;

pub static PROFILE: Profile = Profile {
    meter: Some(&crate::usage::GROK),
    terminal: Some(Terminal {
        program: "grok",
        args,
        leading_args: no_args,
        role_args: no_role,
        allow_args: super::no_allow,
        hooks: HOOKS,
        env: launch::grok_hook_shell_env,
        screen_errors: &[
            "request failed",
            "server error",
            "weekly limit",
            "spending cap",
            "credit limit",
        ],
        boot_signal: false,
        prompt_on_resume: false,
        suggestion_scan: false,
        own_checkpoints: false,
        post_guidance_on_start: false,
        trust_dir: super::no_trust,
    }),
    history: None,
    limits: Some(Limits {
        enabled: |config| config.grok_limits,
        windows: limits::windows,
    }),
    setup: &Setup {
        skills: AGENTS_SKILLS,
        rule: None,
        reads_agents_md: true,
        mcp: Some(Mcp {
            file: ".grok/config.toml",
            format: McpFormat::Toml,
            approved_in_settings: false,
        }),
        mcp_over_acp: false,
        hooks: Some(HookFormat::Grok),
        imports_hooks_of: &[AgentKind::Claude, AgentKind::Cursor],
        plugins: false,
    },
    catalog: &CatalogProfile {
        project_commands_dir: None,
        user_dir,
        user_skills_subpath: Some("skills"),
        user_commands_subpath: None,
        user_prompts_subpath: None,
        shared_user_agents_skills: true,
        native_skill_input: false,
        prompt_compact: false,
        writable_skills_rpc: false,
        writable_plugins_settings: false,
        mcp_config_home_paths: &[],
        config_gaps: &[(
            "trusted_folders",
            "Configured in ~/.grok/trusted_folders.toml",
        )],
    },
};

fn user_dir() -> Option<std::path::PathBuf> {
    Some(installer::grok_home())
}

pub const HOOKS: Hooks = Hooks {
    endpoint: "grok",
    install: install_hooks,
    context: HookContext::None,
    foreground: true,
    windows: false,
    powershell_on_windows: false,
    cli_events: &[],
};

fn install_hooks(_worktree: &Path) -> Result<()> {
    installer::install_grok_hooks(&installer::grok_home())
}

fn args(launch: &Launch) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = launch.session {
        args.extend(["--resume".to_string(), sid.to_string()]);
    }
    args.push("--always-approve".to_string());
    if let Some(m) = launch.model {
        args.extend(["-m".to_string(), m.to_string()]);
    }
    if let Some(e) = launch.effort {
        args.extend(["--reasoning-effort".to_string(), e.to_string()]);
    }
    let rules = [
        (!launch.resumed()).then_some(AUTO_TITLE_INSTRUCTION),
        post_guidance(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n\n");
    if !rules.is_empty() {
        args.extend(["--rules".to_string(), rules]);
    }
    args.extend(launch.prompt.map(String::from));
    args
}
