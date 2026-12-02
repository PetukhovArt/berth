use std::sync::Mutex;
use std::time::Duration;

use berth_hub::login::Loopback;
use serde::Serialize;
use tokio::task::AbortHandle;

const SIGN_IN_WAIT: Duration = Duration::from_secs(10 * 60);

static WAITING: Mutex<Option<AbortHandle>> = Mutex::new(None);

#[derive(Debug, Serialize)]
pub struct HubCallback {
    url: String,
    code: String,
    code_verifier: String,
    redirect_uri: String,
}

fn configured_hub() -> Result<Option<String>, String> {
    let config = crate::settings::berth_config_object(&berth_core::paths::config_path())?;
    Ok(config
        .get("hub_url")
        .and_then(|value| value.as_str())
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| !url.is_empty())
        .map(str::to_owned))
}

fn session_label() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|var| std::env::var(var).ok().filter(|v| !v.is_empty()))
        .map_or_else(
            || "Berth app".to_string(),
            |host| format!("Berth app on {host}"),
        )
}

async fn catch(url: String, provider: String) -> Result<HubCallback, String> {
    let loopback = Loopback::bind().await.map_err(|e| format!("{e:#}"))?;
    let start = loopback
        .start_url(&url, &provider, &session_label())
        .map_err(|e| format!("{e:#}"))?;
    berth_core::platform::open_url(&start).map_err(|e| format!("{e:#}"))?;
    let caught = tokio::time::timeout(SIGN_IN_WAIT, loopback.callback())
        .await
        .map_err(|_| crate::host_text!("hubSignInTimeout", minutes = SIGN_IN_WAIT.as_secs() / 60))?
        .map_err(|e| format!("{e:#}"))?;
    Ok(HubCallback {
        url,
        code: caught.code,
        code_verifier: caught.code_verifier,
        redirect_uri: caught.redirect_uri,
    })
}

fn waiting() -> std::sync::MutexGuard<'static, Option<AbortHandle>> {
    WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub async fn hub_address() -> Result<Option<String>, String> {
    configured_hub()
}

pub async fn hub_sign_in(provider: String) -> Result<HubCallback, String> {
    let url = configured_hub()?.ok_or_else(|| crate::host_text!("hubSignInNoHub"))?;
    let task = tokio::spawn(catch(url, provider));
    if let Some(earlier) = waiting().replace(task.abort_handle()) {
        earlier.abort();
    }
    let outcome = task.await;
    let mut slot = waiting();
    if slot.as_ref().is_some_and(|h| h.is_finished()) {
        *slot = None;
    }
    drop(slot);
    outcome.map_err(|_| crate::host_text!("hubSignInCancelled"))?
}

pub async fn hub_sign_in_cancel() -> Result<(), String> {
    if let Some(handle) = waiting().take() {
        handle.abort();
    }
    Ok(())
}
