use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::definitions::{self, Definition};

fn read_definition(file: &Path) -> Result<Definition> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    definitions::parse_definition(&text, stem).or_else(|errors| {
        for error in &errors {
            if error.line > 0 {
                eprintln!("{}:{error}", file.display());
            } else {
                eprintln!("{}: {error}", file.display());
            }
        }
        bail!(
            "{} is not a valid Definition: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

pub fn run_check(file: &Path) -> Result<()> {
    let definition = read_definition(file)?;
    println!(
        "{}: Definition `{}` is valid, {} on `{}`, version {}",
        file.display(),
        definition.name,
        definition.scope,
        definition.harness,
        &definitions::definition_version(&definition)[..12]
    );
    Ok(())
}
