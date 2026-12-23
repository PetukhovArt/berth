use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::machines::Isolation;
use berth_core::platform::{self, NoWindow};
use berth_core::{AgentId, AgentKind, EntityId, ProjectId, Worktree, WorktreeId};

use crate::acp::providers;
use crate::acp::wire::{self, DaemonHost, Host, LaunchSpec, Wire};
use crate::acp::ChatLaunch;
use crate::config::{
    Config, CONTAINER_NETWORK_NONE, CONTAINER_RUNTIME_AUTO, CONTAINER_RUNTIME_OFF,
};
use crate::registry::Daemon;
use crate::store::Store;

const RUNTIMES: [&str; 2] = ["docker", "podman"];
const ISOLATED: &str = "isolated";
const CHECKOUT: &str = "checkout";
const HOME: &str = "home";
const NETWORK: &str = "berth-agents";
const NO_NETWORK: &str = "none";
const NAME_PREFIX: &str = "berth-";
const MACHINE_LABEL: &str = "berth.machine";
const PIDS_LIMIT: u32 = 512;
const BYPASS_PERMISSIONS: &str = "bypassPermissions";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub runtime: PathBuf,
    pub image: String,
    pub user: String,
}

pub(crate) fn offer(config: &Config) -> std::result::Result<Offer, String> {
    let user = platform::container_user().ok_or_else(|| {
        "berth runs no container Agents on this OS: install berth in a WSL2 distro with Docker and register that as its own Machine".to_owned()
    })?;
    let runtime = match config.container_runtime.trim() {
        CONTAINER_RUNTIME_OFF => return Err("`container_runtime` is `off`".to_owned()),
        "" | CONTAINER_RUNTIME_AUTO => platform::container_runtime(&RUNTIMES),
        named => platform::container_runtime(&[named]),
    }
    .ok_or_else(|| {
        format!(
            "no container runtime on PATH for `container_runtime` `{}`",
            config.container_runtime
        )
    })?;
    let image = config
        .container_image
        .as_deref()
        .map(str::trim)
        .filter(|image| !image.is_empty())
        .ok_or_else(|| "`container_image` is not set".to_owned())?
        .to_owned();
    Ok(Offer {
        runtime,
        image,
        user,
    })
}

fn isolated_root() -> PathBuf {
    berth_core::paths::data_dir().join(ISOLATED)
}

fn isolated_dir(agent: &AgentId) -> PathBuf {
    isolated_root().join(agent.as_str())
}

fn checkout_of(agent: &AgentId) -> PathBuf {
    isolated_dir(agent).join(CHECKOUT)
}

fn home_of(agent: &AgentId) -> PathBuf {
    isolated_dir(agent).join(HOME)
}

fn claude_dir(home: &Path) -> PathBuf {
    home.join(".claude")
}

fn container_name(agent: &AgentId) -> String {
    format!("{NAME_PREFIX}{}", agent.as_str().to_ascii_lowercase())
}

fn network_of(setting: &str) -> &'static str {
    if setting.trim() == CONTAINER_NETWORK_NONE {
        NO_NETWORK
    } else {
        NETWORK
    }
}

fn program_in_image(program: &str) -> String {
    Path::new(program)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_owned())
}

struct RunLine<'a> {
    agent: &'a AgentId,
    machine: &'a str,
    offer: &'a Offer,
    network: &'static str,
    memory: Option<&'a str>,
    checkout: &'a Path,
    home: &'a Path,
    passed: &'a [String],
}

fn run_args(line: &RunLine, spec: &LaunchSpec) -> Vec<String> {
    let mount = |dir: &Path| format!("{0}:{0}", dir.display());
    let mut args: Vec<String> = ["run", "-i", "--rm", "--init"]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
    args.extend([
        "--name".to_owned(),
        container_name(line.agent),
        "--label".to_owned(),
        format!("{MACHINE_LABEL}={}", line.machine),
        "--user".to_owned(),
        line.offer.user.clone(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--security-opt".to_owned(),
        "no-new-privileges".to_owned(),
        "--pids-limit".to_owned(),
        PIDS_LIMIT.to_string(),
        "--network".to_owned(),
        line.network.to_owned(),
        "--volume".to_owned(),
        mount(line.checkout),
        "--volume".to_owned(),
        mount(line.home),
        "--workdir".to_owned(),
        spec.cwd.display().to_string(),
        "--env".to_owned(),
        format!("HOME={}", line.home.display()),
        "--env".to_owned(),
        format!("CLAUDE_CONFIG_DIR={}", claude_dir(line.home).display()),
        "--env".to_owned(),
        format!("CODEX_HOME={}", line.home.join(".codex").display()),
    ]);
    if let Some(memory) = line.memory {
        args.extend(["--memory".to_owned(), memory.to_owned()]);
    }
    for (name, value) in &spec.env {
        args.extend(["--env".to_owned(), format!("{name}={value}")]);
    }
    for name in line.passed {
        args.extend(["--env".to_owned(), name.clone()]);
    }
    args.push(line.offer.image.clone());
    args.push(program_in_image(&spec.program));
    args.extend(spec.args.iter().cloned());
    args
}

fn remove_container(runtime: &Path, name: &str) {
    let mut command = std::process::Command::new(runtime);
    command
        .args(["rm", "--force", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .no_window();
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(error) => {
            tracing::debug!(container = name, %error, "removing an Agent's container failed")
        }
    }
}

pub(crate) struct ContainerHost {
    agent: AgentId,
    machine: String,
    offer: Offer,
    network: &'static str,
    memory: Option<String>,
    pass: Vec<String>,
    unattended: bool,
}

impl Host for ContainerHost {
    fn spawn(&self, spec: LaunchSpec) -> Result<Wire> {
        anyhow::ensure!(
            spec.profile.is_none(),
            "A local Claude account cannot run in a container"
        );
        let home = home_of(&self.agent);
        let checkout = checkout_of(&self.agent);
        std::fs::create_dir_all(claude_dir(&home))
            .with_context(|| format!("create {}", home.display()))?;
        let leased = crate::model_access::leased_env(&self.agent);
        let mut passed: Vec<(String, String)> = self
            .pass
            .iter()
            .map(|name| name.trim())
            .filter(|name| {
                leased.is_empty() || !crate::model_access::LEASE_REPLACED_VARS.contains(name)
            })
            .filter_map(|name| berth_core::env::non_empty(name).map(|v| (name.to_owned(), v)))
            .collect();
        passed.extend(leased);
        let names: Vec<String> = passed.iter().map(|(name, _)| name.clone()).collect();
        let args = run_args(
            &RunLine {
                agent: &self.agent,
                machine: &self.machine,
                offer: &self.offer,
                network: self.network,
                memory: self.memory.as_deref(),
                checkout: &checkout,
                home: &home,
                passed: &names,
            },
            &spec,
        );
        let name = container_name(&self.agent);
        let _ = std::process::Command::new(&self.offer.runtime)
            .args(["rm", "--force", name.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .no_window()
            .status();
        let mut command = tokio::process::Command::new(&self.offer.runtime);
        command.args(&args).current_dir(&checkout).envs(passed);
        let runtime = self.offer.runtime.clone();
        let stop: wire::Stop = Box::new(move || remove_container(&runtime, &name));
        wire::pipe(command, &self.agent, &self.offer.runtime, Some(stop), false)
    }

    fn claude_config_dir(&self) -> Option<PathBuf> {
        Some(claude_dir(&home_of(&self.agent)))
    }

    fn permission_mode(&self) -> Option<&'static str> {
        self.unattended.then_some(BYPASS_PERMISSIONS)
    }
}

struct SandboxHost(DaemonHost);

impl Host for SandboxHost {
    fn spawn(&self, spec: LaunchSpec) -> Result<Wire> {
        self.0.spawn(spec)
    }

    fn permission_mode(&self) -> Option<&'static str> {
        Some(BYPASS_PERMISSIONS)
    }
}

pub(crate) fn host_for(store: &Store, agent: &AgentId) -> Result<Arc<dyn Host>> {
    let placed = crate::machine_work::isolation_of(store, agent).filter(|(isolation, _)| {
        *isolation != Isolation::Sandbox || crate::sandbox_run::mode().is_none()
    });
    let unattended = match placed {
        None | Some((Isolation::Host, _)) => {
            let host = DaemonHost {
                agent: agent.clone(),
            };
            if crate::sandbox_run::mode().is_some() {
                return Ok(Arc::new(SandboxHost(host)));
            }
            return Ok(Arc::new(host));
        }
        Some((Isolation::Container, unattended)) => unattended,
        Some((Isolation::Sandbox, _)) => {
            bail!("this Machine runs no Agents in `sandbox` isolation")
        }
    };
    let config = Config::load();
    let offer = offer(&config).map_err(|why| {
        anyhow!("this Agent runs in a container and this Machine offers none now: {why}")
    })?;
    Ok(Arc::new(ContainerHost {
        agent: agent.clone(),
        machine: crate::machines::machine_id(store)?,
        offer,
        network: network_of(&config.container_network),
        memory: config
            .container_memory
            .clone()
            .filter(|memory| !memory.trim().is_empty()),
        pass: config.container_env.clone(),
        unattended,
    }))
}

pub(crate) fn refuse_move(store: &Store, agent: &AgentId) -> Result<()> {
    if matches!(
        crate::machine_work::isolation_of(store, agent),
        Some((Isolation::Container, _))
    ) {
        bail!(
            "this Agent runs in a container on its own checkout: it does not move to another worktree or into a terminal"
        );
    }
    Ok(())
}

async fn output(program: &Path, args: &[&str]) -> Result<String> {
    let out = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .no_window()
        .output()
        .await
        .with_context(|| format!("run {}", program.display()))?;
    if !out.status.success() {
        bail!(
            "{} {}: {}",
            program.display(),
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn ensure_network(runtime: &Path, network: &str) -> Result<()> {
    if network != NETWORK
        || output(runtime, &["network", "inspect", NETWORK])
            .await
            .is_ok()
    {
        return Ok(());
    }
    let docker = runtime.file_stem().is_some_and(|stem| stem == "docker");
    let mut args = vec!["network", "create", "--driver", "bridge"];
    if docker {
        args.extend(["--opt", "com.docker.network.bridge.enable_icc=false"]);
    }
    args.push(NETWORK);
    output(runtime, &args).await.map(drop)
}

async fn make_checkout(
    agent: &AgentId,
    reference: &Path,
    remote: &str,
    branch: Option<&str>,
    base: Option<&str>,
) -> Result<(PathBuf, String)> {
    let checkout = checkout_of(agent);
    let home = home_of(agent);
    tokio::fs::create_dir_all(claude_dir(&home))
        .await
        .with_context(|| format!("create {}", home.display()))?;
    let source = match remote.trim() {
        "" => reference.to_string_lossy().into_owned(),
        remote => remote.to_owned(),
    };
    let reference_arg = reference.to_string_lossy().into_owned();
    let target = checkout.to_string_lossy().into_owned();
    crate::git::git(
        &isolated_dir(agent),
        &[
            "clone",
            "--quiet",
            "--reference",
            &reference_arg,
            "--dissociate",
            "--",
            &source,
            &target,
        ],
    )
    .await
    .with_context(|| format!("cloning {source} for the container failed"))?;
    let branch = match branch.map(str::trim).filter(|b| !b.is_empty()) {
        Some(branch) => {
            if crate::git::git(&checkout, &["switch", "--quiet", branch])
                .await
                .is_err()
            {
                let start = base.map(|base| format!("origin/{base}"));
                let mut args = vec!["switch", "--quiet", "-c", branch];
                args.extend(start.as_deref());
                crate::git::git(&checkout, &args).await.with_context(|| {
                    format!("making branch {branch} in the container's checkout failed")
                })?;
            }
            branch.to_owned()
        }
        None => crate::git::git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await?
            .trim()
            .to_owned(),
    };
    Ok((checkout, branch))
}

pub(crate) struct CheckoutFrom<'a> {
    pub project: &'a ProjectId,
    pub remote: &'a str,
    pub branch: Option<&'a str>,
    pub base: Option<&'a str>,
}

fn remove_isolated(agent: &AgentId) {
    let dir = isolated_dir(agent);
    if let Err(error) = std::fs::remove_dir_all(&dir) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(dir = %dir.display(), %error, "removing an Agent's isolated checkout failed");
        }
    }
}

impl Daemon {
    pub(crate) async fn start_contained(
        self: &Arc<Self>,
        agent: AgentId,
        from: CheckoutFrom<'_>,
        name: String,
        kind: AgentKind,
        launch: ChatLaunch,
    ) -> Result<EntityId> {
        let config = Config::load();
        let offer = offer(&config)
            .map_err(|why| anyhow!("this Machine runs no container Agents: {why}"))?;
        let provider = providers::default_chat(&config.providers, kind).ok_or_else(|| {
            anyhow!(
                "{} has no chat in berth, and a container runs chat Agents only",
                kind.label()
            )
        })?;
        ensure_network(&offer.runtime, network_of(&config.container_network)).await?;
        let reference = self
            .store
            .get_project(from.project)?
            .context("the Project is gone from this Machine")?
            .repo_path;
        let made = make_checkout(&agent, &reference, from.remote, from.branch, from.base).await;
        let (checkout, branch) = match made {
            Ok(made) => made,
            Err(e) => {
                remove_isolated(&agent);
                return Err(e);
            }
        };
        let worktree = Worktree {
            id: WorktreeId::generate(),
            project_id: from.project.clone(),
            path: checkout,
            branch,
            is_main: false,
            sort_order: 0,
        };
        self.store.insert_worktree(&worktree)?;
        self.broadcast(berth_core::ServerEvent::EntityUpserted {
            entity: berth_core::Entity::Worktree(worktree.clone()),
        });
        let created = self
            .create_acp_agent_as(
                agent.clone(),
                worktree.id.clone(),
                name,
                &provider.id,
                true,
                launch,
            )
            .await;
        if created.is_err() {
            let _ = self.store.delete_worktree(&worktree.id);
            self.broadcast(berth_core::ServerEvent::EntityRemoved {
                id: EntityId::Worktree(worktree.id),
            });
            remove_isolated(&agent);
        }
        created
    }

    pub(crate) async fn clear_leftover_containers(self: Arc<Self>) {
        let config = Config::load();
        self.prune_isolated();
        let Ok(offer) = offer(&config) else {
            return;
        };
        let machine = match crate::machines::machine_id(&self.store) {
            Ok(machine) => machine,
            Err(e) => {
                tracing::warn!(error = %e, "reading this Machine's id failed");
                return;
            }
        };
        let filter = format!("label={MACHINE_LABEL}={machine}");
        let listed = match output(
            &offer.runtime,
            &["ps", "--all", "--quiet", "--filter", &filter],
        )
        .await
        {
            Ok(listed) => listed,
            Err(e) => {
                tracing::debug!(error = %e, "listing leftover Agent containers failed");
                return;
            }
        };
        let ids: Vec<&str> = listed.split_whitespace().collect();
        if ids.is_empty() {
            return;
        }
        let mut args = vec!["rm", "--force"];
        args.extend(ids);
        if let Err(e) = output(&offer.runtime, &args).await {
            tracing::warn!(error = %e, "removing leftover Agent containers failed");
        }
    }

    fn prune_isolated(&self) {
        let Ok(dirs) = std::fs::read_dir(isolated_root()) else {
            return;
        };
        for dir in dirs.flatten() {
            let agent = AgentId(dir.file_name().to_string_lossy().into_owned());
            let gone = matches!(self.store.get_agent(&agent), Ok(None));
            if gone {
                remove_isolated(&agent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_for<'a>(
        agent: &'a AgentId,
        offer: &'a Offer,
        checkout: &'a Path,
        home: &'a Path,
        passed: &'a [String],
    ) -> RunLine<'a> {
        RunLine {
            agent,
            machine: "mc-box",
            offer,
            network: NETWORK,
            memory: Some("2g"),
            checkout,
            home,
            passed,
        }
    }

    fn offer_of(image: &str) -> Offer {
        Offer {
            runtime: PathBuf::from("docker"),
            image: image.to_owned(),
            user: "1000:1000".to_owned(),
        }
    }

    #[test]
    fn the_run_line_mounts_only_this_agents_checkout_and_home() {
        let agent = AgentId("01AGENT".into());
        let offer = offer_of("berth-agent:1");
        let checkout = PathBuf::from("/data/isolated/01AGENT/checkout");
        let home = PathBuf::from("/data/isolated/01AGENT/home");
        let passed = vec!["ANTHROPIC_API_KEY".to_owned()];
        let spec = LaunchSpec {
            program: "/usr/local/bin/claude".into(),
            args: vec!["-p".into()],
            cwd: checkout.clone(),
            env: vec![("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "true".into())],
            profile: None,
            shell_env_args: None,
        };

        let args = run_args(&line_for(&agent, &offer, &checkout, &home, &passed), &spec);

        let mounts: Vec<&String> = args
            .iter()
            .zip(args.iter().skip(1))
            .filter(|(flag, _)| *flag == "--volume" || *flag == "-v" || *flag == "--mount")
            .map(|(_, value)| value)
            .collect();
        assert_eq!(
            mounts,
            vec![
                "/data/isolated/01AGENT/checkout:/data/isolated/01AGENT/checkout",
                "/data/isolated/01AGENT/home:/data/isolated/01AGENT/home",
            ],
            "{args:?}"
        );
        for flag in [
            "--cap-drop",
            "--security-opt",
            "--user",
            "--pids-limit",
            "--memory",
        ] {
            assert!(args.iter().any(|a| a == flag), "{flag} in {args:?}");
        }
        assert!(
            !args.iter().any(|a| a.contains("ANTHROPIC_API_KEY=")),
            "a secret's value travels on the command line: {args:?}"
        );
        assert!(args.iter().any(|a| a == "ANTHROPIC_API_KEY"), "{args:?}");
        let image_at = args.iter().position(|a| a == "berth-agent:1").unwrap();
        assert_eq!(args[image_at + 1], "claude", "the image's own program runs");
        assert_eq!(args[image_at + 2], "-p");
    }

    #[tokio::test]
    #[ignore = "needs docker and the image named in BERTH_TEST_AGENT_IMAGE (default debian:bookworm-slim)"]
    async fn a_container_agent_cannot_read_another_agents_checkout_or_home() {
        let image = std::env::var("BERTH_TEST_AGENT_IMAGE")
            .unwrap_or_else(|_| "debian:bookworm-slim".to_owned());
        let user = platform::container_user().expect("a unix host");
        let runtime = platform::container_runtime(&RUNTIMES).expect("docker or podman on PATH");
        let offer = Offer {
            runtime: runtime.clone(),
            image,
            user,
        };
        let root = tempfile::tempdir().unwrap();
        let dirs_of = |agent: &str| {
            let checkout = root.path().join(agent).join(CHECKOUT);
            let home = root.path().join(agent).join(HOME);
            std::fs::create_dir_all(&checkout).unwrap();
            std::fs::create_dir_all(&home).unwrap();
            (checkout, home)
        };
        let (other_checkout, other_home) = dirs_of("other");
        std::fs::write(other_checkout.join("secret.txt"), "other's code").unwrap();
        std::fs::write(other_home.join("token"), "other's token").unwrap();
        let (checkout, home) = dirs_of("mine");
        std::fs::write(checkout.join("mine.txt"), "my code").unwrap();
        let agent = AgentId(format!("test{}", std::process::id()));
        let probe = format!(
            "cat {}/mine.txt; cat {}/secret.txt || echo NO_CHECKOUT; cat {}/token || echo NO_HOME",
            checkout.display(),
            other_checkout.display(),
            other_home.display()
        );
        let spec = LaunchSpec {
            program: "sh".into(),
            args: vec!["-c".into(), probe],
            cwd: checkout.clone(),
            env: Vec::new(),
            profile: None,
            shell_env_args: None,
        };
        let mut line = line_for(&agent, &offer, &checkout, &home, &[]);
        line.network = NO_NETWORK;
        line.memory = None;

        let out = tokio::process::Command::new(&runtime)
            .args(run_args(&line, &spec))
            .stdin(Stdio::null())
            .output()
            .await
            .unwrap();

        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("my code"), "{said}");
        assert!(said.contains("NO_CHECKOUT"), "{said}");
        assert!(said.contains("NO_HOME"), "{said}");
        assert!(!said.contains("other's"), "{said}");
    }
}
