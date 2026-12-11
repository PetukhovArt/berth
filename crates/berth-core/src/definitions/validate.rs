use super::ast::{Definition, Isolation, Unattended, DEFINITION_VERSION};
use crate::agent::AgentKind;
use crate::model_access::AccessKind;
use crate::rules::validate::{Problem, Seg};

pub const ACP_PREFIX: &str = "acp:";
const NAME_MAX: usize = 64;
const PROVIDER_ID_MAX: usize = 40;

pub fn validate(definition: &Definition, file_stem: Option<&str>) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut flag = |path: &[&str], message: String| {
        problems.push(Problem {
            path: path.iter().map(|key| Seg::Key((*key).to_owned())).collect(),
            message,
        })
    };
    if definition.v != DEFINITION_VERSION {
        flag(
            &["v"],
            format!(
                "`v` is {}: this berth reads Definition format {DEFINITION_VERSION}, a newer berth is needed",
                definition.v
            ),
        );
    }
    match (name_problem(&definition.name), file_stem) {
        (Some(why), _) => flag(&["name"], format!("the name `{}` {why}", definition.name)),
        (None, Some(stem)) if stem != definition.name => flag(
            &["name"],
            format!(
                "the name `{}` differs from the file name `{stem}.yaml`",
                definition.name
            ),
        ),
        _ => {}
    }
    if let Some(why) = harness_problem(&definition.harness) {
        flag(&["harness"], why);
    }
    for (key, value) in [
        ("title", &definition.title),
        ("note", &definition.note),
        ("model", &definition.model),
        ("effort", &definition.effort),
    ] {
        if value.as_deref().is_some_and(|text| text.trim().is_empty()) {
            flag(&[key], format!("`{key}` is empty: leave it out instead"));
        }
    }
    if let Some(access) = &definition.model_access {
        if access.prefer.contains(&AccessKind::Unknown) {
            flag(
                &["model_access", "prefer"],
                "`prefer` lists a kind that is not `personal`, `gateway` or `service_account`"
                    .to_owned(),
            );
        }
        if access
            .account
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            flag(
                &["model_access", "account"],
                "`account` is empty: leave it out instead".to_owned(),
            );
        }
    }
    if let Some(instructions) = &definition.instructions {
        for (key, value) in [
            ("before", &instructions.before),
            ("after", &instructions.after),
        ] {
            if value.as_deref().is_some_and(|text| text.trim().is_empty()) {
                flag(
                    &["instructions", key],
                    format!("`{key}` is empty: leave it out instead"),
                );
            }
        }
    }
    if let Some(setup) = &definition.setup {
        if let Some(why) = name_problem(setup) {
            flag(&["setup"], format!("the Setup Bundle name `{setup}` {why}"));
        }
    }
    if let Some(machine) = &definition.machine {
        if machine.labels.is_empty() {
            flag(
                &["machine", "labels"],
                "`labels` is empty: leave `machine` out instead".to_owned(),
            );
        }
        for label in &machine.labels {
            if label.is_empty() || label.chars().any(char::is_whitespace) {
                flag(
                    &["machine", "labels"],
                    format!("the label `{label}` is empty or holds a space"),
                );
            }
        }
    }
    if definition.unattended == Some(Unattended::Bypass)
        && !definition
            .isolation
            .is_some_and(Isolation::walls_off_the_host)
    {
        flag(
            &["unattended"],
            "`unattended: bypass` runs the Agent without permission prompts, so it needs `isolation: container` or `isolation: sandbox`".to_owned(),
        );
    }
    if let Some(policy) = &definition.network_policy {
        for (list_name, hosts) in [
            ("allowed_hosts", &policy.allowed_hosts),
            ("denied_hosts", &policy.denied_hosts),
        ] {
            for (i, host) in hosts.iter().enumerate() {
                if !is_valid_host_entry(host) {
                    problems.push(Problem {
                        path: vec![
                            Seg::Key("network_policy".to_owned()),
                            Seg::Key(list_name.to_owned()),
                            Seg::Index(i),
                        ],
                        message: format!(
                            "the host entry `{host}` must be a non-empty hostname or IP without whitespace"
                        ),
                    });
                }
            }
        }
    }
    for (i, repo) in definition.required_repos.iter().enumerate() {
        if repo.owner.trim().is_empty() || repo.owner.chars().any(char::is_whitespace) {
            problems.push(Problem {
                path: vec![
                    Seg::Key("required_repos".to_owned()),
                    Seg::Index(i),
                    Seg::Key("owner".to_owned()),
                ],
                message: "`owner` must be non-empty without whitespace".to_owned(),
            });
        }
        if repo.name.trim().is_empty() || repo.name.chars().any(char::is_whitespace) {
            problems.push(Problem {
                path: vec![
                    Seg::Key("required_repos".to_owned()),
                    Seg::Index(i),
                    Seg::Key("name".to_owned()),
                ],
                message: "`name` must be non-empty without whitespace".to_owned(),
            });
        }
        if let Some(forge) = &repo.forge {
            if forge.trim().is_empty() || forge.chars().any(char::is_whitespace) {
                problems.push(Problem {
                    path: vec![
                        Seg::Key("required_repos".to_owned()),
                        Seg::Index(i),
                        Seg::Key("forge".to_owned()),
                    ],
                    message: "`forge` must be non-empty without whitespace".to_owned(),
                });
            }
        }
    }
    for (i, secret) in definition.secrets.iter().enumerate() {
        if secret.trim().is_empty() || secret.chars().any(char::is_whitespace) {
            problems.push(Problem {
                path: vec![Seg::Key("secrets".to_owned()), Seg::Index(i)],
                message: format!(
                    "the secret `{secret}` must be a non-empty name without whitespace"
                ),
            });
        } else if secret.contains('=') {
            problems.push(Problem {
                path: vec![Seg::Key("secrets".to_owned()), Seg::Index(i)],
                message: "`secrets` holds secret names only, not `key=value` assignments"
                    .to_owned(),
            });
        }
    }
    problems
}

fn is_valid_host_entry(host: &str) -> bool {
    !host.is_empty()
        && !host.chars().any(char::is_whitespace)
        && !host.contains('/')
        && !host.contains("://")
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

fn harness_problem(harness: &str) -> Option<String> {
    if let Some(provider) = harness.strip_prefix(ACP_PREFIX) {
        let fine = !provider.is_empty()
            && provider.len() <= PROVIDER_ID_MAX
            && provider
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        return (!fine).then(|| {
            format!(
                "`{harness}` names no ACP provider: write `{ACP_PREFIX}<provider id>`, the id in lowercase letters, digits, `-` or `_`"
            )
        });
    }
    let bare_acp = ACP_PREFIX.strip_suffix(':') == Some(harness);
    if AgentKind::parse(harness).is_some() && !bare_acp {
        return None;
    }
    let keys: Vec<String> = AgentKind::NATIVE
        .iter()
        .map(|kind| format!("`{}`", kind.as_str()))
        .collect();
    Some(format!(
        "the harness `{harness}` is not an Agent Kind key, such as {}, or `{ACP_PREFIX}<provider id>`",
        keys.join(", ")
    ))
}
