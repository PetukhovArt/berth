use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Result};
use berth_core::tracker::{LinkKind, TrackerBinding};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{key_of, Driver};

pub(crate) const BLOCKED_BY: &str = "Blocked by:";
const FACTORY: &str = "factory";

#[derive(Deserialize)]
struct Slice {
    n: u64,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default, rename = "blockedBy")]
    blocked_by: Vec<u64>,
    #[serde(default, rename = "for")]
    goes_to: Option<String>,
}

pub(crate) fn blockers_in(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|line| line.trim().strip_prefix(BLOCKED_BY))
        .flat_map(|keys| keys.split(','))
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
        .collect()
}

pub(crate) async fn create(
    binding: &TrackerBinding,
    hub: &Driver,
    parent: &str,
    slices: &Value,
) -> Result<Value> {
    let slices: Vec<Slice> = serde_json::from_value(slices.clone())
        .map_err(|e| anyhow!("the slices are not a split report's slices: {e}"))?;
    if slices.is_empty() {
        bail!("the split has no slices");
    }
    let (parent_project, parent_number) = key_of(binding, parent)?;
    let native = hub
        .blocking_links(&parent_project.project, parent_number)
        .await?;
    let project = &binding.tracker.project;
    let mut made: BTreeMap<u64, String> = BTreeMap::new();
    let mut issues = Vec::new();
    for slice in &slices {
        let blockers = slice
            .blocked_by
            .iter()
            .map(|n| {
                made.get(n).cloned().ok_or_else(|| {
                    anyhow!(
                        "slice {} is blocked by slice {n}, which does not come before it",
                        slice.n
                    )
                })
            })
            .collect::<Result<Vec<String>>>()?;
        let mut body = slice.body.clone();
        if !native && !blockers.is_empty() {
            body.push_str(&format!("\n\n{BLOCKED_BY} {}", blockers.join(", ")));
        }
        let for_factory = slice.goes_to.as_deref().unwrap_or(FACTORY) == FACTORY;
        let labels = match for_factory {
            true => vec![binding.intake_label().to_owned()],
            false => Vec::new(),
        };
        let (issue, id) = hub.create(project, &slice.title, &body, &labels).await?;
        hub.link_made(
            (&parent_project.project, parent_number),
            (project, id),
            LinkKind::Parent,
        )
        .await
        .map_err(|e| {
            anyhow!(
                "{} was made, but not linked to its parent: {e:#}",
                issue.key
            )
        })?;
        if native {
            let (_, number) = key_of(binding, &issue.key)?;
            for blocker in &blockers {
                let (other, other_number) = key_of(binding, blocker)?;
                hub.link(
                    project,
                    number,
                    (&other.project, other_number),
                    LinkKind::BlockedBy,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "{} was made, but not blocked by {blocker}: {e:#}",
                        issue.key
                    )
                })?;
            }
        }
        made.insert(slice.n, issue.key.clone());
        issues.push(json!({
            "n": slice.n,
            "key": issue.key,
            "for": if for_factory { FACTORY } else { "person" },
        }));
    }
    let mut text: Vec<String> = issues
        .iter()
        .map(|i| {
            format!(
                "S{} -> {} ({})",
                i["n"],
                i["key"].as_str().unwrap_or_default(),
                i["for"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !native {
        text.push(format!(
            "This tracker has no blocking link: the order is written into each issue's body as `{BLOCKED_BY}`."
        ));
    }
    Ok(json!({
        "outcome": "created",
        "issues": issues,
        "order_in_body": !native,
        "text": text.join("\n"),
    }))
}

#[cfg(test)]
#[path = "split_tests.rs"]
mod tests;
