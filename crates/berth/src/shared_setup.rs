use anyhow::{bail, Result};
use berth_daemon::shared_setup::SharedSetup;

use crate::client::{connect_or_spawn, runtime};
use crate::sessions::snapshot;

pub fn run_sync(json: bool) -> Result<()> {
    runtime()?.block_on(async {
        let setup = match SharedSetup::fetch().await? {
            Some(setup) => setup,
            None => {
                if !json {
                    println!(
                        "no shared_setup in the config: only the Hub Store's Setup Bundles stay"
                    );
                }
                SharedSetup::default()
            }
        };
        let mut conn = connect_or_spawn().await?;
        let tree = snapshot(&mut conn).await?;
        let mut failed = 0;
        let mut checkouts = Vec::new();
        for worktree in &tree.worktrees {
            let Some(project) = tree.projects.iter().find(|p| p.id == worktree.project_id) else {
                continue;
            };
            if !worktree.path.is_dir() {
                continue;
            }
            let at = format!("{} {}", project.name, worktree.path.display());
            match setup.sync(project, &worktree.path) {
                Ok(report) => {
                    if json {
                        checkouts.push(serde_json::json!({
                            "project": project.name,
                            "path": worktree.path.display().to_string(),
                            "written": report.written,
                            "removed": report.removed,
                            "kept_as_found": report.kept_as_found,
                            "skipped": report.skipped,
                            "overridden": report.overridden,
                        }));
                    } else {
                        println!(
                            "{at}: {} written, {} removed",
                            report.written.len(),
                            report.removed.len()
                        );
                        for path in report.kept_as_found {
                            println!("  kept {path}: not written by berth, or changed since");
                        }
                        for line in report.skipped {
                            println!("  skipped {line}");
                        }
                        for line in report.overridden {
                            println!("  {line}");
                        }
                    }
                }
                Err(e) => {
                    failed += 1;
                    if json {
                        checkouts.push(serde_json::json!({
                            "project": project.name,
                            "path": worktree.path.display().to_string(),
                            "error": format!("{e:#}"),
                        }));
                    } else {
                        eprintln!("{at}: {e:#}");
                    }
                }
            }
        }
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": failed == 0,
                    "checkouts": checkouts,
                }))?
            );
            if failed > 0 {
                std::process::exit(1);
            }
            return Ok(());
        }
        if failed > 0 {
            bail!("the shared setup failed in {failed} checkout(s)");
        }
        Ok(())
    })
}
