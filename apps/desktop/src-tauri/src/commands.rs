use serde::Serialize;
use serde_json::Value;

pub fn to_json<T: Serialize>(result: Result<T, String>) -> Result<Value, String> {
    result.and_then(|value| serde_json::to_value(value).map_err(|error| error.to_string()))
}

macro_rules! plain_commands {
    ($then:ident) => {
        $then! {
            state connectors_list() = $crate::connectors::connectors_list;
            state connectors_check() = $crate::connectors::connectors_check;
            state connectors_reconnect() = $crate::connectors::monitor::connectors_reconnect;
            state connectors_detect() = $crate::connectors::connectors_detect;
            state connector_add(
                kind: $crate::connectors::types::Kind,
                base_url: String,
                label: Option<String>,
                auth: $crate::connectors::types::AuthMode,
                token: Option<String>,
                email: Option<String>
            ) = $crate::connectors::connector_add;
            state connector_update(
                id: String,
                label: Option<String>,
                token: Option<String>,
                email: Option<String>
            ) = $crate::connectors::connector_update;
            state connector_remove(id: String) = $crate::connectors::connector_remove;
            state connector_asset(id: String, url: String) = $crate::connectors::connector_asset;
            state forge_inbox() = $crate::connectors::forge::forge_inbox;
            state forge_for_worktree(path: String, branch: String) = $crate::connectors::forge::forge_for_worktree;
            state forge_change_request(connector: String, project: String, number: u64) = $crate::connectors::forge::forge_change_request;
            state forge_diff(connector: String, project: String, number: u64) = $crate::connectors::forge::forge_diff;
            state forge_discussions(connector: String, project: String, number: u64) = $crate::connectors::forge::forge_discussions;
            state forge_reply(connector: String, project: String, number: u64, discussion: String, body: String) = $crate::connectors::forge::forge_reply;
            state forge_comment(connector: String, project: String, number: u64, body: String) = $crate::connectors::forge::forge_comment;
            state forge_resolve(connector: String, project: String, number: u64, discussion: String, resolved: bool) = $crate::connectors::forge::forge_resolve;
            state forge_pipeline(connector: String, project: String, number: u64) = $crate::connectors::forge::forge_pipeline;
            state forge_file(connector: String, project: String, r#ref: String, path: String) = $crate::connectors::forge::forge_file;
            state forge_source(connector: String, project: String, number: u64) = $crate::connectors::forge::forge_source;
            free mr_fetch_source(repo: String, branch: String, local: String, fork: Option<$crate::connectors::types::Fork>) = $crate::mr_checkout::mr_fetch_source;
            free worktree_base_source(repo: String, branch: String) = $crate::new_worktree_base::worktree_base_source;
            free worktree_base_prefetch(repo: String, branch: String) = $crate::new_worktree_base::worktree_base_prefetch;
            state jira_search(connector: String, jql: String, start: Option<u32>, limit: Option<u32>) = $crate::connectors::jira::jira_search;
            state jira_issue(connector: String, key: String) = $crate::connectors::jira::jira_issue;
            state confluence_search(connector: String, text: String, limit: Option<u32>) = $crate::connectors::confluence::confluence_search;
            state confluence_page(connector: String, id: String) = $crate::connectors::confluence::confluence_page;
            state ai_list() = $crate::connectors::ai::ai_list;
            state ai_check() = $crate::connectors::ai::ai_check;
            state ai_refresh(kind: $crate::connectors::ai::AiKind) = $crate::connectors::ai::ai_refresh;
            state ai_key_set(kind: $crate::connectors::ai::AiKind, key: String) = $crate::connectors::ai::ai_key_set;
            state ai_key_remove(kind: $crate::connectors::ai::AiKind) = $crate::connectors::ai::ai_key_remove;
            local_state ai_login(kind: $crate::connectors::ai::AiKind) = $crate::connectors::ai::ai_login;
            local_state ai_logout(kind: $crate::connectors::ai::AiKind) = $crate::connectors::ai::ai_logout;
            local_state ai_env() = $crate::connectors::ai::ai_env;
            free platform_info() = $crate::platform::platform_info;
            free settings_read(file: Option<$crate::settings::ConfigFile>) = $crate::settings::settings_read;
            free settings_write(text: String, file: Option<$crate::settings::ConfigFile>) = $crate::settings::settings_write;
            free berth_idle_timeout_read() = $crate::settings::berth_idle_timeout_read;
            free berth_idle_timeout_write(value: String) = $crate::settings::berth_idle_timeout_write;
            free berth_session_archive_after_read() = $crate::settings::berth_session_archive_after_read;
            free berth_session_archive_after_write(value: String) = $crate::settings::berth_session_archive_after_write;
            free berth_restore_sessions_read() = $crate::settings::berth_restore_sessions_read;
            free berth_restore_sessions_write(value: bool) = $crate::settings::berth_restore_sessions_write;
            free berth_flag_read(key: String) = $crate::settings::berth_flag_read;
            free berth_flag_write(key: String, value: bool) = $crate::settings::berth_flag_write;
            free chat_bridge_read() = $crate::chat_bridge::chat_bridge_read;
            free chat_bridge_write(telegram_token: String, telegram_chat: String, telegram_owner: String, webhook_url: String) = $crate::chat_bridge::chat_bridge_write;
            free berth_worktree_base_read() = $crate::settings::berth_worktree_base_read;
            free berth_worktree_base_write(value: std::collections::BTreeMap<String, String>) = $crate::settings::berth_worktree_base_write;
            free berth_model_rates_read() = $crate::settings::berth_model_rates_read;
            free berth_model_rates_write(value: berth_core::model_access::ModelRates) = $crate::settings::berth_model_rates_write;
            free factory_setup_read(repos: std::collections::BTreeMap<String, String>) = $crate::factory_setup::factory_setup_read;
            free factory_compile_project(input: $crate::factory_setup::FactoryProjectInput) = $crate::factory_setup::factory_compile_project;
            free factory_remove_project(project: String) = $crate::factory_setup::factory_remove_project;
            free providers_read() = $crate::providers::providers_read;
            local_free subscription_profile_archive(id: String, archived: bool) = $crate::claude_profiles::subscription_profile_archive;
            local_free claude_profile_list() = $crate::claude_profiles::claude_profile_list;
            local_free codex_profile_list() = $crate::codex_profiles::codex_profile_list;
            local_free cli_profile_list() = $crate::cli_profiles::cli_profile_list;
            local_free cli_profile_save(family: String, id: Option<String>, name: String) = $crate::cli_profiles::cli_profile_save;
            local_free cli_profile_status(id: String) = $crate::cli_profiles::cli_profile_status;
            local_free cli_profile_login_command(id: String) = $crate::cli_profiles::cli_profile_login_command;
            local_free codex_profile_save(id: Option<String>, name: String) = $crate::codex_profiles::codex_profile_save;
            local_free codex_profile_status(id: String) = $crate::codex_profiles::codex_profile_status;
            local_free codex_profile_login_command(id: String) = $crate::codex_profiles::codex_profile_login_command;
            local_free claude_profile_save(id: Option<String>, name: String, git_hosts: Option<Vec<String>>, limits: Option<$crate::claude_profiles::QuotaConfig>, allow_unrestricted: Option<bool>) = $crate::claude_profiles::claude_profile_save;
            local_free subscription_quota_read(id: String) = $crate::subscription_quota::subscription_quota_read;
            local_free claude_profile_git_origin(repo: String) = $crate::claude_profiles::claude_profile_git_origin;
            local_free claude_profile_status(id: String) = $crate::claude_profiles::claude_profile_status;
            local_free claude_profile_gateway_path(id: String) = $crate::claude_profiles::claude_profile_gateway_path;
            local_free claude_profile_login_command(id: String) = $crate::claude_profiles::claude_profile_login_command;
            free providers_write(id: String, acp: bool, enabled: bool) = $crate::providers::providers_write;
            free providers_save_acp(id: String, name: String, command: String, args: Vec<String>, create_only: Option<bool>) = $crate::providers::providers_save_acp;
            free providers_remove_acp(id: String) = $crate::providers::providers_remove_acp;
            free acp_agent_log(agent: String) = $crate::providers::acp_agent_log;
            free agent_sessions_list(since_days: Option<u32>) = $crate::agent_sessions::agent_sessions_list;
            free agent_session_transcript(harness: $crate::agent_sessions::Harness, id: String, tail: Option<u32>, reach: Option<String>) = $crate::agent_sessions::agent_session_transcript;
            free agent_subagent_transcript(harness: $crate::agent_sessions::Harness, id: String, call_id: String, tail: Option<u32>) = $crate::agent_sessions::agent_subagent_transcript;
            free search_conversations(query: String, limit: Option<u32>) = $crate::search_index::search_conversations;
            free slash_commands(harness: $crate::agent_sessions::Harness, cwd: String) = $crate::slash_commands::slash_commands;
            free review_queue(repo: String) = $crate::review::review_queue;
            free review_adapter(repo: String) = $crate::review::review_adapter;
            free fs_read_text(path: String) = $crate::files::fs_read_text;
            free html_preview_open(path: String) = $crate::html_preview::html_preview_open;
            free fs_read_doc(path: String) = $crate::files::fs_read_doc;
            free fs_write_text(path: String, text: String, expected: String) = $crate::files::fs_write_text;
            free fs_read_binary(path: String) = $crate::files::fs_read_binary;
            free fs_list_markdown(root: String) = $crate::files::fs_list_markdown;
            free fs_list_dirs(root: String) = $crate::files::fs_list_dirs;
            local_free history_projects() = $crate::history_projects::history_projects;
            local_free hub_address() = $crate::hub_sign_in::hub_address;
            local_free hub_sign_in(provider: String) = $crate::hub_sign_in::hub_sign_in;
            local_free hub_sign_in_cancel() = $crate::hub_sign_in::hub_sign_in_cancel;
            free worktree_changes(path: String, scope: Option<String>) = $crate::changes::worktree_changes;
            free worktree_commits(path: String) = $crate::changes::worktree_commits;
            free worktree_git_state(path: String) = $crate::git_step::worktree_git_state;
            free worktree_git_step(path: String, step: String, message: Option<String>) = $crate::git_step::worktree_git_step;
            state forge_create_change_request(path: String, branch: String, target: String, title: String, description: String) = $crate::connectors::forge::forge_create_change_request;
            free project_repo_url(path: String) = $crate::connectors::forge::project_repo_url;
            free merge_watch_list() = $crate::merge_watch::merge_watch_list;
            free merge_watch_set(connector: String, project: String, number: u64, on: bool) = $crate::merge_watch::merge_watch_set;
            local_free settings_open_external(file: Option<$crate::settings::ConfigFile>) = $crate::settings::settings_open_external;
            local_free fs_open_external(path: String, line: Option<u32>, column: Option<u32>) = $crate::files::fs_open_external;
            local_free stratum_probe(repo: String, target: String) = $crate::stratum::stratum_probe;
            local_state stratum_visualize(connector: String, project: String, number: u64, repo: String, target: String) = $crate::stratum::stratum_visualize;
            local_free stratum_progress(connector: String, project: String, number: u64) = $crate::stratum::stratum_progress;
            local_free stratum_release(key: String) = $crate::stratum::stratum_release;
            local_state cleanup_scan(projects: Vec<$crate::cleanup::ScanProject>, stale_days: u32) = $crate::cleanup::cleanup_scan;
            local_free cleanup_sizes(paths: Vec<String>) = $crate::cleanup::cleanup_sizes;
            local_free cleanup_unlink(repo: String, path: String, remove: bool) = $crate::cleanup::cleanup_unlink;
            local_free cleanup_finish(repo: String, branch: Option<String>, delete_branch: bool) = $crate::cleanup::cleanup_finish;
            local_free cleanup_diff(path: String) = $crate::cleanup::cleanup_diff;
        }
    };
}

pub(crate) use plain_commands;
