use super::repo::{run, HubStore, MAIN};
use crate::server::Shared;
use crate::store::now_ms;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TRIES_MAX: u32 = 5;
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);
const ERROR_MAX: usize = 600;

#[derive(Clone)]
pub(crate) struct MirrorTarget {
    pub(crate) url: String,
    pub(crate) header: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreMirror {
    pub url: String,
    #[serde(default)]
    pub pushed: Option<String>,
    #[serde(default)]
    pub pushed_at_ms: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_at_ms: Option<i64>,
}

#[derive(Default)]
struct Pushes {
    pushed: Option<String>,
    pushed_at_ms: Option<i64>,
    error: Option<String>,
    error_at_ms: Option<i64>,
    trying: Option<String>,
    tries: u32,
    given_up: bool,
}

pub(crate) struct ForgeMirror {
    target: Option<MirrorTarget>,
    pushes: Mutex<Pushes>,
    pushing: AtomicBool,
}

impl ForgeMirror {
    pub(crate) fn to(target: Option<MirrorTarget>) -> Self {
        Self {
            target,
            pushes: Mutex::new(Pushes::default()),
            pushing: AtomicBool::new(false),
        }
    }

    pub(crate) fn view(&self) -> Option<StoreMirror> {
        let target = self.target.as_ref()?;
        let p = self.pushes.lock().unwrap();
        Some(StoreMirror {
            url: target.url.clone(),
            pushed: p.pushed.clone(),
            pushed_at_ms: p.pushed_at_ms,
            error: p.error.clone(),
            error_at_ms: p.error_at_ms,
        })
    }

    fn owed(&self, head: &str) -> bool {
        let mut p = self.pushes.lock().unwrap();
        if p.pushed.as_deref() == Some(head) {
            return false;
        }
        if p.trying.as_deref() != Some(head) {
            p.trying = Some(head.to_string());
            p.tries = 0;
            p.given_up = false;
        }
        !p.given_up
    }

    fn pushed(&self, head: &str) {
        let mut p = self.pushes.lock().unwrap();
        p.pushed = Some(head.to_string());
        p.pushed_at_ms = Some(now_ms());
        p.error = None;
        p.error_at_ms = None;
        p.tries = 0;
    }

    fn failed(&self, url: &str, error: &Failure) {
        let mut p = self.pushes.lock().unwrap();
        p.tries += 1;
        p.error = Some(error.text.clone());
        p.error_at_ms = Some(now_ms());
        let tries = p.tries;
        if error.refused || tries >= TRIES_MAX {
            p.given_up = true;
            tracing::warn!(tries, mirror = %url, error = %error.text, "Hub Store: pushing `main` to the forge mirror failed, trying again at the next change or hub start");
        } else {
            tracing::warn!(tries, mirror = %url, error = %error.text, "Hub Store: pushing `main` to the forge mirror failed, trying again");
        }
    }
}

pub(crate) async fn mirror_to_forge(s: &Shared) {
    let store = &s.hub_store;
    let Some(target) = store.forge_mirror.target.clone() else {
        return;
    };
    if store.forge_mirror.pushing.load(Ordering::SeqCst) {
        return;
    }
    let head = match store.head().await {
        Ok(Some(head)) => head,
        Ok(None) => return,
        Err(e) => {
            tracing::debug!(error = %format!("{e:#}"), "Hub Store: reading `main` for the forge mirror failed");
            return;
        }
    };
    if !store.forge_mirror.owed(&head) || store.forge_mirror.pushing.swap(true, Ordering::SeqCst) {
        return;
    }
    let store: Arc<HubStore> = store.clone();
    tokio::spawn(async move {
        match push(&store, &target, &head).await {
            Ok(()) => store.forge_mirror.pushed(&head),
            Err(e) => store.forge_mirror.failed(&target.url, &e),
        }
        store.forge_mirror.pushing.store(false, Ordering::SeqCst);
    });
}

struct Failure {
    text: String,
    refused: bool,
}

async fn push(store: &HubStore, target: &MirrorTarget, head: &str) -> Result<(), Failure> {
    pushed_to(store, target, head).await.map_err(|e| {
        let text = format!("{e:#}");
        let refused = text.contains("[rejected]");
        let text = if refused {
            format!("the forge's `main` has commits the Hub Store does not have, and the mirror is one way, so the hub does not overwrite them: put the forge's `main` back to a commit of the Hub Store; git said `{text}`")
        } else {
            text
        };
        Failure {
            text: text.chars().take(ERROR_MAX).collect(),
            refused,
        }
    })
}

async fn pushed_to(store: &HubStore, target: &MirrorTarget, head: &str) -> Result<()> {
    let mut cmd = store.in_repo();
    if let Some(header) = &target.header {
        cmd.env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "http.extraHeader")
            .env("GIT_CONFIG_VALUE_0", header);
    }
    cmd.arg("push")
        .arg(&target.url)
        .arg(format!("{head}:{MAIN}"))
        .kill_on_drop(true);
    let out = tokio::time::timeout(PUSH_TIMEOUT, run(&mut cmd, None))
        .await
        .map_err(|_| anyhow!("git push took over {} s", PUSH_TIMEOUT.as_secs()))??;
    if !out.status.success() {
        let said: String = String::from_utf8_lossy(&out.stderr)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        bail!("{said}");
    }
    Ok(())
}
