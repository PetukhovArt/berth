//! Managed-hook installation into the agent CLI's config:
//! `<worktree>/.claude/settings.local.json` (Claude Code),
//! `~/.codex/hooks.json` (Codex CLI), or `~/.grok/hooks/berth.json` (Grok).
//!
//! The three share one hooks dialect (PascalCase event names, groups of
//! `{"hooks": [{"type": "command", ...}]}`).
//!
//! Rules, each one paid for by a bug:
//! - MERGE, never replace: user hooks are preserved untouched.
//! - Our groups carry `_berthManaged: true` and are stripped + rebuilt on
//!   every spawn, so upgrades never accumulate duplicates. A legacy-signature
//!   check (command contains our endpoint + env var) catches untagged strays.
//!   Groups pacer wrote (`_pacerManaged`, `PACER_AGENT_ID`) count as ours,
//!   so a berth install replaces them instead of running beside them.
//! - A corrupt file ABORTS the install — never clobber user data.
//! - Commands are env-guarded, so the hooks are inert when the user runs
//!   `claude`/`codex`/`grok` outside berth (no BERTH_* in env →
//!   exit 0).
//!
//! Codex caveat, and the reason its hooks are the one set that does NOT go
//! in the worktree: codex gates every hook behind a startup "Hooks need
//! review" prompt and records the approval in `~/.codex/config.toml
//! [hooks.state]` under the hook FILE'S PATH. Project-local
//! `.codex/hooks.json` therefore re-prompts in every fresh worktree — and
//! an unanswered prompt means no hooks at all, so status stayed grey and no
//! title was ever injected. Installing into `$CODEX_HOME/hooks.json`
//! (default `~/.codex`) makes that path stable: the user trusts berth's
//! hooks once and every later worktree is silent. The commands stay
//! env-guarded, so they remain inert in codex sessions outside berth.

use anyhow::{bail, Context, Result};
use berth_core::env::{AGENT_ID, API_TOKEN, API_URL};
use berth_core::legacy;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

use super::windows_command;
use crate::agent::{antigravity, claude, codex, gemini, grok, Hooks};
use crate::git_exclude::{add_to_block, remove_from_block, CREATED_HOOK_FILES_BLOCK};

/// The hooks file's name under codex's home. Claude keeps its hooks in its
/// settings file instead.
const HOOKS_FILE: &str = "hooks.json";
const HOOK_TAG: &str = "_berthManaged";
/// Claude Code's per-checkout settings: hooks and permission rules both.
const CLAUDE_SETTINGS_FILE: &str = "settings.local.json";
/// The CLIs' config directories: `.claude` is per-worktree and `.cursor` holds
/// only what an older berth wrote there;
/// `.codex` is both the worktree-local one an older berth wrote (pruned
/// now) and the name under `$HOME` when `$CODEX_HOME` is unset.
const CLAUDE_DIR: &str = ".claude";
const CURSOR_DIR: &str = ".cursor";
const CODEX_DIR: &str = ".codex";
const GROK_DIR: &str = ".grok";
const GROK_HOOKS_FILE: &str = "berth.json";
const GEMINI_DIR: &str = ".gemini";
const GEMINI_SETTINGS_FILE: &str = "settings.json";
const ANTIGRAVITY_CONFIG_SUBDIR: &str = "config";
const ANTIGRAVITY_DATA_SUBDIR: &str = "antigravity-cli";
const CURSOR_TITLE_RULE_FILE: &str = "berth-title.mdc";
const CLAUDE_SETTINGS_IN_CHECKOUT: &str = ".claude/settings.local.json";
const CURSOR_HOOKS_IN_CHECKOUT: &str = ".cursor/hooks.json";
const CURSOR_TITLE_RULE_IN_CHECKOUT: &str = ".cursor/rules/berth-title.mdc";
pub const WRITTEN_IN_CHECKOUT: [&str; 1] = [CLAUDE_SETTINGS_IN_CHECKOUT];
/// How long a hook waits on the daemon. Hooks run inline in the agent's
/// turn, so a hung daemon has to cost seconds, not a stuck session.
pub(super) const HOOK_CURL_TIMEOUT_SECS: u32 = 3;

/// (hook event, optional matcher)
const CLAUDE_EVENTS: &[(&str, Option<&str>)] = &[
    ("UserPromptSubmit", None),
    ("Stop", None),
    ("SessionStart", None),
    ("PermissionRequest", None),
    // No matcher: Claude filters Notification hooks by notification_type
    // before dispatch, and we need `idle_prompt` ("Claude is waiting for
    // your input") as well as `permission_prompt` — it is the only signal
    // that arrives when a turn ends without a Stop. See status.rs.
    ("Notification", None),
    ("PreToolUse", Some("AskUserQuestion")),
    ("PostToolUse", Some("AskUserQuestion")),
    // Not a status signal — a position one. Claude reports the session's
    // working directory on every hook payload, and these are the tools that
    // change it: EnterWorktree/ExitWorktree relocate the whole session (what
    // "do this in a worktree" actually runs), and a Bash `cd` moves it too.
    // Hooking them re-homes the row seconds after the session moves instead
    // of at the turn's Stop, which can be many minutes later. Matchers are
    // regexes, so one group covers all three.
    // See registry::reparent_agent_by_cwd.
    ("PostToolUse", Some("Bash|EnterWorktree|ExitWorktree")),
    ("SubagentStart", None),
    ("SubagentStop", None),
];

/// Codex has no Notification hook and no AskUserQuestion tool; its native
/// PermissionRequest covers the waiting-on-user state.
const CODEX_EVENTS: &[(&str, Option<&str>)] = &[
    ("UserPromptSubmit", None),
    ("Stop", None),
    ("SessionStart", None),
    ("PermissionRequest", None),
    ("SubagentStart", None),
    ("SubagentStop", None),
];

/// Grok reads Claude-dialect matcher groups. Its Stop fires for the main
/// agent only (a subagent's turn end is SubagentStop, left out: the payload
/// carries no subagent id to track), and permission waits arrive as
/// Notification `permission_prompt`, so there is no PermissionRequest.
const GROK_EVENTS: &[(&str, Option<&str>)] = &[
    ("UserPromptSubmit", None),
    ("Stop", None),
    ("StopCancelled", None),
    ("StopFailure", None),
    ("SessionStart", None),
    ("Notification", None),
];

const GEMINI_EVENTS: &[(&str, Option<&str>)] = &[
    ("UserPromptSubmit", None),
    ("Stop", None),
    ("SessionStart", None),
    ("Notification", None),
];

/// The shell test every hook opens with. Outside berth (a bare `claude`
/// in the same checkout) the session env is absent and the hook must be
/// inert — exit before curl ever runs.
fn env_guard() -> String {
    format!("[ -z \"${AGENT_ID}\" ] || [ -z \"${API_URL}\" ]")
}

/// The POST itself, identical for every dialect: bearer auth, the hook's
/// stdin payload passed straight through, and the agent id plus event
/// name on the query string so the daemon needs nothing else to route it.
/// `--noproxy '*'`: the daemon is loopback, but a machine-wide `HTTP_PROXY`
/// still captures the call (curl ignores `NO_PROXY` masks like `127.*`) and
/// the proxy answers 502 for every hook, so no session ever gets its id.
fn hook_curl(endpoint: &str, event: &str) -> String {
    format!(
        "curl -sS -m {HOOK_CURL_TIMEOUT_SECS} --noproxy '*' -X POST -H \"Authorization: Bearer ${API_TOKEN}\" \
         -H \"Content-Type: application/json\" --data-binary @- \
         \"${API_URL}/api/hooks/{endpoint}?agentId=${AGENT_ID}&hookEvent={event}\""
    )
}

fn hook_command(hooks: &Hooks, event: &str) -> String {
    // UserPromptSubmit passes the daemon's response body through to stdout:
    // Claude Code (and Codex, same dialect) add a hook's stdout to the
    // model's context, which is how the session auto-title instruction
    // reaches the agent. The daemon keeps that body empty except when an
    // instruction is due. Every other event stays fully silent.
    // Grok discards a UserPromptSubmit hook's stdout instead, so it stays silent.
    let tail = if matches!(event, "UserPromptSubmit" | "SessionStart") && hooks.injects_context() {
        "2>/dev/null || true"
    } else if EVENTS_THE_DAEMON_MUST_SEE_IN_ORDER.contains(&event) || hooks.foreground {
        ">/dev/null 2>&1 || true"
    } else {
        "<&0 >/dev/null 2>&1 &"
    };
    format!(
        "if {}; then exit 0; fi; {} {tail}",
        env_guard(),
        hook_curl(hooks.endpoint, event)
    )
}

const EVENTS_THE_DAEMON_MUST_SEE_IN_ORDER: &[&str] = &[
    "UserPromptSubmit",
    "SessionStart",
    "SubagentStart",
    "SubagentStop",
];

/// Permission rules letting Claude Code run berth's own commands without a
/// permission prompt: the auto-title `berth rename`, and the `berth
/// worktree` relocation its appended system prompt tells it to use
/// (codex runs with its skip-permissions flag).
const CLAUDE_ALLOW_RULES: &[&str] = &[
    "Bash(berth rename:*)",
    "Bash(berth worktree:*)",
    "Bash(berth spawn:*)",
];

fn is_berth_command(cmd: Option<&Value>) -> bool {
    cmd.and_then(Value::as_str)
        .map(|c| {
            c.contains("/api/hooks/") && (c.contains(AGENT_ID) || c.contains(legacy::AGENT_ID))
        })
        .unwrap_or(false)
}

fn is_berth_group(group: &Value) -> bool {
    if [HOOK_TAG, legacy::HOOK_TAG]
        .iter()
        .any(|tag| group.get(*tag).and_then(Value::as_bool) == Some(true))
    {
        return true;
    }
    // Legacy/untagged detection by command signature — nested Claude/Codex
    // shape and the flat shape an older berth wrote for Cursor both.
    if is_berth_command(group.get("command")) {
        return true;
    }
    group
        .get("hooks")
        .and_then(Value::as_array)
        .map(|hooks| hooks.iter().any(|h| is_berth_command(h.get("command"))))
        .unwrap_or(false)
}

fn managed_group(hooks: &Hooks, event: &str, matcher: Option<&str>) -> Value {
    let mut group = Map::new();
    if let Some(m) = matcher {
        group.insert("matcher".into(), json!(m));
    }
    let passthrough = matches!(event, "UserPromptSubmit" | "SessionStart");
    let command = if hooks.powershell_on_windows && cfg!(windows) {
        windows_command::command(hooks.endpoint, event, passthrough)
    } else {
        hook_command(hooks, event)
    };
    let mut hook = json!({ "type": "command", "command": command });
    if hooks.windows {
        hook["commandWindows"] =
            json!(windows_command::command(hooks.endpoint, event, passthrough));
    }
    group.insert("hooks".into(), json!([hook]));
    group.insert(HOOK_TAG.into(), json!(true));
    Value::Object(group)
}

/// Merge berth's managed hooks for Claude Code into
/// `<cwd>/.claude/settings.local.json`, plus the permission rule that lets
/// the auto-title `berth rename` run unprompted.
pub fn install_claude_hooks(cwd: &Path) -> Result<()> {
    let created = !cwd.join(CLAUDE_SETTINGS_IN_CHECKOUT).exists();
    install_managed_hooks(
        &cwd.join(CLAUDE_DIR),
        CLAUDE_SETTINGS_FILE,
        &claude::HOOKS,
        CLAUDE_EVENTS,
        CLAUDE_ALLOW_RULES,
    )?;
    if created {
        exclude_from_git(cwd, CLAUDE_SETTINGS_IN_CHECKOUT);
    }
    Ok(())
}

fn exclude_from_git(cwd: &Path, file: &str) {
    if let Err(error) = add_to_block(cwd, &CREATED_HOOK_FILES_BLOCK, file) {
        tracing::debug!(cwd = %cwd.display(), %file, %error, "hook file not added to git's exclude");
    }
}

pub fn install_claude_settings(cwd: &Path) -> Result<()> {
    let dir = cwd.join(CLAUDE_DIR);
    let path = dir.join(CLAUDE_SETTINGS_FILE);
    let mut root = load_hooks_root(&path)?;
    let root_obj = root_object_mut(&mut root, &path)?;
    strip_managed_hooks(root_obj, &path)?;
    for rule in CLAUDE_ALLOW_RULES {
        ensure_permission_allow(root_obj, rule, &path)?;
    }
    write_hooks_root(&dir, CLAUDE_SETTINGS_FILE, &root)
}

pub fn add_claude_directories(cwd: &Path, dirs: &[PathBuf]) -> Result<()> {
    let dir = cwd.join(CLAUDE_DIR);
    let path = dir.join(CLAUDE_SETTINGS_FILE);
    let mut root = load_hooks_root(&path)?;
    let root_obj = root_object_mut(&mut root, &path)?;
    let perms = root_obj.entry("permissions").or_insert_with(|| json!({}));
    let perms_obj = object_mut(perms, "\"permissions\"", &path)?;
    let listed = perms_obj
        .entry("additionalDirectories")
        .or_insert_with(|| json!([]));
    let listed = array_mut(listed, "permissions.additionalDirectories", &path)?;
    for added in dirs {
        let added = added.to_string_lossy().into_owned();
        if !listed.iter().any(|v| v.as_str() == Some(added.as_str())) {
            listed.push(json!(added));
        }
    }
    write_hooks_root(&dir, CLAUDE_SETTINGS_FILE, &root)
}

fn strip_managed_hooks(root_obj: &mut Map<String, Value>, path: &Path) -> Result<()> {
    let Some(hooks) = root_obj.get_mut("hooks") else {
        return Ok(());
    };
    let hooks_obj = object_mut(hooks, "\"hooks\"", path)?;
    hooks_obj.retain(|_, groups| match groups.as_array_mut() {
        Some(groups) => {
            groups.retain(|g| !is_berth_group(g));
            !groups.is_empty()
        }
        None => true,
    });
    if hooks_obj.is_empty() {
        root_obj.remove("hooks");
    }
    Ok(())
}

/// Idempotently add one entry to `permissions.allow`, preserving everything
/// the user put there. Same abort-don't-clobber policy as the hook merge.
fn ensure_permission_allow(
    root_obj: &mut Map<String, Value>,
    entry: &str,
    path: &Path,
) -> Result<()> {
    let perms = root_obj.entry("permissions").or_insert_with(|| json!({}));
    let perms_obj = object_mut(perms, "\"permissions\"", path)?;
    let allow = perms_obj.entry("allow").or_insert_with(|| json!([]));
    let allow_arr = array_mut(allow, "permissions.allow", path)?;
    if !allow_arr.iter().any(|v| v.as_str() == Some(entry)) {
        allow_arr.push(json!(entry));
    }
    Ok(())
}

/// The abort-don't-clobber gate on a config file's root: anything but an
/// object is not a config berth understands, so it is left exactly as
/// found and the install fails instead.
fn root_object_mut<'a>(root: &'a mut Value, path: &Path) -> Result<&'a mut Map<String, Value>> {
    match root.as_object_mut() {
        Some(obj) => Ok(obj),
        None => bail!(
            "{} is not a JSON object — refusing to modify it",
            path.display()
        ),
    }
}

/// `v` as a mutable object, or the same refusal naming the field (`what`,
/// spelled as the message should show it) inside `path`.
fn object_mut<'a>(v: &'a mut Value, what: &str, path: &Path) -> Result<&'a mut Map<String, Value>> {
    match v.as_object_mut() {
        Some(obj) => Ok(obj),
        None => bail!(
            "{what} in {} is not an object — refusing to modify it",
            path.display()
        ),
    }
}

/// Array twin of [`object_mut`].
fn array_mut<'a>(v: &'a mut Value, what: &str, path: &Path) -> Result<&'a mut Vec<Value>> {
    match v.as_array_mut() {
        Some(arr) => Ok(arr),
        None => bail!(
            "{what} in {} is not an array — refusing to modify it",
            path.display()
        ),
    }
}

/// Codex's home (`$CODEX_HOME`, else `~/.codex`) — where its hooks live so
/// one trust approval covers every worktree. See the module header.
pub fn codex_home() -> PathBuf {
    berth_core::env::non_empty("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            berth_core::env::home_dir()
                .unwrap_or_default()
                .join(CODEX_DIR)
        })
}

/// Merge berth's managed hooks for Codex into `<codex_home>/hooks.json`.
pub fn install_codex_hooks(codex_home: &Path) -> Result<()> {
    install_managed_hooks(codex_home, HOOKS_FILE, &codex::HOOKS, CODEX_EVENTS, &[])
}

/// Grok's home: `$GROK_HOME`, else `~/.grok`.
pub fn grok_home() -> PathBuf {
    berth_core::env::non_empty("GROK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            berth_core::env::home_dir()
                .unwrap_or_default()
                .join(GROK_DIR)
        })
}

/// Merge berth's managed hooks for Grok into `<grok_home>/hooks/berth.json`,
/// a file of its own in the directory Grok loads every `*.json` from.
pub fn install_grok_hooks(grok_home: &Path) -> Result<()> {
    install_managed_hooks(
        &grok_home.join("hooks"),
        GROK_HOOKS_FILE,
        &grok::HOOKS,
        GROK_EVENTS,
        &[],
    )
}

pub fn gemini_home() -> PathBuf {
    berth_core::env::non_empty("GEMINI_CLI_HOME")
        .map(PathBuf::from)
        .or_else(berth_core::env::home_dir)
        .unwrap_or_default()
        .join(GEMINI_DIR)
}

pub fn install_gemini_hooks(gemini_home: &Path) -> Result<()> {
    install_managed_hooks(
        gemini_home,
        GEMINI_SETTINGS_FILE,
        &gemini::HOOKS,
        GEMINI_EVENTS,
        &[],
    )
}

pub fn antigravity_config_dir() -> PathBuf {
    berth_core::env::home_dir()
        .unwrap_or_default()
        .join(GEMINI_DIR)
        .join(ANTIGRAVITY_CONFIG_SUBDIR)
}

pub fn antigravity_data_dir() -> PathBuf {
    berth_core::env::home_dir()
        .unwrap_or_default()
        .join(GEMINI_DIR)
        .join(ANTIGRAVITY_DATA_SUBDIR)
}

fn antigravity_handler(event: &str) -> Value {
    let passthrough = matches!(event, "UserPromptSubmit" | "SessionStart");
    let command = if antigravity::HOOKS.powershell_on_windows && cfg!(windows) {
        windows_command::command(antigravity::HOOKS.endpoint, event, passthrough)
    } else {
        hook_command(&antigravity::HOOKS, event)
    };
    json!({ "type": "command", "command": command })
}

/// Merge berth's managed hooks for Antigravity (`agy`) into
/// `<config_dir>/hooks.json` under the top-level `_berthManaged` hook name.
/// Flat events (`SessionStart`, `PreInvocation`, `Stop`) take handler lists
/// directly; tool events (`PreToolUse`, `PostToolUse`) use matcher groups.
pub fn install_antigravity_hooks(config_dir: &Path) -> Result<()> {
    let path = config_dir.join(HOOKS_FILE);
    let mut root = load_hooks_root(&path)?;
    let root_obj = root_object_mut(&mut root, &path)?;
    root_obj.insert(
        HOOK_TAG.into(),
        json!({
            "SessionStart": [antigravity_handler("SessionStart")],
            "PreInvocation": [antigravity_handler("UserPromptSubmit")],
            "Stop": [antigravity_handler("Stop")],
            "PreToolUse": [{
                "matcher": "ask_question",
                "hooks": [antigravity_handler("PreToolUse")],
            }],
            "PostToolUse": [{
                "matcher": "ask_question",
                "hooks": [antigravity_handler("PostToolUse")],
            }],
        }),
    );
    write_hooks_root(config_dir, HOOKS_FILE, &root)
}

/// Drop the per-worktree `.codex/hooks.json` groups an older berth wrote:
/// left in place they are a second, never-trusted copy of the same hooks
/// that codex would re-prompt for. Groups another tool wrote stay;
/// a file left holding nothing at all is removed, and so is a `.codex`
/// directory that existed only for it.
pub fn prune_codex_worktree_hooks(cwd: &Path) -> Result<()> {
    let dir = cwd.join(CODEX_DIR);
    let path = dir.join(HOOKS_FILE);
    if !path.exists() {
        return Ok(());
    }
    let mut root = load_hooks_root(&path)?;
    let Some(hooks_obj) = root
        .as_object_mut()
        .and_then(|o| o.get_mut("hooks"))
        .and_then(Value::as_object_mut)
    else {
        return Ok(());
    };
    let before = hooks_obj.len();
    purge_berth_groups(hooks_obj);
    let emptied = hooks_obj.is_empty();
    if emptied && before > 0 && root.as_object().map(|o| o.len()) == Some(1) {
        std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
        // Only ours to remove, and only while it holds nothing else.
        let _ = std::fs::remove_dir(&dir);
        return Ok(());
    }
    write_hooks_root(&dir, HOOKS_FILE, &root)
}

pub fn prune_cursor_worktree_hooks(cwd: &Path) -> Result<()> {
    let dir = cwd.join(CURSOR_DIR);
    let path = dir.join(HOOKS_FILE);
    let mut removed = Vec::new();
    if path.exists() {
        let mut root = load_hooks_root(&path)?;
        let before = root.clone();
        if let Some(hooks_obj) = root.get_mut("hooks").and_then(Value::as_object_mut) {
            purge_berth_groups(hooks_obj);
        }
        let holds_nothing = root.as_object().is_some_and(|o| {
            o.iter().all(|(k, v)| {
                k == "version" || (k == "hooks" && v.as_object().is_some_and(Map::is_empty))
            })
        });
        if before != root && holds_nothing {
            std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
            removed.push(CURSOR_HOOKS_IN_CHECKOUT);
        } else if before != root {
            write_hooks_root(&dir, HOOKS_FILE, &root)?;
        }
    }
    let rules = dir.join("rules");
    for (name, in_checkout) in [
        (CURSOR_TITLE_RULE_FILE, Some(CURSOR_TITLE_RULE_IN_CHECKOUT)),
        (legacy::CURSOR_TITLE_RULE, None),
    ] {
        let rule = rules.join(name);
        if rule.exists() {
            std::fs::remove_file(&rule).with_context(|| format!("remove {}", rule.display()))?;
            removed.extend(in_checkout);
        }
    }
    for file in removed {
        if let Err(error) = remove_from_block(cwd, &CREATED_HOOK_FILES_BLOCK, file) {
            tracing::debug!(cwd = %cwd.display(), %file, %error, "hook file still in git's exclude");
        }
    }
    let _ = std::fs::remove_dir(&rules);
    let _ = std::fs::remove_dir(&dir);
    Ok(())
}

/// Strip berth's groups from under EVERY event key of a loaded hooks
/// object (not just the ones about to be reinstalled: stale keys from an
/// older install shape must go, and events berth may drop in the future
/// must not linger), then drop the keys that emptied. User groups are left
/// exactly as found.
fn purge_berth_groups(hooks_obj: &mut Map<String, Value>) {
    for (_, groups) in hooks_obj.iter_mut() {
        if let Some(arr) = groups.as_array_mut() {
            arr.retain(|g| !is_berth_group(g));
        }
    }
    hooks_obj.retain(|_, groups| groups.as_array().map(|a| !a.is_empty()).unwrap_or(true));
}

fn load_hooks_root(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_str(&text) {
        Ok(v) => Ok(v),
        Err(e) => bail!(
            "{} is not valid JSON ({e}) — refusing to modify it; fix or remove the file",
            path.display()
        ),
    }
}

fn write_hooks_root(dir: &Path, file_name: &str, root: &Value) -> Result<()> {
    write_text_atomic(dir, file_name, &serde_json::to_string_pretty(root)?)
}

fn write_text_atomic(dir: &Path, file_name: &str, text: &str) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    // Atomic write: tmp + rename.
    let tmp = dir.join(format!(".{file_name}.berth-tmp"));
    let path = dir.join(file_name);
    std::fs::write(&tmp, text).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("rename into {}", path.display()))?;
    Ok(())
}

/// Load `<dir>/<file_name>`, strip-and-rebuild berth's groups for `events`
/// in the Claude/Codex dialect, make sure each of `allow_rules` is in
/// `permissions.allow`, and write it back. Claude's settings file carries
/// hooks and permissions both, so the one pass serves it and codex's
/// hooks-only file alike (codex passes no rules).
fn install_managed_hooks(
    dir: &Path,
    file_name: &str,
    hooks: &Hooks,
    events: &[(&str, Option<&str>)],
    allow_rules: &[&str],
) -> Result<()> {
    let path = dir.join(file_name);
    let mut root = load_hooks_root(&path)?;

    let root_obj = root_object_mut(&mut root, &path)?;
    merge_managed_hooks(root_obj, hooks, events, &path)?;
    for rule in allow_rules {
        ensure_permission_allow(root_obj, rule, &path)?;
    }
    write_hooks_root(dir, file_name, &root)
}

/// Strip-and-rebuild berth's groups under each event key of a loaded
/// Claude/Codex-dialect config, leaving user groups untouched.
fn merge_managed_hooks(
    root_obj: &mut Map<String, Value>,
    hooks: &Hooks,
    events: &[(&str, Option<&str>)],
    path: &Path,
) -> Result<()> {
    let hooks_json = root_obj.entry("hooks").or_insert_with(|| json!({}));
    let hooks_obj = object_mut(hooks_json, "\"hooks\"", path)?;

    // One event can carry several managed groups (PostToolUse has one per
    // matcher), so the strip-and-rebuild happens once per event name —
    // stripping again for the second matcher would delete the group the
    // first one just added.
    let mut stripped: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for (event, matcher) in events {
        let key = hooks.cli_event(event);
        let groups = hooks_obj
            .entry(key.to_string())
            .or_insert_with(|| json!([]));
        let groups_arr = array_mut(groups, &format!("hooks.{key}"), path)?;
        if stripped.insert(key) {
            groups_arr.retain(|g| !is_berth_group(g));
        }
        groups_arr.push(managed_group(hooks, event, *matcher));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact one-liners that land in users' config files. Pinned
    /// verbatim so the shared curl prelude can be factored without a byte
    /// of the installed command drifting.
    #[test]
    fn hook_commands_are_spelled_exactly() {
        assert_eq!(
            hook_command(&claude::HOOKS, "UserPromptSubmit"),
            "if [ -z \"$BERTH_AGENT_ID\" ] || [ -z \"$BERTH_API_URL\" ]; then exit 0; fi; \
             curl -sS -m 3 --noproxy '*' -X POST -H \"Authorization: Bearer $BERTH_API_TOKEN\" \
             -H \"Content-Type: application/json\" --data-binary @- \
             \"$BERTH_API_URL/api/hooks/claude?agentId=$BERTH_AGENT_ID&hookEvent=UserPromptSubmit\" \
             2>/dev/null || true"
        );
        assert_eq!(
            hook_command(&codex::HOOKS, "Stop"),
            "if [ -z \"$BERTH_AGENT_ID\" ] || [ -z \"$BERTH_API_URL\" ]; then exit 0; fi; \
             curl -sS -m 3 --noproxy '*' -X POST -H \"Authorization: Bearer $BERTH_API_TOKEN\" \
             -H \"Content-Type: application/json\" --data-binary @- \
             \"$BERTH_API_URL/api/hooks/codex?agentId=$BERTH_AGENT_ID&hookEvent=Stop\" \
             <&0 >/dev/null 2>&1 &"
        );
        assert_eq!(
            hook_command(&claude::HOOKS, "SubagentStop"),
            "if [ -z \"$BERTH_AGENT_ID\" ] || [ -z \"$BERTH_API_URL\" ]; then exit 0; fi; \
             curl -sS -m 3 --noproxy '*' -X POST -H \"Authorization: Bearer $BERTH_API_TOKEN\" \
             -H \"Content-Type: application/json\" --data-binary @- \
             \"$BERTH_API_URL/api/hooks/claude?agentId=$BERTH_AGENT_ID&hookEvent=SubagentStop\" \
             >/dev/null 2>&1 || true"
        );
        assert_eq!(
            hook_command(&grok::HOOKS, "Stop"),
            "if [ -z \"$BERTH_AGENT_ID\" ] || [ -z \"$BERTH_API_URL\" ]; then exit 0; fi; \
             curl -sS -m 3 --noproxy '*' -X POST -H \"Authorization: Bearer $BERTH_API_TOKEN\" \
             -H \"Content-Type: application/json\" --data-binary @- \
             \"$BERTH_API_URL/api/hooks/grok?agentId=$BERTH_AGENT_ID&hookEvent=Stop\" \
             >/dev/null 2>&1 || true"
        );
    }

    fn read_json(dir: &Path, rel: &str) -> Value {
        let text = std::fs::read_to_string(dir.join(rel)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn read_settings(dir: &Path) -> Value {
        read_json(dir, ".claude/settings.local.json")
    }

    #[test]
    fn claude_settings_strip_berth_hooks_and_keep_the_users() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let path = tmp.path().join(".claude/settings.local.json");
        let mut settings = read_settings(tmp.path());
        settings["hooks"]["Stop"].as_array_mut().unwrap().insert(
            0,
            json!({ "hooks": [{ "type": "command", "command": "say done" }] }),
        );
        std::fs::write(&path, serde_json::to_string(&settings).unwrap()).unwrap();

        install_claude_settings(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        let hooks = settings["hooks"].as_object().unwrap();
        assert_eq!(hooks.keys().collect::<Vec<_>>(), vec!["Stop"]);
        assert_eq!(hooks["Stop"][0]["hooks"][0]["command"], json!("say done"));
        assert_eq!(
            settings["permissions"]["allow"].as_array().unwrap().len(),
            CLAUDE_ALLOW_RULES.len()
        );
    }

    #[test]
    fn installs_into_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        let stop = &settings["hooks"]["Stop"];
        assert_eq!(stop.as_array().unwrap().len(), 1);
        assert_eq!(stop[0]["_berthManaged"], json!(true));
        assert!(stop[0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("hookEvent=Stop"));
        // Notification carries no matcher: idle_prompt has to reach us too.
        let notification = &settings["hooks"]["Notification"];
        assert!(notification[0].get("matcher").is_none());
        let pre = &settings["hooks"]["PreToolUse"];
        assert_eq!(pre[0]["matcher"], json!("AskUserQuestion"));
    }

    #[test]
    fn post_tool_use_keeps_both_matchers_across_reinstalls() {
        // Two managed groups share the PostToolUse event: AskUserQuestion is
        // the waiting-on-user signal, the other is the cwd probe that
        // re-homes a session into a worktree it just entered. A reinstall
        // (every spawn) must leave exactly one of each.
        let tmp = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        let groups = settings["hooks"]["PostToolUse"].as_array().unwrap();
        let matchers: Vec<&str> = groups
            .iter()
            .map(|g| g["matcher"].as_str().unwrap())
            .collect();
        assert_eq!(
            matchers,
            vec!["AskUserQuestion", "Bash|EnterWorktree|ExitWorktree"]
        );
        assert!(groups.iter().all(|g| g["_berthManaged"] == json!(true)));
    }

    #[test]
    fn user_prompt_submit_command_pipes_response_to_stdout() {
        // The daemon's UserPromptSubmit response body is the auto-title
        // context injection — that one command must let stdout through
        // (stderr still silenced); every other event stays fully silent.
        let tmp = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        let submit = settings["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(submit.contains("2>/dev/null"), "stderr silenced: {submit}");
        assert!(
            !submit.contains(">/dev/null 2>&1"),
            "stdout must pass through: {submit}"
        );
        let stop = settings["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(
            stop.contains(">/dev/null 2>&1"),
            "stop stays silent: {stop}"
        );
    }

    #[test]
    fn claude_install_adds_rename_permission_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.local.json"),
            serde_json::to_string(&json!({
                "permissions": { "allow": ["Bash(ls:*)"], "deny": ["WebFetch"] }
            }))
            .unwrap(),
        )
        .unwrap();

        install_claude_hooks(tmp.path()).unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        assert_eq!(allow[0], json!("Bash(ls:*)"), "user entry preserved first");
        for rule in CLAUDE_ALLOW_RULES {
            assert_eq!(
                allow.iter().filter(|v| v.as_str() == Some(rule)).count(),
                1,
                "exactly one {rule} entry after reinstalls: {allow:?}"
            );
        }
        assert_eq!(settings["permissions"]["deny"][0], json!("WebFetch"));
    }

    /// Codex hooks land in its home dir, not the worktree — that stable
    /// path is what keeps its trust prompt to a single approval.
    #[test]
    fn grok_installs_its_own_file_and_stays_silent() {
        let tmp = tempfile::tempdir().unwrap();
        install_grok_hooks(tmp.path()).unwrap();
        let hooks = read_json(tmp.path(), "hooks/berth.json");
        let submit = hooks["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(
            submit.contains("/api/hooks/grok?"),
            "grok endpoint: {submit}"
        );
        assert!(submit.contains(">/dev/null 2>&1"), "stdout: {submit}");
        assert!(hooks["hooks"]["Notification"].is_array());
        assert!(hooks["hooks"]["StopCancelled"].is_array());
        assert!(hooks["hooks"].get("PermissionRequest").is_none());
    }

    #[test]
    fn gemini_hooks_merge_into_its_settings_under_its_own_event_names() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"model": {"name": "gemini-2.5-pro"}, "hooks": {"AfterAgent": [{"hooks": [{"type": "command", "command": "say done"}]}]}}"#,
        )
        .unwrap();
        install_gemini_hooks(tmp.path()).unwrap();
        install_gemini_hooks(tmp.path()).unwrap();
        let settings = read_json(tmp.path(), "settings.json");
        assert_eq!(settings["model"]["name"], json!("gemini-2.5-pro"));
        let hooks = settings["hooks"].as_object().unwrap();
        let mut keys = hooks.keys().map(String::as_str).collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["AfterAgent", "BeforeAgent", "Notification", "SessionStart"]
        );
        let after = hooks["AfterAgent"].as_array().unwrap();
        assert_eq!(after.len(), 2);
        assert_eq!(after[0]["hooks"][0]["command"], json!("say done"));
        assert_eq!(after[1]["_berthManaged"], json!(true));
        let command = |event: &str| {
            let managed = hooks[event]
                .as_array()
                .unwrap()
                .iter()
                .find(|g| g["_berthManaged"] == json!(true))
                .unwrap();
            let cmd = managed["hooks"][0]["command"].as_str().unwrap();
            if cfg!(windows) {
                assert!(cmd.starts_with("powershell -NoProfile"), "{cmd}");
                decode_utf16_base64(cmd.rsplit(' ').next().unwrap())
            } else {
                cmd.to_string()
            }
        };
        let stop = command("AfterAgent");
        assert!(stop.contains("/api/hooks/gemini?"), "{stop}");
        assert!(stop.contains("hookEvent=Stop"), "{stop}");
        let submit = command("BeforeAgent");
        assert!(submit.contains("hookEvent=UserPromptSubmit"), "{submit}");
        assert!(
            !submit.contains(">/dev/null"),
            "the body is context: {submit}"
        );
        assert!(hooks["BeforeAgent"][0]["hooks"][0]
            .get("commandWindows")
            .is_none());
    }

    #[test]
    fn antigravity_hooks_merge_as_named_hook_and_keep_user_hooks() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("hooks.json"),
            r#"{"my-lint":{"Stop":[{"type":"command","command":"./lint.sh"}]}}"#,
        )
        .unwrap();
        install_antigravity_hooks(tmp.path()).unwrap();
        install_antigravity_hooks(tmp.path()).unwrap();
        let hooks = read_json(tmp.path(), "hooks.json");
        assert_eq!(hooks["my-lint"]["Stop"][0]["command"], json!("./lint.sh"));
        let berth = &hooks["_berthManaged"];
        let decode = |cmd: &str| {
            if cfg!(windows) {
                assert!(cmd.starts_with("powershell -NoProfile"), "{cmd}");
                decode_utf16_base64(cmd.rsplit(' ').next().unwrap())
            } else {
                cmd.to_string()
            }
        };
        let start = decode(berth["SessionStart"][0]["command"].as_str().unwrap());
        assert!(start.contains("/api/hooks/antigravity?"), "{start}");
        assert!(start.contains("hookEvent=SessionStart"), "{start}");
        let pre = decode(berth["PreInvocation"][0]["command"].as_str().unwrap());
        assert!(pre.contains("hookEvent=UserPromptSubmit"), "{pre}");
        assert!(
            !pre.contains(">/dev/null"),
            "context must pass through: {pre}"
        );
        let stop = decode(berth["Stop"][0]["command"].as_str().unwrap());
        assert!(stop.contains("hookEvent=Stop"), "{stop}");
        assert_eq!(berth["PreToolUse"][0]["matcher"], json!("ask_question"));
        assert_eq!(berth["PostToolUse"][0]["matcher"], json!("ask_question"));
    }

    #[test]
    fn codex_installs_into_codex_home() {
        let tmp = tempfile::tempdir().unwrap();
        install_codex_hooks(tmp.path()).unwrap();
        let hooks = read_json(tmp.path(), "hooks.json");
        let stop = &hooks["hooks"]["Stop"];
        assert_eq!(stop.as_array().unwrap().len(), 1);
        assert_eq!(stop[0]["_berthManaged"], json!(true));
        let cmd = stop[0]["hooks"][0]["command"].as_str().unwrap();
        assert!(cmd.contains("/api/hooks/codex?"), "codex endpoint: {cmd}");
        assert!(cmd.contains("hookEvent=Stop"));
        // Claude-only events must not leak into the codex file.
        assert!(hooks["hooks"].get("Notification").is_none());
        assert!(hooks["hooks"].get("PreToolUse").is_none());
        assert!(hooks["hooks"].get("PostToolUse").is_none());
        assert_eq!(
            hooks["hooks"]["PermissionRequest"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // UserPromptSubmit still lets the daemon's response through: that
        // body is the auto-title injection.
        let submit = hooks["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(!submit.contains(">/dev/null 2>&1"), "stdout: {submit}");
        let win = stop[0]["hooks"][0]["commandWindows"].as_str().unwrap();
        assert!(win.starts_with("powershell -NoProfile"), "{win}");
        let script = decode_utf16_base64(win.rsplit(' ').next().unwrap());
        assert!(script.contains("/api/hooks/codex?agentId="), "{script}");
        assert!(script.contains("hookEvent=Stop"), "{script}");
    }

    fn decode_utf16_base64(s: &str) -> String {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digits: Vec<u32> = s
            .bytes()
            .filter_map(|c| alphabet.iter().position(|a| *a == c))
            .map(|v| v as u32)
            .collect();
        let mut bytes = Vec::new();
        for chunk in digits.chunks(4) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |a, (i, d)| a | d << (18 - 6 * i));
            for i in 0..chunk.len() - 1 {
                bytes.push((n >> (16 - 8 * i)) as u8);
            }
        }
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn codex_home_prefers_env_over_home() {
        // Serialised with the other env-reading test by running in one test.
        let tmp = tempfile::tempdir().unwrap();
        let saved = std::env::var("CODEX_HOME").ok();
        std::env::set_var("CODEX_HOME", tmp.path());
        assert_eq!(codex_home(), tmp.path());
        std::env::set_var("CODEX_HOME", "");
        assert_eq!(
            codex_home(),
            berth_core::env::home_dir()
                .unwrap_or_default()
                .join(".codex")
        );
        match saved {
            Some(v) => std::env::set_var("CODEX_HOME", v),
            None => std::env::remove_var("CODEX_HOME"),
        }
    }

    /// Migration off the old per-worktree install: our groups go, foreign
    /// ones stay, and a file left with nothing in it is removed outright.
    #[test]
    fn codex_worktree_hooks_are_pruned() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".codex");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("hooks.json"),
            serde_json::to_string(&json!({
                "hooks": {
                    "Stop": [
                        { "_berthManaged": true,
                          "hooks": [{ "type": "command",
                            "command": "curl $BERTH_API_URL/api/hooks/codex?agentId=$BERTH_AGENT_ID" }] },
                        { "_otherToolManaged": true,
                          "hooks": [{ "type": "command", "command": "curl $OTHER_TOOL_URL/hooks/codex" }] }
                    ],
                    "UserPromptSubmit": [
                        { "_berthManaged": true,
                          "hooks": [{ "type": "command",
                            "command": "curl $BERTH_API_URL/api/hooks/codex?agentId=$BERTH_AGENT_ID" }] }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        prune_codex_worktree_hooks(tmp.path()).unwrap();
        let hooks = read_json(tmp.path(), ".codex/hooks.json");
        // Ours gone from both keys; the emptied key pruned; foreign kept.
        assert!(hooks["hooks"].get("UserPromptSubmit").is_none());
        let stop = hooks["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 1);
        assert_eq!(stop[0]["_otherToolManaged"], json!(true));

        // Second worktree: the file was berth's alone, so nothing is left
        // behind — not the file, not the directory it needed.
        let solo = tempfile::tempdir().unwrap();
        let solo_dir = solo.path().join(".codex");
        std::fs::create_dir_all(&solo_dir).unwrap();
        std::fs::write(
            solo_dir.join("hooks.json"),
            serde_json::to_string(&json!({
                "hooks": { "Stop": [
                    { "_berthManaged": true,
                      "hooks": [{ "type": "command",
                        "command": "curl $BERTH_API_URL/api/hooks/codex?agentId=$BERTH_AGENT_ID" }] }
                ] }
            }))
            .unwrap(),
        )
        .unwrap();
        prune_codex_worktree_hooks(solo.path()).unwrap();
        assert!(!solo_dir.join("hooks.json").exists());
        assert!(!solo_dir.exists());

        // Nothing to prune is not an error.
        let bare = tempfile::tempdir().unwrap();
        prune_codex_worktree_hooks(bare.path()).unwrap();
    }

    #[test]
    fn preserves_user_hooks_and_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.local.json"),
            serde_json::to_string(&json!({
                "permissions": { "allow": ["Bash(ls:*)"] },
                "hooks": {
                    "Stop": [
                        { "hooks": [{ "type": "command", "command": "say done" }] }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        assert_eq!(settings["permissions"]["allow"][0], json!("Bash(ls:*)"));
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "user group + berth group");
        assert_eq!(stop[0]["hooks"][0]["command"], json!("say done"));
        assert_eq!(stop[1]["_berthManaged"], json!(true));
    }

    #[test]
    fn reinstall_does_not_accumulate_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        for (event, _) in CLAUDE_EVENTS {
            // One group per (event, matcher) pair — PostToolUse carries two.
            let expected = CLAUDE_EVENTS.iter().filter(|(e, _)| e == event).count();
            assert_eq!(
                settings["hooks"][*event].as_array().unwrap().len(),
                expected,
                "{event} accumulated duplicates"
            );
        }
    }

    #[test]
    fn strips_legacy_untagged_berth_groups() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.local.json"),
            serde_json::to_string(&json!({
                "hooks": {
                    "Stop": [
                        // Old berth install without the marker.
                        { "hooks": [{ "type": "command",
                            "command": "curl $BERTH_API_URL/api/hooks/claude?agentId=$BERTH_AGENT_ID" }] }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        let settings = read_settings(tmp.path());
        assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn corrupt_file_aborts_without_clobbering() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        let original = "{ this is not json";
        std::fs::write(dir.join("settings.local.json"), original).unwrap();
        assert!(install_claude_hooks(tmp.path()).is_err());
        let after = std::fs::read_to_string(dir.join("settings.local.json")).unwrap();
        assert_eq!(after, original, "corrupt file must be left untouched");
    }

    #[test]
    fn codex_preserves_foreign_managed_groups() {
        // Other agent tooling writes its own tagged groups into the same
        // file; a reinstall of ours must not disturb them.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("hooks.json"),
            serde_json::to_string(&json!({
                "hooks": {
                    "Stop": [
                        { "hooks": [{ "type": "command", "command": "curl $OTHER_TOOL_URL/hooks/codex" }],
                          "_otherToolManaged": true }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        install_codex_hooks(tmp.path()).unwrap();
        install_codex_hooks(tmp.path()).unwrap();
        let hooks = read_json(tmp.path(), "hooks.json");
        let stop = hooks["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "foreign managed group + berth group");
        assert_eq!(stop[0]["_otherToolManaged"], json!(true));
        assert_eq!(stop[1]["_berthManaged"], json!(true));
    }

    #[test]
    fn codex_corrupt_file_aborts_without_clobbering() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let original = "not json at all";
        std::fs::write(dir.join("hooks.json"), original).unwrap();
        assert!(install_codex_hooks(dir).is_err());
        // A worktree copy in the same shape is left alone too.
        assert!(prune_codex_worktree_hooks(dir).is_ok());
        let after = std::fs::read_to_string(dir.join("hooks.json")).unwrap();
        assert_eq!(after, original, "corrupt file must be left untouched");
    }

    #[test]
    fn per_kind_installs_do_not_interfere() {
        let tmp = tempfile::tempdir().unwrap();
        let codex_dir = tempfile::tempdir().unwrap();
        install_claude_hooks(tmp.path()).unwrap();
        install_codex_hooks(codex_dir.path()).unwrap();
        let grok_dir = tempfile::tempdir().unwrap();
        install_grok_hooks(grok_dir.path()).unwrap();
        let claude = read_settings(tmp.path());
        let codex = read_json(codex_dir.path(), "hooks.json");
        let grok = read_json(grok_dir.path(), "hooks/berth.json");
        assert!(claude["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("/api/hooks/claude?"));
        assert!(codex["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("/api/hooks/codex?"));
        assert!(grok["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("/api/hooks/grok?"));
    }

    fn git_in(repo: &Path, args: &[&str]) -> String {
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
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn hook_files_berth_creates_in_a_worktree_stay_out_of_git_status() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git_in(&repo, &["init", "-b", "main"]);
        std::fs::create_dir_all(repo.join(".git/info")).unwrap();
        std::fs::write(repo.join(".git/info/exclude"), "# the user's line\n*.log\n").unwrap();
        git_in(&repo, &["commit", "--allow-empty", "-m", "a"]);
        let worktree = tmp.path().join("wt");
        git_in(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                &worktree.to_string_lossy(),
            ],
        );

        install_claude_hooks(&worktree).unwrap();
        install_claude_hooks(&worktree).unwrap();

        assert_eq!(git_in(&worktree, &["status", "--porcelain"]), "");
        let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert!(
            exclude.starts_with("# the user's line\n*.log\n"),
            "{exclude}"
        );
        assert_eq!(exclude.matches("/.claude/settings.local.json").count(), 1);
    }

    #[test]
    fn a_settings_file_the_user_had_is_not_excluded() {
        let tmp = tempfile::tempdir().unwrap();
        git_in(tmp.path(), &["init", "-b", "main"]);
        let no_global_ignore = tmp.path().join("no-global-ignore");
        git_in(
            tmp.path(),
            &[
                "config",
                "core.excludesFile",
                no_global_ignore.to_str().unwrap(),
            ],
        );
        std::fs::create_dir(tmp.path().join(".claude")).unwrap();
        std::fs::write(tmp.path().join(".claude/settings.local.json"), "{}").unwrap();

        install_claude_hooks(tmp.path()).unwrap();

        let exclude =
            std::fs::read_to_string(tmp.path().join(".git/info/exclude")).unwrap_or_default();
        assert!(!exclude.contains("settings.local.json"), "{exclude}");
        assert!(git_in(tmp.path(), &["status", "--porcelain"]).contains(".claude/"));
    }
}
