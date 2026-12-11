use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::platform::NoWindow;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::git::git;

const ORIGIN: &str = "origin";
const OPENED: &str = "opened";
const HANDED_BACK: &str = "handed_back";
const NOT_CONFIGURED: &str = "not_configured";
const CHECKS_FAILED: &str = "checks_failed";
const REPLIED: &str = "replied";
const CLI_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Forge {
    Github { project: String },
    Gitlab { project: String },
}

pub(crate) fn forge_of(remote: &str) -> Option<Forge> {
    let url = remote.trim();
    let url = url.strip_suffix(".git").unwrap_or(url);
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
            let (host, path) = rest.split_once('/')?;
            (host.split(':').next()?.to_owned(), path.to_owned())
        }
        None => {
            let rest = url.rsplit_once('@').map_or(url, |(_, r)| r);
            let (host, path) = rest.split_once(':')?;
            (host.to_owned(), path.to_owned())
        }
    };
    let project = path.trim_matches('/').to_owned();
    if host.is_empty() || !project.contains('/') {
        return None;
    }
    if host == "github.com" {
        return (project.split('/').count() == 2).then_some(Forge::Github { project });
    }
    Some(Forge::Gitlab { project })
}

fn tail(text: &str) -> String {
    let start = text.len().saturating_sub(2000);
    let start = (start..text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(text.len());
    text[start..].trim().to_owned()
}

struct Ran {
    ok: bool,
    stdout: String,
    out: String,
}

async fn run(program: &Path, pre: &[String], args: &[&str], dir: Option<&Path>) -> Result<Ran> {
    let mut command = Command::new(program);
    command
        .args(pre)
        .args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .no_window();
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let name = program.display();
    let output = tokio::time::timeout(CLI_TIMEOUT, command.output())
        .await
        .map_err(|_| anyhow!("`{name}` did not finish within {}s", CLI_TIMEOUT.as_secs()))?
        .with_context(|| format!("running `{name}`"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let out = format!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    Ok(Ran {
        ok: output.status.success(),
        stdout,
        out,
    })
}

fn program(name: &str) -> Result<PathBuf> {
    berth_core::platform::resolve_program(name)
        .ok_or_else(|| anyhow!("`{name}` is not on the PATH of the berth daemon"))
}

struct Process {
    program: PathBuf,
    args: Vec<String>,
}

fn review_process() -> Result<Option<Process>> {
    let command = crate::config::Config::load().review_process;
    let Some((first, rest)) = command.split_first() else {
        return Ok(None);
    };
    let program = match Path::new(first).is_absolute() {
        true => PathBuf::from(first),
        false => program(first)?,
    };
    Ok(Some(Process {
        program,
        args: rest.to_vec(),
    }))
}

async fn run_process(process: &Process, args: &[&str], dir: &Path) -> Result<Ran> {
    let ran = run(&process.program, &process.args, args, Some(dir)).await?;
    if !ran.ok {
        bail!("review_process {}: {}", args.join(" "), tail(&ran.out));
    }
    Ok(ran)
}

fn handback_outcome(iid: u64, stdout: &str) -> Result<Value> {
    let start = stdout.find('{').unwrap_or(0);
    let said: Value = serde_json::from_str(stdout[start..].trim()).with_context(|| {
        format!(
            "review_process handback {iid} --json printed no JSON: {}",
            tail(stdout)
        )
    })?;
    let outcome = match said["configured"].as_bool() {
        Some(false) => NOT_CONFIGURED,
        _ => HANDED_BACK,
    };
    Ok(json!({
        "outcome": outcome,
        "iid": iid,
        "round": said["round"],
        "max_rounds": said["maxRounds"],
        "output": said["lines"].as_array().map(|lines| {
            lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")
        }),
    }))
}

async fn branch_or_current(dir: &Path, branch: Option<&str>) -> Result<String> {
    match branch {
        Some(branch) => Ok(branch.to_owned()),
        None => Ok(git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await?
            .trim()
            .to_owned()),
    }
}

fn gitlab_iid(url: &str) -> Option<u64> {
    url.trim()
        .trim_end_matches('/')
        .rsplit_once("/merge_requests/")?
        .1
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

async fn gitlab_open(dir: &Path, branch: &str, to: &str) -> Result<Option<(u64, String)>> {
    let glab = program("glab")?;
    let args = [
        "mr",
        "list",
        "--source-branch",
        branch,
        "--target-branch",
        to,
        "-F",
        "json",
    ];
    let ran = run(&glab, &[], &args, Some(dir)).await?;
    if !ran.ok {
        bail!("glab mr list: {}", tail(&ran.out));
    }
    let start = ran.out.find('[').unwrap_or(0);
    let found: Value = serde_json::from_str(&ran.out[start..]).unwrap_or(Value::Null);
    Ok(found
        .as_array()
        .and_then(|all| all.first())
        .and_then(|mr| Some((mr["iid"].as_u64()?, mr["web_url"].as_str()?.to_owned()))))
}

async fn gitlab_create(
    dir: &Path,
    (branch, to): (&str, &str),
    (title, body): (&str, &str),
) -> Result<(u64, String)> {
    let glab = program("glab")?;
    let args = [
        "mr",
        "create",
        "--source-branch",
        branch,
        "--target-branch",
        to,
        "--title",
        title,
        "--description",
        body,
        "--yes",
    ];
    let ran = run(&glab, &[], &args, Some(dir)).await?;
    if !ran.ok {
        bail!("glab mr create: {}", tail(&ran.out));
    }
    let url = ran
        .out
        .split_whitespace()
        .find(|w| w.contains("/merge_requests/"))
        .ok_or_else(|| {
            anyhow!(
                "glab mr create printed no merge request: {}",
                tail(&ran.out)
            )
        })?;
    let iid = gitlab_iid(url).ok_or_else(|| anyhow!("no merge request number in `{url}`"))?;
    Ok((iid, url.to_owned()))
}

const MAX_TITLE_CHARS: usize = 255;

fn normalize_title(title: Option<&str>, fallback: &str) -> String {
    let raw = title
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fallback.to_owned());
    if raw.chars().count() <= MAX_TITLE_CHARS {
        return raw;
    }
    let limit = MAX_TITLE_CHARS - 1;
    let prefix: String = raw.chars().take(limit).collect();
    let trimmed = prefix
        .rsplit_once(' ')
        .filter(|(head, _)| head.chars().count() >= limit / 2)
        .map(|(head, _)| head)
        .unwrap_or(&prefix)
        .trim_end();
    format!("{trimmed}…")
}

pub(crate) async fn open(
    dir: &Path,
    branch: Option<&str>,
    to: &str,
    (title, body): (Option<&str>, Option<&str>),
) -> Result<Value> {
    let branch = branch_or_current(dir, branch).await?;
    if branch == to || branch == "HEAD" {
        bail!("the Worktree is on `{branch}`, not on a branch of its own");
    }
    let remote = git(dir, &["remote", "get-url", ORIGIN]).await?;
    let forge = forge_of(&remote).ok_or_else(|| {
        anyhow!(
            "`{}` is neither a GitHub nor a GitLab project",
            remote.trim()
        )
    })?;
    let refspec = format!("HEAD:refs/heads/{branch}");
    if let Err(e) = git(dir, &["push", "--force-with-lease", ORIGIN, &refspec]).await {
        return Ok(json!({ "outcome": CHECKS_FAILED, "error": tail(&e.to_string()) }));
    }
    let title = normalize_title(title, &branch);
    let body = body.unwrap_or_default();
    let merge_request = match &forge {
        Forge::Github { project } => {
            let hub = crate::tracker::github_dotcom().await?;
            let number = match hub.open_pull(project, &branch, to).await? {
                Some((number, _)) => number,
                None => {
                    hub.create_pull(project, (&branch, to), (&title, body))
                        .await?
                }
            };
            let url = format!("https://github.com/{project}/pull/{number}");
            json!({ "forge": "github", "project": project, "iid": number, "url": url })
        }
        Forge::Gitlab { project, .. } => {
            let (iid, url) = match gitlab_open(dir, &branch, to).await? {
                Some(found) => found,
                None => gitlab_create(dir, (&branch, to), (&title, body)).await?,
            };
            json!({ "forge": "gitlab", "project": project, "iid": iid, "url": url })
        }
    };
    Ok(json!({ "outcome": OPENED, "merge_request": merge_request, "branch": branch, "to": to }))
}

pub(crate) async fn process_status(dir: &Path) -> Result<Option<Value>> {
    let Some(process) = review_process()? else {
        return Ok(None);
    };
    let ran = run_process(&process, &["status", "--json"], dir).await?;
    let start = ran.stdout.find('[').unwrap_or(0);
    let statuses = serde_json::from_str(ran.stdout[start..].trim()).with_context(|| {
        format!(
            "review_process status --json printed no JSON list: {}",
            tail(&ran.stdout)
        )
    })?;
    Ok(Some(statuses))
}

pub(crate) async fn hand_back(dir: &Path, branch: Option<&str>, to: &str) -> Result<Value> {
    let branch = branch_or_current(dir, branch).await?;
    let remote = git(dir, &["remote", "get-url", ORIGIN]).await?;
    let iid = match forge_of(&remote) {
        Some(Forge::Github { project }) => crate::tracker::github_dotcom()
            .await?
            .open_pull(&project, &branch, to)
            .await?
            .map(|(number, _)| number),
        Some(Forge::Gitlab { .. }) => gitlab_open(dir, &branch, to).await?.map(|(iid, _)| iid),
        None => bail!(
            "`{}` is neither a GitHub nor a GitLab project",
            remote.trim()
        ),
    }
    .ok_or_else(|| anyhow!("`{branch}` has no open merge request into `{to}`"))?;
    let Some(process) = review_process()? else {
        return Ok(json!({
            "outcome": NOT_CONFIGURED,
            "iid": iid,
            "output": "no review_process is set, so the team is not told; say so in the reply",
        }));
    };
    let iid_text = iid.to_string();
    let ran = run_process(&process, &["handback", iid_text.as_str(), "--json"], dir).await?;
    handback_outcome(iid, &ran.stdout)
}

async fn reply_on_gitlab(project: &str, iid: u64, thread: &str, reply: &str) -> Result<()> {
    let glab = program("glab")?;
    let path = format!(
        "projects/{}/merge_requests/{iid}/discussions/{thread}/notes",
        project.replace('/', "%2F")
    );
    let body = format!("body={reply}");
    let args = [
        "api",
        "--method",
        "POST",
        path.as_str(),
        "-f",
        body.as_str(),
    ];
    let ran = run(&glab, &[], &args, None).await?;
    if !ran.ok {
        bail!("glab api {path}: {}", tail(&ran.out));
    }
    Ok(())
}

pub(crate) async fn reply_threads(merge_request: &Value, threads: &[Value]) -> Result<Value> {
    let project = merge_request["project"]
        .as_str()
        .ok_or_else(|| anyhow!("the report names no merge request project"))?;
    let iid = merge_request["iid"]
        .as_u64()
        .ok_or_else(|| anyhow!("the report names no merge request number"))?;
    let github = match merge_request["forge"].as_str() {
        Some("github") => Some(crate::tracker::github_dotcom().await?),
        Some("gitlab") => None,
        other => bail!("the report names the forge {other:?}, not github or gitlab"),
    };
    let mut posted = Vec::new();
    for thread in threads {
        let (Some(id), Some(reply)) = (thread["thread"].as_str(), thread["reply"].as_str()) else {
            continue;
        };
        match &github {
            Some(hub) => hub.reply_to_thread(id, reply).await,
            None => reply_on_gitlab(project, iid, id, reply).await,
        }
        .with_context(|| format!("replying on the thread `{id}`"))?;
        posted.push(id.to_owned());
    }
    Ok(json!({ "outcome": REPLIED, "posted": posted.len(), "threads": posted }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_names_its_forge_and_project() {
        let github = |p: &str| Some(Forge::Github { project: p.into() });
        let gitlab = |p: &str| Some(Forge::Gitlab { project: p.into() });
        assert_eq!(forge_of("git@github.com:o/r.git"), github("o/r"));
        assert_eq!(forge_of("https://github.com/o/r"), github("o/r"));
        assert_eq!(
            forge_of("ssh://git@git.example.org:2222/g/sub/r.git"),
            gitlab("g/sub/r")
        );
        assert_eq!(forge_of("https://git.example.org/g/r.git"), gitlab("g/r"));
        assert_eq!(forge_of("/local/path"), None);
        assert_eq!(
            gitlab_iid("https://git.example.org/g/r/-/merge_requests/42"),
            Some(42)
        );
    }

    #[test]
    fn a_handback_the_team_process_lacks_is_not_configured() {
        let off = r#"{"configured":false,"lines":["handback is not configured"],"round":0,"maxRounds":3}"#;
        assert_eq!(handback_outcome(7, off).unwrap()["outcome"], NOT_CONFIGURED);
        let done = r#"{"configured":true,"lines":["moved to review"],"round":1,"maxRounds":3}"#;
        let done = handback_outcome(7, done).unwrap();
        assert_eq!(done["outcome"], HANDED_BACK);
        assert_eq!(done["round"], 1);
    }

    #[test]
    fn merge_request_title_is_single_line_and_capped_at_255_chars() {
        assert_eq!(normalize_title(None, "factory/1"), "factory/1");
        assert_eq!(normalize_title(Some("  \n\t "), "factory/1"), "factory/1");
        assert_eq!(
            normalize_title(Some("TIK#813:\n  first line\n  second"), "b"),
            "TIK#813: first line second"
        );
        let exact = "я".repeat(MAX_TITLE_CHARS);
        assert_eq!(normalize_title(Some(&exact), "b"), exact);
        let long = format!("TIK/scada2_group/frontend#813: {}", "слово ".repeat(60));
        let capped = normalize_title(Some(&long), "b");
        assert!(
            capped.chars().count() <= MAX_TITLE_CHARS,
            "len={}",
            capped.chars().count()
        );
        assert!(capped.ends_with('…'));
        assert!(!capped.ends_with(" …"));
    }
}
