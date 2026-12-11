use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ast::{Definition, Isolation, NetworkPolicy, RepositoryRef, RoleKind};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Override<T> {
    #[default]
    Inherit,
    Clear,
    Set(T),
}

impl<T> Override<T> {
    pub fn is_inherit(&self) -> bool {
        matches!(self, Override::Inherit)
    }

    pub fn apply(&self, inherited: Option<T>) -> Option<T>
    where
        T: Clone,
    {
        match self {
            Override::Inherit => inherited,
            Override::Clear => None,
            Override::Set(value) => Some(value.clone()),
        }
    }
}

impl<T: Serialize> Serialize for Override<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Override::Inherit | Override::Clear => s.serialize_none(),
            Override::Set(value) => value.serialize(s),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Override<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Option::<T>::deserialize(d)? {
            None => Ok(Override::Clear),
            Some(value) => Ok(Override::Set(value)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoleDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<Isolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_policy: Option<NetworkPolicy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_repos: Vec<RepositoryRef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    #[serde(default)]
    pub worker_defaults: RoleDefaults,
    #[serde(default)]
    pub scorer_defaults: RoleDefaults,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleOverride {
    #[serde(default, skip_serializing_if = "Override::is_inherit")]
    pub model: Override<String>,
    #[serde(default, skip_serializing_if = "Override::is_inherit")]
    pub effort: Override<String>,
    #[serde(default, skip_serializing_if = "Override::is_inherit")]
    pub isolation: Override<Isolation>,
    #[serde(default, skip_serializing_if = "Override::is_inherit")]
    pub network_policy: Override<NetworkPolicy>,
    #[serde(default, skip_serializing_if = "Override::is_inherit")]
    pub secrets: Override<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_repos: Vec<RepositoryRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDefinition {
    pub role_kind: RoleKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub isolation: Option<Isolation>,
    pub network_policy: Option<NetworkPolicy>,
    pub secrets: Vec<String>,
    pub required_repos: Vec<RepositoryRef>,
}

fn repo_same_identity(a: &RepositoryRef, b: &RepositoryRef) -> bool {
    a.owner.eq_ignore_ascii_case(&b.owner)
        && a.name.eq_ignore_ascii_case(&b.name)
        && match (&a.forge, &b.forge) {
            (Some(fa), Some(fb)) => fa.eq_ignore_ascii_case(fb),
            (None, None) => true,
            _ => false,
        }
}

fn merge_repos(base: &[RepositoryRef], extra: &[RepositoryRef]) -> Vec<RepositoryRef> {
    let mut out = Vec::new();
    for repo in base.iter().chain(extra.iter()) {
        if let Some(existing) = out.iter_mut().find(|r| repo_same_identity(r, repo)) {
            existing.deferred = repo.deferred;
        } else {
            out.push(repo.clone());
        }
    }
    out
}

pub fn resolve(
    defaults: &Defaults,
    definition: &Definition,
    rule_override: &RuleOverride,
) -> ResolvedDefinition {
    let role_kind = definition.role_kind.unwrap_or_default();
    let base = match role_kind {
        RoleKind::Worker => &defaults.worker_defaults,
        RoleKind::Scorer => &defaults.scorer_defaults,
    };

    let def_model = definition.model.clone().or_else(|| base.model.clone());
    let def_effort = definition.effort.clone().or_else(|| base.effort.clone());
    let def_isolation = definition.isolation.or(base.isolation);
    let def_network_policy = definition
        .network_policy
        .clone()
        .or_else(|| base.network_policy.clone());
    let def_secrets = if definition.secrets.is_empty() {
        base.secrets.clone()
    } else {
        definition.secrets.clone()
    };
    let def_repos = merge_repos(&base.required_repos, &definition.required_repos);

    let secrets = match &rule_override.secrets {
        Override::Inherit => def_secrets,
        Override::Clear => Vec::new(),
        Override::Set(list) => list.clone(),
    };
    let required_repos = merge_repos(&def_repos, &rule_override.required_repos);

    ResolvedDefinition {
        role_kind,
        model: rule_override.model.apply(def_model),
        effort: rule_override.effort.apply(def_effort),
        isolation: rule_override.isolation.apply(def_isolation),
        network_policy: rule_override.network_policy.apply(def_network_policy),
        secrets,
        required_repos,
    }
}
