use super::path::{area, is_mirrored_rule, mirrored_rule_path};
use super::repo::Signature;
use super::signature_of;
use crate::rules::mirror::{MirroredRule, RuleChange};
use crate::server::Shared;
use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const TRIES_MAX: u32 = 5;
const SHORT: usize = 12;
const HUB_NAME: &str = "berth hub";
const HUB_EMAIL: &str = "hub@hub.berth";

pub(crate) struct RulesMirror {
    owed: AtomicBool,
    tries: AtomicU32,
}

impl RulesMirror {
    pub(crate) fn owed_at_start() -> Self {
        Self {
            owed: AtomicBool::new(true),
            tries: AtomicU32::new(0),
        }
    }

    pub(crate) fn owe(&self) {
        self.tries.store(0, Ordering::SeqCst);
        self.owed.store(true, Ordering::SeqCst);
    }
}

pub(crate) async fn mirror_rules(s: &Shared) {
    let mirror = &s.hub_store.rules_mirror;
    if !mirror.owed.swap(false, Ordering::SeqCst) {
        return;
    }
    let Err(e) = reconcile(s).await else {
        return;
    };
    let tries = mirror.tries.fetch_add(1, Ordering::SeqCst) + 1;
    if tries < TRIES_MAX {
        mirror.owed.store(true, Ordering::SeqCst);
        tracing::warn!(tries, error = %format!("{e:#}"), "Hub Store: mirroring the workspace rules failed, trying again");
    } else {
        tracing::warn!(tries, error = %format!("{e:#}"), "Hub Store: mirroring the workspace rules failed, trying again at the next rule change or hub start");
    }
}

enum Mirrored<'a> {
    Written(&'a MirroredRule),
    Removed(String),
}

async fn reconcile(s: &Shared) -> Result<()> {
    let rules = {
        let store = s.store.lock().unwrap();
        if store.personal_hub {
            return Ok(());
        }
        store.mirrored_rules()?
    };
    let wanted: BTreeMap<String, &MirroredRule> = rules
        .iter()
        .map(|rule| (mirrored_rule_path(&rule.workspace, &rule.id), rule))
        .filter(|(path, _)| area(path).is_ok())
        .collect();
    let head = s.hub_store.head().await?;
    if head.is_none() && wanted.is_empty() {
        return Ok(());
    }
    s.hub_store
        .ready()
        .await
        .map_err(|(_, text): (StatusCode, String)| anyhow!(text))?;
    let held: BTreeMap<String, String> = match &head {
        Some(head) => s
            .hub_store
            .list(head)
            .await?
            .into_iter()
            .filter(|e| is_mirrored_rule(&e.path))
            .map(|e| (e.path, e.blob))
            .collect(),
        None => BTreeMap::new(),
    };
    let mut changes = Vec::new();
    let mut mirrored = Vec::new();
    for (path, rule) in &wanted {
        if held.get(path) == Some(&blob_id(&rule.yaml)) {
            continue;
        }
        changes.push((path.clone(), Some(rule.yaml.clone())));
        mirrored.push(Mirrored::Written(*rule));
    }
    for path in held.keys().filter(|path| !wanted.contains_key(*path)) {
        changes.push((path.clone(), None));
        mirrored.push(Mirrored::Removed(rule_id_of(path)));
    }
    if changes.is_empty() {
        return Ok(());
    }
    let made_by: Vec<Option<RuleChange>> = {
        let store = s.store.lock().unwrap();
        let mut made_by = Vec::new();
        for m in &mirrored {
            let id = match m {
                Mirrored::Written(rule) => rule.id.as_str(),
                Mirrored::Removed(id) => id.as_str(),
            };
            made_by.push(store.last_rule_change(id)?);
        }
        made_by
    };
    let author = one_author(&made_by);
    let author_signature = match author {
        Some(by) => signature_of(&by.actor, &by.actor_name),
        None => hub_signature(),
    };
    let message = message_of(&mirrored, &made_by, author.map(|by| by.actor.as_str()));
    s.hub_store
        .mirror(&author_signature, &hub_signature(), &changes, &message)
        .await
        .map_err(|refused| {
            let (_, text): (StatusCode, String) = refused.into();
            anyhow!(text)
        })?;
    Ok(())
}

fn hub_signature() -> Signature {
    Signature {
        name: HUB_NAME.into(),
        email: HUB_EMAIL.into(),
    }
}

fn one_author(made_by: &[Option<RuleChange>]) -> Option<&RuleChange> {
    let first = made_by.first()?.as_ref()?;
    made_by
        .iter()
        .all(|by| by.as_ref().is_some_and(|by| by.actor == first.actor))
        .then_some(first)
}

fn rule_id_of(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".yaml").unwrap_or(file).to_string()
}

fn short(version: &str) -> &str {
    version.get(..SHORT).unwrap_or(version)
}

fn line_of(m: &Mirrored, by: Option<&RuleChange>) -> String {
    match m {
        Mirrored::Written(rule) => format!(
            "rules: publish `{}` ({}) version {}",
            rule.name,
            rule.id,
            short(&rule.version)
        ),
        Mirrored::Removed(id) => {
            let name = by.and_then(|by| by.name.as_deref()).unwrap_or(id.as_str());
            match by.and_then(|by| by.version.as_deref()) {
                Some(version) => {
                    format!("rules: delete `{name}` ({id}) version {}", short(version))
                }
                None => format!("rules: delete `{name}` ({id})"),
            }
        }
    }
}

fn message_of(
    mirrored: &[Mirrored],
    made_by: &[Option<RuleChange>],
    member: Option<&str>,
) -> String {
    let lines: Vec<String> = mirrored
        .iter()
        .zip(made_by)
        .map(|(m, by)| line_of(m, by.as_ref()))
        .collect();
    let mut message = match lines.as_slice() {
        [one] => format!("{one}\n\n"),
        many => format!(
            "rules: mirror {} workspace rules\n\n{}\n\n",
            many.len(),
            many.join("\n")
        ),
    };
    if let Some(member) = member {
        message.push_str(&format!("Berth-Member: {member}\n"));
    }
    message
}

fn blob_id(text: &str) -> String {
    let mut object = format!("blob {}\0", text.len()).into_bytes();
    object.extend_from_slice(text.as_bytes());
    ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &object)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
