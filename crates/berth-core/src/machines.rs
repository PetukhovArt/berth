use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Where the Agent runs: `host` on the Machine itself, `container` in a container on the Machine, `sandbox` in a cloud sandbox the team hub creates for the run."
)]
pub enum Isolation {
    Host,
    Container,
    Sandbox,
}

impl Isolation {
    pub fn walls_off_the_host(self) -> bool {
        matches!(self, Isolation::Container | Isolation::Sandbox)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "What a Machine must offer to run the Agent.")]
pub struct MachineNeeds {
    #[schemars(
        description = "Labels the Machine must carry, every one of them, such as `os:linux` or `gpu`."
    )]
    pub labels: Vec<String>,
}

impl Isolation {
    pub fn as_str(self) -> &'static str {
        match self {
            Isolation::Host => "host",
            Isolation::Container => "container",
            Isolation::Sandbox => "sandbox",
        }
    }

    pub fn label(self) -> String {
        format!("isolation:{}", self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub live: bool,
    pub labels: Vec<String>,
    pub running: u32,
    pub max: u32,
    pub holds_project: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    Offline,
    Lacks(Vec<String>),
    Full { max: u32 },
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unfit::Offline => f.write_str("offline"),
            Unfit::Lacks(labels) => write!(f, "lacks {}", labels.join(", ")),
            Unfit::Full { max } => write!(f, "runs its {max} Agents already"),
        }
    }
}

pub fn pick<'a>(
    needs: &[String],
    candidates: &'a [Candidate],
) -> Result<&'a Candidate, Vec<(String, Unfit)>> {
    let mut refused = Vec::new();
    let mut fit: Vec<&Candidate> = Vec::new();
    for c in candidates {
        let lacks: Vec<String> = needs
            .iter()
            .filter(|need| !c.labels.iter().any(|l| l == *need))
            .cloned()
            .collect();
        let unfit = if !c.live {
            Some(Unfit::Offline)
        } else if !lacks.is_empty() {
            Some(Unfit::Lacks(lacks))
        } else if c.running >= c.max {
            Some(Unfit::Full { max: c.max })
        } else {
            None
        };
        match unfit {
            Some(why) => refused.push((c.name.clone(), why)),
            None => fit.push(c),
        }
    }
    fit.into_iter()
        .min_by(|a, b| {
            b.holds_project
                .cmp(&a.holds_project)
                .then(a.running.cmp(&b.running))
                .then_with(|| a.name.cmp(&b.name))
        })
        .ok_or(refused)
}
