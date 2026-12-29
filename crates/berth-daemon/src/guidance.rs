pub const CLI_GUIDANCE: &str = "[berth] Session runs in Berth (`berth` CLI on PATH). Never use `git worktree add`, `EnterWorktree`, or raw agent CLIs (`claude`/`codex`/`grok`/`agy`) for worktrees, sibling sessions, repo moves, ending sessions, or channel posts; use `berth` instead.\nRun `berth help <topic>` on demand: `session` | `channels` | `automation` | `team` | `system` (`berth <cmd> --help` for flags).";

pub const CLI_GUIDANCE_NO_CHANNELS: &str = "[berth] Session runs in Berth (`berth` CLI on PATH). Never use `git worktree add`, `EnterWorktree`, or raw agent CLIs (`claude`/`codex`/`grok`/`agy`) for worktrees, sibling sessions, repo moves, or ending sessions; use `berth` instead.\nRun `berth help <topic>` on demand: `session` | `automation` | `team` | `system` (`berth <cmd> --help` for flags).";

pub fn cli_guidance() -> &'static str {
    let unit_test_ignores_own_config = cfg!(test);
    if unit_test_ignores_own_config || crate::config::Config::load().channels {
        CLI_GUIDANCE
    } else {
        CLI_GUIDANCE_NO_CHANNELS
    }
}
