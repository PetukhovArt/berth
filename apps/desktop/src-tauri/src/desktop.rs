use std::sync::Arc;

use berth_core::{AgentId, AgentKind, SessionRef, WorktreeId};
use serde_json::Value;
use tauri::ipc::{Channel, IpcResponse};
use tauri::{AppHandle, Manager, Runtime, State};

use crate::agent_sessions::{self, AgentSessionWatch, AgentSessionsChanged};
use crate::autostart;
use crate::berth::{self, Berth, SessionEvent, WatchEvent};
use crate::commands::{plain_commands, to_json};
use crate::connectors::monitor::{self, ConnectorsChanged};
use crate::connectors::Connectors;
use crate::files::{self, FileChanged, FileWatches};
use crate::remote::{Remote, RemoteStatus, WebAsset, WebSource};
use crate::remote_devices::{Pairing, Scope};
use crate::settings::{self, ConfigFile, SettingsChanged, SettingsWatch};
use crate::sink::Sink;
use crate::tray;
use crate::working_copy;

struct ChannelSink<T: IpcResponse>(Channel<T>);

impl<T: IpcResponse + Send + Sync + 'static> Sink<T> for ChannelSink<T> {
    fn send(&self, event: T) -> bool {
        self.0.send(event).is_ok()
    }
}

fn sink<T: IpcResponse + Send + Sync + 'static>(channel: Channel<T>) -> Box<ChannelSink<T>> {
    Box::new(ChannelSink(channel))
}

macro_rules! tauri_wrappers {
    ($( $kind:ident $name:ident ( $( $arg:ident : $ty:ty ),* ) = $path:path ; )*) => {
        $( tauri_wrappers!(@one $kind $name ( $( $arg : $ty ),* ) $path); )*
    };
    (@one state $($rest:tt)*) => { tauri_wrappers!(@state $($rest)*); };
    (@one local_state $($rest:tt)*) => { tauri_wrappers!(@state $($rest)*); };
    (@one free $($rest:tt)*) => { tauri_wrappers!(@free $($rest)*); };
    (@one local_free $($rest:tt)*) => { tauri_wrappers!(@free $($rest)*); };
    (@state $name:ident ( $( $arg:ident : $ty:ty ),* ) $path:path) => {
        #[tauri::command]
        pub async fn $name(state: State<'_, Arc<Connectors>>, $( $arg : $ty ),*) -> Result<Value, String> {
            to_json($path(&state, $( $arg ),*).await)
        }
    };
    (@free $name:ident ( $( $arg:ident : $ty:ty ),* ) $path:path) => {
        #[tauri::command]
        pub async fn $name($( $arg : $ty ),*) -> Result<Value, String> {
            to_json($path($( $arg ),*).await)
        }
    };
}

plain_commands!(tauri_wrappers);

fn preview_response(path: &str) -> tauri::http::Response<Vec<u8>> {
    let mut builder = tauri::http::Response::builder();
    for (name, value) in crate::html_preview::HEADERS {
        builder = builder.header(name, value);
    }
    match crate::html_preview::serve(path) {
        Some(served) => builder
            .status(200)
            .header("Content-Type", served.mime)
            .body(served.bytes),
        None => builder
            .status(404)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(Vec::new()),
    }
    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[tauri::command]
async fn pick_project_folder(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let folder = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .pick_folder()
        .await;
    folder
        .map(|folder| {
            let path = folder.path();
            path.to_str()
                .map(str::to_owned)
                .ok_or_else(|| crate::host_text!("notUtf8", path = path.display()))
        })
        .transpose()
}

#[tauri::command]
fn app_show_on_startup(window: tauri::WebviewWindow, dark: bool) -> Result<(), String> {
    if window.is_visible().map_err(|error| error.to_string())? {
        return Ok(());
    }
    let backdrop = if dark {
        tauri::window::Color(74, 70, 22, 255)
    } else {
        tauri::window::Color(230, 230, 182, 255)
    };
    let _ = window.set_background_color(Some(backdrop));
    window.show().map_err(|error| error.to_string())?;
    if cfg!(any(target_os = "windows", target_os = "linux"))
        && !tauri::is_dev()
        && window.app_handle().config().identifier == crate::IDENTIFIER
    {
        window.set_focus().map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn berth_watch(berth: State<'_, Berth>, on_event: Channel<WatchEvent>) {
    berth::berth_watch(&berth, sink(on_event));
}

#[tauri::command]
pub fn berth_attach(
    berth: State<'_, Berth>,
    session: SessionRef,
    cols: u16,
    rows: u16,
    on_event: Channel<SessionEvent>,
) {
    berth::berth_attach(&berth, session, cols, rows, sink(on_event));
}

#[tauri::command]
pub fn berth_input(berth: State<'_, Berth>, session: SessionRef, data: String) {
    berth::berth_input(&berth, session, data);
}

#[tauri::command]
pub fn berth_resize(berth: State<'_, Berth>, session: SessionRef, cols: u16, rows: u16) {
    berth::berth_resize(&berth, session, cols, rows);
}

#[tauri::command]
pub fn berth_detach(berth: State<'_, Berth>, session: SessionRef) {
    berth::berth_detach(&berth, session);
}

#[tauri::command]
pub fn berth_mark_seen(berth: State<'_, Berth>, agent: AgentId) {
    berth::berth_mark_seen(&berth, agent);
}

#[tauri::command]
pub fn berth_prewarm(
    berth: State<'_, Berth>,
    worktree: WorktreeId,
    kind: AgentKind,
    model: Option<String>,
    effort: Option<String>,
) {
    berth::berth_prewarm(&berth, worktree, kind, model, effort);
}

#[tauri::command]
pub async fn berth_call(berth: State<'_, Berth>, request: Value) -> Result<Value, String> {
    berth::berth_call(&berth, request).await
}

#[tauri::command]
pub async fn settings_watch(
    watch: State<'_, SettingsWatch>,
    on_event: Channel<SettingsChanged>,
    file: Option<ConfigFile>,
) -> Result<(), String> {
    settings::settings_watch(&watch, sink(on_event), file);
    Ok(())
}

#[tauri::command]
pub async fn connectors_watch(
    state: State<'_, Arc<Connectors>>,
    on_event: Channel<ConnectorsChanged>,
) -> Result<(), String> {
    monitor::connectors_watch(&state, sink(on_event)).await
}

#[tauri::command]
pub async fn fs_watch(
    watches: State<'_, FileWatches>,
    path: String,
    on_event: Channel<FileChanged>,
) -> Result<u32, String> {
    Ok(files::fs_watch(&watches, path, sink(on_event)))
}

#[tauri::command]
pub async fn agent_session_watch(
    watch: State<'_, AgentSessionWatch>,
    since_days: Option<u32>,
    on_event: Channel<AgentSessionsChanged>,
) -> Result<(), String> {
    agent_sessions::agent_session_watch(&watch, since_days, sink(on_event));
    Ok(())
}

#[tauri::command]
pub fn fs_unwatch(watches: State<'_, FileWatches>, id: u32) {
    files::fs_unwatch(&watches, id);
}

#[tauri::command]
pub fn remote_access_request(remote: State<'_, Remote>) -> Option<crate::remote::AccessRequest> {
    remote.access_request()
}

#[tauri::command]
pub fn remote_decide_access(remote: State<'_, Remote>, id: String, allow: bool) {
    remote.decide_access(&id, allow);
}

#[tauri::command]
pub fn remote_status(remote: State<'_, Remote>) -> RemoteStatus {
    remote.status()
}

#[tauri::command]
pub async fn remote_regenerate_token(remote: State<'_, Remote>) -> Result<RemoteStatus, String> {
    remote.regenerate().await
}

#[tauri::command]
pub async fn remote_push_notify(
    remote: State<'_, Remote>,
    payload: serde_json::Value,
) -> Result<(), String> {
    remote.push_notify(payload).await
}

#[tauri::command]
pub fn remote_add_device(
    remote: State<'_, Remote>,
    name: String,
    scope: Scope,
) -> Result<Pairing, String> {
    remote.add_device(name, scope)
}

#[tauri::command]
pub fn remote_revoke_device(remote: State<'_, Remote>, id: u64) -> Result<RemoteStatus, String> {
    remote.revoke_device(id)
}

#[tauri::command]
pub fn remote_share_session(
    remote: State<'_, Remote>,
    agent: String,
    name: String,
    diffs: bool,
) -> Result<Pairing, String> {
    remote.share_session(agent, name, diffs)
}

#[tauri::command]
pub fn remote_unshare_session(remote: State<'_, Remote>, agent: String) -> Result<(), String> {
    remote.unshare_session(agent)
}

#[tauri::command]
pub fn app_autostart_read(app: AppHandle) -> Result<bool, String> {
    autostart::enabled(&app)
}

#[tauri::command]
pub fn app_autostart_write(app: AppHandle, value: bool) -> Result<(), String> {
    autostart::set(&app, value)
}

#[tauri::command]
pub async fn app_update_info() -> Result<working_copy::Info, String> {
    working_copy::app_update_info().await
}

#[tauri::command]
pub async fn app_update_status() -> Option<Value> {
    working_copy::app_update_status().await
}

#[tauri::command]
pub async fn app_update_changes(from: String) -> Result<Vec<working_copy::CommitChange>, String> {
    working_copy::app_update_changes(from).await
}

#[tauri::command]
pub async fn app_update_fetch() -> Result<(), String> {
    working_copy::app_update_fetch().await
}

#[tauri::command]
pub fn app_update_start() -> Result<(), String> {
    working_copy::app_update_start()
}

#[tauri::command]
pub fn app_update_cancel() -> Result<(), String> {
    working_copy::app_update_cancel()
}

#[tauri::command]
pub async fn app_rollback() -> Result<(), String> {
    working_copy::app_rollback().await
}

#[tauri::command]
pub async fn app_daemon_update() -> Result<(), String> {
    if crate::platform::RELEASE_UPDATE {
        return crate::release_update::restart_daemon().await;
    }
    working_copy::app_daemon_update().await
}

#[tauri::command]
pub fn app_restart(app: AppHandle) -> Result<(), String> {
    if !crate::platform::SELF_UPDATE {
        app.restart();
    }
    working_copy::app_restart(&app)
}

#[tauri::command]
pub fn remote_ssh_started() -> crate::ssh_remote::StartedTarget {
    crate::ssh_remote::started_target()
}

pub fn web_source<R: Runtime>(app: &AppHandle<R>) -> WebSource {
    if tauri::is_dev() {
        if let Some(url) = app.config().build.dev_url.as_ref() {
            return WebSource::Proxy(url.to_string());
        }
    }
    let resolver = app.asset_resolver();
    WebSource::Assets(Arc::new(move |path: &str| {
        let path = if path == "/" { "/index.html" } else { path };
        resolver.get(path.to_owned()).map(|asset| WebAsset {
            bytes: asset.bytes().to_vec(),
            mime: asset.mime_type().to_owned(),
        })
    }))
}

pub fn run() {
    crate::platform::adopt_login_shell_path();
    crate::release_update::adopt_bundled_cli();
    if !cfg!(debug_assertions) && std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        crate::legacy::adopt_webview_profile();
    }
    if crate::legacy::env("BERTH_SECRETS").as_deref() == Some("file") {
        if let Ok(dir) = settings::berth_dir() {
            crate::connectors::secrets::install(Box::new(
                crate::connectors::secrets::FileStore::new(dir.join("secrets.json")),
            ));
        }
    }
    let berth = tauri::async_runtime::block_on(async { Berth::spawn_starting_daemon() });
    let connectors = Arc::new(Connectors::load());
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tray::show_main(app)
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(autostart::plugin())
        .register_asynchronous_uri_scheme_protocol("berth-preview", |_ctx, request, responder| {
            let path = request.uri().path().trim_start_matches('/').to_owned();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(preview_response(&path))
            });
        });
    #[cfg(feature = "updater")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .manage(crate::release_update::ReleaseUpdate::default())
        .manage(connectors.clone())
        .manage(berth)
        .manage(SettingsWatch::default())
        .manage(FileWatches::default())
        .manage(AgentSessionWatch::default())
        .setup(move |app| {
            tauri::async_runtime::spawn(monitor::run(connectors.clone()));
            tauri::async_runtime::spawn(crate::merge_watch::run(connectors.clone()));
            tauri::async_runtime::spawn(crate::notice_watch::run(
                app.handle().clone(),
                connectors.clone(),
            ));
            tauri::async_runtime::spawn(crate::search_index::run());
            tauri::async_runtime::spawn(crate::stratum::sweep_once());
            let remote = Remote::new(connectors, web_source(app.handle()));
            let watcher = remote.clone();
            tauri::async_runtime::spawn(async move { watcher.spawn_watch() });
            app.manage(remote);
            app.manage(crate::voice::Voice::new(app.handle().clone()));
            tray::install(app.handle())?;
            crate::app_menu::install(app.handle())?;
            if crate::platform::WINDOW_CHROME.native_decorations {
                if let Some(window) = app.get_webview_window("main") {
                    window.set_decorations(true)?;
                }
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            app_show_on_startup,
            pick_project_folder,
            berth_watch,
            berth_attach,
            berth_input,
            berth_resize,
            berth_detach,
            berth_mark_seen,
            berth_prewarm,
            berth_call,
            platform_info,
            settings_read,
            settings_write,
            berth_idle_timeout_read,
            berth_idle_timeout_write,
            berth_session_archive_after_read,
            berth_session_archive_after_write,
            berth_restore_sessions_read,
            berth_restore_sessions_write,
            berth_flag_read,
            berth_flag_write,
            chat_bridge_read,
            chat_bridge_write,
            berth_worktree_base_read,
            berth_worktree_base_write,
            berth_model_rates_read,
            berth_model_rates_write,
            factory_setup_read,
            factory_compile_project,
            factory_remove_project,
            providers_read,
            claude_profile_list,
            subscription_profile_archive,
            codex_profile_list,
            cli_profile_list,
            cli_profile_save,
            cli_profile_status,
            cli_profile_login_command,
            codex_profile_save,
            codex_profile_status,
            codex_profile_login_command,
            claude_profile_save,
            subscription_quota_read,
            claude_profile_git_origin,
            claude_profile_status,
            claude_profile_gateway_path,
            claude_profile_login_command,
            providers_write,
            providers_save_acp,
            providers_remove_acp,
            acp_agent_log,
            settings_watch,
            settings_open_external,
            connectors_list,
            connectors_check,
            connectors_reconnect,
            connectors_watch,
            connectors_detect,
            connector_add,
            connector_update,
            connector_remove,
            connector_asset,
            forge_inbox,
            forge_for_worktree,
            forge_change_request,
            forge_diff,
            forge_discussions,
            forge_reply,
            forge_comment,
            forge_resolve,
            forge_pipeline,
            merge_watch_list,
            merge_watch_set,
            forge_file,
            forge_source,
            mr_fetch_source,
            worktree_base_source,
            worktree_base_prefetch,
            fs_read_text,
            html_preview_open,
            review_queue,
            review_adapter,
            fs_read_doc,
            fs_write_text,
            fs_read_binary,
            fs_watch,
            fs_unwatch,
            fs_list_markdown,
            fs_list_dirs,
            worktree_changes,
            worktree_commits,
            worktree_git_state,
            worktree_git_step,
            forge_create_change_request,
            project_repo_url,
            fs_open_external,
            stratum_probe,
            stratum_visualize,
            stratum_progress,
            stratum_release,
            cleanup_scan,
            cleanup_sizes,
            cleanup_unlink,
            cleanup_finish,
            cleanup_diff,
            agent_sessions_list,
            history_projects,
            hub_address,
            hub_sign_in,
            hub_sign_in_cancel,
            agent_session_watch,
            agent_session_transcript,
            search_conversations,
            agent_subagent_transcript,
            slash_commands,
            jira_search,
            jira_issue,
            confluence_search,
            confluence_page,
            ai_list,
            ai_check,
            ai_refresh,
            ai_login,
            ai_logout,
            ai_key_set,
            ai_key_remove,
            ai_env,
            remote_status,
            remote_access_request,
            remote_decide_access,
            remote_regenerate_token,
            remote_add_device,
            remote_revoke_device,
            remote_share_session,
            remote_unshare_session,
            remote_push_notify,
            tray::tray_status,
            tray::tray_cleanup,
            crate::voice::voice_models,
            crate::voice::voice_listen,
            crate::voice::voice_stop,
            crate::voice::voice_cancel,
            crate::voice::voice_download_model,
            crate::voice::voice_cancel_download,
            crate::voice::voice_remove_model,
            crate::voice::voice_remove_models,
            crate::voice::voice_link_local,
            crate::voice::voice_unload,
            crate::voice::voice_shared_dictionary_read,
            crate::voice::voice_shared_dictionary_write,
            crate::voice::voice_setup_status,
            crate::voice::voice_setup_install,
            app_autostart_read,
            app_autostart_write,
            app_update_info,
            app_update_status,
            app_update_changes,
            app_update_fetch,
            app_update_start,
            app_update_cancel,
            app_rollback,
            app_daemon_update,
            app_restart,
            remote_ssh_started,
            crate::release_update::app_version,
            crate::release_update::app_release_status,
            crate::release_update::app_release_check,
            crate::release_update::app_release_install,
            crate::diagnostics::diagnostics_build,
            crate::diagnostics::diagnostics_save,
        ])
        .build(tauri::generate_context!())
        .expect("error while building berth desktop")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                crate::stratum::shutdown();
                if let Some(remote) = app.try_state::<Remote>() {
                    remote.shutdown();
                }
            }
            if crate::platform::reopens_main_window(&event) {
                tray::show_main(app);
            }
        });
}
