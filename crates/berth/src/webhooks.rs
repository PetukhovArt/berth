use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::webhooks::{self, Webhook};

fn read_webhook(file: &Path) -> Result<Webhook> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    webhooks::parse_webhook(&text, stem).or_else(|errors| {
        for error in &errors {
            if error.line > 0 {
                eprintln!("{}:{error}", file.display());
            } else {
                eprintln!("{}: {error}", file.display());
            }
        }
        bail!(
            "{} is not a valid Webhook: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

pub fn run_check(file: &Path) -> Result<()> {
    let webhook = read_webhook(file)?;
    println!(
        "{}: Webhook `{}` is valid, auth `{:?}`, version {}",
        file.display(),
        webhook.name,
        webhook.auth_mode,
        &webhooks::webhook_version(&webhook)[..12]
    );
    Ok(())
}
