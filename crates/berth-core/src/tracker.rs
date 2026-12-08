use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackerKind {
    Github,
    Gitlab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerProject {
    pub kind: TrackerKind,
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

const PLAIN_HTTP: &str = "http://";

impl TrackerProject {
    pub fn parse(text: &str) -> Result<TrackerProject, String> {
        let (kind, project) = text.split_once(':').ok_or_else(|| {
            format!("`{text}` is not <tracker>:<project>, such as github:owner/repo")
        })?;
        let project = project.trim();
        let (scheme, project) = match project.strip_prefix(PLAIN_HTTP) {
            Some(rest) if kind == "gitlab" => (PLAIN_HTTP, rest),
            _ => ("", project.strip_prefix("https://").unwrap_or(project)),
        };
        let project = project.trim_matches('/');
        let parts: Vec<&str> = project.split('/').collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(format!("`{project}` has an empty path segment"));
        }
        match kind {
            "github" if parts.len() == 2 => Ok(TrackerProject {
                kind: TrackerKind::Github,
                project: project.to_owned(),
                host: None,
            }),
            "github" => Err(format!("`{project}` is not owner/repo")),
            "gitlab" if parts.len() >= 3 => Ok(TrackerProject {
                kind: TrackerKind::Gitlab,
                project: parts[1..].join("/"),
                host: Some(format!("{scheme}{}", parts[0].to_ascii_lowercase())),
            }),
            "gitlab" => Err(format!(
                "`{project}` is not host/group/project, such as gitlab.com/group/app"
            )),
            other => Err(format!(
                "`{other}` is not a tracker berth drives; it drives github and gitlab"
            )),
        }
    }

    pub fn api_base(&self) -> Option<String> {
        let host = self.host.as_deref()?;
        Some(match host.starts_with(PLAIN_HTTP) {
            true => format!("{host}/api/v4"),
            false => format!("https://{host}/api/v4"),
        })
    }

    pub fn bare_host(&self) -> Option<&str> {
        let host = self.host.as_deref()?;
        Some(host.strip_prefix(PLAIN_HTTP).unwrap_or(host))
    }

    pub fn in_project(&self, project: &str) -> TrackerProject {
        TrackerProject {
            kind: self.kind.clone(),
            project: project.to_owned(),
            host: self.host.clone(),
        }
    }
}

impl std::fmt::Display for TrackerProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.kind, &self.host) {
            (TrackerKind::Github, _) => write!(f, "github:{}", self.project),
            (TrackerKind::Gitlab, Some(host)) => write!(f, "gitlab:{host}/{}", self.project),
            (TrackerKind::Gitlab, None) => write!(f, "gitlab:{}", self.project),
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
