mod cost;
mod decide;
pub mod usage;

use std::borrow::Cow;
use std::fmt;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::agent::AgentKind;

pub use cost::{cost, ModelRate, ModelRates};
pub use decide::{decide, preferred, Refusal, RefusalReason};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    Personal,
    Gateway,
    ServiceAccount,
    #[serde(other)]
    Unknown,
}

impl AccessKind {
    pub const ALL: [AccessKind; 3] = [
        AccessKind::Personal,
        AccessKind::Gateway,
        AccessKind::ServiceAccount,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AccessKind::Personal => "personal",
            AccessKind::Gateway => "gateway",
            AccessKind::ServiceAccount => "service_account",
            AccessKind::Unknown => "unknown",
        }
    }
}

impl JsonSchema for AccessKind {
    fn schema_name() -> Cow<'static, str> {
        "AccessKind".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "enum": ["personal", "gateway", "service_account"],
            "description": "Who pays for the model calls: `personal` is your own sign-in, `gateway` a team proxy, `service_account` a team API key."
        })
    }
}

impl fmt::Display for AccessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelApi {
    Anthropic,
    #[serde(other)]
    Unknown,
}

impl ModelApi {
    pub fn serves(self, kind: AgentKind) -> bool {
        kind.model_apis().contains(&self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PolicyScope {
    Org,
    Workspace(String),
}

impl fmt::Display for PolicyScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyScope::Org => f.write_str("org"),
            PolicyScope::Workspace(id) => write!(f, "workspace:{id}"),
        }
    }
}

impl Serialize for PolicyScope {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PolicyScope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        match text.split_once(':') {
            None if text == "org" => Ok(PolicyScope::Org),
            Some(("workspace", id)) if !id.trim().is_empty() => {
                Ok(PolicyScope::Workspace(id.trim().to_owned()))
            }
            _ => Err(serde::de::Error::custom(format!(
                "scope `{text}` is not `org` or `workspace:<id>`"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessPolicy {
    pub scope: PolicyScope,
    pub kinds: Vec<AccessKind>,
    #[serde(default)]
    pub default_account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePolicy {
    pub workspace: Option<WorkspaceRef>,
    pub kinds: Vec<AccessKind>,
    pub default_account: Option<String>,
}

impl EffectivePolicy {
    pub fn of(policies: &[AccessPolicy], workspace: Option<&WorkspaceRef>) -> Self {
        let row = |scope: &PolicyScope| policies.iter().find(|p| &p.scope == scope);
        let org = row(&PolicyScope::Org);
        let own = workspace.and_then(|w| row(&PolicyScope::Workspace(w.id.clone())));
        let kinds = AccessKind::ALL
            .into_iter()
            .filter(|kind| [org, own].iter().flatten().all(|p| p.kinds.contains(kind)))
            .collect();
        let default_account = own
            .and_then(|p| p.default_account.clone())
            .or_else(|| org.and_then(|p| p.default_account.clone()));
        Self {
            workspace: workspace.cloned(),
            kinds,
            default_account,
        }
    }

    pub fn allows(&self, kind: AccessKind) -> bool {
        self.kinds.contains(&kind)
    }

    pub fn admits(&self, account: &ModelAccount) -> bool {
        self.allows(account.kind)
            && (account.workspaces.is_empty()
                || self
                    .workspace
                    .as_ref()
                    .is_some_and(|w| account.workspaces.contains(&w.id)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelAccount {
    pub name: String,
    pub kind: AccessKind,
    pub api: ModelApi,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub workspaces: Vec<String>,
    #[serde(default)]
    pub rates: ModelRates,
}

impl ModelAccount {
    pub fn serves_model(&self, model: &str) -> bool {
        self.models.is_empty() || self.models.iter().any(|m| m == model)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    Person,
    PersonalRule,
    WorkspaceRule,
    Sandbox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Requested {
    Personal,
    Account(String),
}

impl Requested {
    pub fn parse(text: &str) -> Self {
        match text {
            "personal" => Requested::Personal,
            name => Requested::Account(name.to_owned()),
        }
    }
}

impl fmt::Display for Requested {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Requested::Personal => f.write_str("personal"),
            Requested::Account(name) => f.write_str(name),
        }
    }
}

impl Serialize for Requested {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Requested {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Requested::parse(&String::deserialize(d)?))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub agent_kind: AgentKind,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub access: Option<Requested>,
    pub started_by: StartedBy,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Personal,
    Account(ModelAccount),
}

pub fn usage_session(session_id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(session_id.as_bytes())[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
