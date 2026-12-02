use crate::channel::call;
use crate::client::{runtime, ONE_SHOT_REQ_ID};
use anyhow::{anyhow, bail, Result};
use berth_core::{ClientRequest, ServerEvent};
use berth_hub::login::Loopback;
use berth_hub::ProviderView;
use serde_json::{json, Value};
use std::time::Duration;

const SIGN_IN_WAIT: Duration = Duration::from_secs(10 * 60);

async fn hub_reply(request: ClientRequest) -> Result<String> {
    match call(request).await? {
        ServerEvent::Hub { json, .. } => Ok(json),
        _ => bail!("unexpected reply"),
    }
}

fn pick(providers: &[ProviderView], wanted: Option<&str>) -> Result<String> {
    let ids = || {
        providers
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (wanted, providers) {
        (_, []) => bail!(
            "this hub has no sign-in providers: pair this device with `berth hub pair` instead"
        ),
        (Some(id), _) if providers.iter().any(|p| p.id == id) => Ok(id.to_string()),
        (Some(id), _) => bail!("this hub has no provider `{id}`: it has {}", ids()),
        (None, [only]) => Ok(only.id.clone()),
        (None, _) => bail!(
            "this hub has several sign-in providers: choose one with --provider ({})",
            ids()
        ),
    }
}

fn session_label() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|var| std::env::var(var).ok().filter(|v| !v.is_empty()))
        .map_or_else(|| "berth".to_string(), |host| format!("berth on {host}"))
}

pub fn run_login(url: Option<String>, provider: Option<String>, link: bool) -> Result<()> {
    let url = url
        .or_else(|| berth_daemon::config::Config::load().hub_url)
        .ok_or_else(|| anyhow!("name the hub: berth hub login <url>"))?;
    runtime()?.block_on(async {
        let providers: Vec<ProviderView> = serde_json::from_str(
            &hub_reply(ClientRequest::GetHubProviders {
                req_id: ONE_SHOT_REQ_ID,
                url: Some(url.clone()),
            })
            .await?,
        )?;
        let provider = pick(&providers, provider.as_deref())?;
        let loopback = Loopback::bind().await?;
        let start = loopback.start_url(&url, &provider, &session_label())?;
        eprintln!(
            "Sign in to {url} in your browser. If no browser opened, open this address:\n{start}"
        );
        if let Err(e) = berth_core::platform::open_url(&start) {
            eprintln!("could not open a browser: {e}");
        }
        let caught = tokio::time::timeout(SIGN_IN_WAIT, loopback.callback())
            .await
            .map_err(|_| anyhow!("no sign-in came back within 10 minutes"))??;
        let view: Value = serde_json::from_str(
            &hub_reply(ClientRequest::SignInHub {
                req_id: ONE_SHOT_REQ_ID,
                url: url.clone(),
                code: caught.code,
                code_verifier: caught.code_verifier,
                redirect_uri: caught.redirect_uri,
                link,
            })
            .await?,
        )?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "hub": url, "view": view }))?
        );
        Ok(())
    })
}

pub fn run_logout() -> Result<()> {
    runtime()?.block_on(async {
        let view: Value = serde_json::from_str(
            &hub_reply(ClientRequest::SignOutHub {
                req_id: ONE_SHOT_REQ_ID,
            })
            .await?,
        )?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "view": view }))?
        );
        Ok(())
    })
}
