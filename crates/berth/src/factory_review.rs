use anyhow::{ensure, Context, Result};
use berth_daemon::config::Config;
use berth_daemon::router::rules::{self, PreReviewExecutor, RouterFile};
use serde_json::{json, Value};
use std::io::{ErrorKind, Write};
use std::path::Path;

fn route(file: &RouterFile, profile: &str) -> Value {
    let stage = "pre_review";
    match file.factory.pre_review_executor {
        PreReviewExecutor::External => {
            let key = file
                .factory
                .external_reviewer_id
                .as_ref()
                .and(file.factory.external_reviewer_public_key.as_ref());
            json!({
                "stage": stage,
                "executor": "external",
                "profile": profile,
                "reviewerId": file.factory.external_reviewer_id,
                "reviewerName": file.factory.external_reviewer_name,
                "publicKey": key,
                "configured": key.is_some(),
            })
        }
        PreReviewExecutor::Cli => json!({ "stage": stage, "executor": "cli", "profile": profile }),
    }
}

fn saved_route(path: &Path) -> Result<Option<Value>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("invalid pinned factory review route")?,
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn validate_coordinator_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
        "invalid coordinator session ID"
    );
    Ok(())
}

fn pin_route(directory: &Path, id: &str, value: &Value) -> Result<Value> {
    validate_coordinator_id(id)?;
    let path = directory.join(format!("{id}.json"));
    if let Some(saved) = saved_route(&path)? {
        return Ok(saved);
    }
    std::fs::create_dir_all(directory)?;
    let temp = directory.join(format!(".{id}.{}.tmp", std::process::id()));
    let mut handle = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> Result<()> {
        handle.write_all(&serde_json::to_vec(value)?)?;
        handle.sync_all()?;
        drop(handle);
        match std::fs::hard_link(&temp, &path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error.into()),
        }
    })();
    let _ = std::fs::remove_file(&temp);
    result?;
    saved_route(&path)?.context("pinned factory review route disappeared")
}

fn read_router() -> Result<RouterFile> {
    let path = berth_daemon::router::router_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => rules::parse(&text)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("reading factory route in {}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(RouterFile::default()),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

fn connect_pinned_reviewer(
    folder: &Path,
    id: &str,
    mut selected: Value,
    available: Option<&Value>,
) -> Result<Value> {
    if selected["executor"] == "external" && selected["configured"] != true {
        let keys = folder.join("reviewer-keys");
        let path = keys.join(format!("{id}.json"));
        let matches_reviewer = |value: &Value| {
            value["reviewerId"].is_string()
                && value["publicKey"].is_string()
                && (selected["reviewerId"].is_null()
                    || value["reviewerId"] == selected["reviewerId"])
        };
        let connection = match saved_route(&path)? {
            Some(connection) => Some(connection),
            None => available
                .filter(|value| value["executor"] == "external" && value["configured"] == true)
                .filter(|value| matches_reviewer(value))
                .map(|value| pin_route(&keys, id, value))
                .transpose()?,
        };
        if let Some(connection) = connection {
            ensure!(
                matches_reviewer(&connection),
                "invalid pinned reviewer connection"
            );
            selected["reviewerId"] = connection["reviewerId"].clone();
            selected["reviewerName"] = connection["reviewerName"].clone();
            selected["publicKey"] = connection["publicKey"].clone();
            selected["configured"] = json!(true);
        }
    }
    Ok(selected)
}

fn reviewer_route(id: &str, folder: &Path) -> Result<Value> {
    validate_coordinator_id(id)?;
    let selected = saved_route(&folder.join(format!("{id}.json")))?
        .context("no factory review route pinned for that coordinator")?;
    // A worker can read an existing connection, not take a key from
    // current settings and attach it to the old run.
    connect_pinned_reviewer(folder, id, selected, None)
}

pub fn run(project: Option<&str>, coordinator: Option<&str>) -> Result<()> {
    let folder = berth_core::paths::data_dir().join("factory-review-routes");
    if let Some(id) = coordinator {
        println!("{}", reviewer_route(id, &folder)?);
        return Ok(());
    }

    let session = berth_core::env::non_empty(berth_core::env::AGENT_ID);
    if let Some(id) = &session {
        validate_coordinator_id(id)?;
        if let Some(saved) = saved_route(&folder.join(format!("{id}.json")))? {
            if saved["executor"] == "external" && saved["configured"] != true {
                let available = route(&read_router()?, "full");
                println!(
                    "{}",
                    connect_pinned_reviewer(&folder, id, saved, Some(&available))?
                );
            } else {
                println!("{saved}");
            }
            return Ok(());
        }
    }
    let file = read_router()?;
    let profile = project.map_or("full", |name| Config::load().factory_profile_for(name));
    let current = route(&file, profile);
    let selected = match (session, project) {
        (Some(id), Some(_)) => pin_route(&folder, &id, &current)?,
        _ => current,
    };
    println!("{selected}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_choice_does_not_fall_back_to_cli_without_a_key() {
        let file = rules::parse("schema_version = 1\n[factory]\npre_review_executor = 'external'")
            .unwrap();
        assert_eq!(
            route(&file, "full"),
            json!({"stage":"pre_review","executor":"external","profile":"full","reviewerId":null,"reviewerName":null,"publicKey":null,"configured":false})
        );
        assert_eq!(
            route(&RouterFile::default(), "lite"),
            json!({"stage":"pre_review","executor":"cli","profile":"lite"})
        );
    }

    #[test]
    fn a_key_without_a_reviewer_id_is_not_an_active_connection() {
        let mut file = RouterFile::default();
        file.factory.pre_review_executor = PreReviewExecutor::External;
        file.factory.external_reviewer_public_key = Some("key".into());
        assert_eq!(route(&file, "full")["configured"], false);
        assert!(route(&file, "full")["publicKey"].is_null());
        file.factory.external_reviewer_id = Some("review-bot".into());
        assert_eq!(route(&file, "full")["configured"], true);
        assert_eq!(route(&file, "lite")["reviewerId"], "review-bot");
    }

    #[test]
    fn lite_is_opt_in_for_one_named_project() {
        let config: Config =
            serde_json::from_str(r#"{"factory_profile":{"berth":"lite"}}"#).unwrap();
        assert_eq!(config.factory_profile_for("Berth"), "lite");
        assert_eq!(config.factory_profile_for("acme"), "full");
        assert_eq!(config.factory_profile_for("berth-tools"), "full");
    }

    #[test]
    fn a_coordinator_keeps_its_reviewer_when_router_settings_change() {
        let directory = tempfile::tempdir().unwrap();
        let first = json!({"executor":"external","profile":"full","reviewerId":"first","publicKey":"first","configured":true});
        let changed = json!({"executor":"cli","profile":"lite"});
        assert_eq!(pin_route(directory.path(), "run-a", &first).unwrap(), first);
        assert_eq!(
            pin_route(directory.path(), "run-a", &changed).unwrap(),
            first
        );
        assert_eq!(
            pin_route(directory.path(), "run-b", &changed).unwrap(),
            changed
        );
        assert!(pin_route(directory.path(), "../run-a", &changed).is_err());
    }

    #[test]
    fn a_waiting_external_route_accepts_only_the_same_reviewer_once() {
        let directory = tempfile::tempdir().unwrap();
        let pending = json!({"executor":"external","reviewerId":"first-worker","publicKey":null,"configured":false});
        let first = json!({"executor":"external","reviewerId":"first-worker","reviewerName":"First","publicKey":"first","configured":true});
        let other = json!({"executor":"external","reviewerId":"different","publicKey":"second","configured":true});
        assert_eq!(
            connect_pinned_reviewer(directory.path(), "run-a", pending.clone(), Some(&other))
                .unwrap(),
            pending
        );
        let connected =
            connect_pinned_reviewer(directory.path(), "run-a", pending.clone(), Some(&first))
                .unwrap();
        assert_eq!(connected, first);
        assert_eq!(
            connect_pinned_reviewer(directory.path(), "run-a", pending, Some(&other)).unwrap(),
            connected
        );
    }

    #[test]
    fn a_worker_can_only_read_the_named_pinned_route_and_its_connection() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path();
        assert!(reviewer_route("../run-a", folder).is_err());
        assert!(reviewer_route("missing", folder).is_err());
        let pending = json!({"executor":"external","publicKey":null,"configured":false});
        pin_route(folder, "run-a", &pending).unwrap();
        pin_route(folder, "run-b", &json!({"executor":"cli"})).unwrap();
        assert_eq!(reviewer_route("run-a", folder).unwrap(), pending);
        assert!(!folder.join("reviewer-keys").exists());
        let selected = json!({"executor":"external","reviewerId":"first-worker","reviewerName":"First","publicKey":"first","configured":true});
        let connected = connect_pinned_reviewer(folder, "run-a", pending, Some(&selected)).unwrap();
        assert_eq!(reviewer_route("run-a", folder).unwrap(), connected);
        assert_eq!(reviewer_route("run-b", folder).unwrap()["executor"], "cli");
    }
}
