use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{json, Value};

fn config_file() -> Option<PathBuf> {
    match berth_core::env::non_empty("CLAUDE_CONFIG_DIR") {
        Some(dir) => Some(PathBuf::from(dir).join(".claude.json")),
        None => berth_core::env::home_dir().map(|home| home.join(".claude.json")),
    }
}

fn key(dir: &Path) -> String {
    dir.display().to_string().replace('\\', "/")
}

pub(crate) fn trust_in(file: &Path, dir: &Path) -> Result<()> {
    let mut config: Value = match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).context("Claude's config is not JSON")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.into()),
    };
    let Some(root) = config.as_object_mut() else {
        anyhow::bail!("Claude's config is not a JSON object");
    };
    let projects = root.entry("projects").or_insert_with(|| json!({}));
    let Some(projects) = projects.as_object_mut() else {
        anyhow::bail!("`projects` in Claude's config is not an object");
    };
    let project = projects.entry(key(dir)).or_insert_with(|| json!({}));
    if project["hasTrustDialogAccepted"] == true {
        return Ok(());
    }
    project["hasTrustDialogAccepted"] = json!(true);
    let staged = file.with_extension("json.berth-tmp");
    std::fs::write(&staged, serde_json::to_string_pretty(&config)?)?;
    std::fs::rename(&staged, file)?;
    Ok(())
}

pub(crate) fn trust_dir(dir: &Path) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    match config_file() {
        Some(file) => trust_in(&file, dir),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_marked_trusted_and_other_settings_stay() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".claude.json");
        std::fs::write(
            &file,
            r#"{"theme":"dark","projects":{"/a":{"hasTrustDialogAccepted":true}}}"#,
        )
        .unwrap();
        trust_in(&file, Path::new("/work/tree")).unwrap();
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(config["theme"], "dark");
        assert_eq!(config["projects"]["/a"]["hasTrustDialogAccepted"], true);
        assert_eq!(
            config["projects"]["/work/tree"]["hasTrustDialogAccepted"],
            true
        );
    }
}
