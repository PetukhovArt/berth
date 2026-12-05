use super::ast::{AppManifest, APP_FORMAT_VERSION};
use super::bridge::{self, BRIDGE_ACCEPTS, BRIDGE_VERSION};
use crate::rules::validate::{Problem, Seg};

const NAME_MAX: usize = 64;

pub fn validate(manifest: &AppManifest, folder: Option<&str>) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut flag = |path: Vec<Seg>, message: String| problems.push(Problem { path, message });
    let key = |name: &str| vec![Seg::Key(name.to_owned())];
    if manifest.v != APP_FORMAT_VERSION {
        flag(
            key("v"),
            format!(
                "`v` is {}: this berth reads App format {APP_FORMAT_VERSION}, a newer berth is needed",
                manifest.v
            ),
        );
    }
    match (name_problem(&manifest.name), folder) {
        (Some(why), _) => flag(key("name"), format!("the name `{}` {why}", manifest.name)),
        (None, Some(folder)) if folder != manifest.name => flag(
            key("name"),
            format!(
                "the name `{}` differs from the folder name `{folder}`",
                manifest.name
            ),
        ),
        _ => {}
    }
    if manifest.title.trim().is_empty() {
        flag(key("title"), "`title` is empty".to_owned());
    }
    if !BRIDGE_ACCEPTS.contains(&manifest.bridge) {
        let newer = if manifest.bridge > BRIDGE_VERSION {
            ", a newer berth is needed"
        } else {
            ""
        };
        flag(
            key("bridge"),
            format!(
                "`bridge` is {}: this berth speaks App Bridge {BRIDGE_VERSION}{newer}",
                manifest.bridge
            ),
        );
    }
    for (index, listed) in manifest.permissions.iter().enumerate() {
        let at = vec![Seg::Key("permissions".to_owned()), Seg::Index(index)];
        if bridge::permission(listed).is_none() {
            let known: Vec<String> = bridge::PERMISSIONS
                .iter()
                .map(|permission| format!("`{}`", permission.key))
                .collect();
            flag(
                at,
                format!(
                    "`{listed}` is not an App permission: use {}",
                    known.join(", ")
                ),
            );
        } else if manifest.permissions[..index].contains(listed) {
            flag(at, format!("`{listed}` is listed twice"));
        }
    }
    if let Some(fork) = &manifest.fork {
        if let Some(why) = name_problem(&fork.of) {
            flag(
                vec![Seg::Key("fork".to_owned()), Seg::Key("of".to_owned())],
                format!("the default App name `{}` {why}", fork.of),
            );
        }
        if fork.base.trim().is_empty() {
            flag(
                vec![Seg::Key("fork".to_owned()), Seg::Key("base".to_owned())],
                "`base` is empty: it is the version of the default App the fork is based on"
                    .to_owned(),
            );
        }
    }
    problems
}

fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("is empty".to_owned());
    }
    if name.len() > NAME_MAX {
        return Some(format!("is longer than {NAME_MAX} characters"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some("may hold only lowercase letters, digits and `-`".to_owned());
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Some("may not start or end with `-`".to_owned());
    }
    None
}
