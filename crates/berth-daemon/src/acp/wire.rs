use anyhow::{Context, Result};
use berth_core::platform::{self, NoWindow};
use berth_core::AgentId;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

const STDERR_LINES_KEPT: usize = 200;
const LOG_BYTES_KEPT: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub enum WireIn {
    Line { text: String, read_at: Instant },
    Exited(Option<i32>),
}

impl WireIn {
    pub fn line(text: String) -> Self {
        Self::Line {
            text,
            read_at: Instant::now(),
        }
    }
}

pub struct Wire {
    pub inbound: mpsc::UnboundedReceiver<WireIn>,
    pub outbound: mpsc::UnboundedSender<String>,
    pub process: Arc<dyn Process>,
}

pub trait Process: Send + Sync {
    fn kill(&self);
    fn stderr_tail(&self) -> Vec<String>;
    fn pid(&self) -> Option<u32> {
        None
    }
    fn role_process_group(&self) -> Option<crate::pty::kill::ProcessGroup> {
        None
    }
}

pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub profile: Option<ProfileLaunch>,
    /// Arguments that make the CLI hand the Agent's variables on to the shells
    /// it runs, for a CLI that may not pass its own environment through.
    pub shell_env_args: Option<fn(&AgentId) -> Vec<String>>,
}

pub enum ProfileLaunch {
    Claude(PathBuf),
    Codex(PathBuf),
    Cli(berth_core::AgentKind, PathBuf),
}

pub(crate) struct WithEnvHost {
    inner: Arc<dyn Host>,
    env: Vec<(String, String)>,
}

impl WithEnvHost {
    pub(crate) fn new(inner: Arc<dyn Host>, env: Vec<(String, String)>) -> Self {
        Self { inner, env }
    }
}

impl Host for WithEnvHost {
    fn spawn(&self, mut spec: LaunchSpec) -> Result<Wire> {
        spec.env.extend(self.env.iter().cloned());
        self.inner.spawn(spec)
    }

    fn claude_config_dir(&self) -> Option<PathBuf> {
        self.inner.claude_config_dir()
    }

    fn permission_mode(&self) -> Option<&'static str> {
        self.inner.permission_mode()
    }
}

pub trait Host: Send + Sync {
    fn spawn(&self, spec: LaunchSpec) -> Result<Wire>;

    fn claude_config_dir(&self) -> Option<PathBuf> {
        None
    }

    fn permission_mode(&self) -> Option<&'static str> {
        None
    }
}

pub(crate) type Stop = Box<dyn Fn() + Send + Sync>;

#[derive(Debug)]
pub struct SpawnFailed(String);

impl std::fmt::Display for SpawnFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SpawnFailed {}

pub struct DaemonHost {
    pub agent: AgentId,
}

type StderrTail = Arc<Mutex<VecDeque<String>>>;

struct StdioProcess {
    pid: Option<u32>,
    stderr: StderrTail,
    stop: Option<Stop>,
    role_group: Option<crate::pty::kill::ProcessGroup>,
}

impl Process for StdioProcess {
    fn kill(&self) {
        if let Some(stop) = &self.stop {
            stop();
        }
        if let Some(group) = &self.role_group {
            group.kill_all();
            return;
        }
        if let Some(pid) = self.pid {
            if let Err(error) = platform::kill_process_tree(pid) {
                tracing::debug!(pid, error, "ACP agent kill failed");
            }
        }
    }

    fn stderr_tail(&self) -> Vec<String> {
        self.stderr.lock().unwrap().iter().cloned().collect()
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn role_process_group(&self) -> Option<crate::pty::kill::ProcessGroup> {
        self.role_group.clone()
    }
}

impl Host for DaemonHost {
    fn spawn(&self, spec: LaunchSpec) -> Result<Wire> {
        let program = platform::resolve_program(&spec.program)
            .with_context(|| format!("`{}` is not installed", spec.program))?;
        let (program, lead) = super::shim::unwrap(program);
        let mut command = Command::new(&program);
        command.args(&lead).args(&spec.args).current_dir(&spec.cwd);
        if let Some(shell_env_args) = spec.shell_env_args {
            command.args(shell_env_args(&self.agent));
        }
        for name in berth_core::env::AGENT_SESSION_VARS
            .iter()
            .chain(berth_core::env::HOST_AGENT_SESSION_VARS)
        {
            command.env_remove(name);
        }
        let leased = crate::model_access::leased_env(&self.agent);
        if !leased.is_empty() {
            for name in crate::model_access::LEASE_REPLACED_VARS {
                command.env_remove(name);
            }
        }
        let is_role = spec
            .env
            .iter()
            .any(|(key, _)| key == crate::role_run::ROLE_VAR);
        command.envs(spec.env);
        if let Some(ProfileLaunch::Claude(dir)) = spec.profile.as_ref() {
            anyhow::ensure!(
                leased.is_empty(),
                "A Claude account cannot run with a model access lease"
            );
            configure_claude_profile(
                &mut command,
                dir,
                berth_core::claude_profiles::shared_config_dir().as_deref(),
            )?;
        } else if let Some(ProfileLaunch::Codex(dir)) = spec.profile.as_ref() {
            anyhow::ensure!(
                leased.is_empty(),
                "A Codex account cannot run with a model access lease"
            );
            let shared = berth_core::codex_profiles::default_home()
                .context("The shared Codex home is unavailable")?;
            let home = berth_core::codex_profiles::prepare(&shared, dir)
                .context("Could not prepare the Codex account")?;
            for name in berth_core::codex_profiles::AUTH_ENV {
                command.env_remove(name);
            }
            command
                .env(berth_core::codex_profiles::HOME_ENV, &home)
                .env(berth_core::codex_profiles::SQLITE_ENV, home.join("sqlite"));
        } else if let Some(ProfileLaunch::Cli(family, dir)) = spec.profile.as_ref() {
            anyhow::ensure!(
                leased.is_empty(),
                "A CLI profile cannot run with a model access lease"
            );
            configure_cli_profile(
                &mut command,
                *family,
                dir,
                berth_core::cli_profiles::shared_home(*family).as_deref(),
            )?;
        } else {
            command.envs(leased);
        }
        command.env(berth_core::env::AGENT_ID, &self.agent.0);
        pipe(command, &self.agent, &program, None, is_role)
    }
}

pub(crate) fn pipe(
    mut command: Command,
    agent: &AgentId,
    program: &Path,
    stop: Option<Stop>,
    is_role: bool,
) -> Result<Wire> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .no_window();
    platform::lead_process_tree(&mut command);
    let (mut child, role_group) = spawn_stdio(&mut command, is_role).map_err(|error| {
        anyhow::Error::new(SpawnFailed(format!("start {}: {error}", program.display())))
    })?;
    let stdin = child.stdin.take().context("agent stdin")?;
    let stdout = child.stdout.take().context("agent stdout")?;
    let stderr = child.stderr.take().context("agent stderr")?;
    let process = Arc::new(StdioProcess {
        pid: child.id(),
        stderr: Default::default(),
        stop,
        role_group,
    });
    let (inbound_tx, inbound) = mpsc::unbounded_channel();
    let (outbound, outbound_rx) = mpsc::unbounded_channel();
    let log = berth_core::paths::acp_log_path(&agent.0);
    tokio::spawn(write_stdin(stdin, outbound_rx));
    tokio::spawn(read_stderr(stderr, process.stderr.clone(), open_log(&log)));
    tokio::spawn(read_stdout(stdout, child, inbound_tx));
    Ok(Wire {
        inbound,
        outbound,
        process,
    })
}

fn spawn_stdio(
    command: &mut Command,
    is_role: bool,
) -> std::io::Result<(Child, Option<crate::pty::kill::ProcessGroup>)> {
    #[cfg(windows)]
    if is_role {
        return super::windows_role::spawn(command);
    }
    let child = command.spawn()?;
    let group = is_role
        .then(|| crate::pty::kill::ProcessGroup::claim(child.id()))
        .filter(crate::pty::kill::ProcessGroup::supports_fence);
    Ok((child, group))
}

fn open_log(path: &Path) -> Option<std::fs::File> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::File::create(path).ok()
}

async fn write_stdin(mut stdin: ChildStdin, mut lines: mpsc::UnboundedReceiver<String>) {
    while let Some(mut line) = lines.recv().await {
        line.push('\n');
        let written = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        }
        .await;
        if written.is_err() {
            return;
        }
    }
}

async fn read_stderr(stderr: ChildStderr, tail: StderrTail, mut log: Option<std::fs::File>) {
    let mut lines = BufReader::new(stderr).lines();
    let mut logged = 0usize;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(file) = log.as_mut() {
            use std::io::Write;
            logged += line.len() + 1;
            if logged > LOG_BYTES_KEPT || writeln!(file, "{line}").is_err() {
                log = None;
            }
        }
        let mut tail = tail.lock().unwrap();
        if tail.len() == STDERR_LINES_KEPT {
            tail.pop_front();
        }
        tail.push_back(line);
    }
}

async fn read_stdout(
    stdout: ChildStdout,
    mut child: Child,
    inbound: mpsc::UnboundedSender<WireIn>,
) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let _ = inbound.send(WireIn::line(line));
    }
    let code = child.wait().await.ok().and_then(|s| s.code());
    let _ = inbound.send(WireIn::Exited(code));
}

fn configure_claude_profile(
    command: &mut Command,
    dir: &Path,
    shared: Option<&Path>,
) -> Result<()> {
    anyhow::ensure!(
        dir.is_dir(),
        "Sign in to this Claude account before starting a session"
    );
    for name in berth_core::claude_profiles::AUTH_ENV {
        command.env_remove(name);
    }
    let settings = berth_core::claude_profiles::gateway_settings(dir)
        .context("Configure the Claude gateway profile before starting a session")?;
    if let Some(source) = shared {
        berth_core::claude_profiles::refresh_shared_config(source, dir)
            .context("Could not load shared Claude settings for the profile")?;
    }
    if let Some(settings) = settings {
        command.arg("--settings").arg(settings);
    }
    command.env("CLAUDE_CONFIG_DIR", dir);
    Ok(())
}

fn configure_cli_profile(
    command: &mut Command,
    family: berth_core::AgentKind,
    dir: &Path,
    shared: Option<&Path>,
) -> Result<()> {
    berth_core::cli_profiles::prepare(family, dir).context("Could not prepare the CLI profile")?;
    if let Some(source) = shared {
        berth_core::cli_profiles::refresh_shared_config(family, source, dir)
            .context("Could not load shared settings for the CLI profile")?;
    }
    for name in berth_core::cli_profiles::auth_env(family) {
        command.env_remove(name);
    }
    command.envs(berth_core::cli_profiles::profile_env(family, dir));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[tokio::test]
    async fn the_spawned_cli_gets_the_args_that_name_its_agent_to_its_shells() {
        let cwd = tempfile::tempdir().unwrap();
        let host = DaemonHost {
            agent: AgentId("01SHELLENV".into()),
        };
        let mut wire = host
            .spawn(LaunchSpec {
                program: "node".into(),
                args: vec![
                    "-e".into(),
                    "console.log(JSON.stringify(process.argv.slice(1)))".into(),
                    "--".into(),
                ],
                cwd: cwd.path().to_path_buf(),
                env: Vec::new(),
                profile: None,
                shell_env_args: Some(crate::codex_server::shell_env_args),
            })
            .unwrap();
        let Some(WireIn::Line { text, .. }) = wire.inbound.recv().await else {
            panic!("no argv line");
        };
        let argv: Vec<String> = serde_json::from_str(&text).unwrap();
        assert!(
            argv.windows(2).any(|pair| pair
                == [
                    "-c",
                    "shell_environment_policy.set.BERTH_AGENT_ID='01SHELLENV'"
                ]),
            "{argv:?}"
        );
    }

    #[test]
    fn claude_account_and_gateway_profiles_both_inherit_shared_config_and_mcp_servers() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join(".claude");
        let account = root.path().join("account");
        let gateway = root.path().join("gateway-profile");
        std::fs::create_dir_all(source.join("skills")).unwrap();
        std::fs::create_dir(&account).unwrap();
        std::fs::create_dir_all(berth_core::claude_profiles::gateway_dir(&gateway)).unwrap();
        std::fs::write(
            source.join("settings.json"),
            r#"{"effortLevel":"high","env":{"ANTHROPIC_AUTH_TOKEN":"fixture-secret","SHARED":"1"}}"#,
        )
        .unwrap();
        std::fs::write(source.join("CLAUDE.md"), "Shared instructions").unwrap();
        std::fs::write(source.join("skills/a.md"), "skill").unwrap();
        std::fs::write(
            root.path().join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"personal@example.test"},"mcpServers":{"memory":{"command":"node"}}}"#,
        )
        .unwrap();
        std::fs::write(
            berth_core::claude_profiles::gateway_dir(&gateway).join("settings.json"),
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://gw.example.test","ANTHROPIC_AUTH_TOKEN":"fixture-gw"}}"#,
        )
        .unwrap();

        let mut account_cmd = Command::new("claude");
        configure_claude_profile(&mut account_cmd, &account, Some(&source)).unwrap();
        let account_args: Vec<&OsStr> = account_cmd.as_std().get_args().collect();
        assert!(!account_args.iter().any(|arg| *arg == "--settings"));
        assert_eq!(
            std::fs::read_to_string(account.join("CLAUDE.md")).unwrap(),
            "Shared instructions"
        );
        assert_eq!(
            std::fs::read_to_string(account.join("skills/a.md")).unwrap(),
            "skill"
        );
        let account_state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(account.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(account_state["mcpServers"]["memory"]["command"], "node");
        assert!(account_state.get("oauthAccount").is_none());

        let mut gateway_cmd = Command::new("claude");
        configure_claude_profile(&mut gateway_cmd, &gateway, Some(&source)).unwrap();
        let gateway_args: Vec<&OsStr> = gateway_cmd.as_std().get_args().collect();
        assert!(gateway_args.iter().any(|arg| *arg == "--settings"));
        let gateway_state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(gateway.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(gateway_state["mcpServers"]["memory"]["command"], "node");
        assert!(gateway_state.get("oauthAccount").is_none());
    }

    #[test]
    fn cli_profile_launch_refreshes_shared_config_for_antigravity_and_grok() {
        let root = tempfile::tempdir().unwrap();
        let agy_source = root.path().join("shared-gemini");
        let agy_profile = root.path().join("agy-profile");
        std::fs::create_dir_all(agy_source.join("config")).unwrap();
        std::fs::write(
            agy_source.join("config/mcp_config.json"),
            r#"{"mcpServers":{"memory":{"command":"node"}}}"#,
        )
        .unwrap();

        let mut agy_cmd = Command::new("agy");
        configure_cli_profile(
            &mut agy_cmd,
            berth_core::AgentKind::Antigravity,
            &agy_profile,
            Some(&agy_source),
        )
        .unwrap();
        assert!(agy_profile.join("config/mcp_config.json").is_file());

        let grok_source = root.path().join("shared-grok");
        let grok_profile = root.path().join("grok-profile");
        std::fs::create_dir_all(&grok_source).unwrap();
        std::fs::write(
            grok_source.join("config.toml"),
            "[mcp_servers.memory]\ncommand = \"node\"\n",
        )
        .unwrap();

        let mut grok_cmd = Command::new("grok");
        configure_cli_profile(
            &mut grok_cmd,
            berth_core::AgentKind::Grok,
            &grok_profile,
            Some(&grok_source),
        )
        .unwrap();
        assert!(grok_profile.join("config.toml").is_file());
    }
}
