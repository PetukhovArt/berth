mod access;
mod apps;
mod blueprint;
mod channel;
mod client;
mod definitions;
mod factory_review;
mod hub_sign_in;
mod machines;
mod machines_add;
mod mcp;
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
    about = "Berth is a self-hosted platform for teams and solo developers to coordinate AI coding agents from multiple providers across repositories and machines."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Directory to add as a project — shorthand for `berth add <dir>`.
    /// (A directory whose name collides with a subcommand needs the long
    /// form or a `./` prefix.)
    dir: Option<String>,
}

#[derive(clap::Args)]
struct TargetArgs {
    #[arg(
        long,
        value_name = "ID",
        help = "Type into this session (default: the session this runs in)"
    )]
    agent: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        help = "Start a new session in this worktree instead"
    )]
    worktree: Option<String>,
    #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "Harness of the new session")]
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

#[derive(Subcommand)]
enum Command {
    /// Add a directory as a project, named after the repo's root directory
    /// (`berth add .` for the current one; bare `berth <dir>` works too).
    Add {
        /// Path to a git repository (default: the current directory).
        #[arg(default_value = ".")]
        path: String,
    },
    /// Run the daemon process (normally auto-spawned by the desktop app or a
    /// command that needs it).
    Daemon {
        /// Stay attached to the terminal instead of logging to file.
        #[arg(long)]
        foreground: bool,
    },
    /// Ask a running daemon to shut down cleanly.
    Kill,
    #[command(
        about = "Start the daemon when none runs and print its socket path (the desktop app runs this over ssh)"
    )]
    Socket,
    /// Title this session (run from inside a berth agent session; agents
    /// use it to auto-title on the first prompt).
    Rename {
        /// The new title; multiple words need no quotes.
        #[arg(required = true, num_args = 1..)]
        title: Vec<String>,
        /// Replace an existing title instead of only filling in a missing one.
        #[arg(long)]
        force: bool,
    },
    /// Move this session into a worktree of its project (run from inside a
    /// berth agent session; agents run it when you ask them to work in a
    /// worktree). Creates the checkout when the branch has none, re-homes
    /// the session at once, and restarts it resumed inside the worktree as
    /// soon as the current turn ends.
    Worktree {
        /// Branch name; several words are joined with hyphens, none at all
        /// gets a random `<adj>-<noun>-<verb>` one.
        name: Vec<String>,
        #[arg(
            long,
            value_name = "REF",
            help = "Start point for a new branch (default: worktree_base in config.json, else develop, main or master)"
        )]
        base: Option<String>,
    },
    /// Move this session into another project (run from inside a berth
    /// agent session; agents run it when you ask them to go to another
    /// repo). Adds the repo as a project when berth does not have it yet,
    /// re-homes the session at once, and restarts it resumed there as soon
    /// as the current turn ends.
    Enter {
        /// The repo's directory, or one of its worktrees.
        dir: String,
    },
    #[command(
        about = "End this session once the current turn ends: its process stops and it moves to Ended in the Sessions tree, where opening it resumes the conversation, and later to the Archive per the session_archive_after setting (run from inside a berth agent session; agents run it when you ask them to end or close the session)"
    )]
    EndSession,
    /// Start a new agent session beside this one — same worktree, same
    /// harness unless --kind names another — opening on the given task as
    /// its first prompt (run from inside a berth agent session; agents run
    /// it when you ask for a new berth session). The new row shows up in
    /// the sessions list on its own; this session carries on untouched.
    Spawn {
        /// The task the new session starts on; multiple words need no quotes.
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// Harness for the new session: claude, codex, grok or antigravity (default:
        /// the same as this session's).
        #[arg(long, value_name = "KIND", value_parser = parse_agent_kind)]
        kind: Option<berth_core::AgentKind>,
        #[arg(
            long,
            value_name = "BRANCH",
            help = "Start the session in this branch's worktree of the project instead, creating the branch and worktree when there is none"
        )]
        worktree: Option<String>,
        #[arg(
            long,
            value_name = "REF",
            requires = "worktree",
            help = "Start point for a new --worktree branch (default: worktree_base in config.json, else develop, main or master)"
        )]
        base: Option<String>,
    },
    #[command(
        about = "Start a new session in a project, in its root worktree or in a branch's worktree, opening on the prompt; prints its row as JSON"
    )]
    Start {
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
    },
    #[command(
        about = "Type a prompt into a session, or start a new session on it, after --in (once), repeating with --every"
    )]
    Schedule {
        #[arg(required = true, num_args = 1.., help = "The prompt; multiple words need no quotes")]
        prompt: Vec<String>,
        #[arg(long = "in", value_name = "SPAN", value_parser = triggers::parse_span, help = "Delay before the first run: 30m, 2h, 1d")]
        delay: std::time::Duration,
        #[arg(long, value_name = "SPAN", value_parser = triggers::parse_span, help = "Repeat every span, at least 60s")]
        every: Option<std::time::Duration>,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        target: TargetArgs,
    },
    #[command(
        args_conflicts_with_subcommands = true,
        about = "Create a webhook that types a prompt into a session, or starts a new one; prints its secret once, or check a declarative webhook YAML file. Needs \"webhooks\": true in the config"
    )]
    Webhook {
        #[command(subcommand)]
        command: Option<WebhookCommand>,
        #[arg(num_args = 1.., help = "The prompt; multiple words need no quotes")]
        prompt: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        target: TargetArgs,
    },
    #[command(about = "List scheduled prompts and webhooks as JSON, or delete one with --remove")]
    Triggers {
        #[arg(long, value_name = "ID")]
        remove: Option<String>,
    },
    #[command(
        about = "Check and compile a factory blueprint (the stages, roles and gates a harness publishes) into rules, and publish them"
    )]
    Blueprint {
        #[command(subcommand)]
        command: BlueprintCommand,
    },
    /// Print the configured factory pre-review executor and its public settings as JSON.
    FactoryReviewRoute {
        /// Exactly the project whose factory profile should be read.
        #[arg(long)]
        project: Option<String>,
        /// Read the immutable selection for this coordinator, without opening a new route.
        #[arg(long, conflicts_with = "project")]
        coordinator: Option<String>,
    },
    #[command(
        about = "Check, dry-run and publish rules written in YAML: a Trigger that picks Events and a Reaction of steps"
    )]
    Rules {
        #[command(subcommand)]
        command: RulesCommand,
    },
    #[command(
        about = "Read and write the issue tracker bound to a Workspace, with the tokens of your Connectors; prints JSON"
    )]
    Tracker {
        #[arg(
            long,
            global = true,
            value_name = "ID|NAME",
            help = "The Workspace (default: the calling Agent's, else the open one)"
        )]
        workspace: Option<String>,
        #[command(subcommand)]
        command: tracker::TrackerCommand,
    },
    #[command(
        about = "Check, publish, list and delete Agent Definitions written in YAML: the role an Agent plays, with its harness, model, effort and Setup Bundle"
    )]
    Definitions {
        #[command(subcommand)]
        command: DefinitionsCommand,
    },
    #[command(
        about = "Start, check, publish, list, delete and fork Apps: a folder with an app.yaml manifest and one self-contained index.html that runs in a panel and reaches Berth only through the App Bridge"
    )]
    Apps {
        #[command(subcommand)]
        command: AppsCommand,
    },
    #[command(
        about = "The Machines that run Agents for a hub: this daemon registers itself as one on each hub it reaches"
    )]
    Machines {
        #[command(subcommand)]
        command: MachinesCommand,
    },
    #[command(
        about = "Fetch the Hub Store of each hub into this machine's read-only copy of it, or clone it with git to change it"
    )]
    Store {
        #[command(subcommand)]
        command: StoreCommand,
    },
    #[command(
        about = "Read and post in channels: on the team hub set in the config, or on this machine when none is set; prints JSON"
    )]
    Channel {
        #[command(subcommand)]
        command: ChannelCommand,
    },
    #[command(
        about = "Post to the Channel of this session's worktree, or to --channel: a summary or a result, or a question or approval for the person; prints JSON"
    )]
    Post {
        #[arg(long, value_enum, default_value_t = PostKind::Summary)]
        kind: PostKind,
        #[arg(
            long,
            help = "Channel key; inside a session it defaults to the key of the session's branch"
        )]
        channel: Option<String>,
        #[arg(
            long,
            value_name = "TEXT",
            help = "An answer to pick from, for a question or an approval; repeat it for more. An approval with none offers Approve and Reject"
        )]
        option: Vec<String>,
        #[arg(required = true, num_args = 1.., help = "The text; multiple words need no quotes")]
        text: Vec<String>,
    },
    #[command(about = "Run the team hub, or pair and approve a device")]
    Hub {
        #[command(subcommand)]
        command: HubCommand,
    },
    #[command(
        about = "Propose a map of the hub's Organization, Workspaces and their Projects, and apply it"
    )]
    Org {
        #[command(subcommand)]
        command: OrgCommand,
    },
    #[command(
        about = "Show the Model Access of this directory's Workspace as JSON: the kinds allowed, the accounts you can use, who pays by default"
    )]
    Access {
        #[command(subcommand)]
        command: Option<AccessCommand>,
    },
    #[command(
        about = "List as JSON the models and reasoning efforts of each enabled harness, as its chat sessions last reported them"
    )]
    Models {
        #[arg(long, value_name = "KIND", value_parser = parse_agent_kind, help = "Only this harness: claude, codex, grok or antigravity")]
        kind: Option<berth_core::AgentKind>,
    },
    #[command(
        about = "List the subscription limit windows as JSON: how much of each is used and when it resets"
    )]
    Limits,
    #[command(about = "List sessions as JSON (live ones; --all adds ended and archived)")]
    Sessions {
        #[arg(long, help = "Include ended and archived sessions")]
        all: bool,
    },
    #[command(
        about = "List the sessions that need you as JSON: waiting on a permission or question, or finished a turn nobody has read"
    )]
    Attention,
    #[command(
        about = "Send a message to a running session; prints JSON. The session is an id, an id prefix or an exact name"
    )]
    Send {
        session: String,
        #[arg(required = true, num_args = 1.., help = "The message; multiple words need no quotes")]
        text: Vec<String>,
        #[arg(
            long,
            help = "Terminal sessions only: leave the message in the input box without pressing Enter"
        )]
        no_enter: bool,
    },
    #[command(
        about = "Bring back an ended or archived session, or an agent conversation Search knows, resuming its conversation, then type the prompt into it; prints its row as JSON. A running session is left as it is and only gets the prompt"
    )]
    Resume {
        #[arg(
            help = "Session id, id prefix or exact name, ended and archived ones included, or the agent CLI's conversation id"
        )]
        session: String,
        #[arg(num_args = 0.., help = "The next prompt; multiple words need no quotes")]
        prompt: Vec<String>,
        #[arg(
            long,
            value_name = "DIR",
            conflicts_with = "project",
            help = "Worktree or repo directory to resume an indexed conversation in"
        )]
        dir: Option<String>,
        #[arg(
            long,
            value_name = "PROJECT",
            conflicts_with = "dir",
            help = "Project name, repo directory or worktree directory to resume an indexed conversation in"
        )]
        project: Option<String>,
    },
    #[command(
        about = "List as JSON the modules a session's worktree changed and the other agents changing the same ones"
    )]
    Overlaps {
        #[arg(
            long,
            help = "Session id, id prefix or exact name (default: the session running this command)"
        )]
        session: Option<String>,
    },
    #[command(
        about = "Search indexed agent conversations across all harnesses or list recent ones; prints JSON"
    )]
    Search {
        #[arg(num_args = 0.., help = "Text to search for; omit to list recent conversations")]
        query: Vec<String>,
        #[arg(long, value_name = "KIND", value_parser = transcripts::parse_searchable_kind, help = "Filter by agent kind: claude, codex, grok, antigravity or acp")]
        kind: Option<berth_core::AgentKind>,
        #[arg(
            long,
            value_name = "DIR",
            help = "Filter to conversations under this directory"
        )]
        cwd: Option<String>,
        #[arg(long, value_name = "BRANCH", help = "Filter by git branch")]
        branch: Option<String>,
        #[arg(long, value_name = "ID", help = "Filter by session id or prefix")]
        session: Option<String>,
        #[arg(
            long,
            value_name = "SPAN",
            help = "Only conversations updated within this span, such as 24h or 7d"
        )]
        since: Option<String>,
        #[arg(
            long,
            value_name = "N",
            help = "Maximum conversations to return (default 20, max 200)"
        )]
        limit: Option<u32>,
    },
    #[command(
        about = "Read a bounded slice of messages from an indexed or live conversation transcript; prints JSON"
    )]
    Transcript {
        #[arg(help = "Conversation id, unique id prefix, or Berth session id/name")]
        session: String,
        #[arg(long, value_name = "KIND", value_parser = transcripts::parse_searchable_kind, help = "Disambiguate by agent kind: claude, codex, grok, antigravity or acp")]
        kind: Option<berth_core::AgentKind>,
        #[arg(
            long,
            value_name = "N",
            help = "Maximum messages to return (default 50, max 200)"
        )]
        limit: Option<u32>,
        #[arg(
            long,
            value_name = "KEY",
            conflicts_with = "before",
            help = "Center the slice around this message key"
        )]
        reach: Option<String>,
        #[arg(
            long,
            value_name = "KEY",
            conflicts_with = "reach",
            help = "Read messages strictly before this message key"
        )]
        before: Option<String>,
    },
    #[command(
        about = "Serve MCP over stdio: tools to list sessions, see which need you, message one, start or resume one and list overlaps"
    )]
    Mcp,
    /// Manage workspaces — named project groups.
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    #[command(
        about = "List the Workspace Worktrees, or change the one this session works in: make one of its read Projects writable, add a Project to read, or move the read ones to their base (run from inside a berth agent session)"
    )]
    WorkspaceWorktree {
        #[command(subcommand)]
        command: WorkspaceWorktreeCommand,
    },
    #[command(
        about = "Install the shared setup named by shared_setup in the config into every project and worktree"
    )]
    SharedSetup {
        #[command(subcommand)]
        command: SharedSetupCommand,
    },
    /// Install the latest published berth over this one.
    Upgrade {
        /// Upgrade even when running from a local cargo build.
        #[arg(long)]
        force: bool,
    },
    /// Installer hook: print the cutover note only when a live daemon is on
    /// a different build than this binary (see `make install` / install.sh).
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
    #[command(about = "List the channels you are in, with their unread counts")]
    List,
    #[command(
        about = "Create the channel for a Jira issue key, a merge request branch or a Worktree, or open it when it exists; with no key, inside a session, the key of the session's branch"
    )]
    Open {
        key: Option<String>,
        #[arg(
            long,
            help = "Make it a Shared Channel: everyone approved on the hub is in it, now and later. Needs admin.manage"
        )]
        shared: bool,
    },
    #[command(
        about = "Leave a channel: it goes from your list and your Agents leave it. A Shared Channel cannot be left"
    )]
    Leave { channel: String },
    #[command(
        about = "Delete a channel with its messages, for everyone: one you made, or any with a role that holds channels.delete"
    )]
    Delete { channel: String },
    #[command(about = "Print the events of a channel after a sequence number")]
    Read {
        channel: String,
        #[command(flatten)]
        scope: ChannelScopeArgs,
        #[arg(long, default_value_t = 0)]
        after: i64,
    },
    #[command(
        about = "Post a message in a channel; from inside a session it is posted as that Agent"
    )]
    Post {
        channel: String,
        #[command(flatten)]
        scope: ChannelScopeArgs,
        #[arg(required = true, num_args = 1.., help = "The message; multiple words need no quotes")]
        message: Vec<String>,
    },
    #[command(
        about = "Set the note of a channel's task: every member's Agent that starts a session on the task gets it. The latest note wins; no text clears it"
    )]
    Note {
        channel: String,
        #[arg(num_args = 0.., help = "The note; multiple words need no quotes")]
        text: Vec<String>,
    },
    #[command(
        about = "Answer your Agent's request in a channel: allow, deny or an option number; the free text of a question posted with berth post that has no options"
    )]
    Answer {
        channel: String,
        #[arg(help = "The seq of the request event, as `berth channel read` prints it")]
        request: i64,
        #[arg(required = true, num_args = 1.., help = "The answer; multiple words need no quotes")]
        answer: Vec<String>,
    },
    #[command(
        about = "Deliver a colleague's message to your Agent as an instruction; without --agent, to each of your Agents it mentions"
    )]
    Promote {
        channel: String,
        #[arg(help = "The message's sequence number, as `berth channel read` prints it")]
        seq: i64,
        #[arg(long, value_name = "AGENT_ID")]
        agent: Option<String>,
    },
    #[command(
        about = "Let a colleague instruct one of your Agents in a channel: their mentions of it arrive as instructions"
    )]
    Grant {
        channel: String,
        agent: String,
        #[arg(help = "The colleague's hub member id, or their name as it shows in the channel")]
        colleague: String,
    },
    #[command(about = "Take back a grant")]
    Revoke {
        channel: String,
        agent: String,
        colleague: String,
    },
    #[command(about = "List your grants, in one channel or in all")]
    Grants { channel: Option<String> },
}

#[derive(Subcommand)]
enum HubCommand {
    #[command(about = "Serve the hub; binds loopback unless --bind says otherwise")]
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
            help = "Serve HTTPS with this certificate chain"
        )]
        cert: Option<std::path::PathBuf>,
        #[arg(
            long,
            value_name = "PEM",
            requires = "cert",
            help = "The private key of --cert"
        )]
        key: Option<std::path::PathBuf>,
        #[arg(
            long,
            value_name = "TOML",
            help = "hub.toml: the public URL and the sign-in providers"
        )]
        config: Option<std::path::PathBuf>,
    },
    #[command(about = "Step one: admit this device; prints its token, which opens nothing yet")]
    Pair {
        url: String,
        name: String,
        #[arg(
            long,
            help = "Write the URL and the token to hub_url and hub_token in config.json and print only the id"
        )]
        save: bool,
    },
    #[command(
        about = "Step two: approve an admitted device with a role, or change the role of an approved one"
    )]
    Approve {
        url: String,
        #[arg(
            long,
            help = "The admin token of `berth hub serve`, or the device token of someone whose role holds admin.manage"
        )]
        admin_token: String,
        id: String,
        #[arg(
            long,
            default_value = "member",
            help = "admin, member, guest, or the id of a custom role"
        )]
        role: String,
    },
    #[command(about = "List the devices of the hub with their status and role, and the roles")]
    Devices {
        url: String,
        #[arg(long)]
        admin_token: String,
    },
    #[command(
        about = "Sign in to the hub through its sign-in provider in the browser; the daemon keeps the Hub Session"
    )]
    Login {
        #[arg(help = "The hub's address; hub_url from the config when left out")]
        url: Option<String>,
        #[arg(long, help = "The sign-in provider's id, when the hub has several")]
        provider: Option<String>,
        #[arg(
            long,
            help = "Add this identity to the member this daemon already is on the hub"
        )]
        link: bool,
    },
    #[command(
        about = "Sign out of the hub: the daemon ends its Hub Session and falls back to hub_token"
    )]
    Logout,
    #[command(hide = true, name = "_store-hook")]
    StoreHook,
    #[command(about = "Revoke a device: its token and its Agents stop working at once")]
    Revoke {
        url: String,
        #[arg(long)]
        admin_token: String,
        id: String,
    },
}

#[derive(Subcommand)]
enum OrgCommand {
    #[command(
        about = "Propose a map that changes nothing until it is applied: one Workspace per forge group of the Projects in no Workspace, or the changes in --file; prints the proposal as JSON"
    )]
    Propose {
        #[arg(
            long,
            help = "A JSON list of OrgChange, or a proposal printed by `berth org propose`"
        )]
        file: Option<std::path::PathBuf>,
    },
    #[command(
        about = "Apply a proposal; with --file, the edited changes are applied and kept instead. Needs workspaces.manage"
    )]
    Apply {
        id: String,
        #[arg(
            long,
            help = "The edited map: a JSON list of OrgChange, or a proposal with `changes`"
        )]
        file: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum AccessCommand {
    #[command(
        about = "Allow only these kinds of Model Access for org or workspace:<id>: personal, gateway, service_account. Needs models.manage"
    )]
    Set {
        scope: String,
        #[arg(required = true, num_args = 1.., help = "The kinds, separated by spaces or commas")]
        kinds: Vec<String>,
    },
    #[command(
        about = "Add, rotate or remove a Model Account on the hub; a secret is read from stdin. Needs models.manage"
    )]
    Account {
        #[command(subcommand)]
        command: AccountCommand,
    },
    #[command(
        about = "Show the token counts and cost the hub holds for team accounts, by account, rule, Workspace or member; your own rows without models.manage"
    )]
    Usage {
        #[arg(
            long,
            value_name = "GROUP",
            help = "Group by account, rule, workspace or member"
        )]
        by: Option<String>,
        #[arg(
            long,
            value_name = "AGE",
            help = "Only usage reported in this last span, such as 7d, 12h or 30m"
        )]
        since: Option<String>,
    },
}

#[derive(Subcommand)]
enum AccountCommand {
    #[command(about = "Add a gateway or a service account; reads its token or API key from stdin")]
    Add {
        name: String,
        #[arg(
            long,
            value_name = "URL",
            conflicts_with = "service_account",
            required_unless_present = "service_account",
            help = "A gateway: the Anthropic-compatible proxy its calls go through"
        )]
        gateway: Option<String>,
        #[arg(long, help = "A service account: a vendor API key")]
        service_account: bool,
        #[arg(long, value_delimiter = ',', help = "Only these models (default: any)")]
        models: Vec<String>,
        #[arg(
            long = "workspace",
            value_name = "ID",
            help = "Only in this Workspace; repeat for more (default: the whole Organization)"
        )]
        workspaces: Vec<String>,
        #[arg(
            long = "rate",
            value_name = "PREFIX=IN,OUT",
            help = "Price per million input and output tokens for models starting with PREFIX, such as claude-sonnet=3,15; repeat for more"
        )]
        rates: Vec<String>,
    },
    #[command(about = "Replace a Model Account's secret, read from stdin")]
    Rotate { name: String },
    #[command(about = "Remove a Model Account")]
    Rm { name: String },
}

#[derive(clap::Args)]
struct BlueprintFiles {
    #[arg(help = "The blueprint file, JSON or YAML, version 1")]
    file: std::path::PathBuf,
    #[arg(
        long = "override",
        value_name = "FILE",
        help = "A project's override: states, stages and gates replace the blueprint's of the same id, events those of the same `on`"
    )]
    overlay: Option<std::path::PathBuf>,
}

#[derive(clap::Args)]
struct BlueprintRunner {
    #[arg(long, help = "The Project the roles run in")]
    project: String,
    #[arg(
        long = "semaphore",
        value_name = "NAME",
        help = "A semaphore every stage with a worktree takes, such as `cargo`; repeat for more"
    )]
    semaphores: Vec<String>,
    #[arg(
        long,
        help = "Never approve a gate on the owner's behalf, even where its `skip` holds"
    )]
    no_skip: bool,
    #[arg(
        long,
        help = "The team reviews merge requests: the runner opens one at the first review gate, the owner hands it back for review or returns it, and a fixer's replies wait for the owner as drafts"
    )]
    team_review: bool,
    #[arg(
        long,
        value_name = "BRANCH",
        requires = "team_review",
        help = "The branch the factory's merge request targets, such as `develop` (`main` when left out)"
    )]
    to: Option<String>,
}

#[derive(Subcommand)]
enum BlueprintCommand {
    #[command(about = "Install one blueprint with project bindings and optional overrides")]
    Install {
        file: std::path::PathBuf,
        #[arg(long, help = "JSON project bindings, one per tracker")]
        bindings: std::path::PathBuf,
        #[arg(long, help = "Print compiled YAML without saving or publishing")]
        dry_run: bool,
    },
    #[command(
        about = "Check a blueprint and compile it; prints each problem with its file and line"
    )]
    Check {
        #[command(flatten)]
        files: BlueprintFiles,
    },
    #[command(about = "Print the rules a blueprint compiles to, as YAML documents")]
    Compile {
        #[command(flatten)]
        files: BlueprintFiles,
        #[command(flatten)]
        runner: BlueprintRunner,
    },
    #[command(
        about = "Compile a blueprint and publish its rules as your personal rules on this machine's hub, each a new version of the rule with its name"
    )]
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
enum RulesCommand {
    #[command(
        about = "Check a rule file against the rule format; prints each problem with its line and column"
    )]
    Check { file: std::path::PathBuf },
    #[command(
        about = "Dry run: start a rule with an Event and print, as JSON lines, each input and the commands it would give; nothing runs"
    )]
    Test {
        file: std::path::PathBuf,
        #[arg(
            long,
            value_name = "JSON|FILE",
            help = "The Event, inline JSON or a file: id, at_ms, kind, payload and source"
        )]
        event: String,
        #[arg(
            long,
            value_name = "OPTION",
            help = "The answer to every ask (default: its first option)"
        )]
        answer: Option<String>,
    },
    #[command(
        about = "Check a rule file, then publish it as your personal rule on this machine's hub: a new version of your rule with the same name, or a new rule"
    )]
    Apply { file: std::path::PathBuf },
    #[command(about = "List your published rules with their id, status and version")]
    List,
    #[command(about = "Delete one of your published rules with all its versions")]
    Rm { id: String },
    #[command(
        about = "Run the failed stage of a Work Item again: its last run failed (an offline Machine, a VPN down) and nothing moved it since"
    )]
    Retry {
        #[arg(help = "The Work Item's key, such as owner/repo#12")]
        key: String,
    },
    #[command(
        about = "Record a decision in a Work Item's log: the stages that run after it get it in their prompt"
    )]
    Decide {
        #[arg(help = "The Work Item's key, such as owner/repo#12")]
        key: String,
        text: String,
    },
    #[command(
        about = "Send a message to the live stage session of a Work Item and post it in the Work Item's Channel"
    )]
    Tell {
        #[arg(help = "The Work Item's key, such as owner/repo#12")]
        key: String,
        text: String,
    },
    #[command(
        about = "Propose an answer to a Work Item's open plan card: the owner sends it with one click in the Work Item's Channel"
    )]
    Propose {
        #[arg(help = "The Work Item's key, such as owner/repo#12")]
        key: String,
        #[arg(help = "The answer lines, such as approve, Q2: B, D3: <decision>")]
        answer: String,
    },
}

#[derive(Subcommand)]
enum WebhookCommand {
    #[command(
        about = "Check a declarative webhook YAML file against the Webhook format; prints each problem with its line and column"
    )]
    Check { file: std::path::PathBuf },
}

#[derive(Subcommand)]
enum DefinitionsCommand {
    #[command(
        about = "Check a Definition file against the Definition format; prints each problem with its line and column"
    )]
    Check { file: std::path::PathBuf },
    #[command(
        about = "Check a Definition file, then publish it: personal on the hub on this machine, workspace:<id> or org on the team hub"
    )]
    Apply { file: std::path::PathBuf },
    #[command(
        about = "List the Definitions in this machine's copy of each Hub Store, with their harness, model, effort and Setup Bundle"
    )]
    List,
    #[command(about = "Delete a Definition: its scope (personal, workspace:<id> or org) and name")]
    Rm { scope: String, name: String },
}

#[derive(Subcommand)]
enum AppsCommand {
    #[command(
        about = "Write a starter App into <dir>: app.yaml and an index.html with a small App Bridge client; the name is the folder's unless --name is given"
    )]
    New {
        dir: std::path::PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    #[command(
        about = "Check an App folder: the manifest against the App format, the App Bridge version, the permissions and the size of index.html"
    )]
    Check { dir: std::path::PathBuf },
    #[command(
        about = "Check an App folder, then publish it to the Hub Store of its scope: personal on the hub on this machine, workspace:<id> or org on the team hub; from an Agent it waits for its owner in the Inbox"
    )]
    Publish { dir: std::path::PathBuf },
    #[command(
        about = "List the Apps you can open from this machine's copy of each Hub Store, with their scope, title, permissions and version"
    )]
    List,
    #[command(about = "Delete an App: its scope (personal, workspace:<id> or org) and name")]
    Rm { scope: String, name: String },
    #[command(
        about = "Copy a default App into your own Apps on the hub on this machine, to change it; it stays based on the default it was copied from"
    )]
    Fork { name: String },
    #[command(
        about = "Merge the default App shipped with this berth into your fork of it; on a conflict nothing is saved and the folder with the marked files is printed"
    )]
    Rebase { name: String },
}

#[derive(Subcommand)]
enum MachinesCommand {
    #[command(
        about = "List the Machines of each hub this daemon reaches: name, owner, live or offline, and for your own and the team's Machines their team status, Agents running and labels"
    )]
    List {
        #[arg(long, help = "Print the list as JSON")]
        json: bool,
    },
    #[command(
        about = "Show what this machine offers as a Machine: its id and name, labels, isolation kinds, the agent CLIs found on the PATH, capacity, and whether each hub has it registered"
    )]
    Check,
    #[command(
        about = "Approve a Machine its owner offers as a team Machine, or take it back with --off (machines.manage, or the owner)"
    )]
    Team {
        name: String,
        #[arg(long, help = "Make it a Machine of its owner only again")]
        off: bool,
    },
    #[command(about = "Take a Machine off the hub; its pending work fails")]
    Rm { name: String },
    #[command(
        about = "Install berth on a host over ssh, start its daemon and pair it with your team hub; approves it when you hold admin.manage"
    )]
    Add {
        #[arg(help = "The ssh destination, such as user@build-box")]
        destination: String,
        #[arg(
            long,
            help = "The device name on the hub; the host part of the destination when left out"
        )]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum StoreCommand {
    #[command(
        about = "Fetch the Hub Store of this machine's hub and of the team hub now; a hub that does not answer keeps the copy fetched last"
    )]
    Sync,
    #[command(
        about = "Clone a Hub Store with git into <dir> (hub-store by default); git pull and git push there sign in through berth, so no token is written into the clone"
    )]
    Clone {
        dir: Option<std::path::PathBuf>,
        #[arg(
            long,
            value_enum,
            help = "personal for a copy of the hub on this machine to read, team for the team hub; the team hub when you are signed in to one"
        )]
        hub: Option<store::CloneHub>,
    },
    #[command(
        about = "The git credential helper that berth store clone sets: git runs it with get, store or erase, people do not"
    )]
    Credential { action: String },
}

#[derive(Subcommand)]
enum SharedSetupCommand {
    #[command(
        about = "Fetch the shared setup when it is a repository, then update every checkout from it"
    )]
    Sync,
}

#[derive(Subcommand)]
enum WorkspaceCommand {
    /// Create a workspace (does not open it).
    Add { name: String },
    /// Make a workspace the one berth opens into.
    Open { name: String },
    /// List workspaces; `*` marks the one new instances open into.
    List,
    /// Delete an empty workspace.
    Delete { name: String },
    /// Rename a workspace.
    Rename { name: String, new_name: String },
}

#[derive(Subcommand)]
enum WorkspaceWorktreeCommand {
    #[command(
        about = "Make a Project writable in this session: a read one gets a worktree on the session branch with its uncommitted changes, a new one is added with a worktree"
    )]
    Write {
        #[arg(help = "The Project's name or directory, in the session's Workspace")]
        project: String,
    },
    #[command(
        about = "Add a Project of the session's Workspace to read, as a link to the shared read-only checkout of its base branch"
    )]
    Read {
        #[arg(help = "The Project's name or directory, in the session's Workspace")]
        project: String,
    },
    #[command(
        about = "Fetch the base branch of each read Project and move its shared checkout there; one with uncommitted changes stays where it is"
    )]
    Refresh,
    #[command(
        about = "Print the Workspace Worktrees on this machine with their Projects, modes and checkouts, and the shared read checkouts, as JSON"
    )]
    List,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    berth_core::env::check_isolation_vars().map_err(anyhow::Error::msg)?;
    if let Some(note) = berth_daemon::pacer_migration::run()? {
        eprintln!("berth: {note}");
    }
    match cli.command {
        Some(Command::Daemon { foreground }) => {
            let runtime = std::path::absolute(berth_core::paths::runtime_dir())?;
            std::env::set_var(berth_core::env::RUNTIME_DIR, runtime);
            init_daemon_logging(foreground)?;
            log_fatal(
                berth_daemon::run_daemon(),
                &berth_core::paths::daemon_log_path(),
            )
        }
        Some(Command::Add { path }) => client::run_add_project(path),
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
            client::run_workspace(op)
        }
        Some(Command::WorkspaceWorktree { command }) => match command {
            WorkspaceWorktreeCommand::Write { project } => {
                workspace_worktree::run_set(project, true)
            }
            WorkspaceWorktreeCommand::Read { project } => {
                workspace_worktree::run_set(project, false)
            }
            WorkspaceWorktreeCommand::Refresh => workspace_worktree::run_refresh(),
            WorkspaceWorktreeCommand::List => workspace_worktree::run_list(),
        },
        Some(Command::SharedSetup {
            command: SharedSetupCommand::Sync,
        }) => shared_setup::run_sync(),
        Some(Command::Sessions { all }) => sessions::run_sessions(all),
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
        Some(Command::Transcript {
            session,
            kind,
            limit,
            reach,
            before,
        }) => transcripts::run_transcript(transcripts::TranscriptRequest {
            session,
            kind,
            limit,
            reach,
            before,
        }),
        Some(Command::Mcp) => mcp::run_mcp(),
        Some(Command::Kill) => client::run_kill(),
        Some(Command::Socket) => client::run_socket(),
        Some(Command::Rename { title, force }) => {
            let mode = if force {
                client::RenameMode::Force
            } else {
                client::RenameMode::Auto
            };
            client::run_rename(title.join(" "), mode)
        }
        Some(Command::Worktree { name, base }) => client::run_worktree(name.join(" "), base),
        Some(Command::Enter { dir }) => client::run_enter(dir),
        Some(Command::EndSession) => client::run_end_session(),
        Some(Command::Spawn {
            task,
            kind,
            worktree,
            base,
        }) => client::run_spawn(task.join(" "), kind, worktree, base),
        Some(Command::Start {
            project,
            prompt,
            worktree,
            base,
            kind,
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
        }) => {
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
        }) => triggers::run_schedule(prompt.join(" "), name, delay, every, target.into()),
        Some(Command::Webhook {
            command,
            prompt,
            name,
            target,
        }) => match command {
            Some(WebhookCommand::Check { file }) => webhooks::run_check(&file),
            None => {
                if prompt.is_empty() {
                    anyhow::bail!(
                        "pass a prompt to create a webhook, or run `berth webhook check <file>`"
                    );
                }
                triggers::run_webhook(prompt.join(" "), name, target.into())
            }
        },
        Some(Command::Triggers { remove }) => triggers::run_triggers(remove),
        Some(Command::Blueprint { command }) => match command {
            BlueprintCommand::Install {
                file,
                bindings,
                dry_run,
            } => blueprint::install(&file, &bindings, dry_run),
            BlueprintCommand::Check { files } => {
                blueprint::run_check(&blueprint_args(files, None).0)
            }
            BlueprintCommand::Compile { files, runner } => {
                let (files, options) = blueprint_args(files, Some(runner));
                blueprint::run_compile(&files, &options)
            }
            BlueprintCommand::Apply { files, runner } => {
                let (files, options) = blueprint_args(files, Some(runner));
                blueprint::run_apply(&files, &options)
            }
        },
        Some(Command::FactoryReviewRoute {
            project,
            coordinator,
        }) => factory_review::run(project.as_deref(), coordinator.as_deref()),
        Some(Command::Rules { command }) => match command {
            RulesCommand::Check { file } => rules::run_check(&file),
            RulesCommand::Test {
                file,
                event,
                answer,
            } => rules::run_test(&file, &event, answer),
            RulesCommand::Apply { file } => rules::run_apply(&file),
            RulesCommand::List => rules::run_list(),
            RulesCommand::Rm { id } => rules::run_rm(id),
            RulesCommand::Retry { key } => rules::run_retry(key),
            RulesCommand::Decide { key, text } => rules::run_decide(key, text),
            RulesCommand::Tell { key, text } => rules::run_tell(key, text),
            RulesCommand::Propose { key, answer } => rules::run_propose(key, answer),
        },
        Some(Command::Tracker { workspace, command }) => tracker::run(command, workspace),
        Some(Command::Definitions { command }) => match command {
            DefinitionsCommand::Check { file } => definitions::run_check(&file),
            DefinitionsCommand::Apply { file } => definitions::run_apply(&file),
            DefinitionsCommand::List => definitions::run_list(),
            DefinitionsCommand::Rm { scope, name } => definitions::run_rm(scope, name),
        },
        Some(Command::Apps { command }) => match command {
            AppsCommand::New { dir, name } => apps::run_new(&dir, name),
            AppsCommand::Check { dir } => apps::run_check(&dir),
            AppsCommand::Publish { dir } => apps::run_publish(&dir),
            AppsCommand::List => apps::run_list(),
            AppsCommand::Rm { scope, name } => apps::run_rm(scope, name),
            AppsCommand::Fork { name } => apps::run_fork(name),
            AppsCommand::Rebase { name } => apps::run_rebase(name),
        },
        Some(Command::Machines { command }) => match command {
            MachinesCommand::List { json } => machines::run_list(json),
            MachinesCommand::Check => machines::run_check(),
            MachinesCommand::Team { name, off } => machines::run_team(name, off),
            MachinesCommand::Rm { name } => machines::run_rm(name),
            MachinesCommand::Add { destination, name } => machines_add::run_add(destination, name),
        },
        Some(Command::Store { command }) => match command {
            StoreCommand::Sync => store::run_sync(),
            StoreCommand::Clone { dir, hub } => store::run_clone(dir, hub),
            StoreCommand::Credential { action } => store::run_credential(&action),
        },
        Some(Command::Post {
            kind,
            channel,
            option,
            text,
        }) => channel::run_entry(channel, kind.into(), text.join(" "), option),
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
            OrgCommand::Apply { id, file } => org::run_apply(id, file.as_deref()),
        },
        Some(Command::Access { command }) => match command {
            None => access::run_show(),
            Some(AccessCommand::Set { scope, kinds }) => access::run_set(&scope, &kinds),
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
                } => access::run_account_add(access::NewAccount {
                    name,
                    gateway,
                    models,
                    workspaces,
                    rates,
                }),
                AccountCommand::Rotate { name } => access::run_account_rotate(&name),
                AccountCommand::Rm { name } => access::run_account_rm(&name),
            },
        },
        Some(Command::Upgrade { force }) => upgrade::run_upgrade(force),
        Some(Command::StaleDaemonNote) => {
            if berth_daemon::lifecycle::daemon_is_stale() {
                println!("note: the running daemon was built from older code.");
                println!("{}", upgrade::KILL_HINT);
            }
            Ok(())
        }
        None => match cli.dir {
            Some(dir) => client::run_add_project(dir),
            None => {
                Cli::command().print_help()?;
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
