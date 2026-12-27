pub mod ast;
pub mod decide;
pub mod filter;
pub mod follow;
pub mod parse;
mod reviews;
pub mod template;
pub mod validate;

pub use ast::*;
pub use decide::{progress, StepProgress, StepState};
pub use follow::FollowRoles;
pub use parse::{parse_rule, to_yaml, Diagnostic};
pub use validate::{check, Checked, NodeProblem};

pub fn json_schema() -> String {
    let schema = schemars::schema_for!(Rule);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod decide_tests;
#[cfg(test)]
mod tests;
