pub mod ast;
pub mod bridge;
pub mod defaults;
pub mod validate;

use serde_saphyr::Spanned;
use sha2::{Digest, Sha256};

pub use crate::rules::Diagnostic;
pub use ast::*;
pub use bridge::{allowed, APP_TAG, BRIDGE_ACCEPTS, BRIDGE_VERSION};
pub use defaults::{default_app, DefaultApp, Shipped, DEFAULT_APPS};
pub use validate::validate;

use crate::rules::parse::{locate, yaml_diagnostic, Node};

pub const MANIFEST_FILE: &str = "app.yaml";
pub const INDEX_FILE: &str = "index.html";
pub const BASE_FILE: &str = "base.html";
pub const HTML_PUBLISH_MAX: usize = 256 * 1024;
pub const HTML_READ_MAX: usize = 1024 * 1024;

pub fn parse_app(text: &str, folder: Option<&str>) -> Result<AppManifest, Vec<Diagnostic>> {
    let manifest: AppManifest =
        serde_saphyr::from_str(text).map_err(|e| vec![yaml_diagnostic(&e)])?;
    let problems = validate(&manifest, folder);
    if problems.is_empty() {
        return Ok(manifest);
    }
    let tree = serde_saphyr::from_str::<Spanned<Node>>(text).ok();
    Err(problems
        .into_iter()
        .map(|problem| locate(tree.as_ref(), problem))
        .collect())
}

pub fn parse_unchecked(text: &str) -> Result<AppManifest, Diagnostic> {
    serde_saphyr::from_str(text).map_err(|e| yaml_diagnostic(&e))
}

pub fn to_yaml(manifest: &AppManifest) -> String {
    serde_saphyr::to_string(manifest).unwrap_or_default()
}

pub fn html_problem(html: &str, max: usize) -> Option<String> {
    if html.trim().is_empty() {
        return Some(format!("`{INDEX_FILE}` is empty"));
    }
    (html.len() > max).then(|| {
        format!(
            "`{INDEX_FILE}` is {} KB, over the limit of {} KB: an App is one self-contained document",
            html.len().div_ceil(1024),
            max / 1024
        )
    })
}

pub fn app_version(manifest: &AppManifest, html: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(manifest).unwrap_or_default());
    hasher.update([0u8]);
    hasher.update(html.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn json_schema() -> String {
    let schema = schemars::schema_for!(AppManifest);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
