mod access;
mod apps;
mod blueprint;
mod channel;
mod client;
mod control;
mod definitions;
mod diagnostics;
mod factory_review;
mod help;
mod hub_sign_in;
mod machines;
mod machines_add;
mod mcp;
mod monitor;
mod org;
mod resume;
mod routing;
mod rules;
mod sessions;
mod shared_setup;
mod start;
mod store;
mod tracker;
mod transcripts;
mod triggers;
mod upgrade;
mod webhooks;
mod workspace_worktree;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use start::parse_agent_kind;
use std::path::Path;

#[derive(Parser)]
#[command(
    name = "berth",
    version,
    about = "coordinate coding agents across repos and machines",
    disable_help_subcommand = true
)]
struct Cli {
    #[arg(long, global = true, help = "output JSON")]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
    #[arg(help = "git repo directory (shorthand for berth add <dir>)")]
    dir: Option<String>,
}

#[derive(clap::Args)]
struct TargetArgs {
    #[arg(long, value_name = "ID", help = "target session (default: current)")]
    agent: Option<String>,
    #[arg(long, value_name = "ID", help = "start a new session in this worktree")]
    worktree: Option<String>,
    #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "claude|codex|grok|antigravity")]
    kind: Option<berth_core::AgentKind>,
}

impl From<TargetArgs> for triggers::TriggerTargetArgs {
    fn from(t: TargetArgs) -> Self {
        Self {
            agent: t.agent,
            worktree: t.worktree,
            kind: t.kind,
        }
    }
}

#[derive(clap::Args)]
struct StartArgs {
    #[arg(help = "Project name, its repo directory or one of its worktree directories")]
    project: String,
    #[arg(required = true, num_args = 1.., help = "The task the session starts on; multiple words need no quotes")]
    prompt: Vec<String>,
    #[arg(
        long,
        value_name = "BRANCH",
        help = "Start in this branch's worktree, creating the branch and worktree when there is none"
    )]
    worktree: Option<String>,
    #[arg(
        long,
        value_name = "REF",
        requires = "worktree",
        help = "Start point for a new --worktree branch (default: worktree_base in config.json, else develop, main or master)"
    )]
    base: Option<String>,
    #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "Harness: claude, codex, grok or antigravity (default: the calling session's, else claude)")]
    kind: Option<berth_core::AgentKind>,
    #[arg(
        long,
        conflicts_with_all = ["terminal", "definition", "on", "label", "isolation", "sandbox"],
        help = "Start a local chat with this profile ID or unique name from 'berth profiles'"
    )]
    profile: Option<String>,
    #[arg(long, help = "Model the agent starts with (default: the agent's own)")]
    model: Option<String>,
    #[arg(
        long,
        help = "Reasoning effort the agent starts with (default: the agent's own)"
    )]
    effort: Option<String>,
    #[arg(long, conflicts_with = "terminal", help = "Start a chat session")]
    chat: bool,
    #[arg(
        long,
        conflicts_with = "chat",
        help = "Start a terminal session instead of a chat one"
    )]
    terminal: bool,
    #[arg(
        long,
        help = "Session title (default: agent-N, which the agent retitles on its first prompt)"
    )]
    name: Option<String>,
    #[arg(
        long,
        value_name = "SCOPE/NAME",
        conflicts_with_all = ["kind", "model", "effort", "chat", "terminal"],
        help = "Start from an Agent Definition, such as personal/reviewer or org/fixer: its harness, model, effort, framing text and Setup Bundle"
    )]
    definition: Option<String>,
    #[arg(
        long,
        value_name = "ACCOUNT",
        conflicts_with = "definition",
        help = "Who pays for the session: a Model Account's name or personal (default: the Workspace's default)"
    )]
    access: Option<String>,
    #[arg(
        long,
        value_name = "MACHINE",
        conflicts_with_all = ["label", "definition", "chat", "name", "access"],
        help = "Start the session on this Machine of your hub instead of here: the hub sends it the work, and it checks the Project out when it has no copy; prints the placed work as JSON"
    )]
    on: Option<String>,
    #[arg(
        long,
        value_name = "LABEL",
        conflicts_with_all = ["on", "definition", "chat", "name", "access"],
        help = "Start the session on one of your or the team's Machines that carries this label, such as gpu; repeat for more labels"
    )]
    label: Vec<String>,
    #[arg(
        long,
        value_name = "ISOLATION",
        value_parser = ["host", "container", "sandbox"],
        help = "With --on or --label: run the Agent on the Machine itself (host, the default) or in a container there; sandbox alone starts it in a cloud sandbox the team hub creates"
    )]
    isolation: Option<String>,
    #[arg(
        long,
        value_name = "PROVIDER",
        requires = "isolation",
        help = "With --isolation sandbox: the id of the hub's [[sandbox]] provider to use instead of its first one"
    )]
    sandbox: Option<String>,
    #[arg(
        long,
        value_name = "PROJECT",
        conflicts_with_all = ["base", "on", "label"],
        help = "Another Project of the same Workspace the session writes to: it gets a worktree on the --worktree branch in the session's folder; repeat for more"
    )]
    write: Vec<String>,
    #[arg(
        long,
        value_name = "PROJECT",
        conflicts_with_all = ["base", "on", "label"],
        help = "A Project of the same Workspace the session reads: the shared read-only checkout of its base branch, linked into the session's folder; repeat for more"
    )]
    read: Vec<String>,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "show grouped command help or help for one command")]
    Help {
        #[arg(long, help = "list all commands across every topic")]
        all: bool,
        topic: Vec<String>,
    },
    #[command(about = "add a git repo as a project (or berth <dir>)")]
    Add {
        #[arg(default_value = ".", help = "path to git repo")]
        path: String,
    },
    #[command(args_conflicts_with_subcommands = true, about = "run the daemon")]
    Daemon {
        #[command(subcommand)]
        command: Option<DaemonCommand>,
        #[arg(long, help = "log to terminal instead of file")]
        foreground: bool,
    },
    #[command(hide = true)]
    Kill,
    #[command(about = "ensure daemon runs and print socket path")]
    Socket,
    #[command(about = "title current session")]
    Rename {
        #[arg(long, help = "Rename another session by id, prefix or exact name")]
        session: Option<String>,
        #[arg(required = true, num_args = 1.., help = "new title")]
        title: Vec<String>,
        #[arg(long, help = "overwrite existing title")]
        force: bool,
    },
    #[command(about = "move current session to a worktree (stops turn)")]
    Worktree {
        name: Vec<String>,
        #[arg(long, value_name = "REF", help = "branch start point")]
        base: Option<String>,
    },
    #[command(about = "move current session to another repo (stops turn)")]
    Enter { dir: String },
    #[command(
        alias = "end-session",
        about = "end current session after turn, or end <session>"
    )]
    End {
        #[arg(help = "session id, prefix, or name (default: current)")]
        session: Option<String>,

        #[arg(
            long,
            requires = "session",
            help = "Stop immediately, even during generation"
        )]
        now: bool,
        #[arg(long, requires = "session")]
        dry_run: bool,
    },
    #[command(flatten)]
    Control(control::Command),
    #[command(about = "start a sibling agent session in this worktree")]
    Spawn {
        #[arg(required = true, num_args = 1.., help = "initial task prompt")]
        task: Vec<String>,
        #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "claude|codex|grok|antigravity")]
        kind: Option<berth_core::AgentKind>,
        #[arg(
            long,
            help = "Start a chat with this profile ID or unique name from 'berth profiles'"
        )]
        profile: Option<String>,
        #[arg(
            long,
            value_name = "BRANCH",
            help = "run in branch worktree (create if missing)"
        )]
        worktree: Option<String>,
        #[arg(
            long,
            value_name = "REF",
            requires = "worktree",
            help = "branch start point"
        )]
        base: Option<String>,
    },
    #[command(about = "start a session in a project (JSON)")]
    Start(Box<StartArgs>),
    #[command(about = "schedule a prompt once or on an interval")]
    Schedule {
        #[arg(required = true, num_args = 1.., help = "prompt text")]
        prompt: Vec<String>,
        #[arg(long = "in", value_name = "SPAN", value_parser = triggers::parse_span, help = "delay (e.g. 30m, 2h, 1d)")]
        delay: std::time::Duration,
        #[arg(long, value_name = "SPAN", value_parser = triggers::parse_span, help = "repeat interval (min 60s)")]
        every: Option<std::time::Duration>,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        target: TargetArgs,
    },
    #[command(
        args_conflicts_with_subcommands = true,
        about = "create webhook prompt (needs webhooks: true)"
    )]
    Webhook {
        #[command(subcommand)]
        command: Option<WebhookCommand>,
        #[arg(num_args = 1.., help = "prompt text")]
        prompt: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        target: TargetArgs,
    },
    #[command(about = "list schedules/webhooks (JSON) or remove one")]
    Triggers {
        #[arg(long, value_name = "ID")]
        remove: Option<String>,
    },
    #[command(about = "validate, compile, or apply factory blueprints")]
    Blueprint {
        #[command(subcommand)]
        command: BlueprintCommand,
    },
    #[command(about = "control factory work items and review routing")]
    Factory {
        #[command(subcommand)]
        command: FactoryCommand,
    },
    #[command(hide = true)]
    FactoryReviewRoute {
        #[arg(long, help = "project name")]
        project: Option<String>,
        #[arg(long, conflicts_with = "project", help = "coordinator session id")]
        coordinator: Option<String>,
    },
    #[command(about = "manage YAML automation rules")]
    Rules {
        #[command(subcommand)]
        command: RulesCommand,
    },
    #[command(about = "read/write workspace issue tracker (JSON)")]
    Tracker {
        #[arg(
            long,
            global = true,
            value_name = "ID|NAME",
            help = "workspace id or name"
        )]
        workspace: Option<String>,
        #[command(subcommand)]
        command: tracker::TrackerCommand,
    },
    #[command(about = "manage YAML agent definitions")]
    Definitions {
        #[command(subcommand)]
        command: DefinitionsCommand,
    },
    #[command(about = "manage dock Apps")]
    Apps {
        #[command(subcommand)]
        command: AppsCommand,
    },
    #[command(about = "manage hub machines")]
    Machines {
        #[command(subcommand)]
        command: MachinesCommand,
    },
    #[command(about = "sync or clone Hub Store")]
    Store {
        #[command(subcommand)]
        command: StoreCommand,
    },
    #[command(about = "manage task channels (JSON)")]
    Channel {
        #[command(subcommand)]
        command: ChannelCommand,
    },
    #[command(about = "post summary, result, question, or approval (JSON)")]
    Post {
        #[arg(long, value_enum, default_value_t = PostKind::Summary)]
        kind: PostKind,
        #[arg(long, help = "channel key (default: current branch key)")]
        channel: Option<String>,
        #[arg(long, value_name = "TEXT", help = "choice option (repeatable)")]
        option: Vec<String>,
        #[arg(required = true, num_args = 1.., help = "message text")]
        text: Vec<String>,
    },
    #[command(about = "run team hub or manage devices")]
    Hub {
        #[command(subcommand)]
        command: HubCommand,
    },
    #[command(about = "propose or apply hub org map")]
    Org {
        #[command(subcommand)]
        command: OrgCommand,
    },
    #[command(about = "show workspace model access (JSON)")]
    Access {
        #[command(subcommand)]
        command: Option<AccessCommand>,
    },
    #[command(about = "list available models and efforts (JSON)")]
    Models {
        #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "claude|codex|grok|antigravity")]
        kind: Option<berth_core::AgentKind>,
    },
    #[command(about = "show subscription limit windows (JSON)")]
    Limits,
    #[command(about = "List sessions as JSON (live ones; --all adds ended and archived)")]
    Sessions(sessions::Filters),
    #[command(about = "List enabled chat profiles by id, name and harness as JSON")]
    Profiles {
        #[arg(
            long,
            help = "Check local profile settings without launching agents or signing in"
        )]
        check: bool,
    },
    #[command(
        about = "Continue an idle chat in a new session on another profile, keeping the original"
    )]
    SwitchProfile {
        #[arg(help = "Session id, unique id prefix or exact name")]
        session: String,
        #[arg(help = "Profile id or unique name from 'berth profiles'")]
        profile: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
    },
    #[command(about = "list sessions waiting on you (JSON)")]
    Attention,
    #[command(about = "send message to running session (JSON)")]
    Send {
        session: String,
        #[arg(required = true, num_args = 1.., help = "message text")]
        text: Vec<String>,
        #[arg(long, help = "type without pressing enter (terminal only)")]
        no_enter: bool,
    },
    #[command(about = "resume stopped session or conversation (JSON)")]
    Resume {
        #[arg(help = "session id, prefix, name, or CLI conversation id")]
        session: String,
        #[arg(num_args = 0.., help = "next prompt")]
        prompt: Vec<String>,
        #[arg(
            long,
            value_name = "DIR",
            conflicts_with = "project",
            help = "directory for indexed conversation"
        )]
        dir: Option<String>,
        #[arg(
            long,
            value_name = "PROJECT",
            conflicts_with = "dir",
            help = "project for indexed conversation"
        )]
        project: Option<String>,
    },
    #[command(about = "list overlapping module edits (JSON)")]
    Overlaps {
        #[arg(long, help = "target session (default: current)")]
        session: Option<String>,
    },
    #[command(about = "search indexed conversations (JSON)")]
    Search {
        #[arg(num_args = 0.., help = "query text (omit for recent)")]
        query: Vec<String>,
        #[arg(long, value_name = "KIND", value_parser = transcripts::parse_searchable_kind, help = "claude|codex|grok|antigravity|acp")]
        kind: Option<berth_core::AgentKind>,
        #[arg(long, value_name = "DIR", help = "filter under directory")]
        cwd: Option<String>,
        #[arg(long, value_name = "BRANCH", help = "filter by git branch")]
        branch: Option<String>,
        #[arg(long, value_name = "ID", help = "filter by session id or prefix")]
        session: Option<String>,
        #[arg(long, value_name = "SPAN", help = "age window (e.g. 24h, 7d)")]
        since: Option<String>,
        #[arg(long, value_name = "N", help = "max results (default: 20, max 200)")]
        limit: Option<u32>,
    },
    #[command(
        about = "Wait for all or any named sessions to finish, fail or need input. Prints JSON"
    )]
    Wait {
        #[arg(required = true, value_name = "SESSION", num_args = 1..)]
        sessions: Vec<String>,
        #[arg(
            long,
            conflicts_with = "any",
            help = "Wait for every session (default)"
        )]
        all: bool,
        #[arg(long, help = "Return on the first result")]
        any: bool,
        #[arg(long, value_parser = triggers::parse_span, value_name = "SPAN", help = "Maximum wait, for example 30s or 1h (default 15m)")]
        timeout: Option<std::time::Duration>,
    },
    #[command(about = "Stream session statuses, chat answers and tool updates as JSON Lines")]
    Watch {
        #[arg(value_name = "SESSION", required_unless_present = "all", num_args = 1..)]
        sessions: Vec<String>,
        #[arg(
            long,
            conflicts_with = "sessions",
            help = "Follow every open session, including new ones"
        )]
        all: bool,
        #[arg(long, value_parser = triggers::parse_span, value_name = "SPAN", help = "Stop after this span, for example 15m")]
        timeout: Option<std::time::Duration>,
        #[arg(long, help = "Show only status changes as a table")]
        table: bool,
    },
    #[command(
        about = "Read a bounded slice of messages from an indexed or live conversation transcript; prints JSON"
    )]
    Transcript {
        #[arg(help = "conversation id, prefix, or session id/name")]
        session: String,
        #[arg(long, conflicts_with_all = ["limit", "reach", "before"], help = "Only the last nonempty assistant answer")]
        last: bool,
        #[arg(long, value_name = "KIND", value_parser = transcripts::parse_searchable_kind, help = "Disambiguate by agent kind: claude, codex, grok, antigravity or acp")]
        kind: Option<berth_core::AgentKind>,
        #[arg(long, value_name = "N", help = "max messages (default: 50, max 200)")]
        limit: Option<u32>,
        #[arg(
            long,
            value_name = "KEY",
            conflicts_with = "before",
            help = "center around message key"
        )]
        reach: Option<String>,
        #[arg(
            long,
            value_name = "KEY",
            conflicts_with = "reach",
            help = "read messages before key"
        )]
        before: Option<String>,
    },
    #[command(about = "serve MCP tools over stdio")]
    Mcp,
    #[command(about = "manage workspaces")]
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    #[command(about = "manage multi-project workspace worktrees")]
    WorkspaceWorktree {
        #[command(subcommand)]
        command: WorkspaceWorktreeCommand,
    },
    #[command(about = "sync shared_setup into all checkouts")]
    SharedSetup {
        #[command(subcommand)]
        command: SharedSetupCommand,
    },
    #[command(flatten)]
    Diagnostics(diagnostics::Command),
    #[command(about = "Print shell completions for berth without changing your shell profile")]
    Completions { shell: clap_complete::Shell },
    #[command(about = "Show Hub model usage for team accounts (same as access usage)")]
    Usage {
        #[arg(long, help = "Limit Hub reports to a time span such as 7d, 12h or 30m")]
        since: Option<String>,
    },
    #[command(about = "install latest release over this binary")]
    Upgrade {
        #[arg(long, help = "overwrite a local cargo build")]
        force: bool,
    },
    #[command(hide = true, name = "_stale-daemon-note")]
    StaleDaemonNote,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum PostKind {
    Summary,
    Result,
    Question,
    Approval,
}

impl From<PostKind> for berth_core::EntryKind {
    fn from(kind: PostKind) -> Self {
        match kind {
            PostKind::Summary => Self::Summary,
            PostKind::Result => Self::Result,
            PostKind::Question => Self::Question,
            PostKind::Approval => Self::Approval,
        }
    }
}

#[derive(clap::Args)]
struct ChannelScopeArgs {
    #[arg(
        long,
        requires = "expect_hub",
        help = "Expected absolute daemon data directory"
    )]
    expect_store: Option<std::path::PathBuf>,
    #[arg(
        long,
        requires = "expect_store",
        help = "Expected embedded Hub or exact configured team Hub URL"
    )]
    expect_hub: Option<String>,
}

impl ChannelScopeArgs {
    fn scope(self) -> Result<Option<berth_core::ChannelScope>> {
        match (self.expect_store, self.expect_hub) {
            (None, None) => Ok(None),
            (Some(store), Some(hub)) if store.is_absolute() && !hub.is_empty() => {
                Ok(Some(berth_core::ChannelScope { store, hub }))
            }
            _ => anyhow::bail!("expected an absolute store directory and a Hub"),
        }
    }
}

#[derive(Subcommand)]
enum ChannelCommand {
    #[command(about = "list channels and unread counts")]
    List,
    #[command(about = "create or join a channel")]
    Open {
        key: Option<String>,
        #[arg(long, help = "create shared channel (admin.manage)")]
        shared: bool,
    },
    #[command(about = "leave a channel")]
    Leave { channel: String },
    #[command(about = "delete a channel and its history")]
    Delete { channel: String },
    #[command(about = "read events after seq")]
    Read {
        channel: String,
        #[command(flatten)]
        scope: ChannelScopeArgs,
        #[arg(long, default_value_t = 0)]
        after: i64,
    },
    #[command(hide = true, about = "post a message to a channel")]
    Post {
        channel: String,
        #[command(flatten)]
        scope: ChannelScopeArgs,
        #[arg(required = true, num_args = 1.., help = "message text")]
        message: Vec<String>,
    },
    #[command(about = "set or clear channel task note")]
    Note {
        channel: String,
        #[arg(num_args = 0.., help = "note text (empty clears)")]
        text: Vec<String>,
    },
    #[command(about = "answer agent request (allow|deny|N|text)")]
    Answer {
        channel: String,
        #[arg(help = "request event seq")]
        request: i64,
        #[arg(required = true, num_args = 1.., help = "answer")]
        answer: Vec<String>,
    },
    #[command(about = "forward colleague message as instruction")]
    Promote {
        channel: String,
        #[arg(help = "message seq")]
        seq: i64,
        #[arg(long, value_name = "AGENT_ID")]
        agent: Option<String>,
    },
    #[command(about = "allow colleague to instruct your agent")]
    Grant {
        channel: String,
        agent: String,
        #[arg(help = "member id or display name")]
        colleague: String,
    },
    #[command(about = "revoke colleague instruct grant")]
    Revoke {
        channel: String,
        agent: String,
        colleague: String,
    },
    #[command(about = "list instruct grants")]
    Grants { channel: Option<String> },
}

#[derive(Subcommand)]
enum HubCommand {
    #[command(about = "run the team hub server")]
    Serve {
        #[arg(long, default_value = "127.0.0.1:7843")]
        bind: std::net::SocketAddr,
        #[arg(long, value_name = "FILE")]
        db: Option<std::path::PathBuf>,
        #[arg(long)]
        admin_token: Option<String>,
        #[arg(
            long,
            value_name = "PEM",
            requires = "key",
            help = "TLS certificate chain"
        )]
        cert: Option<std::path::PathBuf>,
        #[arg(long, value_name = "PEM", requires = "cert", help = "TLS private key")]
        key: Option<std::path::PathBuf>,
        #[arg(long, value_name = "TOML", help = "hub.toml config file")]
        config: Option<std::path::PathBuf>,
    },
    #[command(about = "register device with hub (prints token)")]
    Pair {
        url: String,
        name: String,
        #[arg(long, help = "write hub_url and hub_token to config.json")]
        save: bool,
    },
    #[command(about = "approve device or update its role")]
    Approve {
        url: String,
        #[arg(long, help = "serve admin token or admin device token")]
        admin_token: String,
        id: String,
        #[arg(long, default_value = "member", help = "admin|member|guest or role id")]
        role: String,
    },
    #[command(about = "list hub devices and roles")]
    Devices {
        url: String,
        #[arg(long)]
        admin_token: String,
    },
    #[command(about = "sign in via browser provider")]
    Login {
        #[arg(help = "hub url (default: config hub_url)")]
        url: Option<String>,
        #[arg(long, help = "provider id")]
        provider: Option<String>,
        #[arg(long, help = "link identity to current member")]
        link: bool,
    },
    #[command(about = "sign out and end hub session")]
    Logout,
    #[command(hide = true, name = "_store-hook")]
    StoreHook,
    #[command(about = "revoke device access immediately")]
    Revoke {
        url: String,
        #[arg(long)]
        admin_token: String,
        id: String,
    },
}

#[derive(Subcommand)]
enum OrgCommand {
    #[command(about = "propose workspace/project map (JSON)")]
    Propose {
        #[arg(long, help = "JSON OrgChange list or proposal file")]
        file: Option<std::path::PathBuf>,
    },
    #[command(about = "apply org proposal (workspaces.manage)")]
    Apply {
        id: String,
        #[arg(long, help = "edited OrgChange JSON file")]
        file: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum AccessCommand {
    #[command(about = "set allowed model access kinds")]
    Set {
        scope: String,
        #[arg(required = true, num_args = 1.., help = "personal|gateway|service_account")]
        kinds: Vec<String>,
    },
    #[command(about = "manage team model accounts")]
    Account {
        #[command(subcommand)]
        command: AccountCommand,
    },
    #[command(about = "show team account token usage and cost")]
    Usage {
        #[arg(long, value_name = "GROUP", help = "account|rule|workspace|member")]
        by: Option<String>,
        #[arg(long, value_name = "AGE", help = "age window (e.g. 7d, 12h, 30m)")]
        since: Option<String>,
    },
}

#[derive(Subcommand)]
enum AccountCommand {
    #[command(about = "add gateway or service account (secret on stdin)")]
    Add {
        name: String,
        #[arg(
            long,
            value_name = "URL",
            conflicts_with = "service_account",
            required_unless_present = "service_account",
            help = "Anthropic-compatible gateway url"
        )]
        gateway: Option<String>,
        #[arg(long, help = "vendor API key account")]
        service_account: bool,
        #[arg(long, value_delimiter = ',', help = "allowed models")]
        models: Vec<String>,
        #[arg(
            long = "workspace",
            value_name = "ID",
            help = "restrict to workspace id"
        )]
        workspaces: Vec<String>,
        #[arg(long = "rate", value_name = "PREFIX=IN,OUT", help = "cost per MTok")]
        rates: Vec<String>,
    },
    #[command(about = "rotate account secret (stdin)")]
    Rotate { name: String },
    #[command(about = "remove model account")]
    Rm { name: String },
}

#[derive(clap::Args)]
struct BlueprintFiles {
    #[arg(help = "blueprint JSON or YAML file")]
    file: std::path::PathBuf,
    #[arg(long = "override", value_name = "FILE", help = "project override file")]
    overlay: Option<std::path::PathBuf>,
}

#[derive(clap::Args)]
struct BlueprintRunner {
    #[arg(long, help = "project name")]
    project: String,
    #[arg(
        long = "semaphore",
        value_name = "NAME",
        help = "required semaphore name"
    )]
    semaphores: Vec<String>,
    #[arg(long, help = "disable automatic gate skips")]
    no_skip: bool,
    #[arg(long, help = "enable team MR review gates")]
    team_review: bool,
    #[arg(
        long,
        value_name = "BRANCH",
        requires = "team_review",
        help = "MR target branch"
    )]
    to: Option<String>,
}

#[derive(Subcommand)]
enum BlueprintCommand {
    #[command(about = "install blueprint with project bindings")]
    Install {
        file: std::path::PathBuf,
        #[arg(long, help = "JSON bindings file")]
        bindings: std::path::PathBuf,
        #[arg(long, help = "print compiled YAML without publishing")]
        dry_run: bool,
    },
    #[command(about = "validate blueprint file")]
    Check {
        #[command(flatten)]
        files: BlueprintFiles,
    },
    #[command(about = "print compiled rule YAML")]
    Compile {
        #[command(flatten)]
        files: BlueprintFiles,
        #[command(flatten)]
        runner: BlueprintRunner,
    },
    #[command(about = "compile and publish blueprint rules")]
    Apply {
        #[command(flatten)]
        files: BlueprintFiles,
        #[command(flatten)]
        runner: BlueprintRunner,
    },
}

fn blueprint_args(
    files: BlueprintFiles,
    runner: Option<BlueprintRunner>,
) -> (blueprint::Files, blueprint::Options) {
    let runner = runner.unwrap_or(BlueprintRunner {
        project: String::new(),
        semaphores: Vec::new(),
        no_skip: false,
        team_review: false,
        to: None,
    });
    (
        blueprint::Files {
            blueprint: files.file,
            overlay: files.overlay,
        },
        blueprint::Options {
            project: runner.project,
            semaphores: runner.semaphores,
            no_skip: runner.no_skip,
            team_review: runner.team_review,
            to: runner.to,
        },
    )
}

#[derive(Subcommand)]
enum DaemonCommand {
    #[command(about = "stop the daemon and all sessions")]
    Stop,
}

#[derive(Subcommand)]
enum FactoryCommand {
    #[command(about = "retry failed stage of a work item")]
    Retry {
        #[arg(help = "work item key (e.g. owner/repo#12)")]
        key: String,
    },
    #[command(about = "record decision on a work item")]
    Decide {
        #[arg(help = "work item key")]
        key: String,
        text: String,
    },
    #[command(about = "message live stage session of work item")]
    Tell {
        #[arg(help = "work item key")]
        key: String,
        text: String,
    },
    #[command(about = "propose answer to open plan card")]
    Propose {
        #[arg(help = "work item key")]
        key: String,
        #[arg(help = "answer lines")]
        answer: String,
    },
    #[command(about = "show factory pre-review executor (JSON)")]
    ReviewRoute {
        #[arg(long, help = "project name")]
        project: Option<String>,
        #[arg(long, conflicts_with = "project", help = "coordinator session id")]
        coordinator: Option<String>,
    },
}

#[derive(Subcommand)]
enum RulesCommand {
    #[command(about = "validate rule YAML file")]
    Check { file: std::path::PathBuf },
    #[command(about = "dry-run rule against an event (JSONL)")]
    Test {
        file: std::path::PathBuf,
        #[arg(long, value_name = "JSON|FILE", help = "event JSON or file path")]
        event: String,
        #[arg(long, value_name = "OPTION", help = "default answer for asks")]
        answer: Option<String>,
    },
    #[command(about = "validate and publish rule")]
    Apply { file: std::path::PathBuf },
    #[command(about = "list published rules")]
    List,
    #[command(about = "delete a rule and its versions")]
    Rm { id: String },
    #[command(hide = true)]
    Retry {
        #[arg(help = "work item key (e.g. owner/repo#12)")]
        key: String,
    },
    #[command(hide = true)]
    Decide {
        #[arg(help = "work item key")]
        key: String,
        text: String,
    },
    #[command(hide = true)]
    Tell {
        #[arg(help = "work item key")]
        key: String,
        text: String,
    },
    #[command(hide = true)]
    Propose {
        #[arg(help = "work item key")]
        key: String,
        #[arg(help = "answer lines")]
        answer: String,
    },
}

#[derive(Subcommand)]
enum WebhookCommand {
    #[command(about = "validate webhook YAML file")]
    Check { file: std::path::PathBuf },
}

#[derive(Subcommand)]
enum DefinitionsCommand {
    #[command(about = "validate definition YAML file")]
    Check { file: std::path::PathBuf },
    #[command(about = "validate and publish definition")]
    Apply { file: std::path::PathBuf },
    #[command(about = "list definitions from Hub Store copy")]
    List,
    #[command(about = "delete definition by scope and name")]
    Rm { scope: String, name: String },
}

#[derive(Subcommand)]
enum AppsCommand {
    #[command(about = "scaffold a starter App folder")]
    New {
        dir: std::path::PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    #[command(about = "validate App folder and manifest")]
    Check { dir: std::path::PathBuf },
    #[command(about = "validate and publish App to Hub Store")]
    Publish { dir: std::path::PathBuf },
    #[command(about = "list Apps from Hub Store copy")]
    List,
    #[command(about = "delete App by scope and name")]
    Rm { scope: String, name: String },
    #[command(about = "fork default App into personal scope")]
    Fork { name: String },
    #[command(about = "rebase forked App onto bundled default")]
    Rebase { name: String },
}

#[derive(Subcommand)]
enum MachinesCommand {
    #[command(about = "list machines on each hub")]
    List,
    #[command(about = "show what this machine offers")]
    Check,
    #[command(about = "approve or revoke team machine")]
    Team {
        name: String,
        #[arg(long, help = "make machine owner-only")]
        off: bool,
    },
    #[command(about = "remove machine from hub")]
    Rm { name: String },
    #[command(about = "install berth over ssh and pair machine")]
    Add {
        #[arg(help = "ssh destination (e.g. user@host)")]
        destination: String,
        #[arg(long, help = "device name on hub")]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum StoreCommand {
    #[command(about = "fetch Hub Store copies now")]
    Sync,
    #[command(about = "clone Hub Store with git")]
    Clone {
        dir: Option<std::path::PathBuf>,
        #[arg(long, value_enum, help = "personal|team")]
        hub: Option<store::CloneHub>,
    },
    #[command(about = "git credential helper (used by git)")]
    Credential { action: String },
}

#[derive(Subcommand)]
enum SharedSetupCommand {
    #[command(about = "fetch and apply shared_setup")]
    Sync,
}

#[derive(Subcommand)]
enum WorkspaceCommand {
    #[command(about = "create workspace")]
    Add { name: String },
    #[command(about = "set default workspace")]
    Open { name: String },
    #[command(about = "list workspaces (* marks default)")]
    List,
    #[command(about = "delete empty workspace")]
    Delete { name: String },
    #[command(about = "rename workspace")]
    Rename { name: String, new_name: String },
}

#[derive(Subcommand)]
enum WorkspaceWorktreeCommand {
    #[command(about = "make project writable in session")]
    Write {
        #[arg(help = "project name or dir")]
        project: String,
    },
    #[command(about = "add read-only project to session")]
    Read {
        #[arg(help = "project name or dir")]
        project: String,
    },
    #[command(about = "update shared read checkouts")]
    Refresh,
    #[command(about = "list workspace worktrees (JSON)")]
    List,
}

fn main() -> Result<()> {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if raw_args.len() <= 2
        && matches!(
            raw_args.get(1).and_then(|arg| arg.to_str()),
            None | Some("-h" | "--help")
        )
    {
        print!("{}", help::render_root(&Cli::command()));
        return Ok(());
    }
    let wants_json = raw_args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| *arg == "--json");
    let cli = match Cli::try_parse_from(&raw_args) {
        Ok(cli) => cli,
        Err(err)
            if matches!(
                err.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            err.print()?;
            return Ok(());
        }
        Err(err) if wants_json => {
            println!(
                "{}",
                serde_json::json!({ "ok": false, "error": err.to_string().trim() })
            );
            std::process::exit(1);
        }
        Err(err) => err.exit(),
    };
    let json = cli.json;
    if let Err(err) = dispatch(cli) {
        if json {
            println!(
                "{}",
                serde_json::json!({ "ok": false, "error": format!("{err:#}") })
            );
            std::process::exit(1);
        }
        return Err(err);
    }
    Ok(())
}

fn dispatch(cli: Cli) -> Result<()> {
    let json = cli.json;
    berth_core::env::check_isolation_vars().map_err(anyhow::Error::msg)?;
    if !matches!(
        &cli.command,
        Some(
            Command::Help { .. }
                | Command::Diagnostics(_)
                | Command::Profiles { check: true }
                | Command::Completions { .. }
        )
    ) {
        if let Some(note) = berth_daemon::pacer_migration::run()? {
            eprintln!("berth: {note}");
        }
    }
    match cli.command {
        Some(Command::Help { all, topic }) => {
            help::print_help_for(&mut Cli::command(), all, &topic)
        }
        Some(Command::Daemon {
            command: Some(DaemonCommand::Stop),
            ..
        }) => client::run_kill(json),
        Some(Command::Daemon {
            command: None,
            foreground,
        }) => {
            let runtime = std::path::absolute(berth_core::paths::runtime_dir())?;
            std::env::set_var(berth_core::env::RUNTIME_DIR, runtime);
            init_daemon_logging(foreground)?;
            log_fatal(
                berth_daemon::run_daemon(),
                &berth_core::paths::daemon_log_path(),
            )
        }
        Some(Command::Add { path }) => client::run_add_project(path, json),
        Some(Command::Workspace { command }) => {
            use client::WorkspaceOp;
            let op = match command {
                WorkspaceCommand::Add { name } => WorkspaceOp::Add { name },
                WorkspaceCommand::Open { name } => WorkspaceOp::Open { name },
                WorkspaceCommand::List => WorkspaceOp::List,
                WorkspaceCommand::Delete { name } => WorkspaceOp::Delete { name },
                WorkspaceCommand::Rename { name, new_name } => {
                    WorkspaceOp::Rename { name, new_name }
                }
            };
            client::run_workspace(op, json)
        }
        Some(Command::WorkspaceWorktree { command }) => match command {
            WorkspaceWorktreeCommand::Write { project } => {
                workspace_worktree::run_set(project, true, json)
            }
            WorkspaceWorktreeCommand::Read { project } => {
                workspace_worktree::run_set(project, false, json)
            }
            WorkspaceWorktreeCommand::Refresh => workspace_worktree::run_refresh(json),
            WorkspaceWorktreeCommand::List => workspace_worktree::run_list(),
        },
        Some(Command::SharedSetup {
            command: SharedSetupCommand::Sync,
        }) => shared_setup::run_sync(json),
        Some(Command::Sessions(filters)) => sessions::run_sessions(filters),
        Some(Command::Control(command)) => control::run(command),
        Some(Command::Profiles { check: false }) => routing::run_profiles(),
        Some(Command::Profiles { check: true }) => diagnostics::check_profiles(),
        Some(Command::SwitchProfile {
            session,
            profile,
            model,
            effort,
        }) => routing::run_switch_profile(session, profile, model, effort),
        Some(Command::Attention) => sessions::run_attention(),
        Some(Command::Models { kind }) => routing::run_models(kind),
        Some(Command::Limits) => routing::run_limits(),
        Some(Command::Send {
            session,
            text,
            no_enter,
        }) => sessions::run_send(session, text.join(" "), !no_enter),
        Some(Command::Resume {
            session,
            prompt,
            dir,
            project,
        }) => resume::run_resume(session, Some(prompt.join(" ")), dir, project),
        Some(Command::Overlaps { session }) => sessions::run_overlaps(session),
        Some(Command::Search {
            query,
            kind,
            cwd,
            branch,
            session,
            since,
            limit,
        }) => {
            let joined = query.join(" ");
            let query = (!joined.trim().is_empty()).then_some(joined);
            transcripts::run_search(transcripts::SearchRequest {
                query,
                kind,
                cwd,
                branch,
                session,
                since,
                limit,
            })
        }
        Some(Command::Wait {
            sessions,
            any,
            timeout,
            ..
        }) => monitor::run_wait(&sessions, any, timeout),
        Some(Command::Watch {
            sessions,
            all,
            timeout,
            table,
        }) => monitor::run_watch(&sessions, all, timeout, table),
        Some(Command::Transcript {
            session,
            last,
            kind,
            limit,
            reach,
            before,
        }) => transcripts::run_transcript(transcripts::TranscriptRequest {
            session,
            last,
            kind,
            limit,
            reach,
            before,
        }),
        Some(Command::Mcp) => mcp::run_mcp(),
        Some(Command::Kill) => client::run_kill(json),
        Some(Command::Socket) => client::run_socket(json),
        Some(Command::Rename {
            session: Some(session),
            title,
            ..
        }) => control::run_action(session, control::Action::Rename(title.join(" ")), false),
        Some(Command::Rename {
            session: None,
            title,
            force,
        }) => {
            let mode = if force {
                client::RenameMode::Force
            } else {
                client::RenameMode::Auto
            };
            client::run_rename(title.join(" "), mode, json)
        }
        Some(Command::Worktree { name, base }) => client::run_worktree(name.join(" "), base, json),
        Some(Command::Enter { dir }) => client::run_enter(dir, json),
        Some(Command::End {
            session,
            now: false,
            dry_run: false,
        }) => client::run_end(session, json),
        Some(Command::End {
            session: Some(session),
            now,
            dry_run,
        }) => control::run_action(session, control::Action::End { now }, dry_run),
        Some(Command::End { session: None, .. }) => {
            anyhow::bail!("end requires a session with --now or --dry-run")
        }
        Some(Command::Spawn {
            task,
            kind,
            profile,
            worktree,
            base,
        }) => client::run_spawn(task.join(" "), kind, profile, worktree, base, json),
        Some(Command::Start(args)) => {
            let StartArgs {
                project,
                prompt,
                worktree,
                base,
                kind,
                profile,
                model,
                effort,
                chat,
                terminal,
                name,
                definition,
                access,
                on,
                label,
                isolation,
                sandbox,
                write,
                read,
            } = *args;
            let backend = if chat {
                Some(berth_core::Backend::Chat)
            } else if terminal {
                Some(berth_core::Backend::Terminal)
            } else {
                None
            };
            let req = start::StartRequest {
                creation_source: if crate::channel::own_agent().is_some() {
                    berth_core::SessionCreationSource::Agent
                } else {
                    berth_core::SessionCreationSource::Manual
                },
                project,
                prompt: prompt.join(" "),
                worktree,
                base,
                kind,
                profile,
                model,
                effort,
                backend,
                name,
                definition,
                access,
                write,
                read,
            };
            if on.is_some()
                || !label.is_empty()
                || isolation.as_deref().is_some_and(|i| i != "host")
            {
                machines::run_place(req, on, label, isolation, sandbox)
            } else {
                start::run_start(req)
            }
        }
        Some(Command::Schedule {
            prompt,
            delay,
            every,
            name,
            target,
        }) => triggers::run_schedule(prompt.join(" "), name, delay, every, target.into(), json),
        Some(Command::Webhook {
            command,
            prompt,
            name,
            target,
        }) => match command {
            Some(WebhookCommand::Check { file }) => webhooks::run_check(&file, json),
            None => {
                if prompt.is_empty() {
                    anyhow::bail!(
                        "pass a prompt to create a webhook, or run `berth webhook check <file>`"
                    );
                }
                triggers::run_webhook(prompt.join(" "), name, target.into(), json)
            }
        },
        Some(Command::Triggers { remove }) => triggers::run_triggers(remove, json),
        Some(Command::Blueprint { command }) => match command {
            BlueprintCommand::Install {
                file,
                bindings,
                dry_run,
            } => blueprint::install(&file, &bindings, dry_run, json),
            BlueprintCommand::Check { files } => {
                blueprint::run_check(&blueprint_args(files, None).0, json)
            }
            BlueprintCommand::Compile { files, runner } => {
                let (files, options) = blueprint_args(files, Some(runner));
                blueprint::run_compile(&files, &options, json)
            }
            BlueprintCommand::Apply { files, runner } => {
                let (files, options) = blueprint_args(files, Some(runner));
                blueprint::run_apply(&files, &options, json)
            }
        },
        Some(Command::Factory { command }) => match command {
            FactoryCommand::Retry { key } => rules::run_retry(key, json),
            FactoryCommand::Decide { key, text } => rules::run_decide(key, text, json),
            FactoryCommand::Tell { key, text } => rules::run_tell(key, text, json),
            FactoryCommand::Propose { key, answer } => rules::run_propose(key, answer, json),
            FactoryCommand::ReviewRoute {
                project,
                coordinator,
            } => factory_review::run(project.as_deref(), coordinator.as_deref()),
        },
        Some(Command::FactoryReviewRoute {
            project,
            coordinator,
        }) => factory_review::run(project.as_deref(), coordinator.as_deref()),
        Some(Command::Rules { command }) => match command {
            RulesCommand::Check { file } => rules::run_check(&file, json),
            RulesCommand::Test {
                file,
                event,
                answer,
            } => rules::run_test(&file, &event, answer),
            RulesCommand::Apply { file } => rules::run_apply(&file, json),
            RulesCommand::List => rules::run_list(json),
            RulesCommand::Rm { id } => rules::run_rm(id, json),
            RulesCommand::Retry { key } => rules::run_retry(key, json),
            RulesCommand::Decide { key, text } => rules::run_decide(key, text, json),
            RulesCommand::Tell { key, text } => rules::run_tell(key, text, json),
            RulesCommand::Propose { key, answer } => rules::run_propose(key, answer, json),
        },
        Some(Command::Tracker { workspace, command }) => tracker::run(command, workspace),
        Some(Command::Definitions { command }) => match command {
            DefinitionsCommand::Check { file } => definitions::run_check(&file, json),
            DefinitionsCommand::Apply { file } => definitions::run_apply(&file, json),
            DefinitionsCommand::List => definitions::run_list(json),
            DefinitionsCommand::Rm { scope, name } => definitions::run_rm(scope, name, json),
        },
        Some(Command::Apps { command }) => match command {
            AppsCommand::New { dir, name } => apps::run_new(&dir, name, json),
            AppsCommand::Check { dir } => apps::run_check(&dir, json),
            AppsCommand::Publish { dir } => apps::run_publish(&dir, json),
            AppsCommand::List => apps::run_list(json),
            AppsCommand::Rm { scope, name } => apps::run_rm(scope, name, json),
            AppsCommand::Fork { name } => apps::run_fork(name, json),
            AppsCommand::Rebase { name } => apps::run_rebase(name, json),
        },
        Some(Command::Machines { command }) => match command {
            MachinesCommand::List => machines::run_list(json),
            MachinesCommand::Check => machines::run_check(json),
            MachinesCommand::Team { name, off } => machines::run_team(name, off),
            MachinesCommand::Rm { name } => machines::run_rm(name),
            MachinesCommand::Add { destination, name } => machines_add::run_add(destination, name),
        },
        Some(Command::Store { command }) => match command {
            StoreCommand::Sync => store::run_sync(json),
            StoreCommand::Clone { dir, hub } => store::run_clone(dir, hub, json),
            StoreCommand::Credential { action } => store::run_credential(&action),
        },
        Some(Command::Post {
            kind,
            channel,
            option,
            text,
        }) => channel::run_entry(channel, kind.into(), text.join(" "), option, json),
        Some(Command::Channel { command }) => match command {
            ChannelCommand::List => channel::run_list(),
            ChannelCommand::Open { key, shared } => channel::run_open(key, shared),
            ChannelCommand::Leave { channel } => channel::run_leave(channel),
            ChannelCommand::Delete { channel } => channel::run_delete(channel),
            ChannelCommand::Read {
                channel,
                after,
                scope,
            } => channel::run_read(channel, after, scope.scope()?),
            ChannelCommand::Post {
                channel,
                message,
                scope,
            } => channel::run_post(channel, message.join(" "), scope.scope()?),
            ChannelCommand::Note { channel, text } => channel::run_note(channel, text.join(" ")),
            ChannelCommand::Answer {
                channel,
                request,
                answer,
            } => channel::run_answer(channel, request, answer.join(" ")),
            ChannelCommand::Promote {
                channel,
                seq,
                agent,
            } => channel::run_promote(channel, seq, agent),
            ChannelCommand::Grant {
                channel,
                agent,
                colleague,
            } => channel::run_grant(channel, agent, colleague, true),
            ChannelCommand::Revoke {
                channel,
                agent,
                colleague,
            } => channel::run_grant(channel, agent, colleague, false),
            ChannelCommand::Grants { channel } => channel::run_grants(channel),
        },
        Some(Command::Hub { command }) => match command {
            HubCommand::Serve {
                bind,
                db,
                admin_token,
                cert,
                key,
                config,
            } => {
                let tls = cert
                    .zip(key)
                    .map(|(cert, key)| berth_hub::TlsFiles { cert, key });
                channel::run_hub_serve(bind, db, admin_token, tls, config)
            }
            HubCommand::Pair { url, name, save } => channel::run_hub_pair(url, name, save),
            HubCommand::Approve {
                url,
                admin_token,
                id,
                role,
            } => channel::run_hub_approve(url, admin_token, id, role),
            HubCommand::Devices { url, admin_token } => channel::run_hub_devices(url, admin_token),
            HubCommand::Revoke {
                url,
                admin_token,
                id,
            } => channel::run_hub_revoke(url, admin_token, id),
            HubCommand::Login {
                url,
                provider,
                link,
            } => hub_sign_in::run_login(url, provider, link),
            HubCommand::Logout => hub_sign_in::run_logout(),
            HubCommand::StoreHook => std::process::exit(berth_hub::hub_store::hook::pre_receive()),
        },
        Some(Command::Org { command }) => match command {
            OrgCommand::Propose { file } => org::run_propose(file.as_deref()),
            OrgCommand::Apply { id, file } => org::run_apply(id, file.as_deref(), json),
        },
        Some(Command::Access { command }) => match command {
            None => access::run_show(),
            Some(AccessCommand::Set { scope, kinds }) => access::run_set(&scope, &kinds, json),
            Some(AccessCommand::Usage { by, since }) => {
                access::run_usage(by.as_deref(), since.as_deref())
            }
            Some(AccessCommand::Account { command }) => match command {
                AccountCommand::Add {
                    name,
                    gateway,
                    service_account: _,
                    models,
                    workspaces,
                    rates,
                } => access::run_account_add(
                    access::NewAccount {
                        name,
                        gateway,
                        models,
                        workspaces,
                        rates,
                    },
                    json,
                ),
                AccountCommand::Rotate { name } => access::run_account_rotate(&name, json),
                AccountCommand::Rm { name } => access::run_account_rm(&name, json),
            },
        },
        Some(Command::Diagnostics(command)) => diagnostics::run(command),
        Some(Command::Completions { shell }) => {
            clap_complete::generate(shell, &mut Cli::command(), "berth", &mut std::io::stdout());
            Ok(())
        }
        Some(Command::Usage { since }) => access::run_usage(None, since.as_deref()),
        Some(Command::Upgrade { force }) => upgrade::run_upgrade(force, json),
        Some(Command::StaleDaemonNote) => {
            if berth_daemon::lifecycle::daemon_is_stale() {
                println!("note: the running daemon was built from older code.");
                println!("{}", upgrade::KILL_HINT);
            }
            Ok(())
        }
        None => match cli.dir {
            Some(dir) => client::run_add_project(dir, json),
            None => {
                print!("{}", help::render_root(&Cli::command()));
                Ok(())
            }
        },
    }
}

/// Record a fatal top-level error in the log file before it goes to stderr —
/// the daemon's stderr is /dev/null.
fn log_fatal<T>(result: Result<T>, log_path: &Path) -> Result<T> {
    if let Err(err) = &result {
        berth_core::crashlog::append(log_path, &format!("FATAL {err:#}"));
    }
    result
}

fn log_filter() -> tracing_subscriber::EnvFilter {
    berth_core::env::var(berth_core::env::LOG)
        .and_then(|filter| tracing_subscriber::EnvFilter::try_new(filter).ok())
        .unwrap_or_else(|| tracing_subscriber::EnvFilter::new("info"))
}

/// Route tracing to `log_path` (created on demand, appended, no ANSI) — the
/// daemon has no stderr.
fn init_file_logging(log_path: &Path) -> Result<()> {
    std::fs::create_dir_all(berth_core::paths::log_dir())?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    tracing_subscriber::fmt()
        .with_env_filter(log_filter())
        .with_writer(file)
        .with_ansi(false)
        .init();
    Ok(())
}

fn init_daemon_logging(foreground: bool) -> Result<()> {
    // The daemon runs detached with stderr on /dev/null — without this hook a
    // panic (on any thread, tokio workers included) leaves no trace.
    let log_path = berth_core::paths::daemon_log_path();
    berth_core::crashlog::install_panic_hook(log_path.clone());
    if foreground {
        tracing_subscriber::fmt()
            .with_env_filter(log_filter())
            .init();
        return Ok(());
    }
    init_file_logging(&log_path)
}
