mod acp;
mod antigravity;
mod blocks;
mod claude;
mod codex;
pub(super) mod codex_profile;
mod options;
mod shape;
mod translator;

pub(super) use antigravity::retains_context_on_reconnect;
#[cfg(test)]
pub(super) use translator::{run as run_translator, Frame, Outputs, Translator};
pub(crate) fn builtin_models(kind: berth_core::AgentKind) -> Vec<options::Model> {
    match kind {
        berth_core::AgentKind::Claude => claude::static_models(),
        _ => Vec::new(),
    }
}
pub use shape::elicitation_params;
pub use translator::{
    COMPACT, INCOMPATIBLE, MCP_CONTROL, MCP_STATUS, REWIND, SKILLS_CONFIG_WRITE, SKILLS_LIST,
    STEER, STEER_REJECTED,
};

use super::providers::AcpProvider;
use super::wire::{Host, Wire};
use anyhow::{Context, Result};
use berth_core::acp::ACP_DRIVER;
use std::path::Path;
use std::sync::Arc;

pub trait Driver: Sync {
    fn can_cancel_compaction(&self) -> bool {
        false
    }

    fn has_native_skill_catalog(&self) -> bool {
        false
    }

    fn has_native_guidance(&self) -> bool {
        false
    }

    fn requires_exact_resume(&self, _provider: &AcpProvider) -> bool {
        false
    }

    fn open(&self, provider: &AcpProvider, cwd: &Path, host: Arc<dyn Host>) -> Result<Wire>;
}

static DRIVERS: &[(&str, &dyn Driver)] = &[
    (ACP_DRIVER, &acp::PassThrough),
    ("claude", &claude::Claude),
    ("codex", &codex::Codex),
];

pub fn open(
    provider: &AcpProvider,
    cwd: &Path,
    host: Arc<dyn Host>,
) -> Result<(Wire, &'static dyn Driver)> {
    let driver = DRIVERS
        .iter()
        .find(|(known, _)| *known == provider.driver)
        .map(|(_, driver)| *driver)
        .with_context(|| format!("{}: unknown driver `{}`", provider.name, provider.driver))?;
    Ok((driver.open(provider, cwd, host)?, driver))
}
