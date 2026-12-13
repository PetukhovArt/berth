use super::rules::{self, RouterFile};
use anyhow::{Context, Result};
use berth_core::host_text;
use serde::Deserialize;

pub fn to_json(file: &RouterFile) -> Result<String> {
    let text = rules::render(file).map_err(anyhow::Error::msg)?;
    let value: toml::Table = toml::from_str(&text)?;
    Ok(serde_json::to_string(&value)?)
}

pub fn from_json(json: &str) -> Result<(RouterFile, String)> {
    let value: toml::Value = serde_json::from_str(json)
        .with_context(|| host_text!("daemon.routerConfigNotJson", "router config is not JSON"))?;
    let file = RouterFile::deserialize(value).with_context(|| {
        host_text!(
            "daemon.routerConfigMismatch",
            "router config does not fit router.toml"
        )
    })?;
    let text = rules::render(&file).map_err(anyhow::Error::msg)?;
    let file = rules::parse(&text).map_err(anyhow::Error::msg)?;
    Ok((file, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip_keeps_the_file_and_unknown_nodes() {
        let text = r#"
schema_version = 1
mode = "auto"
fallback = ["claude:opus", "codex"]
later = { a = 1 }

[[rule]]
id = "r"
note = "kept"
when = { all = [{ not = { time_of_day = { from = "22:00" } } }, { status = ["finished"] }] }
then = [{ next_in_chain = {} }]
"#;
        let file = rules::parse(text).unwrap();
        let json = to_json(&file).unwrap();
        let (again, rendered) = from_json(&json).unwrap();
        assert_eq!(again, file);
        assert_eq!(rendered, rules::render(&file).unwrap());
        assert!(from_json("{\"schema_version\": 9}").is_err());
        assert!(from_json("[]").is_err());
    }

    #[test]
    fn settings_can_save_external_without_enabling_an_unauthenticated_result() {
        let raw = r#"{"schema_version":1,"factory":{"pre_review_executor":"external","stages":{"verify":["codex::high"]}}}"#;
        let (file, rendered) = from_json(raw).unwrap();
        assert_eq!(
            file.factory.pre_review_executor,
            rules::PreReviewExecutor::External
        );
        assert!(file.factory.external_reviewer_public_key.is_none());
        assert!(rendered.contains("pre_review_executor = \"external\""));
        assert_eq!(file.factory.stages["verify"], ["codex::high"]);
        assert!(
            from_json(r#"{"schema_version":1,"factory":{"pre_review_executor":"typo"}}"#).is_err()
        );
        assert!(from_json(r#"{"schema_version":1,"factory":{"pre_review_executor":"external","external_reviewer_public_key":"not-a-key"}}"#).is_err());
        assert!(
            from_json(r#"{"schema_version":1,"factory":{"external_reviewer_id":"../bad"}}"#)
                .is_err()
        );
    }

    #[test]
    fn settings_read_legacy_choice_but_write_the_generic_executor() {
        let (file, rendered) =
            from_json(r#"{"schema_version":1,"factory":{"pre_review_executor":"dot"}}"#).unwrap();
        assert_eq!(
            file.factory.pre_review_executor,
            rules::PreReviewExecutor::External
        );
        assert!(rendered.contains("pre_review_executor = \"external\""));
    }
}
