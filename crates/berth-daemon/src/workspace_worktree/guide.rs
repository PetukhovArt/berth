use std::path::PathBuf;

use anyhow::Result;

use super::{entries, read, Mode, Row};
use crate::hooks::installer;
use crate::store::Store;

pub(super) const FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

pub(super) fn write(store: &Store, row: &Row) {
    if let Err(e) = try_write(store, row) {
        tracing::warn!(
            dir = %row.dir.display(),
            error = %format!("{e:#}"),
            "writing the Workspace Worktree guide failed"
        );
    }
}

fn try_write(store: &Store, row: &Row) -> Result<()> {
    let mut listed = Vec::new();
    let mut read_checkouts: Vec<PathBuf> = Vec::new();
    let mut a_read_entry = None;
    for entry in entries(store, &row.id)? {
        let Some(project) = store.get_project(&entry.project)? else {
            continue;
        };
        match entry.mode {
            Mode::Write => listed.push(format!(
                "- `{}/`: {}, write: a git worktree on branch `{}`",
                entry.name, project.name, row.branch
            )),
            Mode::Read => {
                let checkout = read::path_of(&project.repo_path);
                listed.push(format!(
                    "- `{}/`: {}, read: a link to the checkout of its base branch at {}, shared with other sessions",
                    entry.name,
                    project.name,
                    checkout.display()
                ));
                a_read_entry.get_or_insert_with(|| entry.name.clone());
                read_checkouts.push(checkout);
            }
        }
    }
    let text = text(&row.branch, &listed, a_read_entry.as_deref());
    for name in FILES {
        std::fs::write(row.dir.join(name), &text)?;
    }
    installer::add_claude_directories(&row.dir, &read_checkouts)?;
    Ok(())
}

fn text(branch: &str, listed: &[String], a_read_entry: Option<&str>) -> String {
    let search = match a_read_entry {
        Some(name) => format!(
            "- A search from this folder does not enter a read folder, because it is a link. Name the folder to search it, for example `{name}/`.\n"
        ),
        None => String::new(),
    };
    format!(
        "# Workspace Worktree `{branch}`\n\
         \n\
         This folder is one session across several Projects. It is not a git repository; each folder in it is one Project:\n\
         \n\
         {entries}\n\
         \n\
         - Commit, push and open a merge request in each write folder.\n\
         - Do not change files in a read folder. To change a Project you read, run `berth workspace-worktree write <project>`: it puts a worktree on `{branch}` in place of the link and carries over uncommitted changes.\n\
         - `berth workspace-worktree read <project>` adds another Project of the Workspace to read.\n\
         - `berth workspace-worktree refresh` moves the read folders to the latest commit of their base branch.\n\
         {search}",
        entries = listed.join("\n"),
    )
}
