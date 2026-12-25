mod acp_history;
pub mod agent_sessions;
#[cfg(feature = "desktop")]
mod app_menu;
#[cfg(feature = "desktop")]
mod autostart;
pub mod berth;
mod changes;
mod chat_bridge;
mod cleanup;
mod commands;
pub mod connectors;
mod daemon_start;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod diagnostics;
mod driver;
mod factory_setup;
pub mod files;
mod git_step;
mod history_projects;
pub mod html_preview;
pub mod hub_sign_in;
pub use berth_core::host_text;
mod claude_profiles;
mod cli_profiles;
mod codex_profiles;
pub mod legacy;
pub mod merge_watch;
mod mr_checkout;
mod new_worktree_base;
#[cfg(feature = "desktop")]
mod notice_watch;
pub mod platform;
mod providers;
pub mod push;
#[cfg(feature = "desktop")]
mod release_update;
pub mod remote;
pub mod remote_devices;
mod review;
pub mod rpc;
pub mod search_index;
pub mod settings;
pub mod sink;
pub mod slash_commands;
pub mod ssh_remote;
pub mod stratum;
mod subscription_quota;
pub mod tailscale;
#[cfg(feature = "desktop")]
mod taskbar;
#[cfg(feature = "desktop")]
mod tray;
#[cfg(feature = "desktop")]
mod voice;
#[cfg(feature = "desktop")]
mod working_copy;

#[cfg(feature = "desktop")]
pub const IDENTIFIER: &str = "dev.berth.desktop";

#[cfg(feature = "desktop")]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    desktop::run();
}
