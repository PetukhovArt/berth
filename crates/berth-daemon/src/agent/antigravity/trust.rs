use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::hooks::installer::antigravity_data_dir;

pub(crate) fn trust_in(file: &Path, dir: &Path) -> Result<()> {
    let mut config: Value = match std::fs::read_to_string(file) {
        Ok(text) if !text.trim().is_empty() => {
            serde_json::from_str(&text).context("Antigravity's settings.json is not JSON")?
        }
        Ok(_) => json!({}),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.into()),
    };
    let Some(root) = config.as_object_mut() else {
        anyhow::bail!("Antigravity's settings.json is not a JSON object");
    };
    let trusted = root.entry("trustedWorkspaces").or_insert_with(|| json!([]));
    let Some(list) = trusted.as_array_mut() else {
        anyhow::bail!("`trustedWorkspaces` in Antigravity's settings.json is not an array");
    };
    let entry = dir
        .to_string_lossy()
        .replace('/', std::path::MAIN_SEPARATOR_STR);
    if list.iter().any(|v| v.as_str() == Some(entry.as_str())) {
        return Ok(());
    }
    list.push(json!(entry));
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let staged = file.with_extension("json.berth-tmp");
    std::fs::write(&staged, serde_json::to_string_pretty(&config)?)?;
    std::fs::rename(&staged, file)?;
    Ok(())
}

pub(crate) fn trust_dir(dir: &Path) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    trust_in(&antigravity_data_dir().join("settings.json"), dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_added_to_trusted_workspaces_without_touching_other_settings() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("settings.json");
        std::fs::write(
            &file,
            r#"{"notifications":true,"trustedWorkspaces":["/existing"]}"#,
        )
        .unwrap();
        trust_in(&file, Path::new("/work/tree")).unwrap();
        trust_in(&file, Path::new("/work/tree")).unwrap();
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(config["notifications"], true);
        let expected = if cfg!(windows) {
            r"\work\tree"
        } else {
            "/work/tree"
        };
        assert_eq!(config["trustedWorkspaces"], json!(["/existing", expected]));
    }
}
