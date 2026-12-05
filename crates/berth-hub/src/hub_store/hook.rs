use super::app::{self, AppPath};
use super::definition::{self, is_definition};
use super::path::{area, case_clash};
use super::policy::{decide, Changed, RefMove, RefUpdate, StoreWriter, AGENT_REFUSED};
use super::repo::MAIN;
use crate::rights::Refusal;
use axum::http::StatusCode;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use berth_core::platform::NoWindow;
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};

pub(crate) const PROGRAM_VAR: &str = "BERTH_STORE_HOOK";
pub(crate) const PUSHER_VAR: &str = "BERTH_STORE_PUSHER";
macro_rules! no_pusher {
    () => {
        "the Hub Store takes a push only through the hub: push to `<hub url>/store/org.git`"
    };
}
pub(crate) const SCRIPT: &str = concat!(
    "#!/bin/sh\n",
    "if [ -z \"$BERTH_STORE_HOOK\" ]; then\n",
    "  echo '",
    no_pusher!(),
    "' >&2\n",
    "  exit 1\n",
    "fi\n",
    "exec \"$BERTH_STORE_HOOK\" hub _store-hook\n",
);
const NO_PUSHER: &str = no_pusher!();

pub fn pre_receive() -> i32 {
    match checked_push() {
        Ok(()) => 0,
        Err(text) => {
            eprintln!("{text}");
            1
        }
    }
}

fn checked_push() -> Result<(), String> {
    let by = pusher_from_env(std::env::var(PUSHER_VAR).ok().as_deref())?;
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| format!("the hook could not read the pushed refs: {e}"))?;
    if by.agent.is_some() {
        return Err(AGENT_REFUSED.into());
    }
    let mut updates = Vec::new();
    let mut tips = Vec::new();
    for line in input.lines().filter(|l| !l.trim().is_empty()) {
        let (old, new, name) = parse_update(line)?;
        updates.push(ref_update(old, new, name)?);
        tips.push(new.to_string());
    }
    decide(&by, &updates).map_err(sentence)?;
    for (update, tip) in updates.iter().zip(&tips) {
        let definitions = update
            .changes
            .iter()
            .filter(|c| c.new_mode.is_some() && is_definition(&c.path));
        for changed in definitions {
            let spec = format!("{tip}:{}", changed.path);
            let blob = git_ok(&["cat-file", "blob", spec.as_str()])?;
            checked_definition(&changed.path, &blob)?;
        }
        let apps = app::written(
            update
                .changes
                .iter()
                .map(|c| (c.path.as_str(), c.new_mode.is_some())),
        )
        .map_err(sentence)?;
        for found in apps {
            let spec = format!("{tip}:{}", found.manifest_path());
            let out = git(&["cat-file", "blob", spec.as_str()])?;
            let blob = out.status.success().then_some(out.stdout);
            checked_app(&found, blob.as_deref(), &by)?;
        }
    }
    Ok(())
}

fn checked_app(found: &AppPath, blob: Option<&[u8]>, by: &StoreWriter) -> Result<(), String> {
    let Some(blob) = blob else {
        return Err(sentence(app::missing(found)));
    };
    let text = std::str::from_utf8(blob).map_err(|_| {
        format!(
            "`{}` is not UTF-8 text, which an App manifest must be",
            found.manifest_path()
        )
    })?;
    app::checked(found, text, by).map_err(sentence)
}

fn checked_definition(path: &str, blob: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(blob)
        .map_err(|_| format!("`{path}` is not UTF-8 text, which a Definition must be"))?;
    let area = area(path).map_err(sentence)?;
    definition::checked(path, &area, text).map_err(sentence)
}

pub(crate) fn hook_program() -> Option<String> {
    let exe = berth_core::platform::strip_verbatim_prefix(std::env::current_exe().ok()?);
    if exe.file_stem()? != "berth" {
        return None;
    }
    let exe = exe.to_string_lossy().into_owned();
    Some(if std::path::MAIN_SEPARATOR == '\\' {
        exe.replace('\\', "/")
    } else {
        exe
    })
}

pub(crate) fn pusher_env(by: &StoreWriter) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(by).unwrap_or_default())
}

fn pusher_from_env(value: Option<&str>) -> Result<StoreWriter, String> {
    let value = value.map(str::trim).filter(|v| !v.is_empty());
    let raw = value
        .and_then(|v| URL_SAFE_NO_PAD.decode(v).ok())
        .ok_or_else(|| NO_PUSHER.to_string())?;
    serde_json::from_slice(&raw).map_err(|_| NO_PUSHER.to_string())
}

fn parse_update(line: &str) -> Result<(&str, &str, &str), String> {
    let mut parts = line.trim_end_matches('\r').splitn(3, ' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(old), Some(new), Some(name)) if is_oid(old) && is_oid(new) && !name.is_empty() => {
            Ok((old, new, name))
        }
        _ => Err(format!(
            "the hook read `{line}` where git gives `<old> <new> <ref>`"
        )),
    }
}

fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_zero(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

fn ref_update(old: &str, new: &str, name: &str) -> Result<RefUpdate, String> {
    let moved = if is_zero(new) {
        RefMove::Delete
    } else if is_zero(old) || name != MAIN {
        RefMove::Create
    } else if is_ancestor(old, new)? {
        RefMove::FastForward
    } else {
        RefMove::Rewrite
    };
    let mut update = RefUpdate {
        name: name.to_string(),
        moved,
        changes: Vec::new(),
    };
    if name != MAIN || !matches!(moved, RefMove::Create | RefMove::FastForward) {
        return Ok(update);
    }
    let modes = tree_modes(new)?;
    if let Some((one, other)) = case_clash(modes.keys().map(String::as_str)) {
        return Err(format!(
            "`{one}` and `{other}` differ only by letter case, and a checkout on Windows or macOS keeps one of them"
        ));
    }
    let paths = match moved {
        RefMove::Create => modes.keys().cloned().collect(),
        _ => changed_paths(old, new)?,
    };
    update.changes = paths
        .into_iter()
        .map(|path| Changed {
            new_mode: modes.get(&path).cloned(),
            path,
        })
        .collect();
    Ok(update)
}

fn git(args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.no_window();
    cmd.output()
        .map_err(|e| format!("the hook could not run git: {e}"))
}

fn git_ok(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = git(args)?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed in the hook: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

fn is_ancestor(old: &str, new: &str) -> Result<bool, String> {
    let out = git(&["merge-base", "--is-ancestor", old, new])?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "git merge-base failed in the hook: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

fn tree_modes(commit: &str) -> Result<BTreeMap<String, String>, String> {
    let out = git_ok(&["ls-tree", "-r", "-z", "--full-tree", commit])?;
    parse_ls_tree(&out)
}

fn parse_ls_tree(out: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let mut modes = BTreeMap::new();
    for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let record = String::from_utf8_lossy(record);
        let Some((meta, path)) = record.split_once('\t') else {
            return Err(format!("git ls-tree printed `{record}`"));
        };
        let Some(mode) = meta.split_whitespace().next() else {
            return Err(format!("git ls-tree printed `{record}`"));
        };
        modes.insert(path.to_string(), mode.to_string());
    }
    Ok(modes)
}

fn changed_paths(old: &str, new: &str) -> Result<Vec<String>, String> {
    let out = git_ok(&[
        "diff-tree",
        "-r",
        "-z",
        "--no-commit-id",
        "--no-renames",
        "--name-only",
        old,
        new,
    ])?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

fn sentence(refusal: Refusal) -> String {
    let (_, text): (StatusCode, String) = refusal.into();
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_with_no_pusher_is_refused() {
        assert_eq!(pusher_from_env(None).unwrap_err(), NO_PUSHER);
        assert_eq!(pusher_from_env(Some("not base64!")).unwrap_err(), NO_PUSHER);
        let by = StoreWriter {
            id: "m-1".into(),
            name: "mia".into(),
            role: "Member".into(),
            permissions: vec!["store.write".into()],
            agent: None,
        };
        let value = pusher_env(&by);
        assert!(!value.contains(['/', '+', '=', ':']), "{value}");
        assert_eq!(pusher_from_env(Some(&value)).unwrap(), by);
    }

    #[test]
    fn the_hook_script_refuses_a_push_that_did_not_come_through_the_hub() {
        let check = SCRIPT.find("-z \"$BERTH_STORE_HOOK\"").unwrap();
        let exec = SCRIPT.find("exec \"$BERTH_STORE_HOOK\"").unwrap();
        assert!(check < exec, "{SCRIPT}");
        assert!(SCRIPT.contains(&format!("echo '{NO_PUSHER}' >&2\n  exit 1\n")));
        assert!(!NO_PUSHER.contains('\''));
    }

    #[test]
    fn the_hook_reads_old_new_and_ref_from_each_line() {
        let zero = "0".repeat(40);
        let new = "a".repeat(40);
        let line = format!("{zero} {new} refs/heads/main");
        assert_eq!(
            parse_update(&line).unwrap(),
            (zero.as_str(), new.as_str(), "refs/heads/main")
        );
        assert!(is_zero(&zero) && !is_zero(&new));
        assert!(parse_update("refs/heads/main").is_err());
    }

    #[test]
    fn a_pushed_definition_is_checked_as_a_commit_checks_it() {
        let path = "members/m-1/definitions/fixer.yaml";
        let fixer = "v: 1\nname: fixer\nscope: personal\nharness: claude\n";
        assert!(checked_definition(path, fixer.as_bytes()).is_ok());
        let bad_harness = fixer.replace("harness: claude", "harness: clod");
        let refused = checked_definition(path, bad_harness.as_bytes()).unwrap_err();
        assert!(
            refused.contains("4:") && refused.contains("`clod`"),
            "{refused}"
        );
        let team_scope = fixer.replace("scope: personal", "scope: org");
        let refused = checked_definition(path, team_scope.as_bytes()).unwrap_err();
        assert!(refused.contains("scope `org`"), "{refused}");
        let refused = checked_definition(path, b"v: 1\n\xff\n").unwrap_err();
        assert!(refused.contains("UTF-8"), "{refused}");
    }

    #[test]
    fn ls_tree_gives_each_path_its_mode() {
        let out = b"100644 blob aaaa\tmembers/m-1/a.yaml\x00120000 blob bbbb\torg/setup/x/link\x00160000 commit cccc\torg/setup/x/sub\0";
        let modes = parse_ls_tree(out).unwrap();
        assert_eq!(modes["members/m-1/a.yaml"], "100644");
        assert_eq!(modes["org/setup/x/link"], "120000");
        assert_eq!(modes["org/setup/x/sub"], "160000");
    }
}
