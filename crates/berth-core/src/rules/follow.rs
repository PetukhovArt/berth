use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Moves the run's Work Item by the role subagents the started Agent runs itself: when a role in `roles` starts, the Work Item goes to its `state`; when it ends with its role report, the first exit whose `when` matches moves it on. The Work Item moves only while it is in one of `states`."
)]
pub struct FollowRoles {
    pub states: Vec<String>,
    pub roles: Vec<FollowedRole>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowedRole {
    pub role: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exits: Vec<FollowedExit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Taken when the report's `when.field` is one of `when.in`, or always without `when`; with no `to` the Work Item stays."
)]
pub struct FollowedExit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<FollowedWhen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowedWhen {
    pub field: String,
    #[serde(rename = "in")]
    pub values: Vec<String>,
}

impl FollowRoles {
    fn role(&self, role: &str, current: &str) -> Option<&FollowedRole> {
        if !self.states.iter().any(|s| s == current) {
            return None;
        }
        self.roles.iter().find(|r| r.role == role)
    }

    pub fn started(&self, role: &str, current: &str) -> Option<&str> {
        let to = self.role(role, current)?.state.as_str();
        (to != current).then_some(to)
    }

    pub fn reported(&self, role: &str, current: &str, report: &Value) -> Option<&str> {
        let exit = self
            .role(role, current)?
            .exits
            .iter()
            .find(|exit| exit.when.as_ref().is_none_or(|when| when.holds(report)))?;
        exit.to.as_deref().filter(|to| *to != current)
    }
}

impl FollowedWhen {
    fn holds(&self, report: &Value) -> bool {
        let found = self
            .field
            .split('.')
            .try_fold(report, |at, key| at.get(key));
        let text = match found {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => return false,
            Some(other) => other.to_string(),
        };
        self.values.contains(&text)
    }
}
