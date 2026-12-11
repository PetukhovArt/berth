use std::borrow::Cow;
use std::fmt;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use crate::machines::{Isolation, MachineNeeds};
use crate::model_access::AccessKind;

pub const DEFINITION_VERSION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "A berth Agent Definition: the role an Agent plays, with its harness, model, effort, framing text and Setup Bundle."
)]
pub struct Definition {
    #[schemars(description = "The Definition format version, 1.")]
    pub v: u16,
    #[schemars(
        description = "Lowercase letters, digits and `-`; equals the file name without `.yaml`."
    )]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The name shown to people.")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub scope: Scope,
    #[schemars(
        description = "An Agent Kind key, such as `claude` or `codex`, or `acp:<provider id>`."
    )]
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The model; the harness's default when left out.")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_access: Option<ModelAccessPreference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The reasoning effort; the harness's default when left out.")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Instructions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "A Setup Bundle name, looked up in the Workspace, then in the Organization."
    )]
    pub setup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineNeeds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Left out, the start decides: `host` for a person, `container` for a workspace rule."
    )]
    pub isolation: Option<Isolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattended: Option<Unattended>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_policy: Option<NetworkPolicy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_repos: Vec<RepositoryRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Secret names exposed to the Agent; names only, never values.")]
    pub secrets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_kind: Option<RoleKind>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Whether the Agent plays a `worker` role or a `scorer` role. Defaults to `worker`. Scorers inherit only from `scorer_defaults`, never from `worker_defaults`."
)]
pub enum RoleKind {
    #[default]
    Worker,
    Scorer,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Outbound network hosts allowed or denied for the Agent. An empty object `{}` denies all non-platform egress."
)]
pub struct NetworkPolicy {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Hostnames or IP addresses the Agent may reach.")]
    pub allowed_hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Hostnames or IP addresses the Agent may not reach.")]
    pub denied_hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "A repository reference required by the Agent. Set `deferred: true` to clone it on demand instead of up front."
)]
pub struct RepositoryRef {
    pub owner: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forge: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deferred: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "`ask` keeps the harness's permission prompts; `bypass` runs without them and needs `isolation` `container` or `sandbox`."
)]
pub enum Unattended {
    Ask,
    Bypass,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "Text put around the task prompt the Agent starts with.")]
pub struct Instructions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Put before the task prompt.")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Put after the task prompt.")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Who pays for the Agent's model calls, within what the Workspace's Model Access allows. Left out, the Workspace default applies."
)]
pub struct ModelAccessPreference {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Access Kinds in the order to try; the first one the Workspace allows wins."
    )]
    pub prefer: Vec<AccessKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "A Model Account by name; it wins over `prefer`.")]
    pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Personal,
    Workspace(String),
    Org,
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Scope::Personal => f.write_str("personal"),
            Scope::Workspace(id) => write!(f, "workspace:{id}"),
            Scope::Org => f.write_str("org"),
        }
    }
}

impl Serialize for Scope {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        match text.split_once(':') {
            None if text == "personal" => Ok(Scope::Personal),
            None if text == "org" => Ok(Scope::Org),
            Some(("workspace", id)) if !id.trim().is_empty() => {
                Ok(Scope::Workspace(id.trim().to_owned()))
            }
            _ => Err(serde::de::Error::custom(format!(
                "scope `{text}` is not `personal`, `workspace:<id>` or `org`"
            ))),
        }
    }
}

impl JsonSchema for Scope {
    fn schema_name() -> Cow<'static, str> {
        "Scope".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^(personal|org|workspace:.+)$",
            "description": "`personal`, `workspace:<id>` or `org`; it must match the folder the file is in."
        })
    }
}
