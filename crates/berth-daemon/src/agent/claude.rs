use super::setup::{HookFormat, Mcp, McpFormat, Rule, RuleFormat, Setup};
use super::{
    no_env, CatalogProfile, History, HookContext, Hooks, Launch, Limits, Profile, Terminal,
    TitleKind,
};
use crate::cli_title::{self, TitleCache};
use crate::hooks::{claude_mod, installer};
use crate::messenger::answer;
use anyhow::Result;
use berth_core::AgentId;
use berth_core::{env, AgentKind};
use std::path::Path;

mod choice;
mod limits;
mod trust;
pub(crate) mod window;

pub const KIND: AgentKind = AgentKind::Claude;

pub static PROFILE: Profile = Profile {
    meter: Some(&crate::usage::CLAUDE),
    terminal: Some(Terminal {
        program: "claude",
        args,
        leading_args,
        role_args: as_agent_out_of_remote_control,
        allow_args: allow_without_prompt,
        hooks: HOOKS,
        env: no_env,
        screen_errors: &["please run /login", "credit balance is too low"],
        boot_signal: true,
        prompt_on_resume: true,
        suggestion_scan: true,
        own_checkpoints: true,
        post_guidance_on_start: false,
        trust_dir: trust::trust_dir,
    }),
    history: Some(History {
        transcripts: true,
        title: Some(title),
        last_answer: Some(answer::claude),
        role_answer: Some(role_answer),
        context: Some(&crate::context_fill::CLAUDE_FORMAT),
        session_choice: Some(choice::read),
    }),
    limits: Some(Limits {
        enabled: |config| config.claude_limits,
        windows: limits::windows,
    }),
    setup: &Setup {
        skills: ".claude/skills",
        rule: Some(Rule {
            dir: ".claude/rules",
            ext: "md",
            format: RuleFormat::Plain,
        }),
        reads_agents_md: false,
        mcp: Some(Mcp {
            file: ".mcp.json",
            format: McpFormat::Json { typed_remote: true },
            approved_in_settings: true,
        }),
        mcp_over_acp: false,
        hooks: Some(HookFormat::Claude),
        imports_hooks_of: &[],
        plugins: true,
    },
    catalog: &CatalogProfile {
        project_commands_dir: Some(".claude/commands"),
        user_dir,
        user_skills_subpath: Some("skills"),
        user_commands_subpath: Some("commands"),
        user_prompts_subpath: None,
        shared_user_agents_skills: false,
        native_skill_input: false,
        prompt_compact: false,
        writable_skills_rpc: false,
        writable_plugins_settings: true,
        mcp_config_home_paths: &[],
        config_gaps: &[
            ("auto_memory", "Managed in Claude settings.json"),
            ("custom_hooks", "Configured in .claude/settings.local.json"),
        ],
    },
};

fn user_dir() -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Some(std::path::PathBuf::from(trimmed));
        }
    }
    berth_core::env::home_dir().map(|home| home.join(".claude"))
}

fn title(
    transcript: Option<&Path>,
    _session_id: &str,
    _cache: &mut TitleCache,
) -> Option<(String, TitleKind)> {
    transcript
        .and_then(cli_title::claude_title)
        .map(|name| (name, TitleKind::User))
}

pub const HOOKS: Hooks = Hooks {
    endpoint: "claude",
    install: install_hooks,
    context: HookContext::AdditionalContext,
    foreground: false,
    windows: false,
    powershell_on_windows: false,
    cli_events: &[],
};

pub const CLAUDE_WORKTREE_GUIDANCE: &str = "[berth] This session runs inside berth, which \
manages this project's git worktrees. When the user asks you to work in a worktree (\"do this in a \
worktree\", \"in a new worktree\", \"branch this off in its own checkout\"), do not use the \
EnterWorktree tool and do not run `git worktree add` yourself. Run this shell command instead, \
exactly once:\n\n  berth worktree <name>\n\nwhere <name> is the branch name the user gave, or a \
short kebab-case name for the task (`berth worktree` with no name invents one; `--base <ref>` picks \
the start point). berth creates the worktree, associates this session with it, and relocates the \
session into it once your current turn ends. So when the command succeeds, end your turn at once: \
tell the user in one line that the session is moving into the worktree, and make no further tool \
calls or edits — you will be resumed inside the worktree with a prompt to carry on there. If the \
command fails, report the error and carry on in the current checkout.";

pub fn pr_system_prompt(pr_url: &str) -> String {
    format!(
        "[berth] This session was created from the OPEN PRS row for {pr_url}. All work in this \
         session must be scoped to that pull request. Inspect the PR before acting, and do not \
         modify or report on unrelated work. Before editing, make sure changes are made on the \
         PR's head branch (using a dedicated worktree if necessary), never in an unrelated \
         checkout. Keep reviews, tests, commits, pushes, and CI actions limited to this PR."
    )
}

fn reports_through_mod() -> bool {
    env::var(env::AGENT_CMD).is_none() && claude_mod::claude_loads_mods()
}

fn install_hooks(worktree: &Path) -> Result<()> {
    if reports_through_mod() {
        claude_mod::install_mod(&claude_mod::plugin_dir())
            .and_then(|()| installer::install_claude_settings(worktree))
    } else {
        installer::install_claude_hooks(worktree)
    }
}

fn as_agent_out_of_remote_control(role: &str) -> Vec<String> {
    vec![
        "--agent".to_owned(),
        role.to_owned(),
        "--settings".to_owned(),
        r#"{"remoteControlAtStartup":false}"#.to_owned(),
    ]
}

fn allow_without_prompt(commands: &[&str]) -> Vec<String> {
    if commands.is_empty() {
        return Vec::new();
    }
    std::iter::once("--allowedTools".to_owned())
        .chain(commands.iter().map(|c| format!("Bash({c}:*)")))
        .collect()
}

fn leading_args(_: &AgentId) -> Vec<String> {
    if reports_through_mod() {
        claude_mod::plugin_dir_args(&claude_mod::plugin_dir())
    } else {
        Vec::new()
    }
}

fn args(launch: &Launch) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(sid) = launch.session {
        args.extend(["--resume".to_string(), sid.to_string()]);
    }
    if let Some(m) = launch.model {
        args.extend(["--model".to_string(), m.to_string()]);
    }
    if let Some(e) = launch.effort {
        args.extend(["--effort".to_string(), e.to_string()]);
    }
    args.extend([
        "--append-system-prompt".to_string(),
        system_prompt(launch.system_prompt),
    ]);
    args.extend(launch.prompt.map(String::from));
    args
}

pub fn system_prompt(extra: Option<&str>) -> String {
    [
        CLAUDE_WORKTREE_GUIDANCE,
        crate::sibling::CLAUDE_SPAWN_GUIDANCE,
        crate::enter_project::CLAUDE_ENTER_GUIDANCE,
        crate::self_end::CLAUDE_END_GUIDANCE,
    ]
    .into_iter()
    .chain(crate::channel_posts::post_guidance())
    .chain(extra)
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn role_answer(
    daemon: &crate::registry::Daemon,
    agent: &berth_core::Agent,
    prompt: &str,
) -> Option<String> {
    let lines = answer::tail(&daemon.claude_transcript(agent)?)?;
    answer::terminal_answer_after(&lines, role_turn, prompt)
}

pub(crate) fn role_turn(line: &serde_json::Value) -> Option<answer::TerminalTurn> {
    if line["isSidechain"].as_bool() == Some(true) {
        return None;
    }
    let text = || answer::joined_text(&line["message"]["content"]);
    if answer::claude_prompt(line) {
        Some(answer::TerminalTurn::Prompt(text()))
    } else if line["type"] == "assistant" {
        Some(answer::TerminalTurn::Reply(text()))
    } else {
        None
    }
}
