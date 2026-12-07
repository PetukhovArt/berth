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
    pub load: Option<Load>,
    pub permits: Vec<Permits>,
}

pub const MIN_FREE_MEMORY_MB: u64 = 1024;
pub const MAX_CPU_PERCENT: u8 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Load {
    pub memory_free_mb: u64,
    pub memory_total_mb: u64,
    pub cpu_percent: u8,
}

impl Load {
    fn short(&self) -> Option<String> {
        if self.memory_free_mb < MIN_FREE_MEMORY_MB {
            return Some(format!("has {} MB of memory free", self.memory_free_mb));
        }
        (self.cpu_percent > MAX_CPU_PERCENT).then(|| format!("is {}% busy", self.cpu_percent))
    }

    fn headroom(&self) -> u64 {
        self.memory_free_mb * u64::from(100 - self.cpu_percent.min(100))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permits {
    pub name: String,
    pub max: u32,
    pub held: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    Offline,
    Lacks(Vec<String>),
    Full { max: u32 },
    Loaded(String),
    NoPermit { name: String, max: u32 },
}

impl Unfit {
    pub fn waits(&self) -> bool {
        matches!(
            self,
            Unfit::Full { .. } | Unfit::Loaded(_) | Unfit::NoPermit { .. }
        )
    }
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unfit::Offline => f.write_str("offline"),
            Unfit::Lacks(labels) => write!(f, "lacks {}", labels.join(", ")),
            Unfit::Full { max } => write!(f, "runs its {max} Agents already"),
            Unfit::Loaded(why) => f.write_str(why),
            Unfit::NoPermit { name, max } => {
                write!(f, "has its {max} `{name}` permits taken")
            }
        }
    }
}

pub fn pick<'a>(
    needs: &[String],
    wants: &[String],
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
        } else if let Some(why) = c.load.as_ref().and_then(Load::short) {
            Some(Unfit::Loaded(why))
        } else {
            wants.iter().find_map(|want| {
                c.permits
                    .iter()
                    .find(|p| &p.name == want && p.held >= p.max)
                    .map(|p| Unfit::NoPermit {
                        name: p.name.clone(),
                        max: p.max,
                    })
            })
        };
        match unfit {
            Some(why) => refused.push((c.name.clone(), why)),
            None => fit.push(c),
        }
    }
    fit.into_iter()
        .min_by(|a, b| {
            let headroom = |c: &Candidate| c.load.as_ref().map(Load::headroom);
            b.holds_project
                .cmp(&a.holds_project)
                .then_with(|| headroom(b).cmp(&headroom(a)))
                .then(a.running.cmp(&b.running))
                .then_with(|| a.name.cmp(&b.name))
        })
        .ok_or(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(name: &str, load: Option<(u64, u8)>, permits: &[(&str, u32, u32)]) -> Candidate {
        Candidate {
            id: name.into(),
            name: name.into(),
            live: true,
            labels: vec!["isolation:host".into()],
            running: 0,
            max: 4,
            holds_project: false,
            load: load.map(|(free, cpu)| Load {
                memory_free_mb: free,
                memory_total_mb: 32_000,
                cpu_percent: cpu,
            }),
            permits: permits
                .iter()
                .map(|(name, max, held)| Permits {
                    name: (*name).into(),
                    max: *max,
                    held: *held,
                })
                .collect(),
        }
    }

    #[test]
    fn a_loaded_machine_is_skipped_and_the_most_headroom_wins() {
        let needs = vec!["isolation:host".to_owned()];
        let all = [
            machine("busy", Some((8_000, 95)), &[]),
            machine("small", Some((2_000, 10)), &[]),
            machine("big", Some((16_000, 30)), &[]),
        ];
        assert_eq!(pick(&needs, &[], &all).unwrap().name, "big");
        let loaded = [
            machine("busy", Some((500, 10)), &[]),
            machine("hot", Some((9_000, 99)), &[]),
        ];
        let refused = pick(&needs, &[], &loaded).unwrap_err();
        assert!(refused.iter().all(|(_, why)| why.waits()), "{refused:?}");
        assert_eq!(refused[0].1.to_string(), "has 500 MB of memory free");
    }

    #[test]
    fn a_semaphore_with_every_permit_held_makes_the_run_wait() {
        let needs = vec!["isolation:host".to_owned()];
        let wants = vec!["cargo".to_owned()];
        let held = [machine("a", None, &[("cargo", 2, 2)])];
        let refused = pick(&needs, &wants, &held).unwrap_err();
        assert!(refused[0].1.waits());
        assert_eq!(refused[0].1.to_string(), "has its 2 `cargo` permits taken");
        let free = [machine("a", None, &[("cargo", 2, 1)])];
        assert!(pick(&needs, &wants, &free).is_ok());
        let undeclared = [machine("a", None, &[("stand", 1, 1)])];
        assert!(
            pick(&needs, &wants, &undeclared).is_ok(),
            "an undeclared name is not limited"
        );
    }
}
