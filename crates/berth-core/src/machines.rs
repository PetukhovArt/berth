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
