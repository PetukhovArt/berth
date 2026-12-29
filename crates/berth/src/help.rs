use anyhow::{bail, Result};
use clap::{Arg, ArgAction, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    Session,
    Channels,
    Automation,
    Team,
    System,
}

impl Topic {
    pub const ALL: [Topic; 5] = [
        Topic::Session,
        Topic::Channels,
        Topic::Automation,
        Topic::Team,
        Topic::System,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Topic::Session => "session",
            Topic::Channels => "channels",
            Topic::Automation => "automation",
            Topic::Team => "team",
            Topic::System => "system",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Topic::Session => "Session",
            Topic::Channels => "Channels",
            Topic::Automation => "Automation",
            Topic::Team => "Team",
            Topic::System => "System",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Topic::Session => "own session, start, control, inspect, search",
            Topic::Channels => "post to channels, read, answer, grants",
            Topic::Automation => "schedules, webhooks, rules, blueprints, factory, tracker",
            Topic::Team => "hub, machines, store, org, definitions, apps, access",
            Topic::System => "projects, workspaces, daemon, setup, mcp, upgrade",
        }
    }

    pub fn commands(self) -> &'static [&'static str] {
        match self {
            Topic::Session => &[
                "rename",
                "worktree",
                "enter",
                "spawn",
                "end",
                "workspace-worktree",
                "start",
                "resume",
                "send",
                "sessions",
                "attention",
                "overlaps",
                "search",
                "transcript",
                "models",
                "limits",
                "inspect",
                "subagents",
                "queue",
                "stop",
                "restart",
                "archive",
                "unarchive",
                "model",
                "effort",
                "compact",
                "checkpoints",
                "diff",
                "wait",
                "watch",
                "switch-profile",
                "profiles",
            ],
            Topic::Channels => &["post", "channel"],
            Topic::Automation => &[
                "schedule",
                "webhook",
                "triggers",
                "rules",
                "blueprint",
                "factory",
                "tracker",
            ],
            Topic::Team => &[
                "hub",
                "machines",
                "store",
                "org",
                "definitions",
                "apps",
                "usage",
                "access",
            ],
            Topic::System => &[
                "projects",
                "worktrees",
                "status",
                "doctor",
                "version",
                "config",
                "logs",
                "completions",
                "add",
                "workspace",
                "daemon",
                "socket",
                "shared-setup",
                "mcp",
                "upgrade",
            ],
        }
    }

    pub fn parse(value: &str) -> Option<Topic> {
        Topic::ALL
            .into_iter()
            .find(|topic| topic.slug().eq_ignore_ascii_case(value))
    }
}

const COMMON_COMMANDS: &[&str] = &["add", "daemon", "end", "sessions", "start"];

fn is_bare_hybrid(path: &[&str]) -> bool {
    matches!(path, ["queue"] | ["daemon"] | ["webhook"] | ["access"])
}

fn about_of(cmd: &Command) -> String {
    cmd.get_about()
        .map(|s| s.to_string())
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn arg_placeholder(arg: &Arg) -> String {
    let raw = arg
        .get_value_names()
        .and_then(|names| names.first())
        .map(|name| name.as_str().to_lowercase())
        .unwrap_or_else(|| arg.get_id().as_str().to_string());
    let variadic = matches!(arg.get_action(), ArgAction::Append)
        || arg
            .get_num_args()
            .is_some_and(|range| range.max_values() > 1);
    if variadic && !raw.ends_with("...") {
        format!("{raw}...")
    } else {
        raw
    }
}

fn usage_for(cmd: &Command, path: &[&str]) -> String {
    let mut parts = Vec::with_capacity(path.len() + 4);
    parts.push("berth".to_string());
    for segment in path {
        parts.push((*segment).to_string());
        if *segment == "queue" && path.len() > 1 {
            parts.push("<session>".to_string());
        }
    }
    for arg in cmd.get_positionals().filter(|a| !a.is_hide_set()) {
        let placeholder = arg_placeholder(arg);
        if arg.is_required_set() {
            parts.push(format!("<{placeholder}>"));
        } else {
            parts.push(format!("[{placeholder}]"));
        }
    }
    let mut required_opts = Vec::new();
    let mut optional_opts = Vec::new();
    for arg in cmd.get_opts().filter(|a| {
        !a.is_hide_set()
            && a.get_id().as_str() != "help"
            && a.get_id().as_str() != "version"
            && !a.is_global_set()
    }) {
        let long = arg
            .get_long()
            .map(|l| format!("--{l}"))
            .unwrap_or_else(|| format!("--{}", arg.get_id().as_str()));
        let token = match arg.get_action() {
            ArgAction::SetTrue | ArgAction::SetFalse | ArgAction::Count => long,
            _ => format!("{long} <{}>", arg_placeholder(arg)),
        };
        if arg.is_required_set() {
            required_opts.push(token);
        } else {
            optional_opts.push(format!("[{token}]"));
        }
    }
    parts.extend(required_opts);
    if !optional_opts.is_empty() {
        let base_len = parts.join(" ").len();
        let inline = optional_opts.join(" ");
        if optional_opts.len() <= 2 && inline.len() <= 28 && base_len + 1 + inline.len() <= 46 {
            parts.push(inline);
        } else {
            parts.push("[options]".to_string());
        }
    }
    parts.join(" ")
}

fn visible_subcommands(cmd: &Command) -> Vec<&Command> {
    cmd.get_subcommands()
        .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
        .collect()
}

fn collect_from_command(cmd: &Command, path: &mut Vec<String>, out: &mut Vec<(String, String)>) {
    let subs = visible_subcommands(cmd);
    let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
    if subs.is_empty() {
        out.push((usage_for(cmd, &path_refs), about_of(cmd)));
        return;
    }
    if is_bare_hybrid(&path_refs) {
        out.push((usage_for(cmd, &path_refs), about_of(cmd)));
    }
    for sub in subs {
        path.push(sub.get_name().to_string());
        collect_from_command(sub, path, out);
        path.pop();
    }
}

fn entries_for_names(root: &Command, names: &[&str]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for name in names {
        if let Some(sub) = root.find_subcommand(name) {
            if sub.is_hide_set() {
                continue;
            }
            let mut path = vec![(*name).to_string()];
            collect_from_command(sub, &mut path, &mut out);
        }
    }
    out
}

fn format_rows(rows: &[(String, String)]) -> String {
    let col = rows
        .iter()
        .map(|(lhs, _)| lhs.len())
        .filter(|len| *len <= 44)
        .max()
        .unwrap_or(24)
        .max(24);
    let mut lines = Vec::with_capacity(rows.len());
    for (lhs, rhs) in rows {
        if rhs.is_empty() {
            lines.push(lhs.clone());
        } else if lhs.len() <= col {
            lines.push(format!("{lhs:<width$}  # {rhs}", width = col));
        } else {
            lines.push(format!("{lhs}  # {rhs}"));
        }
    }
    lines.join("\n")
}

pub fn render_root(root: &Command) -> String {
    let topic_rows: Vec<(String, String)> = Topic::ALL
        .into_iter()
        .map(|t| (t.slug().to_string(), t.summary().to_string()))
        .collect();
    let common_rows = entries_for_names(root, COMMON_COMMANDS);
    format!(
        "berth - {}\n\n\
         Usage:\n  \
         berth <dir>              # add a git repo as a project\n  \
         berth help <topic>       # list commands in a topic\n  \
         berth help --all         # list all commands\n  \
         berth <cmd> --help       # show flags for a command\n\n\
         Global:\n  \
         --json                   # output JSON\n\n\
         Topics:\n{}\n\n\
         Common:\n{}\n",
        about_of(root),
        indent(&format_rows(&topic_rows), "  "),
        indent(&format_rows(&common_rows), "  "),
    )
}

fn indent(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_topic(root: &Command, topic: Topic) -> String {
    let rows = entries_for_names(root, topic.commands());
    format!(
        "{} ({}):\n{}\n",
        topic.title(),
        topic.slug(),
        format_rows(&rows)
    )
}

pub fn render_all(root: &Command) -> String {
    let mut sections = Vec::with_capacity(Topic::ALL.len() + 1);
    sections.push(
        "berth - grouped commands. Flags: berth <cmd> --help. Global: --json ({\"ok\": true, ...} or {\"ok\": false, \"error\": \"...\"}, exit 1).".to_string(),
    );
    for topic in Topic::ALL {
        sections.push(render_topic(root, topic).trim_end().to_string());
    }
    format!("{}\n", sections.join("\n\n"))
}

#[cfg(test)]
fn render_cli_md(root: &Command) -> String {
    let mut out = String::from(
        "<!-- Generated from crates/berth. Run BERTH_DOCS_BLESS=1 cargo test -p berth cli_docs_match_code to update. -->\n\
         # Command reference\n\n\
         Grouped help: `berth help <topic>` or `berth help --all`. Flags: `berth <cmd> --help`.\n\
         Global `--json` requests JSON output; JSON commands print `{\"ok\": true, ...}` on stdout, or `{\"ok\": false, \"error\": \"...\"}` with exit 1.\n\
         `<session>` accepts an id, a unique id prefix, or an exact name.\n",
    );
    for topic in Topic::ALL {
        let rows = entries_for_names(root, topic.commands());
        out.push_str(&format!(
            "\n## {}\n\n```sh\n{}\n```\n",
            topic.title(),
            format_rows(&rows)
        ));
    }
    out.push_str(
        "\nSee also: [configuration](configuration.md), [team hub](team-hub.md), [apps](apps.md), [rules schema](rules.schema.json), [webhook schema](webhook.schema.json), [definition schema](definition.schema.json), [app schema](app.schema.json).\n",
    );
    out
}

pub fn print_help_for(root: &mut Command, all: bool, path: &[String]) -> Result<()> {
    if all {
        print!("{}", render_all(root));
        return Ok(());
    }
    if path.is_empty() {
        print!("{}", render_root(root));
        return Ok(());
    }
    if path.len() == 1 {
        if let Some(topic) = Topic::parse(&path[0]) {
            print!("{}", render_topic(root, topic));
            return Ok(());
        }
    }
    root.build();
    let mut current = root;
    for segment in path {
        let next = current
            .get_subcommands_mut()
            .find(|sub| sub.get_name() == segment && !sub.is_hide_set());
        match next {
            Some(sub) => current = sub,
            None => bail!(
                "unknown help topic or command `{}`; run `berth help` to list topics",
                path.join(" ")
            ),
        }
    }
    current.print_help()?;
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cli;
    use clap::{CommandFactory, Parser};
    use std::collections::{BTreeSet, HashMap};
    use std::path::Path;

    #[test]
    fn every_visible_command_is_in_exactly_one_topic() {
        let root = Cli::command();
        let top_level: BTreeSet<String> = visible_subcommands(&root)
            .into_iter()
            .map(|cmd| cmd.get_name().to_string())
            .collect();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for topic in Topic::ALL {
            assert!(
                !top_level.contains(topic.slug()),
                "topic `{}` collides with a command name",
                topic.slug()
            );
            for name in topic.commands() {
                assert!(
                    top_level.contains(*name),
                    "topic `{}` lists unknown command `{name}`",
                    topic.slug()
                );
                *counts.entry((*name).to_string()).or_insert(0) += 1;
            }
        }
        for name in &top_level {
            assert_eq!(
                counts.get(name).copied().unwrap_or(0),
                1,
                "command `{name}` must belong to exactly one help topic"
            );
        }
        let mut leaves = BTreeSet::new();
        for name in &top_level {
            let sub = root.find_subcommand(name).unwrap();
            let mut path = vec![name.clone()];
            let mut collected = Vec::new();
            collect_from_command(sub, &mut path, &mut collected);
            assert!(
                !collected.is_empty(),
                "command `{name}` produced no help row"
            );
            for (usage, about) in collected {
                assert!(
                    !about.is_empty(),
                    "command `{usage}` is missing a concise about string"
                );
                assert!(leaves.insert(usage.clone()), "duplicate help row `{usage}`");
            }
        }
    }

    #[test]
    fn cli_docs_match_code() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cli.md");
        let generated = render_cli_md(&Cli::command());
        if std::env::var_os("BERTH_DOCS_BLESS").is_some() {
            std::fs::write(&path, &generated).unwrap();
        }
        let on_disk = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(
            on_disk == generated,
            "docs/cli.md is stale: run BERTH_DOCS_BLESS=1 cargo test -p berth cli_docs_match_code"
        );
    }

    #[test]
    fn help_routing_and_subcommand_flags() {
        let mut root = Cli::command();
        let overview = render_root(&root);
        assert!(overview.contains("berth help <topic>"));
        for topic in Topic::ALL {
            assert!(overview.contains(topic.slug()));
        }
        let session = render_topic(&root, Topic::Session);
        assert!(session.contains("berth worktree"));
        assert!(session.contains("berth spawn"));
        let all = render_all(&root);
        assert!(all.contains("berth end"));
        assert!(all.contains("berth daemon stop"));
        assert!(all.contains("berth factory retry"));
        assert!(all.contains("berth factory review-route"));
        assert!(all.contains("berth hub serve"));
        assert!(all.contains("berth schedule <prompt...> --in <span> [options]"));
        assert!(all.contains("berth rules test <file> --event <json|file> [options]"));
        assert!(all.contains("berth tracker bind"));
        assert!(all.contains("berth webhook check"));
        assert!(all.contains("berth access account add"));
        root.build();
        let tracker_get = root
            .find_subcommand_mut("tracker")
            .unwrap()
            .find_subcommand_mut("get")
            .unwrap()
            .render_help()
            .to_string();
        assert!(tracker_get.contains("berth tracker get"));
        assert!(tracker_get.contains("--workspace"));
        assert!(tracker_get.contains("--json"));
        for hidden in [
            "berth kill",
            "berth end-session",
            "berth factory-review-route",
            "berth rules retry",
            "berth channel post",
        ] {
            assert!(!overview.contains(hidden), "root leaked {hidden}");
            assert!(!all.contains(hidden), "help --all leaked {hidden}");
        }
        print_help_for(&mut root, false, &["start".into()]).unwrap();
        print_help_for(&mut root, false, &["channel".into(), "read".into()]).unwrap();
        assert!(print_help_for(&mut root, false, &["nope".into()]).is_err());
        let parsed = Cli::try_parse_from(["berth", "."]).unwrap();
        assert_eq!(parsed.dir.as_deref(), Some("."));
        for compat in [
            vec!["berth", "kill"],
            vec!["berth", "end-session"],
            vec!["berth", "factory-review-route"],
            vec!["berth", "rules", "retry", "org/repo#1"],
            vec!["berth", "channel", "post", "ch", "msg"],
        ] {
            assert!(
                Cli::try_parse_from(compat.clone()).is_ok(),
                "compat alias failed to parse: {compat:?}"
            );
        }
        for json_args in [
            vec!["berth", "--json", "sessions"],
            vec!["berth", "sessions", "--json"],
            vec!["berth", "machines", "list", "--json"],
            vec!["berth", "end", "my-sess", "--json"],
            vec!["berth", "daemon", "stop", "--json"],
        ] {
            let parsed = Cli::try_parse_from(json_args.clone()).unwrap();
            assert!(parsed.json, "missing --json flag for {json_args:?}");
        }
        for args in [
            vec!["berth", "start", "--help"],
            vec!["berth", "spawn", "--help"],
            vec!["berth", "post", "-h"],
            vec!["berth", "channel", "read", "--help"],
            vec!["berth", "factory", "--help"],
            vec!["berth", "end", "--help"],
            vec!["berth", "daemon", "stop", "--help"],
        ] {
            let err = Cli::try_parse_from(args.clone()).err().unwrap();
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::DisplayHelp,
                "{args:?} did not display help"
            );
        }
    }
}
