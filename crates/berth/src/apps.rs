use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::apps::{self, AppManifest, BASE_FILE, HTML_PUBLISH_MAX, INDEX_FILE, MANIFEST_FILE};

const STARTER_HTML: &str = include_str!("app_starter.html");

fn folder_name(dir: &Path) -> Result<String> {
    let absolute =
        std::path::absolute(dir).with_context(|| format!("cannot resolve {}", dir.display()))?;
    absolute
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{} has no folder name", dir.display()))
}

fn title_of(name: &str) -> String {
    let words = name.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

fn starter_manifest(name: &str) -> String {
    format!(
        "v: 1\nname: {name}\ntitle: {}\nscope: personal\nbridge: {}\npermissions: [sessions.read]\n",
        title_of(name),
        apps::BRIDGE_VERSION
    )
}

pub fn run_new(dir: &Path, name: Option<String>) -> Result<()> {
    let name = match name {
        Some(name) => name,
        None => folder_name(dir)?,
    };
    let manifest_text = starter_manifest(&name);
    if let Err(errors) = apps::parse_app(&manifest_text, None) {
        let reasons: Vec<String> = errors.iter().map(|error| error.message.clone()).collect();
        bail!("cannot start an App named `{name}`: {}", reasons.join("; "));
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    let index_path = dir.join(INDEX_FILE);
    for path in [&manifest_path, &index_path] {
        if path.exists() {
            bail!(
                "{} exists already: start the App in an empty folder",
                path.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let html = STARTER_HTML
        .replace("{{title}}", &title_of(&name))
        .replace("{{name}}", &name);
    std::fs::write(&manifest_path, manifest_text)
        .with_context(|| format!("cannot write {}", manifest_path.display()))?;
    std::fs::write(&index_path, html)
        .with_context(|| format!("cannot write {}", index_path.display()))?;
    println!(
        "started App `{name}` in {}: edit {INDEX_FILE}, list the permissions it uses in {MANIFEST_FILE}, then run `berth apps check {}`",
        dir.display(),
        dir.display()
    );
    Ok(())
}

fn read_manifest(dir: &Path, folder: &str) -> Result<AppManifest> {
    let file = dir.join(MANIFEST_FILE);
    let text = std::fs::read_to_string(&file)
        .with_context(|| format!("cannot read {}", file.display()))?;
    apps::parse_app(&text, Some(folder)).or_else(|errors| {
        for error in &errors {
            if error.line > 0 {
                eprintln!("{}:{error}", file.display());
            } else {
                eprintln!("{}: {error}", file.display());
            }
        }
        bail!(
            "{} is not a valid App manifest: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

fn stray_files(dir: &Path) -> Result<Vec<String>> {
    let mut stray = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if ![MANIFEST_FILE, INDEX_FILE, BASE_FILE].contains(&name.as_str()) {
            stray.push(name);
        }
    }
    stray.sort();
    Ok(stray)
}

pub fn run_check(dir: &Path) -> Result<()> {
    let folder = folder_name(dir)?;
    let manifest = read_manifest(dir, &folder)?;
    let index = dir.join(INDEX_FILE);
    let html = std::fs::read_to_string(&index).with_context(|| {
        format!(
            "cannot read {}: an App is one {INDEX_FILE}",
            index.display()
        )
    })?;
    if let Some(why) = apps::html_problem(&html, HTML_PUBLISH_MAX) {
        bail!("{}: {why}", index.display());
    }
    let stray = stray_files(dir)?;
    if !stray.is_empty() {
        bail!(
            "{} holds {}: an App folder holds only {MANIFEST_FILE} and {INDEX_FILE}, with scripts and styles inline",
            dir.display(),
            stray
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let permissions = if manifest.permissions.is_empty() {
        "no permissions".to_owned()
    } else {
        manifest.permissions.join(", ")
    };
    println!(
        "{}: App `{}` is valid, {} on App Bridge {}, {permissions}, version {}",
        dir.display(),
        manifest.name,
        manifest.scope,
        manifest.bridge,
        &apps::app_version(&manifest, &html)[..12]
    );
    Ok(())
}
