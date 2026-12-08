use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use berth_core::blueprint::{self, Located, Origin, Runner, Source};
use berth_core::rules::{to_yaml, Rule};

pub struct Files {
    pub blueprint: PathBuf,
    pub overlay: Option<PathBuf>,
}

pub struct Options {
    pub project: String,
    pub semaphores: Vec<String>,
    pub no_skip: bool,
    pub team_review: bool,
    pub to: Option<String>,
}

fn read_text(file: &Path) -> Result<String> {
    std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))
}

fn shown(files: &Files, problem: &Located) -> String {
    let file = match (problem.origin, &files.overlay) {
        (Origin::Override, Some(overlay)) => overlay,
        _ => &files.blueprint,
    };
    if problem.diagnostic.line > 0 {
        format!("{}:{}", file.display(), problem.diagnostic)
    } else {
        format!("{}: {}", file.display(), problem.diagnostic)
    }
}

fn refuse(files: &Files, problems: &[Located]) -> anyhow::Error {
    for problem in problems {
        eprintln!("{}", shown(files, problem));
    }
    anyhow::anyhow!(
        "{} is not a blueprint this Berth compiles: {} problem{}",
        files.blueprint.display(),
        problems.len(),
        if problems.len() == 1 { "" } else { "s" }
    )
}

fn repository(file: &Path, source: &Source) -> Option<PathBuf> {
    let file = std::fs::canonicalize(file).ok()?;
    let reports: Vec<&str> = source
        .blueprint
        .stages
        .iter()
        .map(|s| s.report.as_str())
        .collect();
    let mut dirs = file.ancestors().skip(1);
    dirs.find(|dir| reports.iter().any(|report| dir.join(report).is_file()))
        .map(Path::to_path_buf)
}

fn compiled(files: &Files, runner: &Runner) -> Result<(Source, Vec<Rule>)> {
    let text = read_text(&files.blueprint)?;
    let overlay = files.overlay.as_deref().map(read_text).transpose()?;
    let source = blueprint::read(&text, overlay.as_deref()).map_err(|p| refuse(files, &p))?;
    let problems = source.check(repository(&files.blueprint, &source).as_deref());
    if !problems.is_empty() {
        return Err(refuse(files, &problems));
    }
    let rules = source.compile(runner).map_err(|p| refuse(files, &p))?;
    Ok((source, rules))
}

fn runner(options: &Options) -> Runner {
    Runner {
        semaphores: options.semaphores.clone(),
        skip_gates: !options.no_skip,
        team_review: options.team_review,
        to: options.to.clone(),
        ..Runner::new(&options.project)
    }
}

pub fn run_check(files: &Files) -> Result<()> {
    let (source, rules) = compiled(files, &Runner::new("project"))?;
    println!(
        "{}: blueprint `{}` is valid and compiles to {} rules",
        files.blueprint.display(),
        source.blueprint.name,
        rules.len()
    );
    Ok(())
}

pub fn run_compile(files: &Files, options: &Options) -> Result<()> {
    let (_, rules) = compiled(files, &runner(options))?;
    let documents: Vec<String> = rules.iter().map(to_yaml).collect();
    print!("{}", documents.join("---\n"));
    Ok(())
}

pub fn run_apply(files: &Files, options: &Options) -> Result<()> {
    let (_, rules) = compiled(files, &runner(options))?;
    if rules.is_empty() {
        bail!("the blueprint compiles to no rules");
    }
    for rule in &rules {
        crate::rules::publish(rule)?;
    }
    Ok(())
}
