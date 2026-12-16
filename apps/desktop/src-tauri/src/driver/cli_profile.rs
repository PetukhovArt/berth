use crate::cli_profiles::CliProfileStatus;
use berth_core::{cli_profiles, AgentKind};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::path::Path;

pub(crate) fn file_status(family: AgentKind, dir: &Path) -> Option<CliProfileStatus> {
    match family {
        AgentKind::Grok => Some(grok_status(dir)),
        _ => None,
    }
}

pub(crate) fn login_args(family: AgentKind, dir: &Path) -> Vec<OsString> {
    let mut args = vec![if family == AgentKind::Antigravity {
        "acp".into()
    } else {
        "login".into()
    }];
    args.extend(cli_profiles::arguments(family, dir));
    if family == AgentKind::Antigravity {
        args.push("--login".into());
    }
    args
}

fn grok_status(dir: &Path) -> CliProfileStatus {
    let Ok(text) = std::fs::read_to_string(dir.join("auth.json")) else {
        return CliProfileStatus::default();
    };
    let Ok(store) = serde_json::from_str::<Map<String, Value>>(text.trim_start_matches('\u{feff}'))
    else {
        return CliProfileStatus::default();
    };
    let Some(entry) = store.values().find(|entry| {
        entry["auth_mode"].as_str() != Some("api_key")
            && entry["key"]
                .as_str()
                .is_some_and(|key| !key.trim().is_empty())
    }) else {
        return CliProfileStatus::default();
    };
    CliProfileStatus {
        signed_in: true,
        email: entry["email"].as_str().map(str::to_owned),
        plan: None,
    }
}
