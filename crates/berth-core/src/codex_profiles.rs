use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const PREFIX: &str = "codex-profile-";
pub const HOME_ENV: &str = "CODEX_HOME";
pub const SQLITE_ENV: &str = "CODEX_SQLITE_HOME";
pub const FILE_AUTH_ARG: &str = "cli_auth_credentials_store=\"file\"";
pub const AUTH_ENV: &[&str] = &[
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "OPENAI_BASE_URL",
];
const SHARED_DIRS: &[&str] = &["sessions", "archived_sessions", "thread-writer-locks"];
const SHARED_ASSET_DIRS: &[&str] = &[
    "skills",
    "rules",
    "agents",
    "prompts",
    "plugins",
    "plugin-sources",
];
const CONFIG_AUTH_KEYS: &[&str] = &[
    "auth",
    "api_key",
    "openai_api_key",
    "codex_api_key",
    "codex_access_token",
    "openai_base_url",
    "chatgpt_base_url",
    "access_token",
    "auth_token",
    "bearer_token",
    "experimental_bearer_token",
    "cli_auth_credentials_store",
    "forced_login_method",
    "forced_chatgpt_workspace_id",
    "model_provider",
    "model_providers",
];

pub fn new_id() -> String {
    format!(
        "{PREFIX}{}",
        ulid::Ulid::generate().to_string().to_ascii_lowercase()
    )
}

pub fn is_profile(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|suffix| {
        suffix.len() == 26
            && suffix
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && suffix.parse::<ulid::Ulid>().is_ok()
    })
}

pub fn home(id: &str) -> Option<PathBuf> {
    is_profile(id).then(|| crate::paths::data_dir().join("codex-profiles").join(id))
}

pub fn default_home() -> Option<PathBuf> {
    crate::env::non_empty(HOME_ENV)
        .map(PathBuf::from)
        .or_else(|| crate::env::home_dir().map(|home| home.join(".codex")))
}

pub fn auth_file_is_private(home: &Path) -> bool {
    fs::symlink_metadata(home.join("auth.json"))
        .is_ok_and(|meta| meta.is_file() && !crate::platform::is_link(&meta))
}

pub fn prepare(shared: &Path, profile: &Path) -> io::Result<PathBuf> {
    crate::claude_profiles::create_config_dir(shared)?;
    crate::claude_profiles::create_config_dir(profile)?;
    let base = shared.canonicalize()?;
    let shadow = profile.canonicalize()?;
    if shadow.starts_with(&base) || base.starts_with(&shadow) || !auth_file_is_private(&shadow) {
        return Err(io::Error::other(
            "a separate Codex home with its own sign-in is required",
        ));
    }
    for name in SHARED_DIRS {
        let target = base.join(name);
        crate::claude_profiles::create_config_dir(&target)?;
        let target = target.canonicalize()?;
        if target.parent() != Some(base.as_path()) {
            return Err(io::Error::other(
                "a shared Codex session directory points outside Codex home",
            ));
        }
        let link = shadow.join(name);
        match fs::symlink_metadata(&link) {
            Ok(meta) if crate::platform::is_link(&meta) => {
                if link.canonicalize()? != target {
                    return Err(io::Error::other(
                        "a Codex session link points to a different home",
                    ));
                }
                continue;
            }
            Ok(meta) if meta.is_dir() => fs::remove_dir(&link)?,
            Ok(_) => {
                return Err(io::Error::other(
                    "a local file blocks the Codex session link",
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Err(error) = crate::platform::link_dir(&target, &link) {
            if link.canonicalize().ok().as_ref() != Some(&target) {
                return Err(error);
            }
        }
    }
    let sqlite = shadow.join("sqlite");
    crate::claude_profiles::create_config_dir(&sqlite)?;
    if sqlite.canonicalize()?.parent() != Some(shadow.as_path()) {
        return Err(io::Error::other(
            "the profile SQLite directory must stay private",
        ));
    }
    refresh_shared_config(&base, &shadow)?;
    Ok(crate::platform::strip_verbatim_prefix(shadow))
}

fn refresh_shared_config(source: &Path, profile: &Path) -> io::Result<()> {
    refresh_config_toml(source, profile)?;
    crate::claude_profiles::copy_shared_file(
        &source.join("hooks.json"),
        &profile.join("hooks.json"),
    )?;
    crate::claude_profiles::copy_shared_file(
        &source.join("AGENTS.md"),
        &profile.join("AGENTS.md"),
    )?;
    for name in SHARED_ASSET_DIRS {
        crate::claude_profiles::link_shared_dir(&source.join(name), &profile.join(name))?;
    }
    Ok(())
}

fn refresh_config_toml(source: &Path, profile: &Path) -> io::Result<()> {
    let source_text = match fs::read_to_string(source.join("config.toml")) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut table: toml::Table = toml::from_str(source_text.trim_start_matches('\u{feff}'))
        .map_err(|_| io::Error::other("Invalid shared Codex config.toml"))?;
    strip_auth_keys(&mut table);
    if let Some(set) = table
        .get_mut("shell_environment_policy")
        .and_then(toml::Value::as_table_mut)
        .and_then(|policy| policy.get_mut("set"))
        .and_then(toml::Value::as_table_mut)
    {
        for key in AUTH_ENV {
            set.remove(*key);
        }
    }
    if let Some(profiles) = table
        .get_mut("profiles")
        .and_then(toml::Value::as_table_mut)
    {
        for (_, entry) in profiles.iter_mut() {
            if let Some(sub) = entry.as_table_mut() {
                strip_auth_keys(sub);
            }
        }
    }
    preserve_profile_hook_state(&profile.join("config.toml"), &mut table);
    let rendered = toml::to_string_pretty(&table)
        .map_err(|_| io::Error::other("Could not serialize Codex config.toml"))?;
    crate::claude_profiles::write_shared_file(&profile.join("config.toml"), rendered.as_bytes())
}

fn strip_auth_keys(table: &mut toml::Table) {
    for key in CONFIG_AUTH_KEYS {
        table.remove(*key);
    }
}

fn preserve_profile_hook_state(profile_config: &Path, target: &mut toml::Table) {
    let Ok(existing_text) = fs::read_to_string(profile_config) else {
        return;
    };
    let Ok(existing) = toml::from_str::<toml::Table>(existing_text.trim_start_matches('\u{feff}'))
    else {
        return;
    };
    let Some(existing_state) = existing
        .get("hooks")
        .and_then(toml::Value::as_table)
        .and_then(|hooks| hooks.get("state"))
        .and_then(toml::Value::as_table)
    else {
        return;
    };
    if existing_state.is_empty() {
        return;
    }
    let hooks_entry = target
        .entry("hooks")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !hooks_entry.is_table() {
        *hooks_entry = toml::Value::Table(toml::Table::new());
    }
    let hooks_table = hooks_entry.as_table_mut().expect("hooks table");
    let state_entry = hooks_table
        .entry("state")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !state_entry.is_table() {
        *state_entry = toml::Value::Table(toml::Table::new());
    }
    let state_table = state_entry.as_table_mut().expect("hooks state table");
    for (key, value) in existing_state {
        state_table.insert(key.clone(), value.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_codex_auth_and_sqlite_share_only_session_directories() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let account = dir.path().join("profile");
        fs::create_dir(&base).unwrap();
        fs::create_dir(&account).unwrap();
        fs::write(base.join("auth.json"), "{}").unwrap();
        fs::write(account.join("auth.json"), r#"{"fixture": true}"#).unwrap();
        fs::write(base.join("state_5.sqlite"), "base database fixture").unwrap();
        let home = prepare(&base, &account).unwrap();
        assert_eq!(
            fs::read_to_string(home.join("auth.json")).unwrap(),
            r#"{"fixture": true}"#
        );
        assert!(!home.join("state_5.sqlite").exists());
        assert_ne!(
            home.join("sqlite").canonicalize().unwrap(),
            base.canonicalize().unwrap()
        );
        fs::write(base.join("sessions/one.jsonl"), "thread fixture").unwrap();
        assert_eq!(
            fs::read_to_string(home.join("sessions/one.jsonl")).unwrap(),
            "thread fixture"
        );
        assert!(prepare(&base, &account).is_ok());
        assert!(prepare(&base, &base).is_err());
    }

    #[test]
    fn inherits_filtered_config_hooks_instructions_and_assets_with_private_auth_and_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let account = dir.path().join("profile");
        fs::create_dir(&base).unwrap();
        fs::create_dir(&account).unwrap();
        fs::write(base.join("auth.json"), r#"{"account":"shared-private"}"#).unwrap();
        fs::write(
            account.join("auth.json"),
            r#"{"account":"profile-private"}"#,
        )
        .unwrap();
        fs::write(base.join("state_5.sqlite"), "shared db").unwrap();
        fs::write(base.join(".codex-global-state.json"), "{}").unwrap();
        fs::write(
            base.join("config.toml"),
            r#"
model = "gpt-5.4"
model_reasoning_effort = "high"
cli_auth_credentials_store = "keyring"
api_key = "fixture-api-value"
openai_api_key = "fixture-openai-value"
openai_base_url = "https://proxy.example.test"
forced_login_method = "chatgpt"
forced_chatgpt_workspace_id = "ws-private"
model_provider = "custom"

[auth]
token = "fixture-token"

[model_providers.custom]
base_url = "https://proxy.example.test"
experimental_bearer_token = "fixture-bearer"

[memories]
generate_memories = true
use_memories = true

[mcp_servers.memory]
command = "node"
args = ["memory.js"]

[shell_environment_policy]
inherit = "all"

[shell_environment_policy.set]
OPENAI_API_KEY = "fixture-env-key"
CODEX_ACCESS_TOKEN = "fixture-env-token"
SHARED_FLAG = "1"

[profiles.work]
model = "gpt-5.4"
api_key = "fixture-profile-key"
model_provider = "custom"
"#,
        )
        .unwrap();
        fs::write(
            account.join("config.toml"),
            r#"
[hooks.state.'profile/hooks.json:stop:0:0']
trusted_hash = "profile-hash"
"#,
        )
        .unwrap();
        fs::write(base.join("hooks.json"), r#"{"hooks":{"Stop":[]}}"#).unwrap();
        fs::write(base.join("AGENTS.md"), "Shared codex rules").unwrap();
        fs::create_dir(base.join("skills")).unwrap();
        fs::write(base.join("skills/marker.md"), "shared skill").unwrap();
        fs::create_dir(base.join("rules")).unwrap();
        fs::write(base.join("rules/default.rules"), "shared rule").unwrap();
        fs::create_dir(base.join("plugins")).unwrap();
        fs::write(base.join("plugins/marker"), "shared plugin").unwrap();

        let home = prepare(&base, &account).unwrap();

        let cfg: toml::Table =
            toml::from_str(&fs::read_to_string(home.join("config.toml")).unwrap()).unwrap();
        assert_eq!(cfg["model"].as_str(), Some("gpt-5.4"));
        assert_eq!(cfg["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(cfg["memories"]["use_memories"].as_bool(), Some(true));
        assert_eq!(
            cfg["mcp_servers"]["memory"]["command"].as_str(),
            Some("node")
        );
        assert_eq!(
            cfg["shell_environment_policy"]["set"]["SHARED_FLAG"].as_str(),
            Some("1")
        );
        assert!(cfg["shell_environment_policy"]["set"]
            .get("OPENAI_API_KEY")
            .is_none());
        assert!(cfg["shell_environment_policy"]["set"]
            .get("CODEX_ACCESS_TOKEN")
            .is_none());
        for forbidden in [
            "auth",
            "api_key",
            "openai_api_key",
            "openai_base_url",
            "cli_auth_credentials_store",
            "forced_login_method",
            "forced_chatgpt_workspace_id",
            "model_provider",
            "model_providers",
        ] {
            assert!(
                !cfg.contains_key(forbidden),
                "Codex config.toml leaked forbidden key `{forbidden}`"
            );
        }
        assert!(cfg["profiles"]["work"].get("api_key").is_none());
        assert!(cfg["profiles"]["work"].get("model_provider").is_none());
        assert_eq!(cfg["profiles"]["work"]["model"].as_str(), Some("gpt-5.4"));
        assert_eq!(
            cfg["hooks"]["state"]["profile/hooks.json:stop:0:0"]["trusted_hash"].as_str(),
            Some("profile-hash")
        );

        assert_eq!(
            fs::read_to_string(home.join("hooks.json")).unwrap(),
            r#"{"hooks":{"Stop":[]}}"#
        );
        assert_eq!(
            fs::read_to_string(home.join("AGENTS.md")).unwrap(),
            "Shared codex rules"
        );
        assert_eq!(
            fs::read_to_string(home.join("skills/marker.md")).unwrap(),
            "shared skill"
        );
        assert_eq!(
            fs::read_to_string(home.join("rules/default.rules")).unwrap(),
            "shared rule"
        );
        assert_eq!(
            fs::read_to_string(home.join("plugins/marker")).unwrap(),
            "shared plugin"
        );

        assert_eq!(
            fs::read_to_string(home.join("auth.json")).unwrap(),
            r#"{"account":"profile-private"}"#
        );
        assert!(!home.join("state_5.sqlite").exists());
        assert!(!home.join(".codex-global-state.json").exists());
    }
}
