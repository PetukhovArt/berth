use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::rules::{self, Diagnostic, Rule};

fn read_rule(file: &Path) -> Result<Rule> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    rules::parse_rule(&text).or_else(|errors| {
        for error in &errors {
            eprintln!("{}", located(file, error));
        }
        bail!(
            "{} is not a valid rule: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

fn located(file: &Path, error: &Diagnostic) -> String {
    if error.line > 0 {
        format!("{}:{error}", file.display())
    } else {
        format!("{}: {error}", file.display())
    }
}

pub fn run_check(file: &Path) -> Result<()> {
    let rule = read_rule(file)?;
    println!(
        "{}: rule `{}` is valid, {} on `{}`, {} step{}",
        file.display(),
        rule.name,
        rule.scope,
        rule.trigger.on,
        rule.reaction.step_count(),
        if rule.reaction.step_count() == 1 {
            ""
        } else {
            "s"
        }
    );
    Ok(())
}
