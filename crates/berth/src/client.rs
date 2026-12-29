//! The one-shot CLI clients: connect to the daemon (auto-spawning it when
//! absent), perform the version handshake, send one request and print the
//! answer.

use anyhow::{bail, Context, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::host_text::plain;
use berth_core::transport::{self, Stream};
use berth_core::{
    env, paths, AgentId, AgentKind, ClientRequest, EnterOutcome, EntityId, Origin, PromptTrigger,
    ServerEvent, TriggerTarget, PROTOCOL_VERSION,
};
use std::time::Duration;

/// Request id for the one-shot CLIs: each opens a fresh connection, sends a
/// single request and waits for its reply, so there is never a second id.
pub(crate) const ONE_SHOT_REQ_ID: u64 = 1;
/// The daemon hung up mid-request — the message every one-shot client shows.
const CLOSED_BEFORE_REPLY: &str = "daemon closed the connection before replying";
/// How often the connect and shutdown waits re-check the daemon.
const POLL_STEP: Duration = Duration::from_millis(50);

pub(crate) struct Connection {
    pub(crate) stream: Stream,
}

/// Connect, auto-spawning `current_exe() daemon` when nothing is listening.
pub(crate) async fn connect_or_spawn() -> Result<Connection> {
    if let Ok(conn) = try_connect().await {
        return handshake(conn).await;
    }

    spawn_daemon()?;

    // Poll-connect while the daemon boots.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        match try_connect().await {
            Ok(conn) => return handshake(conn).await,
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(POLL_STEP).await;
            }
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "daemon did not come up on {} — check {}",
                        transport::endpoint_description(),
                        paths::daemon_log_path().display()
                    )
                })
            }
        }
    }
}

/// Reach the daemon over whatever the DAEMON SOCKET is on this platform,
/// clearing its authorization gate on the way (`berth_core::transport`).
pub(crate) async fn try_connect() -> Result<Stream> {
    Ok(transport::connect().await?)
}

fn spawn_daemon() -> Result<()> {
    let exe = std::env::current_exe().context("resolve current_exe")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for name in berth_core::env::HOST_AGENT_SESSION_VARS {
        cmd.env_remove(name);
    }
    detach(&mut cmd);
    cmd.spawn().context("spawn berth daemon")?;
    Ok(())
}

/// DAEMON SETSID: put the daemon in a new *session*, not just a new process
/// group. Besides outliving this client and skipping its terminal signals
/// (Ctrl+C etc.), the daemon must hold no controlling terminal. It shells out
/// to the user's interactive shell (CLI probes, login-shell agent wrap), and
/// an interactive zsh that can reach a tty via /dev/tty grabs its foreground
/// process group — SIGTTIN-stopping whatever runs in the foreground of
/// this terminal.
#[cfg(unix)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            if libc_setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

// Avoid a libc dependency for one call (same pattern as berth-core's geteuid).
#[cfg(unix)]
fn libc_setsid() -> i32 {
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe { setsid() }
}

/// The Windows spelling of DAEMON SETSID.
///
/// `DETACHED_PROCESS` is the part that matters and the reason this is not
/// `CREATE_NO_WINDOW`: it gives the daemon *no console at all*, which is
/// what "no controlling terminal" means here. A daemon sharing this client's
/// console would let every child it starts write into it and would route the console's Ctrl+C to it as well. `CREATE_NEW_PROCESS_GROUP`
/// adds what `setsid` also gives: console control events aimed at this
/// client's group stop at the boundary.
#[cfg(windows)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

pub(crate) async fn handshake(mut stream: Stream) -> Result<Connection> {
    write_frame(
        &mut stream,
        &ClientRequest::Hello {
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .await?;
    match read_frame::<ServerEvent, _>(&mut stream).await? {
        Some(ServerEvent::HelloOk { .. }) => {
            if let Some(agent) = crate::channel::own_agent() {
                let origin = Origin::Agent(agent);
                write_frame(&mut stream, &ClientRequest::DeclareOrigin { origin }).await?;
            }
            Ok(Connection { stream })
        }
        Some(ServerEvent::Incompatible {
            daemon_protocol_version,
        }) => bail!(version_skew_message(daemon_protocol_version)),
        other => bail!("unexpected handshake reply: {other:?}"),
    }
}

/// Explain a failed version handshake in terms of the fix.
///
/// Which side is stale decides the remedy, and getting it backwards costs a
/// debugging session: when the *daemon* is ahead, the `berth` that just ran
/// is an older build than the one the daemon was launched from, and `berth
/// kill` cannot help — the live instance immediately respawns its daemon
/// from its own binary (`spawn_daemon` above uses `current_exe`), so the
/// skew survives every restart. That is the common shape in a checkout,
/// where `make dev` runs `target/debug` while PATH still finds an older
/// `berth` from the last `make install`.
fn version_skew_message(daemon_protocol_version: u32) -> String {
    let client = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "unknown".into());
    let daemon = daemon_exe_path().unwrap_or_else(|| "unknown".into());
    let header = format!(
        "protocol mismatch: the daemon speaks v{daemon_protocol_version}, this client \
         v{PROTOCOL_VERSION}\n  this client: {client}\n  the daemon:  {daemon}\n"
    );
    if daemon_protocol_version > PROTOCOL_VERSION {
        format!(
            "{header}This client is the older build, so `berth daemon stop` will not fix it — the \
             running instance respawns its daemon from its own binary. Install the daemon's \
             build over this one instead (`make install` from that checkout)."
        )
    } else {
        format!(
            "{header}The daemon is the older build — run `berth daemon stop` and relaunch. That \
             stops every live session."
        )
    }
}

/// Best-effort path of the binary the running daemon was launched from, so
/// the mismatch message can name it. Read from the pidfile rather than the
/// handshake: `Incompatible` is what a *newer* daemon sends an older client,
/// so adding a field to it would only break decoding on the clients that
/// need this message most. The buildstamp beside the pidfile is no help
/// either — it is a content hash, not a path.
fn daemon_exe_path() -> Option<String> {
    let pid = std::fs::read_to_string(paths::pidfile_path()).ok()?;
    let pid = pid.trim();
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    exe_path_of_pid(pid)
}

#[cfg(unix)]
fn exe_path_of_pid(pid: &str) -> Option<String> {
    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        return Some(path.display().to_string());
    }
    let out = std::process::Command::new("ps")
        .args(["-p", pid, "-o", "comm="])
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

/// Windows has neither `/proc` nor `ps`; ask the kernel directly. This used
/// to shell out to `wmic`, which Windows 11 24H2 no longer ships.
#[cfg(windows)]
fn exe_path_of_pid(pid: &str) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let pid: u32 = pid.parse().ok()?;
    // SAFETY: OpenProcess returns null on failure; the handle is closed on
    // every path out, and the buffer outlives the query that fills it.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The agent id a one-shot CLI runs as, from the raw `BERTH_AGENT_ID`
/// value. Unset and empty are the same miss, and the error names the
/// `berth <verb>` that needs it. Pure so the message is testable.
fn agent_id_from(value: Option<String>, verb: &str) -> Result<String> {
    value.filter(|v| !v.is_empty()).with_context(|| {
        format!(
            "{} is not set — `berth {verb}` only works from inside a \
             berth agent session",
            env::AGENT_ID
        )
    })
}

/// [`agent_id_from`] over the live environment.
fn current_agent_id(verb: &str) -> Result<String> {
    agent_id_from(env::non_empty(env::AGENT_ID), verb)
}

/// What the daemon said back to a one-shot request.
enum Reply {
    Ack(Option<EntityId>),
    /// The daemon's own message for a request it declined.
    Error(String),
}

/// Read events until the daemon answers `req_id` — an Ack or an Error —
/// skipping anything else it broadcasts meanwhile. Only the hang-up is an
/// `Err`; the daemon's refusal comes back as a [`Reply::Error`] so each
/// caller can decide whether that is a failure.
async fn await_reply<S: tokio::io::AsyncRead + Unpin>(
    stream: &mut S,
    req_id: u64,
) -> Result<Reply> {
    loop {
        match read_frame::<ServerEvent, _>(stream).await? {
            Some(ServerEvent::Ack { req_id: r, created }) if r == req_id => {
                return Ok(Reply::Ack(created))
            }
            Some(ServerEvent::Error {
                req_id: Some(r),
                message,
            }) if r == req_id => return Ok(Reply::Error(plain(&message))),
            Some(_) => continue,
            None => bail!("{CLOSED_BEFORE_REPLY}"),
        }
    }
}

/// [`await_reply`] for the callers where the daemon declining *is* the
/// failure: its message becomes the error.
async fn await_ack(conn: &mut Connection, req_id: u64) -> Result<()> {
    await_created(conn, req_id).await.map(|_| ())
}

pub(crate) async fn await_created(conn: &mut Connection, req_id: u64) -> Result<Option<EntityId>> {
    match await_reply(&mut conn.stream, req_id).await? {
        Reply::Ack(created) => Ok(created),
        Reply::Error(message) => bail!("{message}"),
    }
}

/// How `berth rename` treats a session that already carries a title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameMode {
    /// Title only an untitled session; the daemon declines otherwise.
    Auto,
    /// Overwrite whatever title the session has (`--force`).
    Force,
}

/// One-shot client for `berth rename`, run from inside an agent session's
/// CLI: resolve the agent from BERTH_AGENT_ID and ask the daemon to title
/// it. Never spawns a daemon — no daemon means no session worth titling.
///
/// Daemon-reported outcomes (renamed, or "already titled" on the non-force
/// path) both print and exit 0: for the model running this, a declined
/// auto-title is a settled answer, not a failure to retry.
async fn rename_current_agent(title: &str, mode: RenameMode, json: bool) -> Result<()> {
    let agent_id = current_agent_id("rename")?;
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — title unchanged");
    };
    let mut conn = handshake(stream).await?;
    let req_id = ONE_SHOT_REQ_ID;
    let id = AgentId(agent_id);
    let name = title.to_string();
    let request = match mode {
        RenameMode::Force => ClientRequest::RenameAgent { req_id, id, name },
        RenameMode::Auto => ClientRequest::AutoRenameAgent { req_id, id, name },
    };
    write_frame(&mut conn.stream, &request).await?;
    match await_reply(&mut conn.stream, req_id).await? {
        Reply::Ack(_) => {
            let message = format!("session renamed to \"{title}\"");
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "renamed": true, "title": title, "message": message })
                );
            } else {
                println!("{message}");
            }
        }
        Reply::Error(message) => {
            let already_titled =
                mode == RenameMode::Auto && message.contains("session already has a title");
            if already_titled {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": true, "renamed": false, "title": title, "message": message })
                    );
                } else {
                    println!("berth: {message}");
                }
            } else {
                bail!("{message}");
            }
        }
    }
    Ok(())
}

/// CLI: `berth spawn "<task>" [--kind <claude|codex|grok|antigravity>]` from inside
/// an agent session — ask the daemon to start a new agent beside this one,
/// in the same worktree, opening on `task` as its first prompt. The caller
/// is untouched: no relocation, no turn-end wait. Never spawns a daemon: no
/// daemon means no session to sit beside.
///
/// What this prints is read by the model that ran it, so it says what
/// happened and that this session carries on. A daemon-side refusal (a
/// blank task, a missing CLI) is a nonzero exit the model reports.
pub(crate) async fn spawn_sibling_for_current_agent(
    task: &str,
    kind: Option<AgentKind>,
    profile: Option<String>,
    worktree: Option<String>,
    base: Option<String>,
) -> Result<(AgentId, String)> {
    let agent_id = current_agent_id("spawn")?;
    let task = task.trim();
    if task.is_empty() {
        bail!(
            "the task is empty — `berth spawn \"<task>\"` needs the work the new session starts on"
        );
    }
    let worktree = match (worktree, base) {
        (None, Some(_)) => {
            bail!("--base needs --worktree: it is the start point of the new worktree's branch")
        }
        (None, None) => None,
        (Some(name), base) => match berth_core::branch_name::slugify(&name) {
            branch if branch.is_empty() => bail!("--worktree needs a branch name"),
            branch => Some(berth_core::SpawnWorktree { branch, base }),
        },
    };
    let place = match &worktree {
        Some(w) => format!("the worktree \"{}\"", w.branch),
        None => "this worktree".to_string(),
    };
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — no session started");
    };
    let mut conn = handshake(stream).await?;
    let req_id = ONE_SHOT_REQ_ID;
    let request = match profile {
        Some(profile) => ClientRequest::SpawnSiblingChat {
            req_id,
            id: AgentId(agent_id),
            provider: crate::routing::launch_profile(&mut conn, &profile, kind).await?,
            starting_prompt: task.to_string(),
            worktree,
        },
        None => ClientRequest::SpawnSiblingAgent {
            req_id,
            id: AgentId(agent_id),
            kind,
            starting_prompt: task.to_string(),
            worktree,
        },
    };
    write_frame(&mut conn.stream, &request).await?;
    let Some(EntityId::Agent(id)) = await_created(&mut conn, req_id).await? else {
        bail!("daemon did not return the new session id");
    };
    Ok((id, place))
}

/// CLI: `berth worktree [name] [--base <ref>]` from inside an agent
/// session — take (or create) the named worktree of this session's project
/// and have the daemon move the session into it. A blank name is invented
/// as a random `<adj>-<noun>-<verb>`, and spaces slugify to
/// hyphens the same way. Never spawns a daemon: no daemon means no session
/// to move.
///
/// What this prints is read by the model that ran it, so the relocating
/// case spells out what happens next: the daemon kills and resumes this
/// very process once the turn ends, and the answer has to be finished by
/// then. A daemon-side failure is a nonzero exit — the model reports it and
/// stays put.
async fn enter_worktree_for_current_agent(
    name: &str,
    base: Option<String>,
    json: bool,
) -> Result<()> {
    let agent_id = current_agent_id("worktree")?;
    let branch = match berth_core::branch_name::slugify(name) {
        slug if slug.is_empty() => berth_core::branch_name::random_name(&[]),
        slug => slug,
    };
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — nothing to move");
    };
    let mut conn = handshake(stream).await?;
    let req_id = ONE_SHOT_REQ_ID;
    write_frame(
        &mut conn.stream,
        &ClientRequest::EnterWorktree {
            req_id,
            id: AgentId(agent_id),
            branch,
            base,
        },
    )
    .await?;
    let (worktree, outcome) = await_entered(&mut conn, req_id).await?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "branch": worktree.branch,
                "path": worktree.path.display().to_string(),
                "outcome": outcome_slug(outcome),
            })
        );
    } else {
        println!(
            "worktree \"{}\" is ready at {}",
            worktree.branch,
            worktree.path.display()
        );
        print_enter_outcome(outcome, "the worktree");
    }
    Ok(())
}

/// CLI: `berth enter <dir>` from inside an agent session — move the
/// session into the checkout at `dir`, in whatever project holds it; the
/// daemon adds the repo to this session's workspace when none does. The
/// path is resolved here, since the daemon's cwd is not ours. Never spawns
/// a daemon: no daemon means no session to move.
async fn enter_project_for_current_agent(path: &str, json: bool) -> Result<()> {
    let agent_id = current_agent_id("enter")?;
    let dir = local_dir(path)?;
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — nothing to move");
    };
    let mut conn = handshake(stream).await?;
    let req_id = ONE_SHOT_REQ_ID;
    write_frame(
        &mut conn.stream,
        &ClientRequest::EnterProject {
            req_id,
            id: AgentId(agent_id),
            path: dir,
        },
    )
    .await?;
    let (worktree, outcome) = await_entered(&mut conn, req_id).await?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "branch": worktree.branch,
                "path": worktree.path.display().to_string(),
                "outcome": outcome_slug(outcome),
            })
        );
    } else {
        println!(
            "checkout \"{}\" at {}",
            worktree.branch,
            worktree.path.display()
        );
        print_enter_outcome(outcome, "that project");
    }
    Ok(())
}

async fn end_current_session(json: bool) -> Result<()> {
    let agent_id = current_agent_id("end")?;
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — nothing to end");
    };
    let mut conn = handshake(stream).await?;
    let req_id = ONE_SHOT_REQ_ID;
    let this_session = AgentId(agent_id.clone());
    write_frame(
        &mut conn.stream,
        &ClientRequest::EndSelf {
            req_id,
            id: this_session.clone(),
        },
    )
    .await?;
    await_ack(&mut conn, req_id).await?;
    write_frame(&mut conn.stream, &ClientRequest::ListTriggers { req_id }).await?;
    let mut warnings = Vec::new();
    for trigger in await_triggers(&mut conn, req_id).await? {
        if trigger.target == TriggerTarget::Agent(this_session.clone()) {
            warnings.push(format!(
                "scheduled prompt \"{}\" targets this session and will stop firing once it ends",
                trigger.name
            ));
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "session": agent_id,
                "mode": "after_turn",
                "warnings": warnings,
            })
        );
    } else {
        for warning in warnings {
            eprintln!("warning: {warning}");
        }
        println!(
            "this session ends once the current turn ends and moves to Ended in the Sessions tree, where opening it resumes the conversation; it later moves to the Archive (setting session_archive_after)"
        );
        println!(
            "Finish now: tell the user in one line that the session is ending (include any warning above), and make no further tool calls."
        );
    }
    Ok(())
}

async fn end_named_session(query: &str, json: bool) -> Result<()> {
    if query.trim().is_empty() {
        bail!("session id, prefix, or name cannot be empty");
    }
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running — nothing to end");
    };
    let mut conn = handshake(stream).await?;
    let snap = crate::sessions::snapshot(&mut conn).await?;
    let resolved = crate::sessions::resolve_session(&snap.agents, query)?;
    if crate::channel::own_agent().as_ref() == Some(&resolved.id) {
        return end_current_session(json).await;
    }
    let id = resolved.id.clone();
    let name = resolved.name.clone();
    write_frame(
        &mut conn.stream,
        &ClientRequest::EndAgent {
            req_id: ONE_SHOT_REQ_ID,
            id: id.clone(),
        },
    )
    .await?;
    await_ack(&mut conn, ONE_SHOT_REQ_ID).await?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "session": id.as_str(),
                "name": name,
                "ended": true,
            })
        );
    } else {
        println!("ended session \"{name}\" ({})", id.as_str());
    }
    Ok(())
}

async fn await_triggers(conn: &mut Connection, req_id: u64) -> Result<Vec<PromptTrigger>> {
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Triggers {
                req_id: r,
                triggers,
            }) if r == req_id => return Ok(triggers),
            Some(ServerEvent::Error {
                req_id: Some(r),
                message,
            }) if r == req_id => bail!("{}", plain(&message)),
            Some(_) => continue,
            None => bail!("{CLOSED_BEFORE_REPLY}"),
        }
    }
}

/// Read events until the daemon answers `req_id` with `WorktreeEntered`.
async fn await_entered(
    conn: &mut Connection,
    req_id: u64,
) -> Result<(berth_core::Worktree, EnterOutcome)> {
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::WorktreeEntered {
                req_id: r,
                worktree,
                outcome,
                warning,
            }) if r == req_id => {
                if let Some(warning) = warning {
                    eprintln!("warning: the worktree was {warning}");
                }
                return Ok((worktree, outcome));
            }
            Some(ServerEvent::Error {
                req_id: Some(r),
                message,
            }) if r == req_id => bail!("{}", plain(&message)),
            Some(_) => continue,
            None => bail!("{CLOSED_BEFORE_REPLY}"),
        }
    }
}

/// What this prints is read by the model that ran the command, so the
/// relocating case spells out how to end the turn.
fn outcome_slug(outcome: EnterOutcome) -> &'static str {
    match outcome {
        EnterOutcome::AlreadyThere => "already_there",
        EnterOutcome::Relocating => "relocating",
        EnterOutcome::NextLaunch => "next_launch",
    }
}

fn print_enter_outcome(outcome: EnterOutcome, place: &str) {
    match outcome {
        EnterOutcome::AlreadyThere => {
            println!("this session already runs inside it — nothing to move.");
        }
        EnterOutcome::Relocating => {
            println!(
                "this session is now associated with it; berth will relocate the session into \
                 it the moment this turn ends."
            );
            println!(
                "Finish now: tell the user in one line that the session is moving into {place}, \
                 and make no further tool calls or edits — you will be resumed there with a \
                 prompt to continue."
            );
        }
        EnterOutcome::NextLaunch => {
            println!("this session is now associated with it and runs there from its next launch.");
        }
    }
}

/// `path` as the daemon must receive it: `~/` expanded, absolute, and in
/// a spelling git accepts — a verbatim `\\?\D:\…` would be a directory
/// berth could never run git in.
pub(crate) fn local_dir(path: &str) -> Result<std::path::PathBuf> {
    let expanded = match (path.strip_prefix("~/"), env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(path),
    };
    std::fs::canonicalize(&expanded)
        .with_context(|| format!("{} does not exist", expanded.display()))?;
    let dir = paths::canonical_or_raw(&expanded);
    if !dir.is_dir() {
        bail!("{} is not a directory", dir.display());
    }
    Ok(dir)
}

/// One-shot client for `berth add <dir>` (and bare `berth <dir>`): resolve
/// the path locally — the daemon's cwd is not ours, so relative paths must be
/// absolutized here — and ask the daemon to register it as a project. The
/// daemon owns the rest: normalizing to the repo toplevel, naming the project
/// after the directory, rejecting non-repos and duplicates. Spawns a daemon
/// when none is running.
async fn add_project(path: &str, json: bool) -> Result<()> {
    let dir = local_dir(path)?;
    let mut conn = connect_or_spawn().await?;
    let req_id = ONE_SHOT_REQ_ID;
    write_frame(
        &mut conn.stream,
        &ClientRequest::AddProject {
            req_id,
            path: dir.clone(),
            name: None,
            create_missing: false,
        },
    )
    .await?;
    let created = await_created(&mut conn, req_id).await?;
    if json {
        let project = created.map(|entity| match entity {
            EntityId::Project(id) => id.0,
            EntityId::Agent(id) => id.0,
            EntityId::Terminal(id) => id.0,
            EntityId::Worktree(id) => id.0,
            EntityId::Workspace(id) => id.0,
        });
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "path": dir.display().to_string(),
                "project": project,
            })
        );
    } else {
        println!("added project {}", dir.display());
    }
    Ok(())
}

/// One `berth workspace <op>` invocation, resolved and executed against the
/// daemon (spawned when absent, same as `berth add`).
#[derive(Debug, Clone)]
pub enum WorkspaceOp {
    Add { name: String },
    Open { name: String },
    List,
    Delete { name: String },
    Rename { name: String, new_name: String },
}

/// One-shot client for `berth workspace …`. Name→id resolution runs off a
/// snapshot (Subscribe's first reply), so the daemon's RPC surface stays
/// id-based for the apps.
async fn run_workspace_op(op: WorkspaceOp, json: bool) -> Result<()> {
    use berth_core::{Workspace, WorkspaceId};
    let mut conn = connect_or_spawn().await?;
    write_frame(&mut conn.stream, &ClientRequest::Subscribe).await?;
    let (workspaces, active, projects) = loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Snapshot {
                workspaces,
                active_workspace,
                projects,
                ..
            }) => break (workspaces, active_workspace, projects),
            Some(_) => continue,
            None => bail!("daemon closed the connection before sending a snapshot"),
        }
    };
    let resolve = |name: &str| -> Result<WorkspaceId> {
        workspaces
            .iter()
            .find(|w: &&Workspace| w.name == name)
            .map(|w| w.id.clone())
            .with_context(|| {
                let names: Vec<&str> = workspaces.iter().map(|w| w.name.as_str()).collect();
                format!(
                    "no workspace named '{name}' (available: {})",
                    names.join(", ")
                )
            })
    };
    let req_id = ONE_SHOT_REQ_ID;
    let (request, done, payload): (ClientRequest, String, serde_json::Value) = match op {
        WorkspaceOp::List => {
            if json {
                let rows: Vec<serde_json::Value> = workspaces
                    .iter()
                    .map(|w| {
                        let count = projects.iter().filter(|p| p.workspace_id == w.id).count();
                        serde_json::json!({
                            "id": w.id.0,
                            "name": w.name,
                            "default": w.id == active,
                            "projects": count,
                        })
                    })
                    .collect();
                let active_name = workspaces
                    .iter()
                    .find(|w| w.id == active)
                    .map(|w| w.name.as_str());
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "active": active_name,
                        "workspaces": rows,
                    })
                );
            } else {
                for w in &workspaces {
                    let marker = if w.id == active { "*" } else { " " };
                    let count = projects.iter().filter(|p| p.workspace_id == w.id).count();
                    println!(
                        "{marker} {}  ({count} project{})",
                        w.name,
                        if count == 1 { "" } else { "s" }
                    );
                }
            }
            return Ok(());
        }
        WorkspaceOp::Add { name } => (
            ClientRequest::AddWorkspace {
                req_id,
                name: name.clone(),
            },
            format!("workspace '{name}' added — open it with `berth workspace open {name}`"),
            serde_json::json!({ "ok": true, "op": "add", "workspace": name }),
        ),
        WorkspaceOp::Open { name } => (
            ClientRequest::OpenWorkspace {
                req_id,
                id: resolve(&name)?,
            },
            format!("workspace '{name}' is now the default for new connections"),
            serde_json::json!({ "ok": true, "op": "open", "workspace": name }),
        ),
        WorkspaceOp::Delete { name } => (
            ClientRequest::RemoveWorkspace {
                req_id,
                id: resolve(&name)?,
            },
            format!("workspace '{name}' deleted"),
            serde_json::json!({ "ok": true, "op": "delete", "workspace": name }),
        ),
        WorkspaceOp::Rename { name, new_name } => (
            ClientRequest::RenameWorkspace {
                req_id,
                id: resolve(&name)?,
                name: new_name.clone(),
            },
            format!("workspace '{name}' renamed to '{new_name}'"),
            serde_json::json!({ "ok": true, "op": "rename", "workspace": name, "new_name": new_name }),
        ),
    };
    write_frame(&mut conn.stream, &request).await?;
    await_ack(&mut conn, req_id).await?;
    if json {
        println!("{payload}");
    } else {
        println!("{done}");
    }
    Ok(())
}

/// Ask a running daemon to shut down. Ok(false) when none is running.
async fn kill_daemon() -> Result<bool> {
    if let Ok(stream) = try_connect().await {
        if let Ok(mut conn) = handshake(stream).await {
            write_frame(&mut conn.stream, &ClientRequest::Shutdown).await?;
            wait_for_daemon_exit().await;
            return Ok(true);
        }
        if let Ok(mut stream) = try_connect().await {
            if write_frame(&mut stream, &ClientRequest::Shutdown)
                .await
                .is_ok()
            {
                wait_for_daemon_exit().await;
            }
        }
        return kill_by_pidfile().await;
    }
    // Nothing listening — but a wedged or mid-boot daemon may still hold the
    // pidfile lock; fall through to the same check.
    kill_by_pidfile().await
}

/// Outcome of `shutdown_if_idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleShutdown {
    /// Nothing listening on the socket.
    NoDaemon,
    /// The daemon held no live PTYs and was shut down cleanly.
    ShutDown,
    /// Live sessions exist; the daemon was left running.
    SessionsLive { count: usize },
    /// A daemon is listening but its protocol version differs, so its
    /// session state can't be inspected.
    Skewed,
}

/// Shut the daemon down only when it holds no live PTYs — the post-upgrade
/// handoff. An idle daemon can die safely (the next client launch spawns one
/// from the new binary on disk); live sessions would be killed with it, so
/// their daemon is left alone and the restart stays the user's call.
async fn shutdown_if_idle() -> Result<IdleShutdown> {
    let Ok(stream) = try_connect().await else {
        return Ok(IdleShutdown::NoDaemon);
    };
    let Ok(mut conn) = handshake(stream).await else {
        return Ok(IdleShutdown::Skewed);
    };
    write_frame(&mut conn.stream, &ClientRequest::Subscribe).await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Snapshot {
                agents, terminals, ..
            }) => {
                let live = agents.iter().filter(|a| a.alive).count()
                    + terminals.iter().filter(|t| t.alive).count();
                if live > 0 {
                    return Ok(IdleShutdown::SessionsLive { count: live });
                }
                write_frame(&mut conn.stream, &ClientRequest::Shutdown).await?;
                wait_for_daemon_exit().await;
                return Ok(IdleShutdown::ShutDown);
            }
            Some(_) => continue,
            None => bail!("daemon closed the connection before sending a snapshot"),
        }
    }
}

/// Terminate the daemon recorded in the pidfile, guarded by the pidfile lock
/// so a stale pid is never signalled. Ok(false) when no daemon is alive.
async fn kill_by_pidfile() -> Result<bool> {
    let path = paths::pidfile_path();
    if !berth_core::pidfile::is_locked(&path) {
        return Ok(false);
    }
    let pid: i32 = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .filter(|pid| *pid > 0)
        .context("daemon is running but its pidfile is unreadable — kill it manually")?;
    if !request_termination(pid) {
        bail!("failed to signal daemon pid {pid} — kill it manually");
    }
    wait_for_daemon_exit().await;
    Ok(true)
}

/// Poll until the daemon releases its pidfile lock, so a relaunch right after
/// `berth kill` can't race the old daemon's teardown.
async fn wait_for_daemon_exit() {
    let path = paths::pidfile_path();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while berth_core::pidfile::is_locked(&path) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL_STEP).await;
    }
}

/// Ask the daemon at `pid` to stop, the hard way. True when the request was
/// delivered.
#[cfg(unix)]
fn request_termination(pid: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    unsafe { kill(pid, SIGTERM) == 0 }
}

/// Windows has no SIGTERM, and a DETACHED_PROCESS daemon has its own console,
/// so no console control event of ours reaches it either. What is left is
/// `TerminateProcess` — abrupt, so it skips the daemon's PTY SESSION
/// teardown; the Job Objects in `pty::kill` are what keeps that from
/// stranding agent CLIs (they die when the daemon's handles close).
///
/// This is the fallback path only: an ordinary BERTH KILL reaches the daemon
/// over the DAEMON SOCKET and gets the clean shutdown.
#[cfg(windows)]
fn request_termination(pid: i32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid as u32);
        if handle.is_null() {
            return false;
        }
        let ok = TerminateProcess(handle, 1) != 0;
        CloseHandle(handle);
        ok
    }
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

/// Post-upgrade daemon handoff: shut the daemon down only when it holds no
/// live sessions (see `shutdown_if_idle`).
pub fn run_shutdown_if_idle() -> Result<IdleShutdown> {
    runtime()?.block_on(shutdown_if_idle())
}

/// `berth rename` (see `rename_current_agent`). `mode` is the CLI's
/// `--force`, decided where the flag is parsed.
pub fn run_rename(title: String, mode: RenameMode, json: bool) -> Result<()> {
    runtime()?.block_on(rename_current_agent(&title, mode, json))
}

/// `berth worktree [name] [--base <ref>]` (see
/// `enter_worktree_for_current_agent`).
pub fn run_worktree(name: String, base: Option<String>, json: bool) -> Result<()> {
    runtime()?.block_on(enter_worktree_for_current_agent(&name, base, json))
}

/// `berth enter <dir>` (see `enter_project_for_current_agent`).
pub fn run_enter(path: String, json: bool) -> Result<()> {
    runtime()?.block_on(enter_project_for_current_agent(&path, json))
}

pub fn run_end(session: Option<String>, json: bool) -> Result<()> {
    runtime()?.block_on(async move {
        match session {
            Some(query) => end_named_session(&query, json).await,
            None => end_current_session(json).await,
        }
    })
}

/// `berth spawn "<task>" [--kind <kind>]` (see
/// `spawn_sibling_for_current_agent`).
pub fn run_spawn(
    task: String,
    kind: Option<AgentKind>,
    profile: Option<String>,
    worktree: Option<String>,
    base: Option<String>,
    json: bool,
) -> Result<()> {
    let branch = worktree.as_deref().map(berth_core::branch_name::slugify);
    let result = runtime()?.block_on(spawn_sibling_for_current_agent(
        &task, kind, profile, worktree, base,
    ));
    if json {
        return crate::sessions::finish(
            result.map(|(id, _)| serde_json::json!({"ok":true,"session":id,"worktree":branch})),
        );
    }
    let (_, place) = result?;
    let harness = kind.map(|k| format!("{} ", k.as_str())).unwrap_or_default();
    println!(
        "started a new {harness}session in {place}; it is working on that task now and \
         shows in the sessions list. This session is unaffected — carry on."
    );
    Ok(())
}

/// `berth add <dir>` and bare `berth <dir>` (see `add_project`).
pub fn run_add_project(path: String, json: bool) -> Result<()> {
    runtime()?.block_on(add_project(&path, json))
}

/// `berth workspace <add|open|list|delete|rename>` (see `run_workspace_op`).
pub fn run_workspace(op: WorkspaceOp, json: bool) -> Result<()> {
    runtime()?.block_on(run_workspace_op(op, json))
}

pub fn run_socket(json: bool) -> Result<()> {
    runtime()?.block_on(async {
        if let Err(error) = connect_or_spawn().await {
            try_connect().await.map_err(|_| error)?;
        }
        let socket = transport::endpoint_description();
        if json {
            println!("{}", serde_json::json!({ "ok": true, "socket": socket }));
        } else {
            println!("{socket}");
        }
        Ok(())
    })
}

/// `berth kill`.
pub fn run_kill(json: bool) -> Result<()> {
    runtime()?.block_on(async {
        let stopped = kill_daemon().await?;
        if json {
            println!("{}", serde_json::json!({ "ok": true, "stopped": stopped }));
        } else if stopped {
            println!("berth daemon shut down");
        } else {
            println!("no berth daemon running");
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn connected_pair() -> (Stream, Stream) {
        #[cfg(unix)]
        return Stream::pair().unwrap();
        #[cfg(windows)]
        {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let near = Stream::connect(listener.local_addr().unwrap());
            let (near, far) = tokio::join!(near, listener.accept());
            (near.unwrap(), far.unwrap().0)
        }
    }

    #[tokio::test]
    async fn an_older_daemon_gets_no_request_it_cannot_read() {
        let (near, mut far) = connected_pair().await;
        let daemon = async {
            let hello = read_frame::<ClientRequest, _>(&mut far).await.unwrap();
            assert!(matches!(hello, Some(ClientRequest::Hello { .. })));
            let reply = ServerEvent::Incompatible {
                daemon_protocol_version: PROTOCOL_VERSION - 1,
            };
            write_frame(&mut far, &reply).await.unwrap();
            read_frame::<ClientRequest, _>(&mut far).await
        };
        let (client, after) = tokio::join!(handshake(near), daemon);
        let refused = client.err().unwrap().to_string();
        assert!(refused.contains("older build"), "{refused}");
        assert!(!matches!(after, Ok(Some(_))), "{after:?}");
    }

    // Unset and empty are the same miss, and the error has to name the
    // command the model just ran so it knows why it can't work here.
    #[test]
    fn agent_id_requires_a_non_empty_value_and_names_the_verb() {
        let err = agent_id_from(None, "rename").unwrap_err().to_string();
        assert!(err.contains("`berth rename`"), "{err}");
        assert!(err.contains(env::AGENT_ID), "{err}");
        let err = agent_id_from(Some(String::new()), "worktree")
            .unwrap_err()
            .to_string();
        assert!(err.contains("`berth worktree`"), "{err}");
        assert_eq!(agent_id_from(Some("a1".into()), "rename").unwrap(), "a1");
        for blank in ["", "   "] {
            let err = run_end(Some(blank.into()), false).unwrap_err().to_string();
            assert!(err.contains("empty"), "{err}");
        }
    }

    // The whole point of the message: `berth kill` is the fix for exactly
    // one of the two skews, and recommending it for the other sends the user
    // in a circle (kill the daemon, the live client respawns the same one).
    #[test]
    fn skew_message_blames_the_older_side() {
        let daemon_ahead = version_skew_message(PROTOCOL_VERSION + 2);
        assert!(daemon_ahead.contains("This client is the older build"));
        assert!(
            !daemon_ahead.contains("run `berth daemon stop` and relaunch"),
            "must not send the user to kill a daemon that is not the stale side: {daemon_ahead}"
        );
        assert!(daemon_ahead.contains("make install"));

        let daemon_behind = version_skew_message(PROTOCOL_VERSION - 1);
        assert!(daemon_behind.contains("The daemon is the older build"));
        assert!(daemon_behind.contains("run `berth daemon stop` and relaunch"));
    }

    #[tokio::test]
    async fn a_coded_daemon_refusal_reaches_the_terminal_in_plain_english() {
        let refusal = anyhow::anyhow!(berth_core::host_text!(
            "daemon.agentArchived",
            "agent {id} is archived",
            id = "a1"
        ))
        .context(berth_core::host_text!(
            "daemon.renameFailed",
            "could not rename {name}",
            name = "\"fix\""
        ));
        let mut frames = Vec::new();
        let event = ServerEvent::Error {
            req_id: Some(ONE_SHOT_REQ_ID),
            message: format!("{refusal:#}"),
        };
        write_frame(&mut frames, &event).await.unwrap();

        let Reply::Error(text) = await_reply(&mut frames.as_slice(), ONE_SHOT_REQ_ID)
            .await
            .unwrap()
        else {
            panic!("the daemon refused, the client saw an Ack");
        };
        assert_eq!(text, "could not rename \"fix\": agent a1 is archived");
    }

    #[test]
    fn skew_message_names_both_binaries() {
        let msg = version_skew_message(PROTOCOL_VERSION + 1);
        assert!(msg.contains("this client: "), "{msg}");
        assert!(msg.contains("the daemon:  "), "{msg}");
        // current_exe resolves under a test binary, so this half is never
        // the "unknown" fallback.
        assert!(msg.contains(&format!("v{PROTOCOL_VERSION}")), "{msg}");
    }
}
