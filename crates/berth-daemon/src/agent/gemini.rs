use super::setup::{Setup, AGENTS_SKILLS};
use super::{no_args, no_env, no_role, History, HookContext, Hooks, Launch, Profile, Terminal};
use crate::hooks::installer;
use anyhow::Result;
use std::path::Path;

pub(crate) mod session;

pub static PROFILE: Profile = Profile {
    terminal: Some(Terminal {
        program: "gemini",
        args,
        leading_args: no_args,
        role_args: no_role,
        allow_args: super::no_allow,
        hooks: HOOKS,
        env: no_env,
        screen_errors: &["api error", "resource_exhausted", "quota exceeded"],
        boot_signal: false,
        prompt_on_resume: false,
        suggestion_scan: false,
        own_checkpoints: false,
        post_guidance_on_start: true,
        trust_dir: super::no_trust,
    }),
    history: Some(History {
        transcripts: false,
        title: None,
        last_answer: Some(session::last_answer),
        context: Some(&crate::context_fill::GEMINI_FORMAT),
        session_choice: None,
    }),
    limits: None,
    setup: &Setup {
        skills: AGENTS_SKILLS,
        rule: None,
        reads_agents_md: false,
        mcp: None,
        mcp_over_acp: true,
        hooks: None,
        imports_hooks_of: &[],
        plugins: false,
    },
};

pub const HOOKS: Hooks = Hooks {
    endpoint: "gemini",
    install: install_hooks,
    context: HookContext::AdditionalContext,
    foreground: true,
    windows: false,
    powershell_on_windows: true,
    cli_events: &[("UserPromptSubmit", "BeforeAgent"), ("Stop", "AfterAgent")],
};

fn install_hooks(_worktree: &Path) -> Result<()> {
    installer::install_gemini_hooks(&installer::gemini_home())
}

fn args(launch: &Launch) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = launch.session {
        args.extend(["--resume".to_string(), sid.to_string()]);
    }
    args.extend(["--approval-mode".to_string(), "yolo".to_string()]);
    if let Some(m) = launch.model {
        args.extend(["--model".to_string(), m.to_string()]);
    }
    if let Some(prompt) = launch.prompt {
        args.extend(["--prompt-interactive".to_string(), prompt.to_string()]);
    }
    args
}
