use anyhow::{Context, Result};
use berth_daemon::config::Config;
use berth_daemon::router::rules::{self, PreReviewExecutor, RouterFile};
use serde_json::{json, Value};

fn route(file: &RouterFile, profile: &str) -> Value {
    let stage = "pre_review";
    match file.factory.pre_review_executor {
        PreReviewExecutor::Dot => json!({
            "stage": stage,
            "executor": "dot",
            "profile": profile,
            "publicKey": file.factory.dot_reviewer_public_key,
            "configured": file.factory.dot_reviewer_public_key.is_some(),
        }),
        PreReviewExecutor::Cli => json!({ "stage": stage, "executor": "cli", "profile": profile }),
    }
}

pub fn run(project: Option<&str>) -> Result<()> {
    let path = berth_daemon::router::router_path();
    let file = match std::fs::read_to_string(&path) {
        Ok(text) => rules::parse(&text)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("reading factory route in {}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => RouterFile::default(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let profile = project.map_or("full", |name| Config::load().factory_profile_for(name));
    println!("{}", route(&file, profile));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_choice_does_not_fall_back_to_cli_without_a_key() {
        let file =
            rules::parse("schema_version = 1\n[factory]\npre_review_executor = 'dot'").unwrap();
        assert_eq!(
            route(&file, "full"),
            json!({"stage":"pre_review","executor":"dot","profile":"full","publicKey":null,"configured":false})
        );
        assert_eq!(
            route(&RouterFile::default(), "lite"),
            json!({"stage":"pre_review","executor":"cli","profile":"lite"})
        );
    }

    #[test]
    fn lite_is_opt_in_for_one_named_project() {
        let config: Config =
            serde_json::from_str(r#"{"factory_profile":{"berth":"lite"}}"#).unwrap();
        assert_eq!(config.factory_profile_for("Berth"), "lite");
        assert_eq!(config.factory_profile_for("TIK"), "full");
        assert_eq!(config.factory_profile_for("berth-tools"), "full");
    }
}
