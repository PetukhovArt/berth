use super::path::{area, in_rules_folder, PermissionArea};
use super::repo::MAIN;
use crate::rights::{Member, Permission, Refusal};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

pub(crate) const FILE_MODE: &str = "100644";
const SYMLINK_MODE: &str = "120000";
const GITLINK_MODE: &str = "160000";
pub(crate) const PROPOSALS: &str = "refs/heads/proposals/";
pub(crate) const AGENT_REFUSED: &str =
    "an Agent cannot push to the Hub Store yet: its save waits on a proposal branch for its owner's approval";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoreWriter {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) role: String,
    pub(crate) permissions: Vec<String>,
    #[serde(default)]
    pub(crate) agent: Option<String>,
}

impl StoreWriter {
    pub(crate) fn of(by: &Member, agent: Option<&str>) -> Self {
        Self {
            id: by.id.clone(),
            name: by.name.clone(),
            role: by.role.name.clone(),
            permissions: Permission::ALL
                .into_iter()
                .filter(|p| by.holds(*p))
                .map(|p| p.key().to_string())
                .collect(),
            agent: agent.map(str::to_string),
        }
    }

    fn holds(&self, p: Permission) -> bool {
        self.permissions.iter().any(|k| k == p.key())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefMove {
    Create,
    FastForward,
    Rewrite,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) path: String,
    pub(crate) new_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefUpdate {
    pub(crate) name: String,
    pub(crate) moved: RefMove,
    pub(crate) changes: Vec<Changed>,
}

pub(crate) fn decide(by: &StoreWriter, updates: &[RefUpdate]) -> Result<(), Refusal> {
    for update in updates {
        match by.agent.as_deref() {
            Some(agent) => proposal_allowed(agent, update)?,
            None => main_allowed(update)?,
        }
        for changed in &update.changes {
            path_allowed(by, changed)?;
        }
    }
    Ok(())
}

fn proposal_allowed(agent: &str, update: &RefUpdate) -> Result<(), Refusal> {
    let own = format!("{PROPOSALS}{agent}/");
    let named = update
        .name
        .strip_prefix(own.as_str())
        .is_some_and(|name| !name.is_empty() && !name.contains('/'));
    if !named {
        return Err(Refusal::Denied(format!(
            "an Agent writes only its own proposal branches `proposals/{agent}/<name>`, not `{}`",
            update.name
        )));
    }
    if update.moved != RefMove::Create {
        return Err(Refusal::Denied(
            "a proposal branch is written once: save the change again as a new proposal".into(),
        ));
    }
    Ok(())
}

fn main_allowed(update: &RefUpdate) -> Result<(), Refusal> {
    if update.name != MAIN {
        return Err(Refusal::Denied(format!(
            "`{}` is not a branch of the Hub Store: push to `main`",
            update.name
        )));
    }
    match update.moved {
        RefMove::Create | RefMove::FastForward => Ok(()),
        RefMove::Rewrite => Err(Refusal::Denied(
            "the push does not fast-forward `main`: fetch, rebase onto it and push again".into(),
        )),
        RefMove::Delete => Err(Refusal::Denied(
            "`main` of the Hub Store cannot be deleted".into(),
        )),
    }
}

fn path_allowed(by: &StoreWriter, changed: &Changed) -> Result<(), Refusal> {
    let path = changed.path.as_str();
    let area = area(path)?;
    if in_rules_folder(path) {
        return Err(Refusal::Denied(format!(
            "`{path}`: rules are changed with `berth rules apply` or on the canvas, and the hub writes them to the Hub Store itself"
        )));
    }
    match changed.new_mode.as_deref() {
        Some(SYMLINK_MODE) => {
            return Err(Refusal::Invalid(format!(
                "`{path}` is a symlink, which the Hub Store does not take"
            )))
        }
        Some(GITLINK_MODE) => {
            return Err(Refusal::Invalid(format!(
                "`{path}` is a submodule, which the Hub Store does not take"
            )))
        }
        _ => {}
    }
    let permission = match area {
        PermissionArea::Member(id) if id == by.id.as_str() => Permission::StoreWrite,
        PermissionArea::Member(_) => {
            return Err(Refusal::Denied(format!(
                "`{path}` is in another member's folder: you write only `members/{}/`",
                by.id
            )))
        }
        PermissionArea::Org | PermissionArea::Workspace(_) => Permission::StoreTeam,
    };
    if by.holds(permission) {
        return Ok(());
    }
    let (_, sentence): (StatusCode, String) = Refusal::Missing {
        role: Some(by.role.clone()),
        permission,
    }
    .into();
    Err(Refusal::Denied(format!("{sentence}: {path}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(role: &str, permissions: &[Permission]) -> StoreWriter {
        StoreWriter {
            id: "m-1".into(),
            name: "mia".into(),
            role: role.into(),
            permissions: permissions.iter().map(|p| p.key().to_string()).collect(),
            agent: None,
        }
    }

    fn member() -> StoreWriter {
        writer("Member", &[Permission::StoreRead, Permission::StoreWrite])
    }

    fn admin() -> StoreWriter {
        writer(
            "Admin",
            &[
                Permission::StoreRead,
                Permission::StoreWrite,
                Permission::StoreTeam,
            ],
        )
    }

    fn update(moved: RefMove, changes: &[(&str, Option<&str>)]) -> Vec<RefUpdate> {
        vec![RefUpdate {
            name: MAIN.into(),
            moved,
            changes: changes
                .iter()
                .map(|(path, mode)| Changed {
                    path: (*path).into(),
                    new_mode: mode.map(str::to_string),
                })
                .collect(),
        }]
    }

    fn refused(by: &StoreWriter, updates: &[RefUpdate]) -> String {
        let (_, text): (StatusCode, String) = decide(by, updates).unwrap_err().into();
        text
    }

    #[test]
    fn a_member_fast_forwards_main_in_their_own_folder() {
        let own = update(
            RefMove::FastForward,
            &[
                ("members/m-1/definitions/fixer.yaml", Some(FILE_MODE)),
                ("members/m-1/setup/tools/run.sh", Some("100755")),
                ("members/m-1/definitions/old.yaml", None),
            ],
        );
        assert!(decide(&member(), &own).is_ok());
        let first = update(
            RefMove::Create,
            &[("members/m-1/definitions/a.yaml", Some(FILE_MODE))],
        );
        assert!(decide(&member(), &first).is_ok());
    }

    #[test]
    fn a_team_folder_names_the_missing_permission_and_the_path() {
        let team = update(
            RefMove::FastForward,
            &[("workspaces/w-1/definitions/x.yaml", Some(FILE_MODE))],
        );
        assert_eq!(
            refused(&member(), &team),
            "your role `Member` does not grant `store.team`: workspaces/w-1/definitions/x.yaml"
        );
        assert!(decide(&admin(), &team).is_ok());
        let other = update(
            RefMove::FastForward,
            &[("members/m-2/definitions/x.yaml", None)],
        );
        assert!(refused(&admin(), &other).contains("another member's folder"));
    }

    #[test]
    fn symlinks_submodules_rules_and_apps_are_refused_to_everyone() {
        for (path, mode, says) in [
            ("org/setup/x/link", SYMLINK_MODE, "symlink"),
            ("org/setup/x/sub", GITLINK_MODE, "submodule"),
            (
                "workspaces/w-1/rules/r.yaml",
                FILE_MODE,
                "berth rules apply",
            ),
            ("org/apps/a.yaml", FILE_MODE, "org/apps/"),
        ] {
            let text = refused(
                &admin(),
                &update(RefMove::FastForward, &[(path, Some(mode))]),
            );
            assert!(text.contains(says), "{path}: {text}");
        }
    }

    #[test]
    fn a_rules_folder_is_refused_to_everyone_for_a_write_and_a_delete() {
        for (path, mode) in [
            ("workspaces/w-1/rules/rule-1.yaml", Some(FILE_MODE)),
            ("workspaces/w-1/rules/rule-1.yaml", None),
            ("org/rules/r.yaml", Some(FILE_MODE)),
            ("members/m-1/rules/r.yaml", Some(FILE_MODE)),
        ] {
            let text = refused(&admin(), &update(RefMove::FastForward, &[(path, mode)]));
            assert_eq!(
                text,
                format!("`{path}`: rules are changed with `berth rules apply` or on the canvas, and the hub writes them to the Hub Store itself")
            );
        }
        let beside = update(
            RefMove::FastForward,
            &[("workspaces/w-1/definitions/rules.yaml", Some(FILE_MODE))],
        );
        assert!(decide(&admin(), &beside).is_ok());
    }

    #[test]
    fn only_a_fast_forward_or_the_first_commit_of_main_moves_a_ref() {
        let own = [("members/m-1/definitions/a.yaml", Some(FILE_MODE))];
        assert!(refused(&admin(), &update(RefMove::Rewrite, &own)).contains("fast-forward"));
        assert!(refused(&admin(), &update(RefMove::Delete, &[])).contains("deleted"));
        let mut branch = update(RefMove::Create, &own);
        branch[0].name = "refs/heads/feature".into();
        assert!(refused(&admin(), &branch).contains("`refs/heads/feature`"));
    }

    #[test]
    fn an_acting_agent_creates_only_its_own_proposal_branch_within_its_owners_rights() {
        let mut agent = member();
        agent.agent = Some("a-1".into());
        let own = [("members/m-1/definitions/a.yaml", Some(FILE_MODE))];
        let mut proposal = update(RefMove::Create, &own);
        proposal[0].name = format!("{PROPOSALS}a-1/a-3f9a1c");
        assert!(decide(&agent, &proposal).is_ok());

        let main = update(RefMove::FastForward, &own);
        assert!(refused(&agent, &main).contains("proposal branches"));
        let mut other = proposal.clone();
        other[0].name = format!("{PROPOSALS}a-2/a-3f9a1c");
        assert!(refused(&agent, &other).contains("`proposals/a-1/<name>`"));
        let mut moved = proposal.clone();
        moved[0].moved = RefMove::FastForward;
        assert!(refused(&agent, &moved).contains("written once"));

        let mut team = update(
            RefMove::Create,
            &[("workspaces/w-1/definitions/x.yaml", Some(FILE_MODE))],
        );
        team[0].name = proposal[0].name.clone();
        assert_eq!(
            refused(&agent, &team),
            "your role `Member` does not grant `store.team`: workspaces/w-1/definitions/x.yaml"
        );
    }
}
