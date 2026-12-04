use anyhow::Result;
use berth_core::rules::Scope;
use rusqlite::{Connection, OptionalExtension};

use crate::org::reach;

pub(super) fn prepare(db: &Connection) -> Result<()> {
    let has_workspace: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('rule_runs') WHERE name = 'workspace')",
        [],
        |r| r.get(0),
    )?;
    if !has_workspace {
        db.execute_batch("ALTER TABLE rule_runs ADD COLUMN workspace TEXT;")?;
    }
    Ok(())
}

pub(super) fn workspace_of(db: &Connection, project: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT workspace FROM projects WHERE id = ?1",
            [project],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

pub(super) fn scopes_seeing(db: &Connection, workspace: &str) -> Result<Vec<String>> {
    let mut scopes = vec![Scope::Workspace(workspace.to_owned()).to_string()];
    scopes.extend(
        reach(db, workspace)?
            .into_iter()
            .map(|consumer| Scope::Workspace(consumer).to_string()),
    );
    Ok(scopes)
}

pub(super) fn work_refused(
    db: &Connection,
    scope: &Scope,
    event_workspace: Option<&str>,
) -> Result<Option<String>> {
    let (Scope::Workspace(own), Some(other)) = (scope, event_workspace) else {
        return Ok(None);
    };
    if own == other {
        return Ok(None);
    }
    let work: Option<bool> = db
        .query_row(
            "SELECT work FROM workspace_links WHERE provider = ?1 AND consumer = ?2",
            [other, own.as_str()],
            |r| r.get(0),
        )
        .optional()?;
    Ok((work != Some(true)).then(|| {
        format!("the rule's Workspace `{own}` may not work in `{other}`: the link {other}->{own} has work off")
    }))
}
