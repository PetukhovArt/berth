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
}
