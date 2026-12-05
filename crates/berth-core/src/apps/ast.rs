use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::definitions::Scope;

pub const APP_FORMAT_VERSION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "A berth App manifest, `app.yaml`: the App's name, scope, the App Bridge version it was written for and the App Bridge permissions it uses. The App itself is one `index.html` beside it."
)]
pub struct AppManifest {
    #[schemars(description = "The App format version, 1.")]
    pub v: u16,
    #[schemars(description = "Lowercase letters, digits and `-`; equals the App's folder name.")]
    pub name: String,
    #[schemars(description = "The name shown to people in the panel header.")]
    pub title: String,
    pub scope: Scope,
    #[schemars(description = "The App Bridge version the App was written for.")]
    pub bridge: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "The App Bridge permissions the App uses, such as `sessions.read`, `channels.read`, `channels.post` or `rules.read`; a tool whose permission is not listed is refused."
    )]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<AppFork>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "Set only on a fork of a default App.")]
pub struct AppFork {
    #[schemars(description = "The name of the default App this App was forked from.")]
    pub of: String,
    #[schemars(description = "The version of the default App the fork was last based on.")]
    pub base: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppChange {
    Publish {
        manifest: AppManifest,
        html: String,
        #[serde(default)]
        base: Option<String>,
    },
    Delete {
        scope: Scope,
        name: String,
    },
    Fork {
        name: String,
    },
    Rebase {
        name: String,
    },
}
