use anyhow::Result;
use berth_core::tracker::{LinkKind, TrackerIssue};

use super::github::{Github, Seen};
use super::gitlab::Gitlab;
use super::jira::Jira;

pub(crate) struct Labeling {
    pub(crate) actor: Option<String>,
    pub(crate) at: String,
}

impl Labeling {
    pub(crate) fn of(actor: &serde_json::Value, at: &serde_json::Value) -> Self {
        Labeling {
            actor: actor.as_str().map(str::to_owned),
            at: at.as_str().unwrap_or_default().to_owned(),
        }
    }
}

pub(crate) enum Driver {
    Github(Github),
    Gitlab(Gitlab),
    Jira(Jira),
}

impl From<Jira> for Driver {
    fn from(jira: Jira) -> Self {
        Driver::Jira(jira)
    }
}

impl From<Github> for Driver {
    fn from(hub: Github) -> Self {
        Driver::Github(hub)
    }
}

impl From<Gitlab> for Driver {
    fn from(lab: Gitlab) -> Self {
        Driver::Gitlab(lab)
    }
}

macro_rules! each {
    ($self:ident, $d:ident => $call:expr) => {
        match $self {
            Driver::Github($d) => $call,
            Driver::Gitlab($d) => $call,
            Driver::Jira($d) => $call,
        }
    };
}

impl Driver {
    pub(crate) fn github(&self) -> Option<&Github> {
        match self {
            Driver::Github(hub) => Some(hub),
            Driver::Gitlab(_) | Driver::Jira(_) => None,
        }
    }

    pub(crate) async fn issue(&self, project: &str, number: u64) -> Result<TrackerIssue> {
        each!(self, d => d.issue(project, number).await)
    }

    pub(crate) async fn search(&self, project: &str, query: &str) -> Result<Vec<TrackerIssue>> {
        each!(self, d => d.search(project, query).await)
    }

    pub(crate) async fn create(
        &self,
        project: &str,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<(TrackerIssue, u64)> {
        each!(self, d => d.create(project, title, body, labels).await)
    }

    pub(crate) async fn link(
        &self,
        project: &str,
        number: u64,
        other: (&str, u64),
        kind: LinkKind,
    ) -> Result<()> {
        each!(self, d => d.link(project, number, other, kind).await)
    }

    pub(crate) async fn link_made(
        &self,
        (project, number): (&str, u64),
        (made_in, made): (&str, u64),
        kind: LinkKind,
    ) -> Result<()> {
        match self {
            Driver::Github(hub) => hub.link_id(project, number, made, kind).await,
            Driver::Gitlab(lab) => lab.link(project, number, (made_in, made), kind).await,
            Driver::Jira(jira) => jira.link(project, number, (made_in, made), kind).await,
        }
    }

    pub(crate) async fn blocking_links(&self, project: &str, number: u64) -> Result<bool> {
        match self {
            Driver::Github(hub) => hub.blocking_links(project, number).await,
            Driver::Gitlab(_) => Ok(false),
            Driver::Jira(jira) => jira.blocking_links().await,
        }
    }

    pub(crate) async fn open_blockers(
        &self,
        project: &str,
        number: u64,
        body: &str,
    ) -> Result<Vec<String>> {
        each!(self, d => d.open_blockers(project, number, body).await)
    }

    pub(crate) async fn comment(&self, project: &str, number: u64, body: &str) -> Result<String> {
        each!(self, d => d.comment(project, number, body).await)
    }

    pub(crate) async fn label(
        &self,
        project: &str,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>> {
        each!(self, d => d.label(project, number, add, remove).await)
    }

    pub(crate) async fn seen_issue(&self, project: &str, number: u64) -> Result<Seen> {
        each!(self, d => d.seen_issue(project, number).await)
    }

    pub(crate) async fn login(&self) -> Result<String> {
        each!(self, d => d.login().await)
    }

    pub(crate) async fn ensure_label(&self, project: &str, label: &str) -> Result<()> {
        match self {
            Driver::Github(hub) => hub.ensure_label(project, label).await,
            Driver::Gitlab(lab) => lab.ensure_label(project, label).await,
            Driver::Jira(_) => Ok(()),
        }
    }

    pub(crate) async fn labeled(&self, project: &str, label: &str) -> Result<Vec<Seen>> {
        each!(self, d => d.labeled(project, label).await)
    }

    pub(crate) async fn changed_since(&self, project: &str, since: &str) -> Result<Vec<Seen>> {
        each!(self, d => d.changed_since(project, since).await)
    }

    pub(crate) async fn labeler(
        &self,
        project: &str,
        number: u64,
        label: &str,
    ) -> Result<Option<Labeling>> {
        each!(self, d => d.labeler(project, number, label).await)
    }
}
