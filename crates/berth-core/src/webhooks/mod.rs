pub mod ast;
pub mod validate;
pub mod verify;

use serde_saphyr::Spanned;
use sha2::{Digest, Sha256};

pub use crate::rules::Diagnostic;
pub use ast::*;
pub use validate::{validate, FORBIDDEN_DELIVERY_ID_HEADERS};
pub use verify::{hmac_sha256, verify_delivery, VerifyError};

use crate::rules::parse::{locate, yaml_diagnostic, Node};

pub fn parse_webhook(text: &str, file_stem: Option<&str>) -> Result<Webhook, Vec<Diagnostic>> {
    let webhook: Webhook = serde_saphyr::from_str(text).map_err(|e| vec![yaml_diagnostic(&e)])?;
    let problems = validate(&webhook, file_stem);
    if problems.is_empty() {
        return Ok(webhook);
    }
    let tree = serde_saphyr::from_str::<Spanned<Node>>(text).ok();
    Err(problems
        .into_iter()
        .map(|problem| locate(tree.as_ref(), problem))
        .collect())
}

pub fn to_yaml(webhook: &Webhook) -> String {
    serde_saphyr::to_string(webhook).unwrap_or_default()
}

pub fn webhook_version(webhook: &Webhook) -> String {
    let canonical = serde_json::to_vec(webhook).unwrap_or_default();
    Sha256::digest(&canonical)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn json_schema() -> String {
    let schema = schemars::schema_for!(Webhook);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
