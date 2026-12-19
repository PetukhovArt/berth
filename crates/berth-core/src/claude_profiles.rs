use std::io;
use std::path::{Path, PathBuf};

const PREFIX: &str = "claude-profile-";

pub const AUTH_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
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
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && suffix.parse::<ulid::Ulid>().is_ok()
    })
}

pub fn config_dir(id: &str) -> Option<PathBuf> {
    is_profile(id).then(|| crate::paths::data_dir().join("claude-profiles").join(id))
}

pub fn create_config_dir(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// A directory marks the profile as a gateway even if its settings file is missing.
pub fn gateway_dir(dir: &Path) -> PathBuf {
    dir.join("gateway")
}

pub fn gateway_settings(dir: &Path) -> io::Result<Option<PathBuf>> {
    let gateway = gateway_dir(dir);
    if !gateway.try_exists()? {
        return Ok(None);
    }
    let path = gateway.join("settings.json");
    let settings = std::fs::read_to_string(&path)?;
    let value: serde_json::Value = serde_json::from_str(settings.trim_start_matches('\u{feff}'))
        .map_err(|_| invalid_gateway())?;
    let env_object = value
        .get("env")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(invalid_gateway)?;
    if value.as_object().is_none_or(|root| root.len() != 1)
        || env_object
            .keys()
            .any(|name| !GATEWAY_ENV.contains(&name.as_str()))
    {
        return Err(invalid_gateway());
    }
    let env = |name| {
        value
            .get("env")?
            .get(name)?
            .as_str()
            .filter(|s| !s.trim().is_empty())
    };
    let endpoint = env("ANTHROPIC_BASE_URL").and_then(|s| url::Url::parse(s).ok());
    if !endpoint.is_some_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    }) || (env("ANTHROPIC_AUTH_TOKEN").is_none() && env("ANTHROPIC_API_KEY").is_none())
    {
        return Err(invalid_gateway());
    }
    Ok(Some(path))
}

pub fn shared_config_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::env::non_empty("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| crate::env::home_dir().map(|home| home.join(".claude")))
}

const GATEWAY_ENV: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
];

/// Refresh the account's derived user settings at each start, at the same
/// precedence as the original. Never copy credentials or transcript state.
pub fn refresh_shared_config(source: &Path, profile: &Path) -> io::Result<()> {
    assert_separate_dirs(source, profile)?;
    let source_file = source.join("settings.json");
    let mut base: serde_json::Value = match std::fs::read_to_string(source_file) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| io::Error::other("Invalid shared Claude settings JSON"))?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => serde_json::json!({}),
        Err(err) => return Err(err),
    };
    let settings = base
        .as_object_mut()
        .ok_or_else(|| io::Error::other("Shared Claude settings must be an object"))?;
    for name in [
        "apiKeyHelper",
        "forceLoginMethod",
        "forceLoginOrgUUID",
        "awsAuthRefresh",
        "awsCredentialExport",
        "gcpAuthRefresh",
    ] {
        settings.remove(name);
    }
    if let Some(env) = settings
        .get_mut("env")
        .and_then(serde_json::Value::as_object_mut)
    {
        for name in AUTH_ENV.iter().chain(GATEWAY_ENV) {
            env.remove(*name);
        }
    }
    write_shared_file(
        &profile.join("settings.json"),
        &serde_json::to_vec_pretty(&base)?,
    )?;
    let instructions = match std::fs::read(source.join("CLAUDE.md")) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err),
    };
    write_shared_file(&profile.join("CLAUDE.md"), &instructions)?;
    refresh_shared_mcp_servers(source, profile)?;
    for name in ["skills", "commands", "agents", "hooks", "rules", "plugins"] {
        link_shared_dir(&source.join(name), &profile.join(name))?;
    }
    Ok(())
}

fn source_claude_json(source: &Path) -> Option<PathBuf> {
    let inside = source.join(".claude.json");
    if inside.is_file() {
        return Some(inside);
    }
    if source.file_name().and_then(|name| name.to_str()) == Some(".claude") {
        let sibling = source.parent()?.join(".claude.json");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

fn refresh_shared_mcp_servers(source: &Path, profile: &Path) -> io::Result<()> {
    let Some(source_path) = source_claude_json(source) else {
        return Ok(());
    };
    let source_text = match std::fs::read_to_string(&source_path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let source_value: serde_json::Value =
        serde_json::from_str(source_text.trim_start_matches('\u{feff}'))
            .map_err(|_| io::Error::other("Invalid shared Claude state JSON"))?;
    let Some(shared_servers) = source_value
        .get("mcpServers")
        .and_then(serde_json::Value::as_object)
        .filter(|map| !map.is_empty())
    else {
        return Ok(());
    };
    let target_path = profile.join(".claude.json");
    let mut target_value: serde_json::Value = match std::fs::read_to_string(&target_path) {
        Ok(text) if !text.trim().is_empty() => {
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|_| io::Error::other("Invalid profile Claude state JSON"))?
        }
        Ok(_) => serde_json::json!({}),
        Err(err) if err.kind() == io::ErrorKind::NotFound => serde_json::json!({}),
        Err(err) => return Err(err),
    };
    let target_obj = target_value
        .as_object_mut()
        .ok_or_else(|| io::Error::other("Profile Claude state JSON must be an object"))?;
    let servers = target_obj
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    if !servers.is_object() {
        *servers = serde_json::json!({});
    }
    let target_servers = servers.as_object_mut().expect("mcpServers object");
    for (name, config) in shared_servers {
        target_servers.insert(name.clone(), config.clone());
    }
    write_shared_file(&target_path, &serde_json::to_vec_pretty(&target_value)?)
}

pub(crate) fn assert_separate_dirs(source: &Path, profile: &Path) -> io::Result<()> {
    let profile = profile.canonicalize()?;
    if let Ok(source) = source.canonicalize() {
        if profile == source || profile.starts_with(&source) || source.starts_with(&profile) {
            return Err(io::Error::other(
                "Source and profile directories must be separate",
            ));
        }
    }
    Ok(())
}

pub(crate) fn write_shared_file(path: &Path, content: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let parent = path.parent().expect("profile file has a parent");
    create_config_dir(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(content)?;
    tmp.persist(path)?;
    Ok(())
}

pub(crate) fn copy_shared_file(source: &Path, dest: &Path) -> io::Result<()> {
    match std::fs::read(source) {
        Ok(content) => write_shared_file(dest, &content),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub(crate) fn link_shared_dir(target: &Path, link: &Path) -> io::Result<()> {
    if !target.is_dir() {
        return Ok(());
    }
    let expected = target.canonicalize()?;
    match std::fs::symlink_metadata(link) {
        Ok(meta) if crate::platform::is_link(&meta) => {
            if link.canonicalize().ok().as_ref() == Some(&expected) {
                return Ok(());
            }
            crate::platform::unlink_dir(link)?;
        }
        Ok(meta) if meta.is_dir() => {
            if std::fs::remove_dir(link).is_err() {
                return Ok(());
            }
        }
        Ok(_) => {
            return Err(io::Error::other(
                "A local file blocks the shared profile directory link",
            ));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = link.parent() {
                create_config_dir(parent)?;
            }
        }
        Err(err) => return Err(err),
    }
    crate::platform::link_dir(&expected, link).or_else(|err| {
        if link.canonicalize().ok().as_ref() == Some(&expected) {
            Ok(())
        } else {
            Err(err)
        }
    })
}

fn invalid_gateway() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid Claude gateway settings",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_user_prefs_and_assets_without_shared_credentials_or_history() {
        let source_root = tempfile::tempdir().unwrap();
        let profile_root = tempfile::tempdir().unwrap();
        let source = source_root.path();
        let profile = profile_root.path();
        let input = r#"{"env":{"ANTHROPIC_BASE_URL":"https://personal.example","ANTHROPIC_AUTH_TOKEN":"fake-personal","CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC":"1","SHARED":"yes"},"apiKeyHelper":"private","hooks":{"SessionStart":[]},"effortLevel":"high"}"#;
        std::fs::write(source.join("settings.json"), input).unwrap();
        std::fs::write(source.join("CLAUDE.md"), "Shared guidance").unwrap();
        std::fs::write(source.join(".credentials.json"), "not copied").unwrap();
        std::fs::create_dir(source.join("projects")).unwrap();
        std::fs::create_dir(source.join("skills")).unwrap();
        std::fs::write(source.join("skills").join("marker"), "shared skill").unwrap();

        refresh_shared_config(source, profile).unwrap();
        let base: serde_json::Value =
            serde_json::from_slice(&std::fs::read(profile.join("settings.json")).unwrap()).unwrap();
        assert_eq!(base["env"], serde_json::json!({"SHARED":"yes"}));
        assert_eq!(base["hooks"]["SessionStart"], serde_json::json!([]));
        assert_eq!(base["effortLevel"], "high");
        assert!(!base.as_object().unwrap().contains_key("apiKeyHelper"));
        assert!(!profile.join(".credentials.json").exists());
        assert!(!profile.join("projects").exists());
        assert_eq!(
            std::fs::read_to_string(profile.join("CLAUDE.md")).unwrap(),
            "Shared guidance"
        );
        assert_eq!(
            std::fs::read_to_string(profile.join("skills").join("marker")).unwrap(),
            "shared skill"
        );

        std::fs::write(source.join("skills").join("marker"), "updated skill").unwrap();
        assert_eq!(
            std::fs::read_to_string(profile.join("skills").join("marker")).unwrap(),
            "updated skill"
        );
        assert_eq!(
            std::fs::read_to_string(source.join("settings.json")).unwrap(),
            input
        );
        refresh_shared_config(source, profile).unwrap();
    }

    #[test]
    fn merges_only_mcp_servers_from_shared_claude_json_without_leaking_auth_or_history() {
        let home_root = tempfile::tempdir().unwrap();
        let source = home_root.path().join(".claude");
        let profile_root = tempfile::tempdir().unwrap();
        let profile = profile_root.path();
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("settings.json"), r#"{"effortLevel":"high"}"#).unwrap();
        std::fs::write(
            home_root.path().join(".claude.json"),
            r#"{
                "oauthAccount": {"emailAddress": "personal@example.test", "accountUuid": "src-uuid"},
                "userID": "src-user-id",
                "projects": {"/personal/repo": {"hasTrustDialogAccepted": true}},
                "history": ["secret prompt"],
                "mcpServers": {
                    "memory": {"command": "node", "args": ["memory.js"]},
                    "context7": {"type": "http", "url": "https://mcp.example.test"}
                }
            }"#,
        )
        .unwrap();
        std::fs::write(
            profile.join(".claude.json"),
            r#"{
                "oauthAccount": {"emailAddress": "work@example.test", "accountUuid": "profile-uuid"},
                "userID": "profile-user-id",
                "projects": {"/work/repo": {"hasTrustDialogAccepted": true}},
                "mcpServers": {
                    "profile-only": {"command": "work-mcp"},
                    "memory": {"command": "old-memory"}
                }
            }"#,
        )
        .unwrap();

        refresh_shared_config(&source, profile).unwrap();

        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(profile.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(state["oauthAccount"]["emailAddress"], "work@example.test");
        assert_eq!(state["userID"], "profile-user-id");
        assert!(state["projects"].get("/work/repo").is_some());
        assert!(state["projects"].get("/personal/repo").is_none());
        assert!(state.get("history").is_none());
        assert_eq!(
            state["mcpServers"]["memory"],
            serde_json::json!({"command": "node", "args": ["memory.js"]})
        );
        assert_eq!(
            state["mcpServers"]["context7"],
            serde_json::json!({"type": "http", "url": "https://mcp.example.test"})
        );
        assert_eq!(
            state["mcpServers"]["profile-only"],
            serde_json::json!({"command": "work-mcp"})
        );
    }

    #[test]
    fn merges_mcp_servers_from_custom_config_dir_into_fresh_profile_without_auth() {
        let source_root = tempfile::tempdir().unwrap();
        let profile_root = tempfile::tempdir().unwrap();
        let source = source_root.path();
        let profile = profile_root.path();
        std::fs::write(
            source.join(".claude.json"),
            r#"{
                "oauthAccount": {"emailAddress": "personal@example.test"},
                "projects": {"/personal/repo": {}},
                "mcpServers": {
                    "figma": {"command": "npx", "args": ["figma-mcp"]}
                }
            }"#,
        )
        .unwrap();

        refresh_shared_config(source, profile).unwrap();

        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(profile.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(
            state,
            serde_json::json!({
                "mcpServers": {
                    "figma": {"command": "npx", "args": ["figma-mcp"]}
                }
            })
        );
    }

    #[test]
    fn corrupt_profile_claude_json_is_not_clobbered() {
        let home_root = tempfile::tempdir().unwrap();
        let source = home_root.path().join(".claude");
        let profile_root = tempfile::tempdir().unwrap();
        let profile = profile_root.path();
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            home_root.path().join(".claude.json"),
            r#"{"mcpServers":{"memory":{"command":"node"}}}"#,
        )
        .unwrap();
        std::fs::write(profile.join(".claude.json"), "{broken").unwrap();

        assert!(refresh_shared_config(&source, profile).is_err());
        assert_eq!(
            std::fs::read_to_string(profile.join(".claude.json")).unwrap(),
            "{broken"
        );
    }

    #[test]
    fn gateway_never_falls_back_when_its_configuration_is_missing_or_invalid() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        assert_eq!(gateway_settings(dir).unwrap(), None);
        let gateway = gateway_dir(dir);
        create_config_dir(&gateway).unwrap();
        let path = gateway.join("settings.json");
        assert!(gateway_settings(dir).is_err());
        std::fs::write(
            &path,
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://work.example:8443"}}"#,
        )
        .unwrap();
        assert!(gateway_settings(dir).is_err());
        std::fs::write(&path, r#"{"env":{"ANTHROPIC_BASE_URL":"https://work.example:8443","ANTHROPIC_AUTH_TOKEN":"fake-test-token","CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC":"1"}}"#).unwrap();
        assert_eq!(gateway_settings(dir).unwrap(), Some(path));
    }

    #[test]
    fn only_a_profile_id_can_select_its_own_config_folder() {
        let work = new_id();
        let personal = new_id();
        let work_dir = config_dir(&work).unwrap();
        let personal_dir = config_dir(&personal).unwrap();
        assert_ne!(work_dir, personal_dir);
        assert!(work_dir.ends_with(&work));
        assert!(personal_dir.ends_with(&personal));
        for id in [
            "claude",
            "claude-profile-",
            "claude-profile-../other",
            "claude-profile-C:/",
        ] {
            assert!(config_dir(id).is_none());
        }
    }
}
