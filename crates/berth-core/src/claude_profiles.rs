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

#[cfg(test)]
mod tests {
    use super::*;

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
