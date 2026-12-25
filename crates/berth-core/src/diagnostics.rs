use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::{Agent, AgentKind, AgentStatus, Backend};

const RECENT_PANICS: usize = 5;

const TRACING_LEVELS: [&str; 5] = ["TRACE", "DEBUG", "INFO", "WARN", "ERROR"];

const KNOWN_EVENTS: &[&str] = &[
    "AssignProcessToJobObject failed",
    "AssignProcessToJobObject on a console host failed",
    "CreateJobObject failed",
    "DSR reply write failed",
    "OpenProcess failed",
    "OpenProcess on a console host failed",
    "SetInformationJobObject failed",
    "accept failed",
    "adopted the CLI's session name",
    "adopting /rename title failed",
    "agent re-homed by hook cwd",
    "agent session spawned",
    "another berth daemon is already running",
    "archive cleared session failed",
    "archiving an ended session failed",
    "auto route",
    "auto route failed",
    "berth daemon listening",
    "boot sweep",
    "boot sweep failed",
    "channel delivery failed",
    "chat bridge could not answer on Telegram",
    "chat bridge could not deliver a queued prompt",
    "chat bridge could not read Telegram",
    "chat bridge could not send an answer",
    "child ignored the hangup",
    "continue after limit failed",
    "continue after the usage limit reset",
    "continue agent in another kind",
    "cwd reparent failed",
    "cwd replay reparent failed",
    "daemon exited cleanly",
    "encode ACP item failed",
    "end at turn end failed",
    "fallback to the terminal failed",
    "first prompt of a new chat failed",
    "handling a berth frame failed",
    "hook http server died",
    "hook install failed",
    "hook receiver listening",
    "keeping orphaned sessions failed",
    "kitty/DA reply write failed",
    "mark agent seen failed",
    "messenger post failed",
    "metrics sample failed",
    "no job for the child",
    "no stored session id",
    "no transcript for the stored session id",
    "persist ACP item failed",
    "persist session id failed",
    "persist status failed",
    "prewarmed agent session",
    "prompt trigger failed",
    "provider error at turn end",
    "provider error on screen",
    "pty pump ended",
    "pty write failed",
    "reaping idle ACP agent",
    "reaping idle session",
    "relocating session into its worktree",
    "respawn after move failed",
    "respawn after worktree relocation failed",
    "restart after worktree relocation failed",
    "restoring live sessions",
    "resume failed fast",
    "resuming Claude in the restored terminal",
    "resuming Claude in the restored terminal failed",
    "router mode is auto",
    "seeding worktree entry failed",
    "seeding worktree link failed",
    "session exited",
    "shutdown requested by client",
    "signal received",
    "spawn worktree base fallback",
    "starting the setup command failed",
    "stopped by the usage limit",
    "switch agent model",
    "the hub on this machine did not start",
    "the hub refuses this berth",
    "transcript carry failed",
    "transcript carry skipped",
    "translating an agent frame failed",
    "typing the starting prompt failed",
    "webhook listener died",
    "webhook listener not started",
    "webhook listener up",
    "worktree sync before spawn failed",
    "worktree sync failed",
];

const STD_PANIC_KINDS: &[(&str, &str)] = &[
    (
        "called `Option::unwrap()` on a `None` value",
        "option_unwrap_none",
    ),
    (
        "called `Result::unwrap()` on an `Err` value",
        "result_unwrap_err",
    ),
    (
        "called `Result::unwrap_err()` on an `Ok` value",
        "result_unwrap_err_ok",
    ),
    ("index out of bounds", "index_out_of_bounds"),
    ("range end index", "slice_range"),
    ("range start index", "slice_range"),
    ("is not a char boundary", "char_boundary"),
    ("with overflow", "arithmetic_overflow"),
    ("attempt to divide by zero", "divide_by_zero"),
    ("already mutably borrowed", "refcell_borrow"),
    ("already borrowed", "refcell_borrow"),
    ("entered unreachable code", "unreachable"),
    ("not yet implemented", "unimplemented"),
    ("not implemented", "unimplemented"),
    ("there is no reactor running", "no_tokio_runtime"),
    (
        "Cannot start a runtime from within a runtime",
        "nested_runtime",
    ),
    ("failed to spawn thread", "thread_spawn_failed"),
    ("memory allocation", "out_of_memory"),
    ("explicit panic", "explicit_panic"),
];

const INSTALL_SCRIPT_STEPS: &[&str] = &[
    "start", "export", "deps", "tokens", "app", "daemon", "install",
];
const INSTALL_SCRIPT_STATES: &[&str] = &["running", "done", "failed", "cancelled"];

const ARCHES: &[&str] = &["x86_64", "aarch64", "x86", "arm", "riscv64"];
const OS_FAMILIES: &[&str] = &["windows", "macos", "linux", "freebsd"];

enum SettingValue {
    Bool,
    Number,
    Enum(&'static [&'static str]),
}

const SETTINGS_WITHOUT_FREE_TEXT: &[(&str, SettingValue)] = &[
    ("theme", SettingValue::Enum(&["dark", "light", "system"])),
    ("ui.language", SettingValue::Enum(&["en", "ru"])),
    (
        "ui.time_format",
        SettingValue::Enum(&["system", "24h", "12h", "iso_utc"]),
    ),
    ("ui.font_size", SettingValue::Number),
    ("ui.animations", SettingValue::Bool),
    (
        "ui.statusAnimation",
        SettingValue::Enum(&["ripple", "blink", "row"]),
    ),
    (
        "workbench.tabs",
        SettingValue::Enum(&["scroll", "wrap", "projects"]),
    ),
    ("workbench.hot", SettingValue::Enum(&["titlebar", "off"])),
    ("window.closeToTray", SettingValue::Bool),
    ("app.launchAtLogin", SettingValue::Bool),
    ("app.autoUpdate", SettingValue::Bool),
    ("notifications.needsFeedback", SettingValue::Bool),
    ("notifications.finished", SettingValue::Bool),
    ("notifications.crashed", SettingValue::Bool),
    ("notifications.limit", SettingValue::Bool),
    ("notifications.channelQuestion", SettingValue::Bool),
    ("notifications.reviewRequested", SettingValue::Bool),
    ("notifications.reviewQueued", SettingValue::Bool),
    ("notifications.ownMrDiscussion", SettingValue::Bool),
    ("notifications.channelUnread", SettingValue::Bool),
    ("terminal.font_size", SettingValue::Number),
    ("terminal.line_height", SettingValue::Number),
    ("terminal.scrollback", SettingValue::Number),
    ("terminal.evictHiddenAfter", SettingValue::Number),
    ("terminal.cursor_blink", SettingValue::Bool),
    ("terminal.option_as_meta", SettingValue::Bool),
    (
        "sessions.default_kind",
        SettingValue::Enum(&[
            "claude:terminal",
            "claude",
            "codex:terminal",
            "codex",
            "grok:terminal",
            "grok",
            "antigravity:terminal",
            "antigravity",
            "terminal",
        ]),
    ),
    (
        "sessions.first_view",
        SettingValue::Enum(&["terminal", "chat", "channel"]),
    ),
    (
        "sessions.mrEndedSession",
        SettingValue::Enum(&["ask", "continue", "new"]),
    ),
    ("sessions.archiveOnMerge", SettingValue::Bool),
    ("sessions.archiveOnClose", SettingValue::Bool),
    ("sessions.focusMode", SettingValue::Bool),
    ("sessions.externalDays", SettingValue::Number),
    ("sessions.restoreOnRestart", SettingValue::Bool),
    (
        "sessions.unloadIdleAfter",
        SettingValue::Enum(&["off", "1m", "5m", "15m", "30m", "1h"]),
    ),
    (
        "sessions.archiveEndedAfter",
        SettingValue::Enum(&["off", "1d", "3d", "7d", "14d", "30d"]),
    ),
    ("cleanup.staleDays", SettingValue::Number),
    ("daemon.gitInitOnCreate", SettingValue::Bool),
    ("daemon.prewarm", SettingValue::Bool),
    ("daemon.claudeLimits", SettingValue::Bool),
    ("daemon.grokLimits", SettingValue::Bool),
    ("daemon.checkpointsClaude", SettingValue::Bool),
    ("daemon.turnSummary", SettingValue::Bool),
    ("daemon.channels", SettingValue::Bool),
    ("daemon.continueAfterLimit", SettingValue::Bool),
    ("daemon.suggestedPrompts", SettingValue::Bool),
    (
        "files.autoSave",
        SettingValue::Enum(&["off", "onBlur", "afterDelay"]),
    ),
    ("connectors.trackerWriteBack", SettingValue::Bool),
    ("connectors.autoReconnect", SettingValue::Bool),
    ("remote.enabled", SettingValue::Bool),
    (
        "remote.bind",
        SettingValue::Enum(&["localhost", "lan", "tailscale", "tailscale-https"]),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    App,
    Daemon,
    DaemonLog,
    PanicLog,
    Settings,
    UpdateLog,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::App => "app",
            Source::Daemon => "daemon",
            Source::DaemonLog => "daemon_log",
            Source::PanicLog => "panic_log",
            Source::Settings => "settings",
            Source::UpdateLog => "update_log",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceState {
    pub source: Source,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub text: String,
    pub sources: Vec<SourceState>,
}

#[derive(Debug, Clone, Default)]
pub struct DaemonCensus {
    pub protocol: u32,
    pub workspaces: usize,
    pub projects: usize,
    pub worktrees: usize,
    pub terminals: usize,
    pub agents: Vec<AgentFacts>,
}

#[derive(Debug, Clone, Copy)]
pub struct AgentFacts {
    pub kind: AgentKind,
    pub backend: Backend,
    pub status: AgentStatus,
    pub archived: bool,
    pub alive: bool,
}

impl From<&Agent> for AgentFacts {
    fn from(agent: &Agent) -> Self {
        Self {
            kind: agent.kind,
            backend: agent.backend,
            status: agent.status,
            archived: agent.archived,
            alive: agent.alive,
        }
    }
}

#[derive(Debug, Default)]
pub struct SourceTexts<'a> {
    pub app_version: Option<&'a str>,
    pub protocol: u32,
    pub os: &'a str,
    pub os_version: Option<&'a str>,
    pub arch: &'a str,
    pub daemon: Option<DaemonCensus>,
    pub daemon_log: Option<&'a str>,
    pub panic_log: Option<&'a str>,
    pub settings: Option<&'a str>,
    pub update_status: Option<&'a str>,
    pub update_log: Option<&'a str>,
}

pub fn build(sources: &SourceTexts) -> Report {
    let mut out = String::new();
    let _ = writeln!(out, "Berth diagnostics report");
    section_app(&mut out, sources);
    section_daemon(&mut out, sources.daemon.as_ref(), sources.daemon_log);
    if let Some(text) = sources.settings {
        section_settings(&mut out, text);
    }
    if let Some(text) = sources.daemon_log {
        section_daemon_log(&mut out, text);
    }
    if let Some(text) = sources.panic_log {
        section_panics(&mut out, text);
    }
    let update_available = sources.update_status.is_some() || sources.update_log.is_some();
    if update_available {
        section_update(&mut out, sources.update_status, sources.update_log);
    }
    let states = vec![
        state(Source::App, true),
        state(Source::Daemon, sources.daemon.is_some()),
        state(Source::DaemonLog, sources.daemon_log.is_some()),
        state(Source::PanicLog, sources.panic_log.is_some()),
        state(
            Source::Settings,
            sources.settings.is_some_and(|text| !text.trim().is_empty()),
        ),
        state(Source::UpdateLog, update_available),
    ];
    let _ = writeln!(out, "\n[sources]");
    for entry in &states {
        let shown = if entry.available {
            "available"
        } else {
            "unavailable"
        };
        let _ = writeln!(out, "{}: {shown}", entry.source.as_str());
    }
    Report {
        text: out,
        sources: states,
    }
}

fn state(source: Source, available: bool) -> SourceState {
    SourceState { source, available }
}

fn section_app(out: &mut String, sources: &SourceTexts) {
    let _ = writeln!(out, "\n[app]");
    if let Some(version) = sources.app_version.filter(|v| is_semver(v)) {
        let _ = writeln!(out, "app_version: {version}");
    }
    let _ = writeln!(out, "protocol: {}", sources.protocol);
    let os_known = OS_FAMILIES.contains(&sources.os);
    if os_known {
        let _ = writeln!(out, "os: {}", sources.os);
    }
    if let Some(version) = sources.os_version.filter(|v| is_os_version(v)) {
        let _ = writeln!(out, "os_version: {version}");
    }
    if os_known && ARCHES.contains(&sources.arch) {
        let _ = writeln!(out, "target: {}-{}", sources.arch, sources.os);
    }
}

fn section_daemon(out: &mut String, daemon: Option<&DaemonCensus>, log: Option<&str>) {
    let _ = writeln!(out, "\n[daemon]");
    if let Some(version) = log.and_then(daemon_version) {
        let _ = writeln!(out, "daemon_version: {version}");
    }
    let Some(daemon) = daemon else {
        return;
    };
    let _ = writeln!(out, "daemon_protocol: {}", daemon.protocol);
    let _ = writeln!(out, "workspaces: {}", daemon.workspaces);
    let _ = writeln!(out, "projects: {}", daemon.projects);
    let _ = writeln!(out, "worktrees: {}", daemon.worktrees);
    let _ = writeln!(out, "terminals: {}", daemon.terminals);
    let _ = writeln!(out, "agents: {}", daemon.agents.len());
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_status: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut archived, mut alive) = (0, 0);
    for agent in &daemon.agents {
        let key = format!("{}.{}", agent.kind.as_str(), agent.backend.as_str());
        *by_kind.entry(key).or_default() += 1;
        *by_status.entry(agent.status.as_str()).or_default() += 1;
        archived += usize::from(agent.archived);
        alive += usize::from(agent.alive);
    }
    let _ = writeln!(out, "agents.alive: {alive}");
    let _ = writeln!(out, "agents.archived: {archived}");
    for (key, count) in by_kind {
        let _ = writeln!(out, "agents.{key}: {count}");
    }
    for (key, count) in by_status {
        let _ = writeln!(out, "status.{key}: {count}");
    }
}

fn section_settings(out: &mut String, text: &str) {
    let _ = writeln!(out, "\n[settings]");
    let parsed = serde_json::from_str(text.trim_start_matches('\u{feff}'));
    let Ok(serde_json::Value::Object(map)) = parsed else {
        let _ = writeln!(out, "parsed: false");
        return;
    };
    for (key, expected) in SETTINGS_WITHOUT_FREE_TEXT {
        let Some(value) = map.get(*key) else {
            continue;
        };
        let shown = match (expected, value) {
            (SettingValue::Bool, serde_json::Value::Bool(flag)) => Some(flag.to_string()),
            (SettingValue::Number, serde_json::Value::Number(number)) => number
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|n| format!("{n}")),
            (SettingValue::Enum(options), serde_json::Value::String(text)) => options
                .iter()
                .find(|option| **option == text.as_str())
                .map(|option| (*option).to_owned()),
            _ => None,
        };
        if let Some(shown) = shown {
            let _ = writeln!(out, "{key}: {shown}");
        }
    }
}

struct LogRecord<'a> {
    level: &'a str,
    target: Option<&'a str>,
    message: &'a str,
}

fn parse_record(line: &str) -> Option<LogRecord<'_>> {
    let (stamp, rest) = line.split_once(' ')?;
    if !is_timestamp(stamp) {
        return None;
    }
    let rest = rest.trim_start();
    let (level, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    if level == "FATAL" || level == "PANIC" {
        return Some(LogRecord {
            level,
            target: None,
            message: rest,
        });
    }
    if !TRACING_LEVELS.contains(&level) {
        return None;
    }
    let (target, message) = rest.trim_start().split_once(": ")?;
    Some(LogRecord {
        level,
        target: Some(target),
        message,
    })
}

fn is_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 20
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && text.ends_with('Z')
}

fn text_before_fields(message: &str) -> &str {
    let is_field = |word: &str| {
        word.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    };
    let end = message
        .match_indices(' ')
        .map(|(index, _)| index)
        .find(|index| is_field(message[index + 1..].split(' ').next().unwrap_or("")))
        .unwrap_or(message.len());
    message[..end].trim()
}

fn known_event(head: &str) -> Option<&'static str> {
    KNOWN_EVENTS
        .iter()
        .filter(|known| {
            head == **known
                || head.strip_prefix(**known).is_some_and(|rest| {
                    rest.starts_with(':') || rest.starts_with(';') || rest.starts_with(" —")
                })
        })
        .max_by_key(|known| known.len())
        .copied()
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_owned()
}

fn berth_target(target: &str) -> Option<&str> {
    let own = target.starts_with("berth") && target.len() <= 64 && target.split("::").all(is_ident);
    own.then_some(target)
}

fn is_ident(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 40
        && !text.as_bytes()[0].is_ascii_digit()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn error_codes(line: &str) -> Vec<String> {
    let mut codes = Vec::new();
    for (index, _) in line.match_indices("os error ") {
        let digits: String = line[index + 9..]
            .chars()
            .take_while(char::is_ascii_digit)
            .take(6)
            .collect();
        if !digits.is_empty() {
            codes.push(format!("os_error_{digits}"));
        }
    }
    for (index, _) in line.match_indices("0x") {
        let rest = &line[index + 2..];
        let hex = rest.get(..8).unwrap_or("");
        let longer = rest[hex.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_hexdigit());
        if hex.len() == 8
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(hex.as_bytes()[0], b'8' | b'C' | b'c')
            && !longer
        {
            codes.push(format!("0x{}", hex.to_ascii_uppercase()));
        }
    }
    for (index, _) in line.match_indices("error[E") {
        let rest = &line[index + 7..];
        let code = rest.get(..4).unwrap_or("");
        if code.len() == 4 && code.bytes().all(|b| b.is_ascii_digit()) && rest[4..].starts_with(']')
        {
            codes.push(format!("E{code}"));
        }
    }
    codes
}

fn daemon_version(log: &str) -> Option<String> {
    log.lines()
        .rev()
        .filter_map(parse_record)
        .filter(|record| text_before_fields(record.message) == "berth daemon listening")
        .find_map(|record| {
            record
                .message
                .split(' ')
                .find_map(|word| word.strip_prefix("version="))
                .map(|v| v.trim_matches('"'))
                .filter(|v| is_semver(v))
                .map(str::to_owned)
        })
}

fn section_daemon_log(out: &mut String, text: &str) {
    let _ = writeln!(out, "\n[daemon log]");
    let mut records = 0usize;
    let mut levels: BTreeMap<String, usize> = BTreeMap::new();
    let mut targets: BTreeMap<String, usize> = BTreeMap::new();
    let mut events: BTreeMap<String, usize> = BTreeMap::new();
    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        let Some(record) = parse_record(line) else {
            continue;
        };
        if record.level == "PANIC" {
            continue;
        }
        records += 1;
        let level = record.level.to_ascii_lowercase();
        if let Some(target) = record.target.and_then(berth_target) {
            *targets.entry(format!("{target}.{level}")).or_default() += 1;
        }
        let event = known_event(text_before_fields(record.message))
            .map(slug)
            .unwrap_or_else(|| "other".to_owned());
        *events.entry(format!("{level}.{event}")).or_default() += 1;
        *levels.entry(level).or_default() += 1;
        for code in error_codes(line) {
            *codes.entry(code).or_default() += 1;
        }
    }
    let _ = writeln!(out, "records: {records}");
    for (level, count) in levels {
        let _ = writeln!(out, "level.{level}: {count}");
    }
    for (target, count) in targets {
        let _ = writeln!(out, "target.{target}: {count}");
    }
    for (event, count) in events {
        let _ = writeln!(out, "event.{event}: {count}");
    }
    for (code, count) in codes {
        let _ = writeln!(out, "error.{code}: {count}");
    }
}

struct Panic {
    kind: &'static str,
    module: String,
}

fn parse_panics(text: &str) -> Vec<Panic> {
    let mut panics = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(record) = parse_record(line).filter(|record| record.level == "PANIC") else {
            continue;
        };
        let mut body = vec![record.message];
        while let Some(next) = lines.next_if(|next| parse_record(next).is_none()) {
            body.push(next);
        }
        panics.push(describe_panic(&body));
    }
    panics
}

fn describe_panic(body: &[&str]) -> Panic {
    let split = body
        .iter()
        .position(|line| line.trim() == "backtrace:")
        .unwrap_or(body.len());
    let (message, frames) = body.split_at(split);
    let joined = message.join("\n");
    let kind = STD_PANIC_KINDS
        .iter()
        .find(|(fragment, _)| joined.contains(fragment))
        .map(|(_, kind)| *kind)
        .unwrap_or("other");
    let module = frames
        .iter()
        .find_map(|frame| frame_module(frame))
        .or_else(|| message.first().and_then(|line| location_module(line)))
        .unwrap_or_else(|| "unknown".to_owned());
    Panic { kind, module }
}

fn frame_module(frame: &str) -> Option<String> {
    let (number, symbol) = frame.trim().split_once(": ")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut parts = symbol.trim_start_matches('<').split("::");
    let krate = parts.next()?;
    if !krate.starts_with("berth") || !is_ident(krate) {
        return None;
    }
    let module = parts.next().filter(|part| is_ident(part));
    let panic_hook_frame = krate == "berth_core" && module == Some("crashlog");
    if panic_hook_frame {
        return None;
    }
    Some(match module {
        Some(module) => format!("{krate}::{module}"),
        None => krate.to_owned(),
    })
}

fn location_module(line: &str) -> Option<String> {
    let normalized = line.replace('\\', "/");
    let (index, krate) = normalized.match_indices("/src/").find_map(|(index, _)| {
        let krate = normalized[..index].rsplit('/').next()?.replace('-', "_");
        (krate.starts_with("berth") && is_ident(&krate)).then_some((index, krate))
    })?;
    let file = normalized[index + 5..].split(['/', ':']).next()?;
    let module = file.strip_suffix(".rs").unwrap_or(file);
    if module == "lib" || module == "main" || !is_ident(module) {
        return Some(krate);
    }
    Some(format!("{krate}::{module}"))
}

fn section_panics(out: &mut String, text: &str) {
    let _ = writeln!(out, "\n[panics]");
    let panics = parse_panics(text);
    let _ = writeln!(out, "count: {}", panics.len());
    let recent = &panics[panics.len().saturating_sub(RECENT_PANICS)..];
    for (index, panic) in recent.iter().enumerate() {
        let _ = writeln!(
            out,
            "panic.{}: kind={} module={}",
            index + 1,
            panic.kind,
            panic.module
        );
    }
}

fn section_update(out: &mut String, status: Option<&str>, log: Option<&str>) {
    let _ = writeln!(out, "\n[update]");
    let parsed =
        status.and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok());
    if let Some(serde_json::Value::Object(map)) = parsed {
        let known = |key: &str, allowed: &[&str]| {
            map.get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|value| allowed.contains(value))
                .map(str::to_owned)
        };
        if let Some(state) = known("state", INSTALL_SCRIPT_STATES) {
            let _ = writeln!(out, "state: {state}");
        }
        if let Some(step) = known("step", INSTALL_SCRIPT_STEPS) {
            let _ = writeln!(out, "step: {step}");
        }
    }
    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    for line in log.unwrap_or("").lines() {
        for code in error_codes(line) {
            *codes.entry(code).or_default() += 1;
        }
    }
    for (code, count) in codes {
        let _ = writeln!(out, "error.{code}: {count}");
    }
}

fn is_semver(text: &str) -> bool {
    let (core, pre) = text.split_once('-').unwrap_or((text, ""));
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit())
        })
        && pre.len() <= 16
        && pre.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
}

fn is_os_version(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text.bytes().any(|b| b.is_ascii_digit())
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b' ' | b'(' | b')'))
}

pub fn save_dir() -> std::path::PathBuf {
    directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(std::path::Path::to_path_buf))
        .unwrap_or_else(crate::paths::log_dir)
}

pub fn file_name(unix_secs: u64) -> String {
    let stamp = crate::crashlog::format_timestamp(unix_secs).replace(':', "-");
    format!("berth-diagnostics-{stamp}.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_secrets(text: &str) -> String {
        text.replace(
            "{GH}",
            &["gh", "p_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789"].concat(),
        )
        .replace(
            "{ANT}",
            &["sk-", "ant-api03-SECRETsecretSECRET-0123456789abcdef"].concat(),
        )
        .replace("{JWT}", &["eyJhbGci", "OiJIUzI1NiJ9"].concat())
    }

    fn private() -> Vec<String> {
        PRIVATE.iter().map(|p| fake_secrets(p)).collect()
    }

    const PRIVATE: &[&str] = &[
        "{GH}",
        "{ANT}",
        "Bearer {JWT}.payload.sig",
        "{JWT}",
        r"C:\Users\alice",
        "alice",
        "/home/bob",
        "bob",
        "/Users/carol/work/acme-billing",
        "acme-billing",
        "feature/PAY-1234-refund-flow",
        "PAY-1234",
        "01M8P4AMH663GAKGSFDKQSXCNT",
        "0b7c4b0e-3f1a-4c2d-9e8f-123456789abc",
        "dave@example.com",
        "https://git.example.internal/acme/billing.git",
        "git.example.internal",
        "please refactor the invoice module",
        "invoice",
        "127.0.0.1:61908",
        "61908",
        "4242",
    ];

    fn daemon_log() -> String {
        let lines = [
            "2026-12-04T05:15:57.240013Z  INFO berth_daemon: berth daemon listening pid=4242 socket=/home/bob/.berth/daemon.sock version=\"0.31.2\"",
            "2026-12-04T05:15:58.000000Z  INFO berth_daemon::registry: agent re-homed by hook cwd agent=01M8P4AMH663GAKGSFDKQSXCNT from=main to=feature/PAY-1234-refund-flow",
            "2026-12-04T05:16:00.000000Z  WARN berth_daemon: worktree sync failed project=acme-billing error=fatal: cannot open C:\\Users\\alice\\repos\\acme-billing (os error 5)",
            "2026-12-04T05:16:01.000000Z  WARN berth_daemon: worktree sync failed project=acme-billing error=0x80070005",
            "2026-12-04T05:16:02.000000Z ERROR berth_daemon::messenger: please refactor the invoice module token={ANT}",
            "2026-12-04T05:16:03.000000Z ERROR berth_daemon::acp: auto route failed: https://git.example.internal/acme/billing.git dave@example.com",
            "2026-12-04T05:16:04.000000Z  INFO berth_daemon: hook receiver listening port=61908 auth=Bearer {JWT}.payload.sig",
            "2026-12-04T05:16:05.000000Z  INFO berth_daemon::pty: pty pump ended session=Agent(AgentId(\"01M8P4AMH663GAKGSFDKQSXCNT\"))",
            "  a continuation line with {GH} and /Users/carol/work/acme-billing",
            "2026-12-04T05:16:06Z FATAL another berth daemon is already running",
            "2026-12-04T05:16:07Z FATAL failed to open /home/bob/.berth/berth.db: 0b7c4b0e-3f1a-4c2d-9e8f-123456789abc",
            "2026-12-04T05:17:00Z PANIC panicked at crates/berth-daemon/src/registry.rs:812:44:",
            "called `Result::unwrap()` on an `Err` value: Os { code: 2, message: \"C:\\Users\\alice\\repos\\acme-billing not found\" } {GH}",
            "backtrace:",
            "   0: std::backtrace::Backtrace::force_capture",
            "   1: berth_core::crashlog::install_panic_hook::{{closure}}",
            "             at /home/bob/src/berth/crates/berth-core/src/crashlog.rs:19:25",
            "   2: std::panicking::rust_panic_with_hook",
            "   3: <berth_daemon::registry::Registry as core::ops::Drop>::drop",
            "             at /Users/carol/work/acme-billing/crates/berth-daemon/src/registry.rs:812:44",
            "2026-12-04T05:18:00Z PANIC panicked at C:\\Users\\alice\\berth\\crates\\berth-daemon\\src\\acp\\driver.rs:10:5:",
            "the agent for /Users/carol/work/acme-billing said: please refactor the invoice module (dave@example.com) {ANT}",
            "backtrace:",
            "   0: <unknown>",
        ];
        fake_secrets(&lines.join("\n"))
    }

    const SETTINGS_TEXT: &str = r#"{
        "theme": "dark",
        "ui.font_size": 14,
        "daemon.prewarm": false,
        "remote.bind": "tailscale",
        "sessions.default_kind": "codex",
        "terminal.font_family": "alice's secret font",
        "sessions.mrPrompt": "please refactor the invoice module",
        "app.sourceRepo": "C:\\Users\\alice\\berth",
        "sessions.worktreeBase": { "acme-billing": "feature/PAY-1234-refund-flow" },
        "remote.enabled": "dave@example.com",
        "workbench.tabs": "https://git.example.internal/acme/billing.git"
    }"#;

    const UPDATE_STATUS: &str = r#"{"state":"failed","step":"app","pid":4242,"repo":"C:\\Users\\alice\\berth","log":"C:\\Users\\alice\\AppData\\Local\\Berth\\build\\logs\\x.log"}"#;

    const UPDATE_LOG: &str = "Compiling berth-desktop\nerror[E0425]: cannot find value `invoice` in C:\\Users\\alice\\berth\\apps\\desktop\\src-tauri\\src\\lib.rs\nfatal: could not read Username for 'https://git.example.internal': dave@example.com";

    fn sample() -> Report {
        let log = daemon_log();
        let daemon = DaemonCensus {
            protocol: 75,
            workspaces: 1,
            projects: 2,
            worktrees: 3,
            terminals: 1,
            agents: vec![
                AgentFacts {
                    kind: AgentKind::Claude,
                    backend: Backend::Terminal,
                    status: AgentStatus::Running,
                    archived: false,
                    alive: true,
                },
                AgentFacts {
                    kind: AgentKind::Codex,
                    backend: Backend::Chat,
                    status: AgentStatus::NeedsFeedback,
                    archived: true,
                    alive: false,
                },
            ],
        };
        build(&SourceTexts {
            app_version: Some("0.31.2"),
            protocol: 75,
            os: "windows",
            os_version: Some("10 (19045)"),
            arch: "x86_64",
            daemon: Some(daemon),
            daemon_log: Some(&log),
            panic_log: Some(&log),
            settings: Some(SETTINGS_TEXT),
            update_status: Some(UPDATE_STATUS),
            update_log: Some(UPDATE_LOG),
        })
    }

    #[test]
    fn diagnostics_report_drops_every_private_string() {
        let report = sample();
        for private in &private() {
            assert!(
                !report.text.contains(private),
                "{private:?} leaked into the report:\n{}",
                report.text
            );
        }
        let lower = report.text.to_lowercase();
        for fragment in ["users", "@", "://", "bearer", "ghp_", "sk-ant", "\\"] {
            assert!(
                !lower.contains(fragment),
                "{fragment:?} leaked into the report:\n{}",
                report.text
            );
        }
    }

    #[test]
    fn diagnostics_report_keeps_the_allowed_facts() {
        let text = sample().text;
        for fact in [
            "app_version: 0.31.2",
            "protocol: 75",
            "os: windows",
            "os_version: 10 (19045)",
            "target: x86_64-windows",
            "daemon_version: 0.31.2",
            "daemon_protocol: 75",
            "projects: 2",
            "worktrees: 3",
            "agents: 2",
            "agents.claude.terminal: 1",
            "agents.codex.chat: 1",
            "agents.archived: 1",
            "status.running: 1",
            "status.needs_feedback: 1",
            "theme: dark",
            "ui.font_size: 14",
            "daemon.prewarm: false",
            "remote.bind: tailscale",
            "sessions.default_kind: codex",
            "level.warn: 2",
            "level.fatal: 2",
            "target.berth_daemon::registry.info: 1",
            "event.warn.worktree_sync_failed: 2",
            "event.info.agent_re_homed_by_hook_cwd: 1",
            "event.error.auto_route_failed: 1",
            "event.fatal.another_berth_daemon_is_already_running: 1",
            "event.error.other: 1",
            "event.fatal.other: 1",
            "error.os_error_5: 1",
            "error.0x80070005: 1",
            "count: 2",
            "panic.1: kind=result_unwrap_err module=berth_daemon::registry",
            "panic.2: kind=other module=berth_daemon::acp",
            "state: failed",
            "step: app",
            "error.E0425: 1",
            "daemon_log: available",
            "update_log: available",
        ] {
            assert!(text.contains(fact), "{fact:?} missing from:\n{text}");
        }
        for dropped in [
            "terminal.font_family",
            "sessions.mrPrompt",
            "app.sourceRepo",
            "remote.enabled",
            "workbench.tabs",
            "sessions.worktreeBase",
        ] {
            assert!(
                !text.contains(dropped),
                "{dropped:?} should be dropped:\n{text}"
            );
        }
    }

    #[test]
    fn diagnostics_missing_sources_are_marked_and_do_not_block() {
        let report = build(&SourceTexts {
            os: "linux",
            arch: "aarch64",
            ..SourceTexts::default()
        });
        let unavailable: Vec<Source> = report
            .sources
            .iter()
            .filter(|entry| !entry.available)
            .map(|entry| entry.source)
            .collect();
        assert_eq!(
            unavailable,
            [
                Source::Daemon,
                Source::DaemonLog,
                Source::PanicLog,
                Source::Settings,
                Source::UpdateLog
            ]
        );
        assert!(report.text.contains("target: aarch64-linux"));
        assert!(report.text.contains("daemon_log: unavailable"));
    }

    #[test]
    fn diagnostics_file_name_has_no_colons() {
        assert_eq!(
            file_name(1_704_067_200),
            "berth-diagnostics-2024-01-01T00-00-00Z.txt"
        );
    }
}
