use crate::{agent::CLI_PROFILE_FAMILIES, AgentKind};
use std::path::{Path, PathBuf};
use std::{fs, io};

pub(crate) const ANTIGRAVITY_DATA_DIR: &str = "antigravity-cli";

pub const FAMILIES: [AgentKind; 2] = CLI_PROFILE_FAMILIES;

pub fn config_key(family: AgentKind) -> &'static str {
    family
        .cli_profile_adapter()
        .expect("not a CLI profile family")
        .config_key()
}

pub fn new_id(family: AgentKind) -> String {
    format!(
        "{}-profile-{}",
        family.as_str(),
        ulid::Ulid::generate().to_string().to_ascii_lowercase()
    )
}

pub fn kind(id: &str) -> Option<AgentKind> {
    let (family, suffix) = id.split_once("-profile-")?;
    if suffix.len() != 26
        || !suffix
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        || suffix.parse::<ulid::Ulid>().is_err()
    {
        return None;
    }
    AgentKind::parse(family).filter(|kind| kind.cli_profile_adapter().is_some())
}

pub fn home(id: &str) -> Option<PathBuf> {
    kind(id).map(|family| {
        crate::paths::data_dir()
            .join(format!("{}-profiles", family.as_str()))
            .join(id)
    })
}

pub fn named_homes(family: AgentKind) -> Vec<(String, PathBuf)> {
    let root = crate::paths::data_dir().join(format!("{}-profiles", family.as_str()));
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .filter(|(id, _)| AgentKind::is_named_profile(id) && AgentKind::of_provider(id) == family)
        .collect()
}

pub fn antigravity_data_dir(home: &Path) -> PathBuf {
    home.join(ANTIGRAVITY_DATA_DIR)
}

pub fn arguments(family: AgentKind, home: &Path) -> Vec<std::ffi::OsString> {
    family
        .cli_profile_adapter()
        .map(|adapter| adapter.arguments(home))
        .unwrap_or_default()
}

pub fn prepare(family: AgentKind, home: &Path) -> io::Result<()> {
    fn assert_private(path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if crate::platform::is_link(&metadata) => Err(io::Error::other(
                "Profile storage cannot be a filesystem link",
            )),
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
    if let Some(parent) = home.parent() {
        assert_private(parent)?;
    }
    assert_private(home)?;
    let adapter = family
        .cli_profile_adapter()
        .ok_or_else(|| io::Error::other("Unknown CLI profile"))?;
    let (credential_location, create_credential_dir) = adapter.credential_location(home);
    assert_private(&credential_location)?;
    crate::claude_profiles::create_config_dir(home)?;
    if create_credential_dir {
        crate::claude_profiles::create_config_dir(&credential_location)?;
    }
    Ok(())
}

pub fn auth_env(family: AgentKind) -> &'static [&'static str] {
    family
        .cli_profile_adapter()
        .map(|adapter| adapter.auth_env())
        .unwrap_or_default()
}

pub fn profile_env(family: AgentKind, home: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    family
        .cli_profile_adapter()
        .map(|adapter| adapter.profile_env(home))
        .unwrap_or_default()
}

pub fn shared_home(family: AgentKind) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    family
        .cli_profile_adapter()
        .and_then(|adapter| adapter.shared_home())
}

const JSON_AUTH_KEYS: &[&str] = &[
    "auth",
    "apiKey",
    "api_key",
    "credentials",
    "oauth",
    "selectedAuthType",
    "googleAccount",
    "account",
    "token",
    "access_token",
    "auth_token",
];

pub fn refresh_shared_config(family: AgentKind, source: &Path, profile: &Path) -> io::Result<()> {
    let adapter = family
        .cli_profile_adapter()
        .ok_or_else(|| io::Error::other("Unknown CLI profile"))?;
    crate::claude_profiles::create_config_dir(profile)?;
    crate::claude_profiles::assert_separate_dirs(source, profile)?;
    if !source.is_dir() {
        return Ok(());
    }
    let env_keys = adapter.auth_env();
    let layout = adapter.shared_layout();
    for rel in layout.toml_files {
        copy_sanitized_toml(
            &source.join(rel),
            &profile.join(rel),
            layout.toml_auth_keys,
            env_keys,
        )?;
    }
    for rel in layout.json_files {
        copy_sanitized_json(
            &source.join(rel),
            &profile.join(rel),
            env_keys,
            layout.strip_security_auth,
        )?;
    }
    for rel in layout.copy_files {
        crate::claude_profiles::copy_shared_file(&source.join(rel), &profile.join(rel))?;
    }
    for rel in layout.link_dirs {
        crate::claude_profiles::link_shared_dir(&source.join(rel), &profile.join(rel))?;
    }
    Ok(())
}

fn copy_sanitized_json(
    source: &Path,
    dest: &Path,
    auth_env_keys: &[&str],
    strip_security_auth: bool,
) -> io::Result<()> {
    let text = match fs::read_to_string(source) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut value: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| io::Error::other("Invalid shared CLI settings JSON"))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| io::Error::other("Shared CLI settings JSON must be an object"))?;
    for key in JSON_AUTH_KEYS {
        object.remove(*key);
    }
    if strip_security_auth {
        let remove_security = object
            .get_mut("security")
            .and_then(serde_json::Value::as_object_mut)
            .is_some_and(|security| {
                security.remove("auth");
                security.is_empty()
            });
        if remove_security {
            object.remove("security");
        }
    }
    if let Some(env) = object
        .get_mut("env")
        .and_then(serde_json::Value::as_object_mut)
    {
        for key in auth_env_keys {
            env.remove(*key);
        }
    }
    crate::claude_profiles::write_shared_file(dest, &serde_json::to_vec_pretty(&value)?)
}

fn copy_sanitized_toml(
    source: &Path,
    dest: &Path,
    auth_keys: &[&str],
    auth_env_keys: &[&str],
) -> io::Result<()> {
    let text = match fs::read_to_string(source) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut table: toml::Table = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| io::Error::other("Invalid shared CLI config.toml"))?;
    for key in auth_keys {
        table.remove(*key);
    }
    if let Some(env) = table.get_mut("env").and_then(toml::Value::as_table_mut) {
        for key in auth_env_keys {
            env.remove(*key);
        }
    }
    let rendered = toml::to_string_pretty(&table)
        .map_err(|_| io::Error::other("Could not serialize CLI config.toml"))?;
    crate::claude_profiles::write_shared_file(dest, rendered.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_cli_profiles_do_not_share_login_files_or_grok_leaders() {
        let parent = tempfile::tempdir().unwrap();
        let first = parent.path().join(new_id(AgentKind::Grok));
        let second = parent.path().join(new_id(AgentKind::Grok));
        for dir in [&first, &second] {
            prepare(AgentKind::Grok, dir).unwrap();
            assert_eq!(
                kind(dir.file_name().unwrap().to_str().unwrap()),
                Some(AgentKind::Grok)
            );
        }
        assert_ne!(
            profile_env(AgentKind::Grok, &first),
            profile_env(AgentKind::Grok, &second)
        );
        assert_ne!(
            arguments(AgentKind::Grok, &first),
            arguments(AgentKind::Grok, &second)
        );
        assert_eq!(kind("grok-profile-../../outside"), None);
    }

    #[test]
    fn antigravity_storage_is_scoped_to_the_profile() {
        let parent = tempfile::tempdir().unwrap();
        let home = parent.path().join(new_id(AgentKind::Antigravity));
        prepare(AgentKind::Antigravity, &home).unwrap();
        assert!(antigravity_data_dir(&home).is_dir());
        let env = profile_env(AgentKind::Antigravity, &home);
        assert!(env.contains(&("GEMINI_HOME", home.clone().into_os_string())));
        assert!(env.contains(&("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1".into())));
        assert!(arguments(AgentKind::Antigravity, &home).contains(&home.into_os_string()));
    }

    #[test]
    fn antigravity_profile_inherits_shared_config_and_assets_without_auth_or_state() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("shared-gemini");
        let profile = root.path().join(new_id(AgentKind::Antigravity));
        fs::create_dir_all(source.join("config/rules")).unwrap();
        fs::create_dir_all(source.join("config/skills")).unwrap();
        fs::create_dir_all(source.join("config/plugins")).unwrap();
        fs::create_dir_all(source.join("antigravity-cli")).unwrap();
        fs::write(
            source.join("settings.json"),
            r#"{"hooks":{"SessionStart":[]},"security":{"auth":{"selectedType":"oauth"}},"apiKey":"fixture-secret","env":{"GEMINI_API_KEY":"fixture-env","SHARED":"ok"}}"#,
        )
        .unwrap();
        fs::write(
            source.join("antigravity-cli/settings.json"),
            r#"{"model":"gemini-3","notifications":true,"auth":{"token":"fixture-tok"}}"#,
        )
        .unwrap();
        fs::write(
            source.join("antigravity-cli/oauth_creds.json"),
            r#"{"token":"shared-oauth"}"#,
        )
        .unwrap();
        fs::write(source.join("google_accounts.json"), r#"{"active":"me"}"#).unwrap();
        fs::write(
            source.join("config/hooks.json"),
            r#"{"claude-sync":{"Stop":[]}}"#,
        )
        .unwrap();
        fs::write(
            source.join("config/mcp_config.json"),
            r#"{"mcpServers":{"memory":{"command":"node"}}}"#,
        )
        .unwrap();
        fs::write(source.join("config/AGENTS.md"), "Shared agy rules").unwrap();
        fs::write(source.join("config/rules/global.md"), "rule body").unwrap();
        fs::write(source.join("config/skills/marker.md"), "skill body").unwrap();
        fs::write(source.join("config/plugins/marker"), "plugin body").unwrap();

        prepare(AgentKind::Antigravity, &profile).unwrap();
        fs::write(
            antigravity_data_dir(&profile).join("oauth_creds.json"),
            r#"{"token":"profile-oauth"}"#,
        )
        .unwrap();
        refresh_shared_config(AgentKind::Antigravity, &source, &profile).unwrap();

        let root_settings: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(profile.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            root_settings["hooks"]["SessionStart"],
            serde_json::json!([])
        );
        assert_eq!(root_settings["env"], serde_json::json!({"SHARED": "ok"}));
        assert!(root_settings.get("apiKey").is_none());
        assert!(root_settings.get("security").is_none());

        let cli_settings: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(antigravity_data_dir(&profile).join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cli_settings["model"], "gemini-3");
        assert_eq!(cli_settings["notifications"], true);
        assert!(cli_settings.get("auth").is_none());

        assert_eq!(
            fs::read_to_string(profile.join("config/hooks.json")).unwrap(),
            r#"{"claude-sync":{"Stop":[]}}"#
        );
        assert_eq!(
            fs::read_to_string(profile.join("config/mcp_config.json")).unwrap(),
            r#"{"mcpServers":{"memory":{"command":"node"}}}"#
        );
        assert_eq!(
            fs::read_to_string(profile.join("config/AGENTS.md")).unwrap(),
            "Shared agy rules"
        );
        assert_eq!(
            fs::read_to_string(profile.join("config/rules/global.md")).unwrap(),
            "rule body"
        );
        assert_eq!(
            fs::read_to_string(profile.join("config/skills/marker.md")).unwrap(),
            "skill body"
        );
        assert_eq!(
            fs::read_to_string(profile.join("config/plugins/marker")).unwrap(),
            "plugin body"
        );

        assert!(!profile.join("google_accounts.json").exists());
        assert_eq!(
            fs::read_to_string(antigravity_data_dir(&profile).join("oauth_creds.json")).unwrap(),
            r#"{"token":"profile-oauth"}"#
        );
        assert!(refresh_shared_config(AgentKind::Antigravity, &source, &source).is_err());
    }

    #[test]
    fn grok_profile_inherits_shared_config_and_assets_without_auth_or_sessions() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("shared-grok");
        let profile = root.path().join(new_id(AgentKind::Grok));
        fs::create_dir_all(source.join("hooks")).unwrap();
        fs::create_dir_all(source.join("rules")).unwrap();
        fs::create_dir_all(source.join("skills")).unwrap();
        fs::create_dir_all(source.join("plugins")).unwrap();
        fs::create_dir_all(source.join("installed-plugins")).unwrap();
        fs::create_dir_all(source.join("sessions")).unwrap();
        fs::write(
            source.join("auth.json"),
            r#"{"shared":{"key":"fixture-a"}}"#,
        )
        .unwrap();
        fs::write(source.join("sessions/private.jsonl"), "private").unwrap();
        fs::write(
            source.join("config.toml"),
            r#"
model = "grok-4"
api_key = "fixture-grok-key"
xai_api_key = "fixture-xai-key"
auth_path = "/other/auth.json"
base_url = "https://proxy.example.test"

[auth]
token = "fixture-token"

[env]
XAI_API_KEY = "fixture-env-key"
GROK_DEPLOYMENT_KEY = "fixture-deploy-key"
SHARED_VAR = "yes"

[memory_v2]
enabled = false

[mcp_servers.memory]
command = "node"
args = ["memory.js"]
"#,
        )
        .unwrap();
        fs::write(
            source.join("settings.json"),
            r#"{"theme":"dark","apiKey":"fixture-secret","env":{"XAI_API_KEY":"fixture-env","KEEP":"1"}}"#,
        )
        .unwrap();
        fs::write(source.join("hooks/berth.json"), r#"{"hooks":{}}"#).unwrap();
        fs::write(source.join("rules/memory.md"), "rule").unwrap();
        fs::write(source.join("skills/s.md"), "skill").unwrap();
        fs::write(source.join("plugins/p.json"), "{}").unwrap();
        fs::write(source.join("installed-plugins/i.json"), "{}").unwrap();

        prepare(AgentKind::Grok, &profile).unwrap();
        fs::write(profile.join("auth.json"), r#"{"own":{"key":"fixture-b"}}"#).unwrap();
        refresh_shared_config(AgentKind::Grok, &source, &profile).unwrap();

        let cfg: toml::Table =
            toml::from_str(&fs::read_to_string(profile.join("config.toml")).unwrap()).unwrap();
        assert_eq!(cfg["model"].as_str(), Some("grok-4"));
        assert_eq!(cfg["memory_v2"]["enabled"].as_bool(), Some(false));
        assert_eq!(
            cfg["mcp_servers"]["memory"]["command"].as_str(),
            Some("node")
        );
        assert_eq!(cfg["env"]["SHARED_VAR"].as_str(), Some("yes"));
        assert!(cfg["env"].get("XAI_API_KEY").is_none());
        assert!(cfg["env"].get("GROK_DEPLOYMENT_KEY").is_none());
        for forbidden in ["auth", "api_key", "xai_api_key", "auth_path", "base_url"] {
            assert!(
                !cfg.contains_key(forbidden),
                "Grok config.toml leaked forbidden key `{forbidden}`"
            );
        }

        let settings: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(profile.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(settings["theme"], "dark");
        assert_eq!(settings["env"], serde_json::json!({"KEEP": "1"}));
        assert!(settings.get("apiKey").is_none());

        assert_eq!(
            fs::read_to_string(profile.join("hooks/berth.json")).unwrap(),
            r#"{"hooks":{}}"#
        );
        assert_eq!(
            fs::read_to_string(profile.join("rules/memory.md")).unwrap(),
            "rule"
        );
        assert_eq!(
            fs::read_to_string(profile.join("skills/s.md")).unwrap(),
            "skill"
        );
        assert_eq!(
            fs::read_to_string(profile.join("plugins/p.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            fs::read_to_string(profile.join("installed-plugins/i.json")).unwrap(),
            "{}"
        );

        assert_eq!(
            fs::read_to_string(profile.join("auth.json")).unwrap(),
            r#"{"own":{"key":"fixture-b"}}"#
        );
        assert!(!profile.join("sessions").exists());
        assert!(refresh_shared_config(AgentKind::Grok, &source, &source).is_err());
    }
}
