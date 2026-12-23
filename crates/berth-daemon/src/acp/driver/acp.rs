use super::{antigravity, Driver};
use crate::acp::providers::AcpProvider;
use crate::acp::wire::{Host, LaunchSpec, ProfileLaunch, Wire};
use anyhow::Result;
use berth_core::{cli_profiles, AgentKind};
use std::path::{Path, PathBuf};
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
        let mut env = Vec::new();
        if family == AgentKind::Antigravity {
            env.push(("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into()));
        }
        let settings_path = if family == AgentKind::Antigravity {
            home.as_deref()
                .map(|dir| cli_profiles::antigravity_data_dir(dir).join("settings.json"))
                .or_else(|| {
                    berth_core::env::non_empty("GEMINI_HOME")
                        .map(PathBuf::from)
                        .or_else(|| berth_core::env::home_dir().map(|h| h.join(".gemini")))
                        .map(|base| cli_profiles::antigravity_data_dir(&base).join("settings.json"))
                })
        } else {
            None
        };
        let wire = host.spawn(LaunchSpec {
            program: provider.command.clone(),
            args,
            cwd: cwd.to_path_buf(),
            env,
            profile: home.map(|home| ProfileLaunch::Cli(family, home)),
            shell_env_args: None,
        })?;
        Ok(if family == AgentKind::Antigravity {
            antigravity::steering(wire, settings_path)
        } else {
            wire
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::wire::{Process, WireIn};
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    struct DummyProcess;
    impl Process for DummyProcess {
        fn kill(&self) {}
        fn stderr_tail(&self) -> Vec<String> {
            Vec::new()
        }
    }

    struct CaptureHost {
        env: Mutex<Vec<(String, String)>>,
    }

    impl Host for CaptureHost {
        fn spawn(&self, spec: LaunchSpec) -> Result<Wire> {
            *self.env.lock().unwrap() = spec.env;
            let (_in_tx, inbound) = mpsc::unbounded_channel::<WireIn>();
            let (outbound, _out_rx) = mpsc::unbounded_channel::<String>();
            Ok(Wire {
                inbound,
                outbound,
                process: Arc::new(DummyProcess),
            })
        }
    }

    #[tokio::test]
    async fn antigravity_launch_disables_auto_update() {
        let host = Arc::new(CaptureHost {
            env: Mutex::new(Vec::new()),
        });
        let provider = AcpProvider {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            command: "agy".into(),
            args: vec!["acp".into()],
            driver: "acp".into(),
            enabled: true,
        };
        let _ = PassThrough
            .open(&provider, Path::new("."), host.clone())
            .unwrap();
        assert!(host
            .env
            .lock()
            .unwrap()
            .contains(&("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into())));
    }
}
