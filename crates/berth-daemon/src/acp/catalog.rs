use berth_core::acp::{
    AcpCommand, AcpExtension, AcpExtensionKind, AcpExtensionScope, ChatCaps, ConfigOption,
    McpAccess, McpServer, OptionCategory,
};
use berth_core::AgentKind;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const DESCRIPTION_CHARS: usize = 200;
const COMMAND_DEPTH: usize = 4;

#[derive(Debug, Clone, Default)]
pub struct CatalogResult {
    pub commands: Vec<AcpCommand>,
    pub extensions: Vec<AcpExtension>,
    pub skill_paths: HashMap<String, PathBuf>,
}

pub fn build(
    kind: AgentKind,
    cwd: &Path,
    caps: &ChatCaps,
    options: &[ConfigOption],
    mcp: &[McpServer],
    runtime_commands: &[AcpCommand],
) -> CatalogResult {
    let profile = crate::agent::of(kind);
    let user_dir = (profile.catalog.user_dir)();
    build_with_user_dir(
        profile,
        cwd,
        user_dir.as_deref(),
        caps,
        options,
        mcp,
        runtime_commands,
    )
}

pub(crate) fn build_with_user_dir(
    profile: &'static crate::agent::Profile,
    cwd: &Path,
    user_dir: Option<&Path>,
    caps: &ChatCaps,
    options: &[ConfigOption],
    mcp: &[McpServer],
    runtime_commands: &[AcpCommand],
) -> CatalogResult {
    let mut commands = Vec::new();
    let mut command_names = HashSet::new();

    let mut push_command = |cmd: AcpCommand| {
        let key = cmd.name.trim_start_matches('/').to_ascii_lowercase();
        if key.is_empty() || !command_names.insert(key) {
            return;
        }
        commands.push(AcpCommand {
            name: cmd.name.trim_start_matches('/').to_string(),
            description: cmd.description,
            action: cmd.action,
            source: cmd.source,
        });
    };

    for cmd in shared_commands(profile, caps, options, mcp) {
        push_command(cmd);
    }

    for cmd in runtime_commands {
        push_command(AcpCommand {
            name: cmd.name.clone(),
            description: cmd.description.clone(),
            action: cmd.action.clone(),
            source: cmd.source.clone().or_else(|| Some("runtime".into())),
        });
    }

    if let Some(rel) = profile.catalog.project_commands_dir {
        for cmd in scan_commands(&cwd.join(rel), None, "project") {
            push_command(cmd);
        }
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_commands_subpath) {
        for cmd in scan_commands(&user.join(sub), None, "user") {
            push_command(cmd);
        }
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_prompts_subpath) {
        for cmd in scan_prompts(&user.join(sub)) {
            push_command(cmd);
        }
    }

    let plugins = if profile.setup.plugins {
        user_dir
            .map(|u| discover_plugins(u, cwd))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    for plugin in &plugins {
        if plugin.enabled {
            for cmd in scan_commands(
                &plugin.install_path.join("commands"),
                Some(&plugin.short_name),
                "plugin",
            ) {
                push_command(cmd);
            }
        }
    }
    drop(push_command);

    let mut extensions = Vec::new();
    let mut skill_paths = HashMap::new();
    let mut seen_skills = HashSet::new();

    let mut add_skill = |skill: DiscoveredSkill, writable: bool| {
        let key = skill.name.to_ascii_lowercase();
        if !seen_skills.insert(key.clone()) {
            return;
        }
        let conflict = command_names.contains(&key);
        let (unavailable_reason, conflict_command) = if conflict {
            (
                Some(format!(
                    "Conflicts with command /{}. Rename the skill and run /reload.",
                    skill.name
                )),
                Some(format!("/{}", skill.name)),
            )
        } else {
            (None, None)
        };
        if !conflict && skill.enabled {
            let source = match skill.scope {
                AcpExtensionScope::Project => "project",
                AcpExtensionScope::User => "user",
                AcpExtensionScope::SharedSetup => "shared_setup",
                AcpExtensionScope::Plugin => "plugin",
            };
            commands.push(AcpCommand {
                name: skill.name.clone(),
                description: skill.description.clone(),
                action: None,
                source: Some(source.into()),
            });
            skill_paths.insert(key, skill.path.clone());
        }
        extensions.push(AcpExtension {
            id: skill.id,
            name: skill.name,
            description: skill.description,
            kind: AcpExtensionKind::Skill,
            scope: skill.scope,
            enabled: skill.enabled && !conflict,
            writable: writable && !conflict,
            path: Some(skill.path.display().to_string()),
            unavailable_reason,
            conflict_command,
        });
    };

    let shared_manifest_skills = shared_setup_skills(cwd);
    let project_skills_dir = cwd.join(profile.setup.skills);
    for mut skill in scan_skills(&project_skills_dir, None, AcpExtensionScope::Project) {
        if shared_manifest_skills.contains(&skill.name.to_ascii_lowercase()) {
            skill.scope = AcpExtensionScope::SharedSetup;
        }
        add_skill(skill, profile.catalog.writable_skills_rpc);
    }
    if profile.setup.skills != crate::agent::setup::AGENTS_SKILLS {
        for mut skill in scan_skills(
            &cwd.join(crate::agent::setup::AGENTS_SKILLS),
            None,
            AcpExtensionScope::Project,
        ) {
            if shared_manifest_skills.contains(&skill.name.to_ascii_lowercase()) {
                skill.scope = AcpExtensionScope::SharedSetup;
            }
            add_skill(skill, profile.catalog.writable_skills_rpc);
        }
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_skills_subpath) {
        for skill in scan_skills(&user.join(sub), None, AcpExtensionScope::User) {
            add_skill(skill, profile.catalog.writable_skills_rpc);
        }
    }
    for plugin in &plugins {
        if plugin.enabled {
            for skill in scan_skills(
                &plugin.install_path.join("skills"),
                Some(&plugin.short_name),
                AcpExtensionScope::Plugin,
            ) {
                add_skill(skill, false);
            }
        }
    }

    for plugin in plugins {
        extensions.push(AcpExtension {
            id: plugin.key,
            name: plugin.short_name,
            description: plugin.description,
            kind: AcpExtensionKind::Plugin,
            scope: AcpExtensionScope::Plugin,
            enabled: plugin.enabled,
            writable: profile.catalog.writable_plugins_settings,
            path: Some(plugin.install_path.display().to_string()),
            unavailable_reason: None,
            conflict_command: None,
        });
    }

    CatalogResult {
        commands,
        extensions,
        skill_paths,
    }
}

fn shared_commands(
    profile: &'static crate::agent::Profile,
    caps: &ChatCaps,
    options: &[ConfigOption],
    mcp: &[McpServer],
) -> Vec<AcpCommand> {
    let mut list = vec![
        shared("reload", "Reload plugins, skills and commands", Some("reload")),
        shared("rename", "Rename this session", None),
        shared("clear", "Start a fresh conversation", None),
        shared("new", "Start a new conversation", None),
        shared("diff", "Show worktree changes", Some("diff")),
        shared("resume", "Resume another conversation", Some("resume")),
        shared("config", "Open agent configuration", Some("config")),
        shared("settings", "Open Berth settings", Some("settings")),
        shared("skills", "Inspect and manage skills", Some("skills")),
    ];
    if profile.setup.plugins {
        list.push(shared("plugins", "Inspect and manage plugins", Some("plugins")));
    }
    if !mcp.is_empty() || caps.mcp != McpAccess::None {
        list.push(shared("mcp", "Manage MCP servers", Some("mcp")));
    }
    if caps.compact {
        list.push(shared("compact", "Compact conversation context", None));
    }
    if options.iter().any(|o| o.category == OptionCategory::Model) {
        list.push(shared("model", "Switch the model", None));
    }
    if options.iter().any(|o| o.category == OptionCategory::Mode) {
        list.push(shared("mode", "Switch the permissions mode", None));
        list.push(shared("permissions", "Switch the permissions mode", None));
    }
    if options
        .iter()
        .any(|o| o.category == OptionCategory::ThoughtLevel)
    {
        list.push(shared("effort", "Switch the reasoning effort", None));
    }
    list.push(shared("context", "Show context window usage", None));
    list.push(shared("status", "Show session status", None));
    list.push(shared("stop", "Stop the running turn", None));
    list
}

fn shared(name: &str, description: &str, action: Option<&str>) -> AcpCommand {
    AcpCommand {
        name: name.into(),
        description: description.into(),
        action: action.map(str::to_string),
        source: Some("shared".into()),
    }
}

struct DiscoveredSkill {
    id: String,
    name: String,
    description: String,
    scope: AcpExtensionScope,
    enabled: bool,
    path: PathBuf,
}

struct DiscoveredPlugin {
    key: String,
    short_name: String,
    description: String,
    enabled: bool,
    install_path: PathBuf,
}

fn qualified(plugin: Option<&str>, name: &str) -> String {
    match plugin {
        Some(plugin) => format!("{plugin}:{name}"),
        None => name.to_string(),
    }
}

fn scan_skills(dir: &Path, plugin: Option<&str>, scope: AcpExtensionScope) -> Vec<DiscoveredSkill> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<DiscoveredSkill> = entries
        .flatten()
        .filter_map(|entry| {
            let skill_file = entry.path().join("SKILL.md");
            let text = fs::read_to_string(&skill_file).ok()?;
            let meta = frontmatter(&text);
            if meta.get("user-invocable").is_some_and(|v| v == "false") {
                return None;
            }
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            let raw_name = meta.get("name").cloned().unwrap_or(dir_name);
            let name = qualified(plugin, &raw_name);
            Some(DiscoveredSkill {
                id: name.clone(),
                name,
                description: describe(&meta, &text),
                scope,
                enabled: true,
                path: skill_file,
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn scan_commands(dir: &Path, plugin: Option<&str>, source: &str) -> Vec<AcpCommand> {
    let mut found: Vec<AcpCommand> = markdown_files(dir, COMMAND_DEPTH)
        .into_iter()
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_string();
            let text = fs::read_to_string(&path).ok()?;
            let meta = frontmatter(&text);
            Some(AcpCommand {
                name: qualified(plugin, &stem),
                description: describe(&meta, &text),
                action: None,
                source: Some(source.into()),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn scan_prompts(dir: &Path) -> Vec<AcpCommand> {
    let mut found: Vec<AcpCommand> = markdown_files(dir, 1)
        .into_iter()
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_string();
            let text = fs::read_to_string(&path).ok()?;
            let meta = frontmatter(&text);
            Some(AcpCommand {
                name: format!("prompts:{stem}"),
                description: describe(&meta, &text),
                action: None,
                source: Some("user".into()),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn discover_plugins(user_dir: &Path, cwd: &Path) -> Vec<DiscoveredPlugin> {
    let mut enabled: BTreeMap<String, bool> = BTreeMap::new();
    let project_claude = cwd.join(".claude");
    for settings in [
        user_dir.join("settings.json"),
        project_claude.join("settings.json"),
        project_claude.join("settings.local.json"),
    ] {
        let Some(value) = read_json(&settings) else {
            continue;
        };
        if let Some(map) = value.get("enabledPlugins").and_then(Value::as_object) {
            for (key, flag) in map {
                if let Some(on) = flag.as_bool() {
                    enabled.insert(key.clone(), on);
                }
            }
        }
    }
    let Some(installed) = read_json(&user_dir.join("plugins").join("installed_plugins.json"))
    else {
        return Vec::new();
    };
    let Some(plugins) = installed.get("plugins").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, installs) in plugins {
        let Some(path) = plugin_install_path(installs, cwd) else {
            continue;
        };
        let short_name = key.split('@').next().unwrap_or(key).to_string();
        let is_enabled = enabled.get(key).copied().unwrap_or(false);
        out.push(DiscoveredPlugin {
            key: key.clone(),
            short_name,
            description: String::new(),
            enabled: is_enabled,
            install_path: path,
        });
    }
    out.sort_by(|a, b| a.short_name.cmp(&b.short_name));
    out
}

fn plugin_install_path(installs: &Value, cwd: &Path) -> Option<PathBuf> {
    let list = installs.as_array()?;
    let pick = list
        .iter()
        .find(|entry| {
            entry
                .get("projectPath")
                .and_then(Value::as_str)
                .is_some_and(|p| Path::new(p) == cwd)
        })
        .or_else(|| {
            list.iter()
                .find(|entry| entry.get("scope").and_then(Value::as_str) == Some("user"))
        })
        .or_else(|| list.first())?;
    let path = PathBuf::from(pick.get("installPath").and_then(Value::as_str)?);
    path.is_dir().then_some(path)
}

fn shared_setup_skills(cwd: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let manifest_path = cwd.join(".git").join("berth-setup.json");
    let Some(value) = read_json(&manifest_path) else {
        return names;
    };
    if let Some(files) = value.get("files").and_then(Value::as_array) {
        for entry in files.iter().filter_map(Value::as_str) {
            let norm = entry.replace('\\', "/");
            if let Some(rest) = norm.split("/skills/").nth(1) {
                if let Some(skill) = rest.split('/').next() {
                    if !skill.is_empty() {
                        names.insert(skill.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    names
}

fn markdown_files(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_markdown(dir, depth, &mut out);
    out
}

fn collect_markdown(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown(&path, depth - 1, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            out.push(path);
        }
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return map;
    }
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let value = value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string();
            if !key.is_empty() && !value.is_empty() {
                map.insert(key, value);
            }
        }
    }
    map
}

fn describe(meta: &BTreeMap<String, String>, text: &str) -> String {
    if let Some(desc) = meta.get("description") {
        return truncate(desc);
    }
    let body = strip_frontmatter(text);
    for line in body.lines() {
        let trimmed = line.trim().trim_start_matches('#').trim();
        if !trimmed.is_empty() {
            return truncate(trimmed);
        }
    }
    String::new()
}

fn strip_frontmatter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    let Some(end) = rest.find("\n---") else {
        return text;
    };
    &rest[end + 4..]
}

fn truncate(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= DESCRIPTION_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(DESCRIPTION_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn compact_is_omitted_when_agent_lacks_compact_capability() {
        let dir = tempdir().unwrap();
        let no_compact = build_with_user_dir(
            crate::agent::of(AgentKind::Grok),
            dir.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        assert!(!no_compact.commands.iter().any(|c| c.name == "compact"));

        let with_compact = build_with_user_dir(
            crate::agent::of(AgentKind::Grok),
            dir.path(),
            None,
            &ChatCaps {
                compact: true,
                ..ChatCaps::default()
            },
            &[],
            &[],
            &[],
        );
        assert!(with_compact.commands.iter().any(|c| c.name == "compact"));
    }

    #[test]
    fn command_wins_on_name_collision_and_skill_is_marked_unavailable_until_renamed() {
        let dir = tempdir().unwrap();
        let cmd_dir = dir.path().join(".claude").join("commands");
        let skill_dir = dir.path().join(".claude").join("skills").join("review");
        fs::create_dir_all(&cmd_dir).unwrap();
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(cmd_dir.join("review.md"), "# Review command\nRuns review").unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: review\ndescription: Skill review\n---\nBody",
        )
        .unwrap();

        let first = build_with_user_dir(
            crate::agent::of(AgentKind::Claude),
            dir.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        let review_cmds: Vec<&AcpCommand> = first
            .commands
            .iter()
            .filter(|c| c.name == "review")
            .collect();
        assert_eq!(review_cmds.len(), 1);
        assert_eq!(review_cmds[0].description, "Review command");

        let skill = first
            .extensions
            .iter()
            .find(|e| e.kind == AcpExtensionKind::Skill && e.name == "review")
            .expect("colliding skill listed in extensions");
        assert!(!skill.enabled);
        assert_eq!(skill.conflict_command.as_deref(), Some("/review"));
        assert!(skill
            .unavailable_reason
            .as_deref()
            .unwrap()
            .contains("/review"));

        let renamed_dir = dir.path().join(".claude").join("skills").join("my-review");
        fs::rename(&skill_dir, &renamed_dir).unwrap();
        fs::write(
            renamed_dir.join("SKILL.md"),
            "---\nname: my-review\ndescription: Skill review\n---\nBody",
        )
        .unwrap();

        let second = build_with_user_dir(
            crate::agent::of(AgentKind::Claude),
            dir.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        assert!(second.commands.iter().any(|c| c.name == "review"));
        assert!(second.commands.iter().any(|c| c.name == "my-review"));
        let renamed_skill = second
            .extensions
            .iter()
            .find(|e| e.kind == AcpExtensionKind::Skill && e.name == "my-review")
            .expect("renamed skill available");
        assert!(renamed_skill.enabled);
        assert!(renamed_skill.unavailable_reason.is_none());
    }
}
