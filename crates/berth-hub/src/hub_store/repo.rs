use super::forge_mirror::{ForgeMirror, MirrorTarget};
use super::hook;
use super::path::case_clash;
use super::rules_mirror::RulesMirror;
use crate::org::ORG_ID;
use crate::rights::Refusal;
use anyhow::{bail, Context, Result};
use axum::http::StatusCode;
use berth_core::platform::NoWindow;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub(crate) const MAIN: &str = "refs/heads/main";
const MIN_GIT: (u32, u32) = (2, 38);
const ZERO_OID: &str = "0000000000000000000000000000000000000000";
const EMPTY_GLOBAL_CONFIG: &str = "gitconfig";
const COMMIT_INDEX: &str = "commit.index";
const INHERITED_GIT_ENV: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreEntry {
    pub path: String,
    pub blob: String,
    pub size: u64,
}

pub(crate) struct Signature {
    pub(crate) name: String,
    pub(crate) email: String,
}

pub(crate) struct Landed {
    pub(crate) before: Option<String>,
    pub(crate) commit: String,
    pub(crate) changed: bool,
}

pub(crate) enum Merged {
    Landed {
        before: Option<String>,
        after: String,
    },
    AlreadyOnMain,
    Conflict,
}

pub(crate) struct HubStore {
    dir: PathBuf,
    write: tokio::sync::Mutex<()>,
    git_version: tokio::sync::OnceCell<String>,
    pub(crate) rules_mirror: RulesMirror,
    pub(crate) forge_mirror: ForgeMirror,
}

impl HubStore {
    pub(crate) fn beside(db: &Path, mirror: Option<MirrorTarget>) -> Self {
        Self {
            dir: db.with_extension("store"),
            write: tokio::sync::Mutex::new(()),
            git_version: tokio::sync::OnceCell::new(),
            rules_mirror: RulesMirror::owed_at_start(),
            forge_mirror: ForgeMirror::to(mirror),
        }
    }

    fn repo(&self) -> PathBuf {
        self.dir.join(format!("{ORG_ID}.git"))
    }

    fn exists(&self) -> bool {
        self.repo().join("HEAD").is_file()
    }

    fn hook_file(&self) -> PathBuf {
        self.repo().join("hooks").join("pre-receive")
    }

    fn hooked(&self) -> bool {
        std::fs::read(self.hook_file()).is_ok_and(|text| text == hook::SCRIPT.as_bytes())
    }

    pub(crate) async fn ready(&self) -> Result<&str, (StatusCode, String)> {
        self.git_version
            .get_or_try_init(|| async {
                let mut cmd = Command::new("git");
                cmd.arg("--version");
                cmd.no_window();
                let text = match run(&mut cmd, None).await {
                    Ok(out) if out.status.success() => {
                        String::from_utf8_lossy(&out.stdout).trim().to_string()
                    }
                    _ => return Err(unavailable("git was not found")),
                };
                match parse_version(&text) {
                    Some(found) if found >= MIN_GIT => Ok(text),
                    _ => Err(unavailable(&format!("it has `{text}`"))),
                }
            })
            .await
            .map(String::as_str)
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        for name in INHERITED_GIT_ENV {
            cmd.env_remove(name);
        }
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.dir.join(EMPTY_GLOBAL_CONFIG))
            .env("GIT_TERMINAL_PROMPT", "0");
        cmd.no_window();
        cmd
    }

    pub(super) fn in_repo(&self) -> Command {
        let mut cmd = self.command();
        cmd.env("GIT_DIR", self.repo());
        cmd
    }

    async fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = self.in_repo();
        cmd.args(args);
        checked(&mut cmd, None).await
    }

    async fn ensure(&self) -> Result<()> {
        if !self.exists() {
            tokio::fs::create_dir_all(&self.dir)
                .await
                .context("create the Hub Store directory")?;
            tokio::fs::write(self.dir.join(EMPTY_GLOBAL_CONFIG), b"")
                .await
                .context("write the Hub Store's git config")?;
            let mut init = self.command();
            init.args(["init", "--quiet", "--bare", "--initial-branch=main"])
                .arg(self.repo());
            checked(&mut init, None).await?;
            self.git(&["config", "receive.fsckObjects", "true"]).await?;
        }
        if !self.hooked() {
            self.write_hook().await?;
        }
        self.pin_hooks_path().await
    }

    async fn pin_hooks_path(&self) -> Result<()> {
        let mut hooks = self.repo().join("hooks");
        if hooks.is_relative() {
            hooks = std::env::current_dir()
                .context("find the hub's working directory")?
                .join(hooks);
        }
        let hooks = hooks.to_string_lossy().into_owned();
        let hooks = if std::path::MAIN_SEPARATOR == '\\' {
            hooks.replace('\\', "/")
        } else {
            hooks
        };
        let mut get = self.in_repo();
        get.args(["config", "--local", "--get", "core.hooksPath"]);
        let out = run(&mut get, None).await?;
        if out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == hooks {
            return Ok(());
        }
        self.git(&["config", "--local", "core.hooksPath", hooks.as_str()])
            .await?;
        Ok(())
    }

    async fn write_hook(&self) -> Result<()> {
        let file = self.hook_file();
        tokio::fs::create_dir_all(self.repo().join("hooks"))
            .await
            .context("create the Hub Store's hooks directory")?;
        tokio::fs::write(&file, hook::SCRIPT)
            .await
            .context("write the Hub Store's pre-receive hook")?;
        berth_core::platform::make_executable(&file)
            .context("make the Hub Store's pre-receive hook executable")?;
        self.git(&["config", "http.receivepack", "true"]).await?;
        Ok(())
    }

    pub(crate) async fn http_backend(&self) -> Result<Command> {
        if !self.exists() || !self.hooked() {
            let _write = self.write.lock().await;
            self.ensure().await?;
        }
        Ok(self.backend())
    }

    pub(crate) async fn lock_for_push(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        let write = self.write.lock().await;
        self.ensure().await?;
        Ok(write)
    }

    pub(crate) fn backend(&self) -> Command {
        let mut cmd = self.command();
        cmd.arg("http-backend")
            .env("GIT_PROJECT_ROOT", &self.dir)
            .env("GIT_HTTP_EXPORT_ALL", "1");
        cmd
    }

    pub(crate) async fn refs(&self) -> Result<BTreeMap<String, String>> {
        let out = self
            .git(&["for-each-ref", "--format=%(refname) %(objectname)"])
            .await?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(name, oid)| (name.to_string(), oid.trim().to_string()))
            .collect())
    }

    pub(crate) async fn changed_paths(
        &self,
        before: Option<&str>,
        after: &str,
    ) -> Result<Vec<String>> {
        let Some(before) = before else {
            let entries = self.list(after).await?;
            return Ok(entries.into_iter().map(|e| e.path).collect());
        };
        let out = self
            .git(&[
                "diff-tree",
                "-r",
                "-z",
                "--no-commit-id",
                "--no-renames",
                "--name-only",
                before,
                after,
            ])
            .await?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect())
    }

    async fn rev(&self, rev: &str) -> Result<Option<String>> {
        let mut cmd = self.in_repo();
        cmd.args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{rev}^{{commit}}"));
        let out = run(&mut cmd, None).await?;
        let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((out.status.success() && !found.is_empty()).then_some(found))
    }

    pub(crate) async fn head(&self) -> Result<Option<String>> {
        if !self.exists() {
            return Ok(None);
        }
        self.rev(MAIN).await
    }

    pub(crate) async fn resolve(&self, at: Option<&str>) -> Result<Option<String>, Refusal> {
        match at {
            None | Some("main") => Ok(self.head().await?),
            Some(id) if is_commit_id(id) => {
                let found = if self.exists() {
                    self.rev(id).await?
                } else {
                    None
                };
                found
                    .map(Some)
                    .ok_or_else(|| Refusal::NotFound(format!("no commit `{id}` in the Hub Store")))
            }
            Some(_) => Err(Refusal::Invalid(
                "`at` takes `main` or a full commit id".into(),
            )),
        }
    }

    pub(crate) async fn list(&self, commit: &str) -> Result<Vec<StoreEntry>> {
        let out = self
            .git(&["ls-tree", "-r", "-z", "-l", "--full-tree", commit])
            .await?;
        let mut entries = Vec::new();
        for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let record = String::from_utf8_lossy(record);
            let Some((meta, path)) = record.split_once('\t') else {
                bail!("git ls-tree printed `{record}`");
            };
            let fields: Vec<&str> = meta.split_whitespace().collect();
            let [_mode, kind, oid, size] = fields.as_slice() else {
                bail!("git ls-tree printed `{record}`");
            };
            if *kind != "blob" {
                continue;
            }
            entries.push(StoreEntry {
                path: path.to_string(),
                blob: oid.to_string(),
                size: size.parse().unwrap_or(0),
            });
        }
        Ok(entries)
    }

    pub(crate) async fn blob(&self, oid: &str) -> Result<Vec<u8>> {
        self.git(&["cat-file", "blob", oid]).await
    }

    pub(crate) async fn commit(
        &self,
        by: &Signature,
        changes: &[(String, Option<String>)],
        base: Option<&str>,
        message: &str,
    ) -> Result<Landed, Refusal> {
        self.commit_to(MAIN, by, by, changes, base, message).await
    }

    pub(crate) async fn mirror(
        &self,
        author: &Signature,
        committer: &Signature,
        changes: &[(String, Option<String>)],
        message: &str,
    ) -> Result<Landed, Refusal> {
        self.commit_to(MAIN, author, committer, changes, None, message)
            .await
    }

    pub(crate) async fn propose_on_new_branch(
        &self,
        branch: &str,
        author: &Signature,
        committer: &Signature,
        changes: &[(String, Option<String>)],
        base: Option<&str>,
        message: &str,
    ) -> Result<Landed, Refusal> {
        self.commit_to(branch, author, committer, changes, base, message)
            .await
    }

    async fn commit_to(
        &self,
        target: &str,
        author: &Signature,
        committer: &Signature,
        changes: &[(String, Option<String>)],
        base: Option<&str>,
        message: &str,
    ) -> Result<Landed, Refusal> {
        let _write = self.write.lock().await;
        self.ensure().await?;
        let before = self.head().await?;
        if let Some(base) = base {
            self.unchanged_since(base, before.as_deref(), changes)
                .await?;
        }
        let index = self.dir.join(COMMIT_INDEX);
        let tree = self.write_tree(&index, before.as_deref(), changes).await;
        let _ = tokio::fs::remove_file(&index).await;
        let tree = tree?;
        let listed = self.list(&tree).await?;
        if let Some((one, other)) = case_clash(listed.iter().map(|e| e.path.as_str())) {
            return Err(Refusal::Invalid(format!(
                "`{one}` and `{other}` differ only by letter case, and a checkout on Windows or macOS keeps one of them"
            )));
        }
        if let Some(before) = &before {
            let spec = format!("{before}^{{tree}}");
            let old_tree = self.git(&["rev-parse", spec.as_str()]).await?;
            if String::from_utf8_lossy(&old_tree).trim() == tree {
                return Ok(Landed {
                    before: Some(before.clone()),
                    commit: before.clone(),
                    changed: false,
                });
            }
        }
        let mut commit = self.in_repo();
        commit
            .args(["-c", "commit.gpgsign=false", "commit-tree", tree.as_str()])
            .env("GIT_AUTHOR_NAME", &author.name)
            .env("GIT_AUTHOR_EMAIL", &author.email)
            .env("GIT_COMMITTER_NAME", &committer.name)
            .env("GIT_COMMITTER_EMAIL", &committer.email);
        if let Some(before) = &before {
            commit.args(["-p", before.as_str()]);
        }
        commit.args(["-F", "-"]);
        let new = checked(&mut commit, Some(message.as_bytes())).await?;
        let new = String::from_utf8_lossy(&new).trim().to_string();
        let old = match target {
            MAIN => before.as_deref().unwrap_or(ZERO_OID),
            _ => ZERO_OID,
        };
        let mut update = self.in_repo();
        update.args(["update-ref", target, new.as_str(), old]);
        if checked(&mut update, None).await.is_err() {
            return Err(Refusal::Conflict(
                "the Hub Store changed while saving: try again".into(),
            ));
        }
        Ok(Landed {
            before,
            commit: new,
            changed: true,
        })
    }

    pub(crate) async fn merge_proposal(
        &self,
        branch: &str,
        tip: &str,
        by: &Signature,
        message: &str,
    ) -> Result<Merged> {
        let _write = self.write.lock().await;
        self.ensure().await?;
        let before = self.head().await?;
        if let Some(main) = &before {
            if self.is_ancestor(tip, main).await? {
                self.drop_branch(branch, tip).await?;
                return Ok(Merged::AlreadyOnMain);
            }
        }
        let mut moved_main = None;
        if let Some(main) = &before {
            if !self.is_ancestor(main, tip).await? {
                moved_main = Some(main.as_str());
            }
        }
        let after = match moved_main {
            Some(main) => match self.merge_commit(main, tip, by, message).await? {
                Some(merged) => merged,
                None => return Ok(Merged::Conflict),
            },
            None => tip.to_string(),
        };
        let old = before.as_deref().unwrap_or(ZERO_OID);
        self.git(&["update-ref", MAIN, after.as_str(), old]).await?;
        self.drop_branch(branch, tip).await?;
        Ok(Merged::Landed { before, after })
    }

    async fn merge_commit(
        &self,
        main: &str,
        tip: &str,
        by: &Signature,
        message: &str,
    ) -> Result<Option<String>> {
        let tree = if self.share_history(main, tip).await? {
            self.merged_tree(main, tip).await?
        } else {
            self.tree_with_files_of(main, tip).await?
        };
        let Some(tree) = tree else {
            return Ok(None);
        };
        let listed = self.list(&tree).await?;
        if case_clash(listed.iter().map(|e| e.path.as_str())).is_some() {
            return Ok(None);
        }
        let mut commit = self.in_repo();
        commit
            .args(["-c", "commit.gpgsign=false", "commit-tree", tree.as_str()])
            .args(["-p", main, "-p", tip, "-F", "-"])
            .env("GIT_AUTHOR_NAME", &by.name)
            .env("GIT_AUTHOR_EMAIL", &by.email)
            .env("GIT_COMMITTER_NAME", &by.name)
            .env("GIT_COMMITTER_EMAIL", &by.email);
        let new = checked(&mut commit, Some(message.as_bytes())).await?;
        Ok(Some(String::from_utf8_lossy(&new).trim().to_string()))
    }

    async fn merged_tree(&self, main: &str, tip: &str) -> Result<Option<String>> {
        let mut merge = self.in_repo();
        merge.args(["merge-tree", "--write-tree", main, tip]);
        let out = run(&mut merge, None).await?;
        match out.status.code() {
            Some(0) => {}
            Some(1) => return Ok(None),
            _ => bail!(
                "git merge-tree: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let tree = stdout.lines().next().unwrap_or_default().trim().to_string();
        if !is_commit_id(&tree) {
            bail!("git merge-tree printed `{stdout}`");
        }
        Ok(Some(tree))
    }

    async fn tree_with_files_of(&self, main: &str, tip: &str) -> Result<Option<String>> {
        let on_main: BTreeMap<String, String> = self
            .list(main)
            .await?
            .into_iter()
            .map(|e| (e.path, e.blob))
            .collect();
        let mut changes = Vec::new();
        for entry in self.list(tip).await? {
            match on_main.get(&entry.path) {
                Some(blob) if *blob == entry.blob => continue,
                Some(_) => return Ok(None),
                None => {}
            }
            let text = String::from_utf8(self.blob(&entry.blob).await?)
                .with_context(|| format!("`{}` of the proposal is not UTF-8 text", entry.path))?;
            changes.push((entry.path, Some(text)));
        }
        let index = self.dir.join(COMMIT_INDEX);
        let tree = self.write_tree(&index, Some(main), &changes).await;
        let _ = tokio::fs::remove_file(&index).await;
        Ok(Some(tree?))
    }

    async fn share_history(&self, main: &str, tip: &str) -> Result<bool> {
        let mut cmd = self.in_repo();
        cmd.args(["merge-base", main, tip]);
        let out = run(&mut cmd, None).await?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!(
                "git merge-base: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        }
    }

    pub(crate) async fn delete_branch(&self, branch: &str, tip: &str) -> Result<()> {
        let _write = self.write.lock().await;
        if !self.exists() {
            return Ok(());
        }
        self.drop_branch(branch, tip).await
    }

    async fn drop_branch(&self, branch: &str, tip: &str) -> Result<()> {
        if self.rev(branch).await?.is_none() {
            return Ok(());
        }
        self.git(&["update-ref", "-d", branch, tip]).await?;
        Ok(())
    }

    async fn is_ancestor(&self, old: &str, new: &str) -> Result<bool> {
        let mut cmd = self.in_repo();
        cmd.args(["merge-base", "--is-ancestor", old, new]);
        let out = run(&mut cmd, None).await?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!(
                "git merge-base: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        }
    }

    async fn unchanged_since(
        &self,
        base: &str,
        head: Option<&str>,
        changes: &[(String, Option<String>)],
    ) -> Result<(), Refusal> {
        if !is_commit_id(base) {
            return Err(Refusal::Invalid("`base` takes a full commit id".into()));
        }
        let Some(head) = head else {
            return Err(Refusal::Conflict(
                "the Hub Store has no commit `base` names: read it again".into(),
            ));
        };
        if base == head {
            return Ok(());
        }
        if self.rev(base).await?.is_none() {
            return Err(Refusal::Conflict(
                "the Hub Store has no commit `base` names: read it again".into(),
            ));
        }
        let blobs = |entries: Vec<StoreEntry>| -> BTreeMap<String, String> {
            entries.into_iter().map(|e| (e.path, e.blob)).collect()
        };
        let then = blobs(self.list(base).await?);
        let now = blobs(self.list(head).await?);
        for (path, _) in changes {
            if then.get(path) != now.get(path) {
                return Err(Refusal::Conflict(format!(
                    "`{path}` changed since `base`: read it again"
                )));
            }
        }
        Ok(())
    }

    async fn write_tree(
        &self,
        index: &Path,
        before: Option<&str>,
        changes: &[(String, Option<String>)],
    ) -> Result<String> {
        let _ = tokio::fs::remove_file(index).await;
        if let Some(before) = before {
            let mut read = self.in_repo();
            read.args(["read-tree", before])
                .env("GIT_INDEX_FILE", index);
            checked(&mut read, None).await?;
        }
        let mut info = Vec::new();
        for (path, content) in changes {
            let line = match content {
                Some(text) => {
                    let mut hash = self.in_repo();
                    hash.args(["hash-object", "-w", "--no-filters", "--stdin"]);
                    let blob = checked(&mut hash, Some(text.as_bytes())).await?;
                    format!("100644 {}\t{path}", String::from_utf8_lossy(&blob).trim())
                }
                None => format!("0 {ZERO_OID}\t{path}"),
            };
            info.extend_from_slice(line.as_bytes());
            info.push(0);
        }
        let mut update = self.in_repo();
        update
            .args(["update-index", "-z", "--index-info"])
            .env("GIT_INDEX_FILE", index);
        checked(&mut update, Some(info.as_slice())).await?;
        let mut write = self.in_repo();
        write.arg("write-tree").env("GIT_INDEX_FILE", index);
        let tree = checked(&mut write, None).await?;
        Ok(String::from_utf8_lossy(&tree).trim().to_string())
    }
}

fn unavailable(found: &str) -> (StatusCode, String) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        format!(
            "the Hub Store needs git {}.{} or newer on the hub host, and {found}: install it and try again",
            MIN_GIT.0, MIN_GIT.1
        ),
    )
}

fn parse_version(text: &str) -> Option<(u32, u32)> {
    let version = text
        .strip_prefix("git version ")?
        .split_whitespace()
        .next()?;
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

pub(crate) fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) async fn run(cmd: &mut Command, input: Option<&[u8]>) -> Result<Output> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().context("run git")?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().context("git took no input")?;
        stdin.write_all(input).await.context("write to git")?;
    }
    child.wait_with_output().await.context("run git")
}

async fn checked(cmd: &mut Command, input: Option<&[u8]>) -> Result<Vec<u8>> {
    let out = run(cmd, input).await?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}
