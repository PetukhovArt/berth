pub mod ast;
pub mod cascade;
pub mod validate;

use serde_saphyr::Spanned;
use sha2::{Digest, Sha256};

pub use crate::rules::Diagnostic;
pub use ast::*;
pub use cascade::{resolve, Defaults, Override, ResolvedDefinition, RoleDefaults, RuleOverride};
pub use validate::{validate, ACP_PREFIX};

use crate::rules::parse::{locate, yaml_diagnostic, Node};

pub fn parse_definition(
    text: &str,
    file_stem: Option<&str>,
) -> Result<Definition, Vec<Diagnostic>> {
    let definition: Definition =
        serde_saphyr::from_str(text).map_err(|e| vec![yaml_diagnostic(&e)])?;
    let problems = validate(&definition, file_stem);
    if problems.is_empty() {
        return Ok(definition);
    }
    let tree = serde_saphyr::from_str::<Spanned<Node>>(text).ok();
    Err(problems
        .into_iter()
        .map(|problem| locate(tree.as_ref(), problem))
        .collect())
}

pub fn to_yaml(definition: &Definition) -> String {
    serde_saphyr::to_string(definition).unwrap_or_default()
}

pub fn definition_version(definition: &Definition) -> String {
    let canonical = serde_json::to_vec(definition).unwrap_or_default();
    Sha256::digest(&canonical)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn json_schema() -> String {
    let schema = schemars::schema_for!(Definition);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
