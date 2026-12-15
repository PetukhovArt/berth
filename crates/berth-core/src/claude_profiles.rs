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
    if source.canonicalize().ok() == Some(profile.canonicalize()?) {
        return Err(io::Error::other(
            "Claude source and profile settings must be separate",
        ));
    }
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
    for name in ["skills", "commands", "agents", "hooks", "rules", "plugins"] {
        let target = source.join(name);
        let link = profile.join(name);
        if !target.is_dir() {
            continue;
        }
        let expected = target.canonicalize()?;
        if link.canonicalize().ok().as_ref() == Some(&expected) {
            continue;
        }
        crate::platform::link_dir(&expected, &link).or_else(|err| {
            if link.canonicalize().ok().as_ref() == Some(&expected) {
                Ok(())
            } else {
                Err(err)
            }
        })?;
    }
    Ok(())
}

fn write_shared_file(path: &Path, content: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().expect("profile file has a parent"))?;
    tmp.write_all(content)?;
    tmp.persist(path)?;
    Ok(())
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
