use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackerKind {
    Github,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerProject {
    pub kind: TrackerKind,
    pub project: String,
}

impl TrackerProject {
    pub fn parse(text: &str) -> Result<TrackerProject, String> {
        let (kind, project) = text.split_once(':').ok_or_else(|| {
            format!("`{text}` is not <tracker>:<project>, such as github:owner/repo")
        })?;
        let kind = match kind {
            "github" => TrackerKind::Github,
            other => {
                return Err(format!(
                    "`{other}` is not a tracker berth drives; it drives github"
                ))
            }
        };
        let project = project.trim().trim_matches('/');
        let well_formed =
            project.split('/').count() == 2 && project.split('/').all(|p| !p.is_empty());
        if !well_formed {
            return Err(format!("`{project}` is not owner/repo"));
        }
        Ok(TrackerProject {
            kind,
            project: project.to_owned(),
        })
    }
}

impl std::fmt::Display for TrackerProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            TrackerKind::Github => write!(f, "github:{}", self.project),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskLink {
    #[default]
    KeyInBranch,
    KeyInTitle,
    ClosingReference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Mirror {
    #[serde(default)]
    pub labels: bool,
    #[serde(default)]
    pub comments: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerBinding {
    pub tracker: TrackerProject,
    #[serde(default)]
    pub forges: Vec<TrackerProject>,
    #[serde(default)]
    pub link: TaskLink,
    #[serde(default)]
    pub mirror: Mirror,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

pub const INTAKE_LABEL: &str = "factory-inbox";

impl TrackerBinding {
    pub fn intake_label(&self) -> &str {
        self.label.as_deref().unwrap_or(INTAKE_LABEL)
    }

    pub fn covers(&self, project: &TrackerProject) -> bool {
        self.tracker == *project || self.forges.contains(project)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerComment {
    pub author: String,
    pub body: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerIssue {
    pub key: String,
    pub title: String,
    pub state: String,
    #[serde(default)]
    pub body: String,
    pub url: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub comments: Vec<TrackerComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Parent,
    BlockedBy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TrackerCall {
    Search {
        query: String,
        #[serde(default)]
        project: Option<String>,
    },
    Get {
        key: String,
    },
    Create {
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        labels: Vec<String>,
    },
    Comment {
        key: String,
        body: String,
    },
    Label {
        key: String,
        #[serde(default)]
        add: Vec<String>,
        #[serde(default)]
        remove: Vec<String>,
    },
    Link {
        key: String,
        to: String,
        kind: LinkKind,
    },
    Bind {
        binding: TrackerBinding,
    },
    Binding,
    Map,
}
