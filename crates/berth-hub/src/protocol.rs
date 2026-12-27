use serde::{Deserialize, Serialize};
use std::fmt;

pub const HUB_PROTOCOL: u32 = 1;
pub const PROTOCOL_HEADER: &str = "berth-hub-protocol";
pub const VERSION_HEADER: &str = "berth-version";
pub const BERTH_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CAPABILITY_ORG: &str = "org";
pub const CAPABILITY_RULES: &str = "rules";
pub const CAPABILITY_RULE_CANVAS: &str = "rule_canvas";
pub const CAPABILITY_STORE: &str = "store";
pub const CAPABILITY_RULE_EDIT: &str = "rule_edit";
pub const CAPABILITY_RULE_STREAM: &str = "rule_stream";
pub const CAPABILITY_MODEL_ACCESS: &str = "model_access";
pub const CAPABILITY_USAGE_V2: &str = "usage_v2";
pub const CAPABILITY_MACHINES: &str = "machines";
pub const CAPABILITY_APPS: &str = "apps";
pub const CAPABILITY_WORK_ITEMS: &str = "work_items";
pub const CAPABILITY_BLUEPRINT_PROFILE: &str = "blueprint_profile";
pub const CAPABILITY_FACTORY_ACTIONS: &str = "factory_actions";
pub(crate) const CAPABILITIES: [&str; 13] = [
    CAPABILITY_ORG,
    CAPABILITY_RULES,
    CAPABILITY_RULE_CANVAS,
    CAPABILITY_STORE,
    CAPABILITY_RULE_EDIT,
    CAPABILITY_RULE_STREAM,
    CAPABILITY_MODEL_ACCESS,
    CAPABILITY_USAGE_V2,
    CAPABILITY_MACHINES,
    CAPABILITY_APPS,
    CAPABILITY_WORK_ITEMS,
    CAPABILITY_BLUEPRINT_PROFILE,
    CAPABILITY_FACTORY_ACTIONS,
];
pub(crate) const UNVERSIONED_BERTH: &str = "0.27 or older";
const UNVERSIONED_HUB_PROTOCOL: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubVersion {
    pub protocol: u32,
    pub version: String,
    pub accepts: Vec<u32>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl HubVersion {
    pub(crate) fn of(protocol: u32) -> Self {
        Self {
            protocol,
            version: BERTH_VERSION.into(),
            accepts: accepted(protocol),
            capabilities: Vec::new(),
        }
    }

    pub(crate) fn without_version_route() -> Self {
        Self {
            protocol: UNVERSIONED_HUB_PROTOCOL,
            version: UNVERSIONED_BERTH.into(),
            accepts: accepted(UNVERSIONED_HUB_PROTOCOL),
            capabilities: Vec::new(),
        }
    }

    pub fn refusal_for(&self, ours: Peer) -> Option<Incompatible> {
        if self.accepts.contains(&ours.protocol) {
            return None;
        }
        let update = if ours.protocol < self.protocol {
            Update::Berth
        } else {
            Update::Hub
        };
        Some(Incompatible {
            ours,
            hub: Peer {
                protocol: self.protocol,
                version: self.version.clone(),
            },
            update,
        })
    }
}

pub(crate) fn accepted(protocol: u32) -> Vec<u32> {
    (protocol.saturating_sub(1)..=protocol).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub protocol: u32,
    pub version: String,
}

impl Peer {
    pub fn this_build() -> Self {
        Self {
            protocol: HUB_PROTOCOL,
            version: BERTH_VERSION.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Update {
    Berth,
    Hub,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incompatible {
    pub ours: Peer,
    pub hub: Peer,
    pub update: Update,
}

impl fmt::Display for Incompatible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (ours, hub) = (&self.ours, &self.hub);
        write!(
            f,
            "the hub runs berth {} (hub protocol {}) and this berth is {} (hub protocol {}): ",
            hub.version, hub.protocol, ours.version, ours.protocol
        )?;
        match self.update {
            Update::Berth => write!(f, "update this berth to {} or newer", hub.version),
            Update::Hub => write!(
                f,
                "ask the hub's admin to update the hub to berth {} or newer",
                ours.version
            ),
        }
    }
}

impl std::error::Error for Incompatible {}
