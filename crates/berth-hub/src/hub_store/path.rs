use crate::rights::{Member, Permission, Refusal};
use axum::http::StatusCode;
use std::collections::BTreeMap;

const PATH_MAX: usize = 1024;

pub(crate) enum PermissionArea<'a> {
    Org,
    Workspace(&'a str),
    Member(&'a str),
}

pub(crate) fn area(path: &str) -> Result<PermissionArea<'_>, Refusal> {
    let bad = |why: &str| Err(Refusal::Invalid(format!("`{path}` {why}")));
    if path.is_empty() || path.len() > PATH_MAX {
        return bad("is not a file path the Hub Store takes");
    }
    if path
        .chars()
        .any(|c| c == '\\' || c == ':' || c.is_control())
    {
        return bad("holds `\\`, `:` or a control character");
    }
    let parts: Vec<&str> = path.split('/').collect();
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." {
            return bad("has an empty, `.` or `..` part");
        }
        if part.eq_ignore_ascii_case(".git") {
            return bad("has a `.git` part");
        }
    }
    match parts.as_slice() {
        ["org", "apps", ..] => Err(Refusal::Denied(
            "`org/apps/` is kept for Apps, which the Hub Store does not take yet".into(),
        )),
        ["org", _, ..] => Ok(PermissionArea::Org),
        ["workspaces", _, "rules", ..] => Err(Refusal::Denied(
            "rules are published with `berth rules apply`, not written to the Hub Store".into(),
        )),
        ["workspaces", id, _, ..] => Ok(PermissionArea::Workspace(*id)),
        ["members", id, _, ..] => Ok(PermissionArea::Member(*id)),
        _ => bad(
            "is outside the folders of the Hub Store: `org/`, `workspaces/<id>/` and `members/<id>/`",
        ),
    }
}

pub(crate) fn allowed(
    by: &Member,
    path: &str,
    area: &PermissionArea,
) -> Result<(), (StatusCode, String)> {
    let permission = match area {
        PermissionArea::Member(id) if *id == by.id.as_str() => Permission::StoreWrite,
        PermissionArea::Member(_) => {
            return Err(Refusal::Denied(format!(
                "`{path}` is in another member's folder: you write only `members/{}/`",
                by.id
            ))
            .into())
        }
        PermissionArea::Org | PermissionArea::Workspace(_) => Permission::StoreTeam,
    };
    if by.holds(permission) {
        return Ok(());
    }
    let (status, text): (StatusCode, String) = Refusal::Missing {
        role: Some(by.role.name.clone()),
        permission,
    }
    .into();
    Err((status, format!("{text}: {path}")))
}

pub(crate) fn commit_folder(path: &str) -> &str {
    let depth = if path.starts_with("org/") { 1 } else { 2 };
    match path.match_indices('/').nth(depth - 1) {
        Some((at, _)) => &path[..at],
        None => path,
    }
}

pub(crate) fn case_clash<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<(String, String)> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for path in paths {
        let ends = path
            .match_indices('/')
            .map(|(at, _)| at)
            .chain([path.len()]);
        for end in ends {
            let name = &path[..end];
            match seen.insert(name.to_lowercase(), name) {
                Some(other) if other != name => return Some((other.to_string(), name.to_string())),
                _ => {}
            }
        }
    }
    None
}
