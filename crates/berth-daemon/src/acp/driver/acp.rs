use super::{antigravity, Driver};
use crate::acp::providers::AcpProvider;
use crate::acp::wire::{Host, LaunchSpec, ProfileLaunch, Wire};
use anyhow::Result;
use berth_core::{cli_profiles, AgentKind};
use std::path::Path;
use std::sync::Arc;

pub struct PassThrough;

impl Driver for PassThrough {
    fn requires_exact_resume(&self, provider: &AcpProvider) -> bool {
        AgentKind::of_provider(&provider.id) == AgentKind::Antigravity
    }

    fn open(&self, provider: &AcpProvider, cwd: &Path, host: Arc<dyn Host>) -> Result<Wire> {
        let family = AgentKind::of_provider(&provider.id);
        let home = cli_profiles::home(&provider.id);
        let mut args = provider.args.clone();
        if let Some(dir) = home.as_deref() {
            for arg in cli_profiles::arguments(family, dir) {
                args.push(
                    arg.into_string()
                        .map_err(|_| anyhow::anyhow!("Profile path is not valid UTF-8"))?,
                );
            }
        }
        let wire = host.spawn(LaunchSpec {
            program: provider.command.clone(),
            args,
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
            profile: home.map(|home| ProfileLaunch::Cli(family, home)),
        })?;
        Ok(if family == AgentKind::Antigravity {
            antigravity::steering(wire)
        } else {
            wire
        })
    }
}
