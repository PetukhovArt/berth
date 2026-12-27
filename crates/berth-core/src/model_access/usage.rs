use crate::agent::AgentKind;
use serde::{Deserialize, Serialize};

pub const USAGE_VERSION: u8 = 2;
pub const USAGE_BATCH_MAX: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageBatch {
    pub version: u8,
    pub id: String,
    pub member: String,
    pub workspace: String,
    pub machine: Option<String>,
    pub lease: Option<String>,
    pub agent_kind: AgentKind,
    pub events: Vec<UsageEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageEvent {
    pub origin: String,
    pub at_ms: i64,
    pub agent: String,
    pub parent: Option<String>,
    pub project: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub profile: Option<String>,
    pub effort: Option<UsageEffort>,
    pub buckets: UsageBuckets,
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageEffort {
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultra,
    Persistent,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageBuckets {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write_5m: Option<u64>,
    pub cache_write_1h: Option<u64>,
    pub reasoning: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReceipt {
    pub id: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageQuery {
    pub member: String,
    pub workspace: String,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRow {
    pub agent_kind: AgentKind,
    pub agent: Option<String>,
    pub parent: Option<String>,
    pub project: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub profile: Option<String>,
    pub effort: Option<UsageEffort>,
    pub account: Option<String>,
    pub buckets: UsageBuckets,
    pub events: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageView {
    pub rows: Vec<UsageRow>,
    pub conflicts: u64,
    pub partial: bool,
}

fn hex(id: &str, len: usize) -> bool {
    id.len() == len
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_scope(member: &str, workspace: &str) -> bool {
    member.strip_prefix("m-").is_some_and(|id| hex(id, 12))
        && workspace.strip_prefix("w-").is_some_and(|id| hex(id, 12))
}

impl UsageBatch {
    pub fn valid(&self) -> bool {
        self.version == USAGE_VERSION
            && hex(&self.id, 64)
            && valid_scope(&self.member, &self.workspace)
            && match (&self.machine, &self.lease) {
                (None, None) => true,
                (Some(machine), Some(lease)) => {
                    machine.strip_prefix("mc-").is_some_and(|id| {
                        (1..=61).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
                    }) && lease.strip_prefix("ml-").is_some_and(|id| hex(id, 16))
                }
                _ => false,
            }
            && AgentKind::NATIVE.contains(&self.agent_kind)
            && (1..=USAGE_BATCH_MAX).contains(&self.events.len())
            && self.events.iter().all(|e| {
                hex(&e.origin, 64)
                    && hex(&e.agent, 64)
                    && e.parent.as_ref() != Some(&e.agent)
                    && [&e.parent, &e.project, &e.profile, &e.provider, &e.model]
                        .into_iter().flatten().all(|id| hex(id, 64))
                    && e.buckets.counts().all(|n| n <= 1_000_000_000_000)
                    && !matches!((e.buckets.reasoning, e.buckets.output), (Some(r), Some(o)) if r > o)
            })
    }
}

impl UsageBuckets {
    fn counts(&self) -> impl Iterator<Item = u64> {
        [
            self.input,
            self.output,
            self.cache_read,
            self.cache_write_5m,
            self.cache_write_1h,
            self.reasoning,
        ]
        .into_iter()
        .flatten()
    }

    pub fn positive(&self) -> bool {
        self.counts().any(|n| n > 0)
    }
}

impl UsageQuery {
    pub fn valid(&self) -> bool {
        valid_scope(&self.member, &self.workspace)
            && self.agent.as_deref().is_none_or(|id| hex(id, 64))
            && !matches!((self.from_ms, self.to_ms), (Some(a), Some(b)) if a >= b)
    }
}
