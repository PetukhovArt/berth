use anyhow::Result;
use berth_core::tracker::{
    LinkKind, Mirror, TaskLink, TrackerBinding, TrackerCall, TrackerProject,
};
use berth_core::ClientRequest;
use clap::{Subcommand, ValueEnum};

use crate::channel::own_agent;
use crate::client::ONE_SHOT_REQ_ID;
use crate::store::hub_reply;

#[derive(Clone, Copy, ValueEnum)]
pub enum LinkArg {
    Parent,
    BlockedBy,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TaskLinkArg {
    Branch,
    Title,
    Closes,
}

#[derive(Subcommand)]
pub enum TrackerCommand {
    #[command(about = "Search the issues of the bound tracker project, or of --project")]
    Search {
        query: String,
        #[arg(long, value_name = "OWNER/REPO")]
        project: Option<String>,
    },
    #[command(about = "One issue with its comments, by key: #12 or owner/repo#12")]
    Get { key: String },
    #[command(about = "Make an issue; with --parent it is linked as that issue's child")]
    Create {
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long, value_name = "OWNER/REPO")]
        project: Option<String>,
        #[arg(long, value_name = "KEY")]
        parent: Option<String>,
        #[arg(long = "label", value_name = "LABEL")]
        labels: Vec<String>,
    },
    #[command(about = "Comment on an issue (needs mirror comments in the binding)")]
    Comment { key: String, body: String },
    #[command(about = "Add or remove labels (needs mirror labels in the binding)")]
    Label {
        key: String,
        #[arg(long = "add", value_name = "LABEL")]
        add: Vec<String>,
        #[arg(long = "remove", value_name = "LABEL")]
        remove: Vec<String>,
    },
    #[command(
        about = "Link two issues with the tracker's own link: parent (to is the child) or blocked-by"
    )]
    Link {
        key: String,
        to: String,
        #[arg(long, value_enum)]
        kind: LinkArg,
    },
    #[command(
        about = "Bind the Workspace (or one Project in it) to its tracker, forges, task link rule, mirror rights and allowlist"
    )]
    Bind {
        #[arg(
            long,
            value_name = "PROJECT",
            help = "Bind one Project inside the Workspace instead of the Workspace default"
        )]
        project: Option<String>,
        #[arg(
            long,
            value_name = "github:OWNER/REPO|gitlab:HOST/GROUP/PROJECT|jira:HOST/KEY"
        )]
        tracker: String,
        #[arg(
            long = "forge",
            value_name = "github:OWNER/REPO|gitlab:HOST/GROUP/PROJECT"
        )]
        forges: Vec<String>,
        #[arg(long, value_enum, default_value = "branch")]
        link: TaskLinkArg,
        #[arg(long = "mirror", value_name = "labels|comments")]
        mirror: Vec<String>,
        #[arg(long = "allow", value_name = "LOGIN")]
        allow: Vec<String>,
        #[arg(
            long,
            value_name = "LABEL",
            help = "The label that hands an issue over (default: factory-inbox)"
        )]
        label: Option<String>,
    },
    #[command(about = "Remove the Workspace's default tracker binding (or one Project's binding)")]
    Unbind {
        #[arg(
            long,
            value_name = "PROJECT",
            help = "Remove one Project's binding inside the Workspace instead of the Workspace default"
        )]
        project: Option<String>,
    },
    #[command(about = "Show the Workspace's tracker binding (and any per-Project bindings)")]
    Binding {
        #[arg(
            long,
            value_name = "PROJECT",
            help = "Show one Project's binding inside the Workspace"
        )]
        project: Option<String>,
    },
}

fn binding(
    tracker: &str,
    forges: &[String],
    link: TaskLinkArg,
    mirror: &[String],
    allow: Vec<String>,
    label: Option<String>,
) -> Result<TrackerBinding> {
    let mut rights = Mirror::default();
    for right in mirror.iter().flat_map(|m| m.split(',')).map(str::trim) {
        match right {
            "labels" => rights.labels = true,
            "comments" => rights.comments = true,
            "" => {}
            other => anyhow::bail!("`{other}` is not a mirror right; they are labels and comments"),
        }
    }
    Ok(TrackerBinding {
        tracker: TrackerProject::parse(tracker).map_err(anyhow::Error::msg)?,
        forges: forges
            .iter()
            .map(|f| TrackerProject::parse(f).map_err(anyhow::Error::msg))
            .collect::<Result<_>>()?,
        link: match link {
            TaskLinkArg::Branch => TaskLink::KeyInBranch,
            TaskLinkArg::Title => TaskLink::KeyInTitle,
            TaskLinkArg::Closes => TaskLink::ClosingReference,
        },
        mirror: rights,
        allow,
        label,
    })
}

pub fn call_of(command: TrackerCommand) -> Result<TrackerCall> {
    Ok(match command {
        TrackerCommand::Search { query, project } => TrackerCall::Search { query, project },
        TrackerCommand::Get { key } => TrackerCall::Get { key },
        TrackerCommand::Create {
            title,
            body,
            project,
            parent,
            labels,
        } => TrackerCall::Create {
            title,
            body,
            project,
            parent,
            labels,
        },
        TrackerCommand::Comment { key, body } => TrackerCall::Comment { key, body },
        TrackerCommand::Label { key, add, remove } => TrackerCall::Label { key, add, remove },
        TrackerCommand::Link { key, to, kind } => TrackerCall::Link {
            key,
            to,
            kind: match kind {
                LinkArg::Parent => LinkKind::Parent,
                LinkArg::BlockedBy => LinkKind::BlockedBy,
            },
        },
        TrackerCommand::Bind {
            project,
            tracker,
            forges,
            link,
            mirror,
            allow,
            label,
        } => TrackerCall::Bind {
            binding: binding(&tracker, &forges, link, &mirror, allow, label)?,
            project,
        },
        TrackerCommand::Unbind { project } => TrackerCall::Unbind { project },
        TrackerCommand::Binding { project } => TrackerCall::Binding { project },
    })
}

pub fn send(call: &TrackerCall, workspace: Option<String>) -> Result<serde_json::Value> {
    hub_reply(ClientRequest::Tracker {
        req_id: ONE_SHOT_REQ_ID,
        call_json: serde_json::to_string(call)?,
        agent: own_agent(),
        workspace,
    })
}

pub fn run(command: TrackerCommand, workspace: Option<String>) -> Result<()> {
    let reply = send(&call_of(command)?, workspace)?;
    println!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}
