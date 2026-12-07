use std::collections::BTreeMap;

use anyhow::Result;
use berth_core::tracker::TrackerBinding;
use serde::Serialize;
use serde_json::Value;

use super::forge_watch::{on_canvas, CanvasMergeRequest, Turn};
use super::github::Github;
use crate::store::Store;

#[derive(Debug, Serialize)]
pub(crate) struct CanvasIssue {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) epic: bool,
    pub(crate) parent: Option<String>,
    pub(crate) state: Option<String>,
    pub(crate) turn: Option<Turn>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WorkMap {
    pub(crate) issues: Vec<CanvasIssue>,
    pub(crate) merge_requests: Vec<CanvasMergeRequest>,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn issue_of(project: &str, raw: &Value) -> Option<CanvasIssue> {
    if !raw["pull_request"].is_null() {
        return None;
    }
    Some(CanvasIssue {
        key: format!("{project}#{}", raw["number"].as_u64()?),
        title: text(&raw["title"]),
        url: text(&raw["html_url"]),
        epic: raw["sub_issues_summary"]["total"].as_u64().unwrap_or(0) > 0,
        parent: None,
        state: None,
        turn: None,
    })
}

fn turn_of_item(item: &berth_hub::WorkItemView) -> Option<Turn> {
    if item.live_run.is_some() {
        Some(Turn::Factory)
    } else if item.waiting {
        Some(Turn::Owner)
    } else {
        None
    }
}

pub(crate) fn assemble(
    mut issues: Vec<CanvasIssue>,
    mut merge_requests: Vec<CanvasMergeRequest>,
    items: &[berth_hub::WorkItemView],
) -> WorkMap {
    let items: BTreeMap<&str, &berth_hub::WorkItemView> =
        items.iter().map(|i| (i.key.as_str(), i)).collect();
    for issue in &mut issues {
        if let Some(item) = items.get(issue.key.as_str()) {
            issue.state = Some(item.state.clone());
            issue.turn = turn_of_item(item);
        }
    }
    for mr in &mut merge_requests {
        let worked = mr
            .issues
            .iter()
            .filter_map(|key| items.get(key.as_str()))
            .any(|item| item.live_run.is_some());
        if worked && mr.turn != Turn::Owner {
            mr.turn = Turn::Factory;
        }
    }
    WorkMap {
        issues,
        merge_requests,
    }
}

async fn issues_of(binding: &TrackerBinding, hub: &Github) -> Result<Vec<CanvasIssue>> {
    let login = hub.login().await?;
    let project = &binding.tracker.project;
    let found = hub
        .search_pulls(&format!("is:issue is:open involves:{login} repo:{project}"))
        .await?;
    let mut issues: Vec<CanvasIssue> = found
        .iter()
        .filter_map(|raw| issue_of(project, raw))
        .collect();
    let epics: Vec<String> = issues
        .iter()
        .filter(|i| i.epic)
        .map(|i| i.key.clone())
        .collect();
    for epic in epics {
        let number = epic.rsplit_once('#').map(|(_, n)| n).unwrap_or_default();
        let children = hub
            .read(&format!(
                "/repos/{project}/issues/{number}/sub_issues?per_page=100"
            ))
            .await?;
        for raw in children.as_array().into_iter().flatten() {
            let Some(child) = issue_of(project, raw) else {
                continue;
            };
            match issues.iter_mut().find(|i| i.key == child.key) {
                Some(known) => known.parent = Some(epic.clone()),
                None if raw["state"] == "open" => issues.push(CanvasIssue {
                    parent: Some(epic.clone()),
                    ..child
                }),
                None => {}
            }
        }
    }
    Ok(issues)
}

pub(crate) async fn map(store: &Store, binding: &TrackerBinding, hub: &Github) -> Result<WorkMap> {
    let issues = issues_of(binding, hub).await?;
    let merge_requests = on_canvas(store)?;
    let mut items = Vec::new();
    for (hub_key, hub) in crate::rule_hubs::RuleHubs::now().reachable() {
        match hub.work_items().await {
            Ok(found) => items.extend(found),
            Err(e) => tracing::debug!(hub = hub_key, error = %e, "reading Work Items failed"),
        }
    }
    Ok(assemble(issues, merge_requests, &items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracker::forge_watch::{linked_issues, turn_of};
    use serde_json::json;

    #[test]
    fn a_merge_request_links_the_issues_its_body_closes_and_its_factory_branch() {
        let body = "Fixes #4, refs other/repo#9.\nCloses #4";
        assert_eq!(
            linked_issues("o/r", body, "factory/o/r#12"),
            ["o/r#4", "other/repo#9", "o/r#12"]
        );
    }

    #[test]
    fn whose_move_follows_the_latest_review_of_each_reviewer_and_the_checks() {
        let review = |who: &str, state: &str| json!({ "user": { "login": who }, "state": state });
        let returned = [review("bo", "APPROVED"), review("bo", "CHANGES_REQUESTED")];
        assert_eq!(turn_of(&returned, false, false, false), Turn::Owner);
        let approved = [review("bo", "CHANGES_REQUESTED"), review("bo", "APPROVED")];
        assert_eq!(turn_of(&approved, false, false, true), Turn::Ci);
        assert_eq!(turn_of(&approved, false, false, false), Turn::Merge);
        assert_eq!(turn_of(&[], false, false, false), Turn::Reviewer);
        assert_eq!(turn_of(&approved, true, false, false), Turn::Owner);
    }
}
