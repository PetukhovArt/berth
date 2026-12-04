use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use berth_core::codec::{read_frame, write_frame};
use berth_core::diagnostics::{self, AgentFacts, DaemonCensus, Report, SourceTexts};
use berth_core::{paths, transport, ClientRequest, ServerEvent, PROTOCOL_VERSION};
use tauri::AppHandle;

use crate::working_copy;

const DAEMON_TIMEOUT: Duration = Duration::from_secs(5);
const DAEMON_LOG_TAIL_BYTES: u64 = 4 * 1024 * 1024;
const UPDATE_LOG_TAIL_BYTES: u64 = 512 * 1024;

#[derive(Default)]
struct LocalTexts {
    os_version: Option<String>,
    daemon_log: Option<String>,
    settings: Option<String>,
    update_status: Option<String>,
    update_log: Option<String>,
}

fn read_tail(path: &Path, limit: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(limit))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn read_local() -> LocalTexts {
    let settings = crate::settings::settings_text();
    let update = working_copy::last_update_files();
    LocalTexts {
        os_version: berth_core::platform::os_version(),
        daemon_log: read_tail(&paths::daemon_log_path(), DAEMON_LOG_TAIL_BYTES),
        settings: (!settings.trim().is_empty()).then_some(settings),
        update_status: update
            .as_ref()
            .and_then(|(status, _)| fs::read_to_string(status).ok()),
        update_log: update
            .and_then(|(_, log)| log)
            .and_then(|log| read_tail(&log, UPDATE_LOG_TAIL_BYTES)),
    }
}

async fn daemon_census() -> Option<DaemonCensus> {
    let mut stream = match crate::ssh_remote::target() {
        Some(target) => crate::ssh_remote::connect(&target).await,
        None => transport::connect().await,
    }
    .ok()?;
    let hello = ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
    };
    write_frame(&mut stream, &hello).await.ok()?;
    let protocol = match read_frame::<ServerEvent, _>(&mut stream).await.ok()?? {
        ServerEvent::HelloOk {
            protocol_version, ..
        } => protocol_version,
        _ => return None,
    };
    write_frame(&mut stream, &ClientRequest::Subscribe)
        .await
        .ok()?;
    loop {
        if let ServerEvent::Snapshot {
            workspaces,
            projects,
            worktrees,
            agents,
            terminals,
            ..
        } = read_frame::<ServerEvent, _>(&mut stream).await.ok()??
        {
            return Some(DaemonCensus {
                protocol,
                workspaces: workspaces.len(),
                projects: projects.len(),
                worktrees: worktrees.len(),
                terminals: terminals.len(),
                agents: agents.iter().map(AgentFacts::from).collect(),
            });
        }
    }
}

#[tauri::command]
pub async fn diagnostics_build(app: AppHandle) -> Report {
    let app_version = app.package_info().version.to_string();
    let daemon = tokio::time::timeout(DAEMON_TIMEOUT, daemon_census())
        .await
        .ok()
        .flatten();
    let local = tauri::async_runtime::spawn_blocking(read_local)
        .await
        .unwrap_or_default();
    diagnostics::build(&SourceTexts {
        app_version: Some(&app_version),
        protocol: PROTOCOL_VERSION,
        os: std::env::consts::OS,
        os_version: local.os_version.as_deref(),
        arch: std::env::consts::ARCH,
        daemon,
        daemon_log: local.daemon_log.as_deref(),
        panic_log: local.daemon_log.as_deref(),
        settings: local.settings.as_deref(),
        update_status: local.update_status.as_deref(),
        update_log: local.update_log.as_deref(),
    })
}

#[tauri::command]
pub async fn diagnostics_save(text: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        let dir = diagnostics::save_dir();
        let path = dir.join(diagnostics::file_name(secs));
        fs::create_dir_all(&dir)
            .and_then(|()| fs::write(&path, text))
            .map_err(|e| crate::host_text!("createFailed", path = path.display(), error = e))?;
        Ok(path.display().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
