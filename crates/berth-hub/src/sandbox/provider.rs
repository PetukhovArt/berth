use anyhow::{anyhow, bail, Context, Result};
use berth_core::env;
use berth_core::platform::{owner_only, resolve_program, NoWindow};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use url::Url;

const CREATE_TIMEOUT: Duration = Duration::from_secs(300);
const DESTROY_TIMEOUT: Duration = Duration::from_secs(120);
const ERROR_MAX: usize = 2000;
const REDACTED: &str = "<redacted>";

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SandboxProvider {
    pub(crate) id: String,
    pub(crate) hub_url: String,
    pub(crate) image: String,
    pub(crate) create: Vec<String>,
    pub(crate) destroy: Vec<String>,
    #[serde(default)]
    pub(crate) env: Vec<String>,
    #[serde(default = "max_minutes")]
    pub(crate) max_minutes: u32,
    #[serde(default = "max_live")]
    pub(crate) max_live: u32,
    #[serde(default = "boot_seconds")]
    pub(crate) boot_seconds: u32,
    #[serde(default)]
    pub(crate) images: BTreeMap<String, String>,
}

fn max_minutes() -> u32 {
    60
}

fn max_live() -> u32 {
    2
}

fn boot_seconds() -> u32 {
    300
}

pub(crate) struct Boot<'a> {
    pub(crate) machine: &'a str,
    pub(crate) token: &'a str,
    pub(crate) image: &'a str,
    pub(crate) deadline_ms: i64,
}

#[derive(Clone, Default)]
pub(crate) struct Sandboxes {
    pub(crate) providers: Vec<SandboxProvider>,
    pub(crate) env_dir: PathBuf,
}

impl Sandboxes {
    pub(crate) fn beside(db: &Path, providers: Vec<SandboxProvider>) -> Self {
        let mut name = db.file_stem().unwrap_or_default().to_owned();
        name.push(".sandbox");
        Self {
            providers,
            env_dir: db.with_file_name(name),
        }
    }

    pub(crate) fn provider(&self, id: &str) -> Option<&SandboxProvider> {
        self.providers.iter().find(|p| p.id == id)
    }

    pub(crate) fn sweep_env_files(&self) {
        let _ = std::fs::remove_dir_all(&self.env_dir);
    }
}

pub(crate) fn checked(providers: Vec<SandboxProvider>) -> Result<Vec<SandboxProvider>> {
    let mut seen = Vec::new();
    for p in &providers {
        let well_formed = !p.id.is_empty()
            && p.id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
        if !well_formed {
            bail!(
                "[[sandbox]] id `{}` must be lowercase letters, digits, - or _",
                p.id
            );
        }
        if seen.contains(&&p.id) {
            bail!("two [[sandbox]] entries have the id `{}`", p.id);
        }
        seen.push(&p.id);
        let url = Url::parse(&p.hub_url)
            .with_context(|| format!("[[sandbox]] `{}`: hub_url is not a URL", p.id))?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("[[sandbox]] `{}`: hub_url must be http or https", p.id);
        }
        if p.create.is_empty() || p.destroy.is_empty() {
            bail!(
                "[[sandbox]] `{}`: create and destroy each need a command",
                p.id
            );
        }
        if p.max_minutes == 0 || p.max_live == 0 {
            bail!(
                "[[sandbox]] `{}`: max_minutes and max_live are at least 1",
                p.id
            );
        }
    }
    Ok(providers)
}

pub(crate) fn scrub(text: &str, secrets: &[String]) -> String {
    let mut out = text.trim().to_owned();
    for secret in secrets.iter().filter(|s| s.len() >= 4) {
        out = out.replace(secret.as_str(), REDACTED);
    }
    if out.len() > ERROR_MAX {
        let mut end = ERROR_MAX;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

struct Rendered<'a> {
    machine: &'a str,
    image: &'a str,
    env_file: &'a str,
    handle: &'a str,
    minutes: u32,
}

fn render(template: &[String], with: &Rendered) -> Vec<String> {
    template
        .iter()
        .map(|arg| {
            arg.replace("{machine}", with.machine)
                .replace("{image}", with.image)
                .replace("{env_file}", with.env_file)
                .replace("{handle}", with.handle)
                .replace("{minutes}", &with.minutes.to_string())
        })
        .collect()
}

async fn run(
    argv: &[String],
    vars: &[(String, String)],
    timeout: Duration,
    secrets: &[String],
) -> Result<String> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| anyhow!("the command is empty"))?;
    let program = resolve_program(program).unwrap_or_else(|| PathBuf::from(program));
    let mut cmd = Command::new(&program);
    cmd.args(args)
        .envs(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd.no_window();
    let child = cmd
        .spawn()
        .with_context(|| format!("cannot run `{}`", program.display()))?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| anyhow!("`{}` ran past {}s", program.display(), timeout.as_secs()))??;
    if !out.status.success() {
        bail!(
            "`{}` failed ({}): {}",
            program.display(),
            out.status,
            scrub(&String::from_utf8_lossy(&out.stderr), secrets)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl SandboxProvider {
    pub(crate) fn image_for(&self, workspace: Option<&str>) -> String {
        workspace
            .and_then(|w| self.images.get(w))
            .unwrap_or(&self.image)
            .clone()
    }

    fn bootstrap(&self, boot: &Boot) -> Result<Vec<(String, String)>> {
        let mut vars = vec![
            (env::SANDBOX.to_owned(), self.id.clone()),
            (env::MACHINE_ID.to_owned(), boot.machine.to_owned()),
            (
                env::SANDBOX_DEADLINE.to_owned(),
                boot.deadline_ms.to_string(),
            ),
            (env::HUB_URL.to_owned(), self.hub_url.clone()),
            (env::HUB_TOKEN.to_owned(), boot.token.to_owned()),
        ];
        for name in &self.env {
            let value = std::env::var(name).with_context(|| {
                format!(
                    "[[sandbox]] `{}`: the environment variable {name} is not set on the hub",
                    self.id
                )
            })?;
            vars.push((name.clone(), value));
        }
        if let Some((name, _)) = vars
            .iter()
            .find(|(_, v)| v.contains(|c: char| c == '\n' || c == '\r'))
        {
            bail!("{name} holds a line break, which an env file cannot carry");
        }
        Ok(vars)
    }

    fn secrets(&self, vars: &[(String, String)]) -> Vec<String> {
        vars.iter()
            .filter(|(k, _)| k == env::HUB_TOKEN || self.env.contains(k))
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub(crate) async fn create(&self, env_dir: &Path, boot: &Boot<'_>) -> Result<Option<String>> {
        let vars = self.bootstrap(boot)?;
        let secrets = self.secrets(&vars);
        std::fs::create_dir_all(env_dir)
            .with_context(|| format!("cannot create {}", env_dir.display()))?;
        let env_file = env_dir.join(format!("{}.env", boot.machine));
        let text: String = vars.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        owner_only(&mut options);
        options
            .open(&env_file)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .with_context(|| format!("cannot write {}", env_file.display()))?;
        let argv = render(
            &self.create,
            &Rendered {
                machine: boot.machine,
                image: boot.image,
                env_file: &env_file.to_string_lossy(),
                handle: "",
                minutes: self.max_minutes,
            },
        );
        let created = run(&argv, &vars, CREATE_TIMEOUT, &secrets).await;
        let _ = std::fs::remove_file(&env_file);
        Ok(created?
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned))
    }

    pub(crate) async fn destroy(&self, machine: &str, handle: Option<&str>) -> Result<()> {
        let argv = render(
            &self.destroy,
            &Rendered {
                machine,
                image: &self.image,
                env_file: "",
                handle: handle.unwrap_or(""),
                minutes: self.max_minutes,
            },
        );
        let secrets = self
            .env
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .collect::<Vec<_>>();
        run(&argv, &[], DESTROY_TIMEOUT, &secrets).await?;
        Ok(())
    }
}
