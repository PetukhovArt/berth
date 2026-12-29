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
    #[command(about = "search bound tracker issues")]
    Search {
        query: String,
        #[arg(long, value_name = "OWNER/REPO")]
        project: Option<String>,
    },
    #[command(about = "get issue and comments")]
    Get { key: String },
    #[command(about = "create issue")]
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
    #[command(about = "comment on issue (needs mirror comments)")]
    Comment { key: String, body: String },
    #[command(about = "add/remove labels (needs mirror labels)")]
    Label {
        key: String,
        #[arg(long = "add", value_name = "LABEL")]
        add: Vec<String>,
        #[arg(long = "remove", value_name = "LABEL")]
        remove: Vec<String>,
    },
    #[command(about = "link two issues (parent|blocked-by)")]
    Link {
        key: String,
        to: String,
        #[arg(long, value_enum)]
        kind: LinkArg,
    },
    #[command(about = "bind workspace or project tracker")]
    Bind {
        #[arg(long, value_name = "PROJECT", help = "bind single project")]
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
            help = "intake label (default: factory-inbox)"
        )]
        label: Option<String>,
    },
    #[command(about = "remove tracker binding")]
    Unbind {
        #[arg(long, value_name = "PROJECT", help = "unbind single project")]
        project: Option<String>,
    },
    #[command(about = "show tracker binding")]
    Binding {
        #[arg(long, value_name = "PROJECT", help = "show single project binding")]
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
