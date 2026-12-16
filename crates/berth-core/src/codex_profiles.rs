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
    Ok(crate::platform::strip_verbatim_prefix(shadow))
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
}
