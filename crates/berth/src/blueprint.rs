use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use berth_core::blueprint::{self, Located, Origin, Runner, Source};
use berth_core::rules::{to_yaml, Rule, SourceSpec};
use serde_json::json;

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
    compile_text(files, runner, &text, overlay.as_deref())
}

fn compile_text(
    files: &Files,
    runner: &Runner,
    text: &str,
    overlay: Option<&str>,
) -> Result<(Source, Vec<Rule>)> {
    let source = blueprint::read(text, overlay).map_err(|p| refuse(files, &p))?;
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

pub fn run_check(files: &Files, json: bool) -> Result<()> {
    let (source, rules) = compiled(files, &Runner::new("project"))?;
    if json {
        println!(
            "{}",
            json!({
                "ok": true,
                "file": files.blueprint.display().to_string(),
                "name": source.blueprint.name,
                "rules": rules.len(),
            })
        );
        return Ok(());
    }
    println!(
        "{}: blueprint `{}` is valid and compiles to {} rules",
        files.blueprint.display(),
        source.blueprint.name,
        rules.len()
    );
    Ok(())
}

pub fn run_compile(files: &Files, options: &Options, json: bool) -> Result<()> {
    let (_, rules) = compiled(files, &runner(options))?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "rules": rules }))?
        );
        return Ok(());
    }
    let documents: Vec<String> = rules.iter().map(to_yaml).collect();
    print!("{}", documents.join("---\n"));
    Ok(())
}

pub fn run_apply(files: &Files, options: &Options, json: bool) -> Result<()> {
    let (source, rules) = compiled(files, &runner(options))?;
    if rules.is_empty() {
        bail!("the blueprint compiles to no rules");
    }
    let origin = format!("Compiled from the blueprint `{}`.", source.blueprint.name);
    if crate::rules::published_rules()?.iter().any(|existing| {
        existing["status"] == "live"
            && existing["ast"]["note"] == origin
            && !existing["ast"]["trigger"]["source"]["blueprint"].is_null()
    }) {
        bail!("this blueprint has project bindings, use blueprint install");
    }
    if json {
        let mut results = Vec::with_capacity(rules.len());
        for rule in &rules {
            results.push(crate::rules::publish_json(rule)?);
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "name": source.blueprint.name,
                "rules": results,
            }))?
        );
    } else {
        for rule in &rules {
            crate::rules::publish(rule)?;
        }
    }
    Ok(())
}

fn entry(rule: &Rule) -> bool {
    matches!(
        rule.trigger.on.as_str(),
        "tracker.issue_taken" | "forge.review_requested"
    )
}

fn unique_rules(rules: Vec<Rule>) -> Result<Vec<Rule>> {
    let mut by_name = BTreeMap::new();
    for rule in rules {
        if let Some(previous) = by_name.get(&rule.name) {
            if previous != &rule {
                bail!("different rules share the name {}", rule.name);
            }
        } else {
            by_name.insert(rule.name.clone(), rule);
        }
    }
    Ok(by_name.into_values().collect())
}

pub fn install(file: &Path, bindings: &Path, dry_run: bool, json: bool) -> Result<()> {
    let base = read_text(file)?;
    let installation: blueprint::Installation = serde_json::from_str(&read_text(bindings)?)?;
    let mut trackers = BTreeSet::new();
    let mut forges = BTreeSet::new();
    let mut snapshots = Vec::new();
    let mut rules = Vec::new();
    let mut names = BTreeSet::new();
    for project in installation.projects {
        let runner = project
            .runner(installation.coordinator.as_ref())
            .map_err(anyhow::Error::msg)?;
        let binding = runner.binding.as_ref().context("missing binding")?;
        if !trackers.insert(binding.tracker.to_lowercase())
            || !forges.insert(binding.forge.to_lowercase())
        {
            bail!("each tracker and forge must identify one project");
        }
        let files = Files {
            blueprint: file.into(),
            overlay: project
                .overlay
                .map(|p| bindings.parent().unwrap_or(Path::new(".")).join(p)),
        };
        let overlay = files.overlay.as_deref().map(read_text).transpose()?;
        let (source, compiled) = compile_text(&files, &runner, &base, overlay.as_deref())?;
        let compiled = unique_rules(compiled)?;
        let first = compiled
            .iter()
            .find(|r| entry(r))
            .context("missing intake rule")?;
        let SourceSpec::Blueprint(scope) = &first.trigger.source else {
            bail!("missing blueprint scope")
        };
        names.insert(format!(
            "Compiled from the blueprint `{}`.",
            source.blueprint.name
        ));
        snapshots.push((
            scope.revision.clone(),
            json!({
                "blueprint":base,"override":overlay,"rules":compiled,
                "semaphores":project.semaphores,"allow_skip":project.allow_skip
            }),
        ));
        rules.extend(compiled);
    }
    if rules.is_empty() {
        bail!("no project bindings");
    }
    rules.sort_by_key(entry);
    if dry_run {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({ "ok": true, "dry_run": true, "rules": rules })
                )?
            );
        } else {
            print!(
                "{}",
                rules.iter().map(to_yaml).collect::<Vec<_>>().join("---\n")
            );
        }
        return Ok(());
    }
    let entry_names: BTreeSet<_> = rules
        .iter()
        .filter(|r| entry(r))
        .map(|r| r.name.as_str())
        .collect();
    for existing in crate::rules::published_rules()? {
        if existing["status"] != "live" {
            continue;
        }
        let ast = &existing["ast"];
        let scope = &ast["trigger"]["source"]["blueprint"];
        if matches!(
            ast["trigger"]["on"].as_str(),
            Some("tracker.issue_taken" | "forge.review_requested")
        ) && !scope.is_null()
            && !entry_names.contains(existing["name"].as_str().unwrap_or_default())
            && (scope["tracker"]
                .as_str()
                .is_some_and(|s| trackers.contains(&s.to_lowercase()))
                || scope["forge"]
                    .as_str()
                    .is_some_and(|s| forges.contains(&s.to_lowercase())))
        {
            bail!("overlapping intake rule {}", existing["name"]);
        }
        let note = ast["note"].as_str().unwrap_or_default();
        if names.contains(note) && scope.is_null() {
            bail!(
                "disable the unscoped rule {} before installation",
                existing["name"]
            );
        }
    }
    let dir = berth_core::paths::data_dir().join("blueprints");
    std::fs::create_dir_all(&dir)?;
    for (revision, snapshot) in snapshots {
        let path = dir.join(format!("{revision}.json"));
        if !path.exists() {
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            std::fs::write(&tmp, serde_json::to_vec_pretty(&snapshot)?)?;
            std::fs::rename(tmp, &path)?;
        }
        if !json {
            println!("blueprint snapshot {}", path.display());
        }
    }
    let mut results = Vec::new();
    for is_entry in [false, true] {
        let mut pending = false;
        for rule in rules.iter().filter(|rule| entry(rule) == is_entry) {
            if json {
                let published = crate::rules::publish_json(rule)?;
                pending |= published["approval"].is_object();
                results.push(published);
            } else {
                pending |= !crate::rules::publish_version(rule)?;
            }
        }
        if pending {
            bail!("approve pending rules and repeat installation");
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({ "ok": true, "dry_run": false, "rules": results })
            )?
        );
    }
    Ok(())
}
