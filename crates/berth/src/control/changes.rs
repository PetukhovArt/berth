use anyhow::{anyhow, ensure, Result};
use berth_core::{platform::NoWindow, AgentId};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

const LIMIT: u64 = 1024 * 1024;

fn git(path: &Path, args: &[&str]) -> Result<(String, bool)> {
    let mut cmd = Command::new("git");
    cmd.no_window()
        .current_dir(path)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "color.ui=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("missing git output"))?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes);
    let truncated = bytes.len() as u64 > LIMIT;
    if truncated || result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(
        truncated || status.success(),
        "git {} failed in {}",
        args[0],
        path.display()
    );
    bytes.truncate(LIMIT as usize);
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

pub(super) fn read(path: &Path, id: &AgentId) -> Result<Value> {
    let (staged, a) = git(
        path,
        &["diff", "--cached", "--no-ext-diff", "--no-textconv", "--"],
    )?;
    let (unstaged, b) = git(path, &["diff", "--no-ext-diff", "--no-textconv", "--"])?;
    let (files, c) = git(
        path,
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
    )?;
    let untracked: Vec<_> = files.split_terminator('\0').collect();
    Ok(
        json!({"ok":true,"session":id,"path":path,"staged":staged,"unstaged":unstaged,"untracked":untracked,"truncated":a||b||c}),
    )
}
