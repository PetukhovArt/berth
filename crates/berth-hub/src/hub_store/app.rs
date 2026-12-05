use super::path::{area, PermissionArea};
use super::policy::StoreWriter;
use super::repo::HubStore;
use super::StoreChange;
use crate::rights::Refusal;
use berth_core::apps::{bridge, parse_app, Scope, BASE_FILE, INDEX_FILE, MANIFEST_FILE};
use std::collections::BTreeMap;

const APP_FILES: [&str; 3] = [MANIFEST_FILE, INDEX_FILE, BASE_FILE];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppPath<'a> {
    pub(crate) folder: &'a str,
    pub(crate) name: &'a str,
}

impl AppPath<'_> {
    pub(crate) fn manifest_path(&self) -> String {
        format!("{}/{MANIFEST_FILE}", self.folder)
    }
}

fn apps_end(path: &str) -> Option<usize> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["org", "apps", ..] => Some("org/apps/".len()),
        ["workspaces", id, "apps", ..] => Some("workspaces/".len() + id.len() + "/apps/".len()),
        ["members", id, "apps", ..] => Some("members/".len() + id.len() + "/apps/".len()),
        _ => None,
    }
}

pub(crate) fn app_path(path: &str) -> Result<Option<AppPath<'_>>, Refusal> {
    let Some(start) = apps_end(path) else {
        return Ok(None);
    };
    let rest = path.get(start..).unwrap_or_default();
    match rest.split_once('/') {
        Some((name, file)) if !name.is_empty() && APP_FILES.contains(&file) => {
            Ok(Some(AppPath {
                folder: &path[..start + name.len()],
                name,
            }))
        }
        _ => Err(Refusal::Invalid(format!(
            "`{path}` is not a file of an App: an App is a folder `apps/<name>/` that holds only `{MANIFEST_FILE}`, `{INDEX_FILE}` and `{BASE_FILE}`"
        ))),
    }
}

pub(crate) fn written<'a>(
    changes: impl IntoIterator<Item = (&'a str, bool)>,
) -> Result<Vec<AppPath<'a>>, Refusal> {
    let mut folders = BTreeMap::new();
    for (path, writes) in changes {
        if let (Some(app), true) = (app_path(path)?, writes) {
            folders.entry(app.folder).or_insert(app);
        }
    }
    Ok(folders.into_values().collect())
}

pub(crate) fn missing(app: &AppPath) -> Refusal {
    Refusal::Invalid(format!(
        "`{}` has no `{MANIFEST_FILE}`: an App is saved with its manifest",
        app.folder
    ))
}

pub(crate) fn checked(app: &AppPath, text: &str, by: &StoreWriter) -> Result<(), Refusal> {
    let manifest = parse_app(text, Some(app.name)).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        Refusal::Invalid(format!(
            "`{}` is not a valid App manifest: {}",
            app.manifest_path(),
            reasons.join("; ")
        ))
    })?;
    let folder = match area(app.folder)? {
        PermissionArea::Org => Scope::Org,
        PermissionArea::Workspace(id) => Scope::Workspace(id.to_owned()),
        PermissionArea::Member(_) => Scope::Personal,
    };
    if manifest.scope != folder {
        return Err(Refusal::Invalid(format!(
            "`{}` has scope `{}`, but its folder takes `{folder}` Apps",
            app.manifest_path(),
            manifest.scope
        )));
    }
    for listed in &manifest.permissions {
        let Some(needs) = bridge::permission(listed).and_then(|p| p.publisher_needs) else {
            continue;
        };
        if !by.permissions.iter().any(|held| held == needs) {
            return Err(Refusal::Denied(format!(
                "App `{}` asks for `{needs}`, which your role `{}` does not grant",
                manifest.name, by.role
            )));
        }
    }
    Ok(())
}

pub(crate) fn saved_manifests(
    changes: &[StoreChange],
    by: &StoreWriter,
) -> Result<Vec<String>, Refusal> {
    let mut on_main = Vec::new();
    for app in written(
        changes
            .iter()
            .map(|c| (c.path.as_str(), c.content.is_some())),
    )? {
        let manifest = app.manifest_path();
        match changes.iter().find(|c| c.path == manifest) {
            Some(StoreChange {
                content: Some(text),
                ..
            }) => checked(&app, text, by)?,
            Some(_) => return Err(missing(&app)),
            None => on_main.push(manifest),
        }
    }
    Ok(on_main)
}

pub(crate) async fn checked_on_main(
    store: &HubStore,
    manifests: &[String],
    by: &StoreWriter,
) -> Result<(), Refusal> {
    if manifests.is_empty() {
        return Ok(());
    }
    let entries = match store.resolve(None).await? {
        Some(commit) => store.list(&commit).await.map_err(Refusal::Internal)?,
        None => Vec::new(),
    };
    for path in manifests {
        let Some(app) = app_path(path)? else {
            continue;
        };
        let Some(entry) = entries.iter().find(|e| e.path == *path) else {
            return Err(missing(&app));
        };
        let bytes = store.blob(&entry.blob).await.map_err(Refusal::Internal)?;
        let text = String::from_utf8(bytes)
            .map_err(|_| Refusal::Invalid(format!("`{path}` is not UTF-8 text")))?;
        checked(&app, &text, by)?;
    }
    Ok(())
}

pub(crate) fn proposal_title(changes: &[StoreChange]) -> Option<String> {
    let (first, rest) = changes.split_first()?;
    let app = app_path(&first.path).ok()??;
    let same = rest
        .iter()
        .all(|c| matches!(app_path(&c.path), Ok(Some(other)) if other.folder == app.folder));
    if !same {
        return None;
    }
    let manifest_path = app.manifest_path();
    let text = changes
        .iter()
        .find(|c| c.path == manifest_path)?
        .content
        .as_deref()?;
    let manifest = parse_app(text, Some(app.name)).ok()?;
    let may: Vec<&str> = manifest
        .permissions
        .iter()
        .filter_map(|key| bridge::permission(key))
        .map(|p| p.may)
        .collect();
    let reach = match may.as_slice() {
        [] => "It uses no App Bridge tools".to_owned(),
        [one] => format!("It may {one}"),
        [head @ .., last] => format!("It may {} and {last}", head.join(", ")),
    };
    Some(format!(
        "Publish App `{}` ({})? {reach}",
        manifest.name, manifest.scope
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(role: &str, permissions: &[&str]) -> StoreWriter {
        StoreWriter {
            id: "m-1".into(),
            name: "mia".into(),
            role: role.into(),
            permissions: permissions.iter().map(|p| (*p).to_string()).collect(),
            agent: None,
        }
    }

    const BOARD: &str = "v: 1\nname: board\ntitle: Board\nscope: org\nbridge: 1\npermissions: [sessions.read, channels.read]\n";

    #[test]
    fn an_app_folder_holds_only_its_three_files() {
        let app = app_path("org/apps/board/index.html").unwrap().unwrap();
        assert_eq!((app.folder, app.name), ("org/apps/board", "board"));
        let app = app_path("workspaces/w-1/apps/q/app.yaml").unwrap().unwrap();
        assert_eq!(app.folder, "workspaces/w-1/apps/q");
        assert!(app_path("members/m-1/definitions/x.yaml")
            .unwrap()
            .is_none());
        for path in [
            "org/apps/a.yaml",
            "org/apps/board/lib/x.js",
            "members/m-1/apps/q/style.css",
        ] {
            assert!(app_path(path).is_err(), "{path}");
        }
    }

    #[test]
    fn a_publisher_without_a_listed_permission_is_refused_with_it_named() {
        let app = app_path("org/apps/board/app.yaml").unwrap().unwrap();
        let reviewer = writer("Reviewer", &["store.read", "store.write", "store.team"]);
        let (_, text): (axum::http::StatusCode, String) =
            checked(&app, BOARD, &reviewer).unwrap_err().into();
        assert_eq!(
            text,
            "App `board` asks for `channels.read`, which your role `Reviewer` does not grant"
        );
        let admin = writer("Admin", &["store.team", "channels.read"]);
        assert!(checked(&app, BOARD, &admin).is_ok());
        let personal = app_path("members/m-1/apps/board/app.yaml")
            .unwrap()
            .unwrap();
        assert!(checked(&personal, BOARD, &admin).is_err());
    }

    #[test]
    fn a_proposal_that_publishes_an_app_names_what_it_may_do() {
        let changes = vec![
            StoreChange {
                path: "members/m-1/apps/board/index.html".into(),
                content: Some("<p>hi</p>".into()),
            },
            StoreChange {
                path: "members/m-1/apps/board/app.yaml".into(),
                content: Some(BOARD.replace("scope: org", "scope: personal")),
            },
        ];
        assert_eq!(
            proposal_title(&changes).unwrap(),
            "Publish App `board` (personal)? It may read your Sessions and read Channels"
        );
    }
}
