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
    pub reaches: Vec<(String, bool)>,
}

pub struct Demand<'a> {
    pub labels: &'a [String],
    pub semaphores: &'a [String],
    pub endpoints: &'a [String],
}

pub fn endpoint(text: &str) -> Option<String> {
    let text = text.trim();
    let (rest, port) = if let Some(rest) = text.strip_prefix("ssh://") {
        (rest, 22)
    } else if let Some(rest) = text.strip_prefix("https://") {
        (rest, 443)
    } else if let Some(rest) = text.strip_prefix("http://") {
        (rest, 80)
    } else if let Some((user_host, _)) = text.split_once(':').filter(|(h, _)| h.contains('@')) {
        let host = user_host.rsplit('@').next()?;
        return (!host.is_empty()).then(|| format!("{host}:22"));
    } else {
        (text, 443)
    };
    let authority = rest.split('/').next()?;
    let host_port = authority.rsplit('@').next()?;
    if host_port.is_empty() {
        return None;
    }
    Some(match host_port.rsplit_once(':') {
        Some((host, p)) if !host.is_empty() && p.parse::<u16>().is_ok() => host_port.to_owned(),
        _ => format!("{host_port}:{port}"),
    })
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
    Unreachable(String),
}

impl Unfit {
    pub fn waits(&self) -> bool {
        matches!(
            self,
            Unfit::Full { .. } | Unfit::Loaded(_) | Unfit::NoPermit { .. } | Unfit::Unreachable(_)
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
            Unfit::Unreachable(endpoint) => write!(f, "does not reach {endpoint}"),
        }
    }
}

pub fn pick<'a>(
    demand: &Demand,
    candidates: &'a [Candidate],
) -> Result<&'a Candidate, Vec<(String, Unfit)>> {
    let needs = demand.labels;
    let wants = demand.semaphores;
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
        } else if let Some(endpoint) = demand
            .endpoints
            .iter()
            .find(|e| c.reaches.iter().any(|(r, ok)| r == *e && !ok))
        {
            Some(Unfit::Unreachable(endpoint.clone()))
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
            reaches: Vec::new(),
        }
    }

    fn demand<'a>(labels: &'a [String], semaphores: &'a [String]) -> Demand<'a> {
        Demand {
            labels,
            semaphores,
            endpoints: &[],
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
        assert_eq!(pick(&demand(&needs, &[]), &all).unwrap().name, "big");
        let loaded = [
            machine("busy", Some((500, 10)), &[]),
            machine("hot", Some((9_000, 99)), &[]),
        ];
        let refused = pick(&demand(&needs, &[]), &loaded).unwrap_err();
        assert!(refused.iter().all(|(_, why)| why.waits()), "{refused:?}");
        assert_eq!(refused[0].1.to_string(), "has 500 MB of memory free");
    }

    #[test]
    fn a_semaphore_with_every_permit_held_makes_the_run_wait() {
        let needs = vec!["isolation:host".to_owned()];
        let wants = vec!["cargo".to_owned()];
        let held = [machine("a", None, &[("cargo", 2, 2)])];
        let refused = pick(&demand(&needs, &wants), &held).unwrap_err();
        assert!(refused[0].1.waits());
        assert_eq!(refused[0].1.to_string(), "has its 2 `cargo` permits taken");
        let free = [machine("a", None, &[("cargo", 2, 1)])];
        assert!(pick(&demand(&needs, &wants), &free).is_ok());
        let undeclared = [machine("a", None, &[("stand", 1, 1)])];
        assert!(
            pick(&demand(&needs, &wants), &undeclared).is_ok(),
            "an undeclared name is not limited"
        );
    }

    #[test]
    fn endpoints_come_from_remotes_and_bare_hosts() {
        assert_eq!(
            endpoint("git@gitlab.corp:team/app.git").as_deref(),
            Some("gitlab.corp:22")
        );
        assert_eq!(
            endpoint("ssh://git@host:2222/a/b").as_deref(),
            Some("host:2222")
        );
        assert_eq!(
            endpoint("https://github.com/org/app.git").as_deref(),
            Some("github.com:443")
        );
        assert_eq!(
            endpoint("stand1.corp:22").as_deref(),
            Some("stand1.corp:22")
        );
        assert_eq!(endpoint("jira.corp").as_deref(), Some("jira.corp:443"));
        assert_eq!(endpoint(""), None);
    }

    #[test]
    fn a_machine_that_does_not_reach_an_endpoint_waits_and_names_it() {
        let needs = vec!["isolation:host".to_owned()];
        let endpoints = vec!["gitlab.corp:22".to_owned()];
        let mut off = machine("home", None, &[]);
        off.reaches = vec![("gitlab.corp:22".into(), false)];
        let mut on = machine("office", None, &[]);
        on.reaches = vec![("gitlab.corp:22".into(), true)];
        let demand = Demand {
            labels: &needs,
            semaphores: &[],
            endpoints: &endpoints,
        };
        assert_eq!(pick(&demand, &[off.clone(), on]).unwrap().name, "office");
        let refused = pick(&demand, &[off]).unwrap_err();
        assert!(refused[0].1.waits());
        assert_eq!(refused[0].1.to_string(), "does not reach gitlab.corp:22");
    }
}
