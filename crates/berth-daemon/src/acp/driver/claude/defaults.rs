use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Defaults {
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub auto_mode_off: bool,
}

fn user_dir_unless_testing() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    berth_core::env::non_empty("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| berth_core::env::home_dir().map(|home| home.join(".claude")))
}

pub fn read(cwd: &Path) -> Defaults {
    read_from(cwd, user_dir_unless_testing().as_deref())
}

pub fn read_from(cwd: &Path, user: Option<&Path>) -> Defaults {
    let local_then_project_then_user = [
        Some(cwd.join(".claude").join("settings.local.json")),
        Some(cwd.join(".claude").join("settings.json")),
        user.map(|dir| dir.join("settings.json")),
    ];
    let settings: Vec<Value> = local_then_project_then_user
        .into_iter()
        .flatten()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect();
    let first = |pick: fn(&Value) -> Option<&Value>| {
        settings
            .iter()
            .find_map(|s| pick(s).and_then(Value::as_str).filter(|v| !v.is_empty()))
            .map(str::to_string)
    };
    Defaults {
        effort: first(|s| s.get("effortLevel")),
        mode: first(|s| s.get("permissions").and_then(|p| p.get("defaultMode"))),
        auto_mode_off: settings.iter().any(|s| {
            [
                s.get("disableAutoMode"),
                s.pointer("/permissions/disableAutoMode"),
            ]
            .into_iter()
            .flatten()
            .any(|v| v == "disable")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_user_settings_name_the_effort_and_mode() {
        let user = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        write(
            &user.path().join("settings.json"),
            r#"{"effortLevel":"high","permissions":{"defaultMode":"auto"}}"#,
        );
        let found = read_from(cwd.path(), Some(user.path()));
        assert_eq!(found.effort.as_deref(), Some("high"));
        assert_eq!(found.mode.as_deref(), Some("auto"));
    }

    #[test]
    fn the_folder_settings_win_over_the_user_ones() {
        let user = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        write(
            &user.path().join("settings.json"),
            r#"{"effortLevel":"high"}"#,
        );
        write(
            &cwd.path().join(".claude/settings.json"),
            r#"{"effortLevel":"low","permissions":{"defaultMode":"plan"}}"#,
        );
        write(
            &cwd.path().join(".claude/settings.local.json"),
            r#"{"effortLevel":"max"}"#,
        );
        let found = read_from(cwd.path(), Some(user.path()));
        assert_eq!(found.effort.as_deref(), Some("max"));
        assert_eq!(found.mode.as_deref(), Some("plan"));
    }

    #[test]
    fn any_settings_file_can_turn_auto_mode_off() {
        let user = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        write(
            &user.path().join("settings.json"),
            r#"{"permissions":{"defaultMode":"auto","disableAutoMode":"disable"}}"#,
        );
        write(
            &cwd.path().join(".claude/settings.json"),
            r#"{"permissions":{"defaultMode":"auto"}}"#,
        );
        assert!(read_from(cwd.path(), Some(user.path())).auto_mode_off);
        assert!(!read_from(cwd.path(), None).auto_mode_off);
    }

    #[test]
    fn no_settings_name_nothing() {
        let cwd = tempfile::tempdir().unwrap();
        assert_eq!(read_from(cwd.path(), None), Defaults::default());
    }
}
