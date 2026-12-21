use berth_core::acp::{
    AcpCommand, AcpExtension, AcpExtensionKind, AcpExtensionScope, ChatCaps, ConfigOption,
    McpAccess, McpServer, OptionCategory,
};
#[cfg(test)]
use berth_core::AgentKind;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const DESCRIPTION_CHARS: usize = 200;
const COMMAND_DEPTH: usize = 4;
const RESERVED_SKILL_NAMES: &[&str] = &[
    "compact",
    "effort",
    "mcp",
    "mode",
    "model",
    "permissions",
    "plugins",
    "reload-plugins",
    "reload-skills",
    "usage",
];

#[derive(Debug, Clone, Default)]
pub struct CatalogResult {
    pub commands: Vec<AcpCommand>,
    pub extensions: Vec<AcpExtension>,
    pub skills: PromptSkills,
}

#[derive(Debug, Clone, Default)]
pub struct PromptSkills {
    pub paths: HashMap<String, PathBuf>,
    pub descriptions: Vec<Value>,
}

pub(super) struct CatalogSource<'a> {
    pub user_dir: Option<&'a Path>,
    pub native_skills: Option<&'a [DiscoveredSkill]>,
}

pub(super) fn is_native_compact(command: &AcpCommand) -> bool {
    command.source.as_deref() == Some("runtime")
        && command
            .name
            .trim_start_matches('/')
            .eq_ignore_ascii_case("compact")
}

pub(super) fn build(
    profile: &'static crate::agent::Profile,
    cwd: &Path,
    source: CatalogSource<'_>,
    caps: &ChatCaps,
    options: &[ConfigOption],
    mcp: &[McpServer],
    runtime_commands: &[AcpCommand],
) -> CatalogResult {
    let CatalogSource {
        user_dir,
        native_skills,
    } = source;
    let mut commands = Vec::new();
    let mut command_names = HashSet::new();
    let mut non_skill_command_names = HashSet::new();
    let mut runtime_descriptions: HashMap<String, String> = HashMap::new();
    let mut hard_command_names = HashSet::new();

    let mut push_command = |cmd: AcpCommand, is_skill: bool, is_runtime: bool| {
        let key = cmd.name.trim_start_matches('/').to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        if !is_skill {
            non_skill_command_names.insert(key.clone());
            if is_runtime {
                runtime_descriptions
                    .entry(key.clone())
                    .or_insert_with(|| cmd.description.clone());
            } else {
                hard_command_names.insert(key.clone());
            }
        }
        if !command_names.insert(key) {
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
        push_command(cmd, false, false);
    }

    for cmd in runtime_commands {
        let key = cmd.name.trim_start_matches('/').to_ascii_lowercase();
        if key == "compact"
            && !(caps.compact || profile.catalog.prompt_compact && is_native_compact(cmd))
        {
            continue;
        }
        push_command(
            AcpCommand {
                name: cmd.name.clone(),
                description: cmd.description.clone(),
                action: cmd.action.clone(),
                source: cmd.source.clone().or_else(|| Some("runtime".into())),
            },
            cmd.source.as_deref() == Some("runtime-skill"),
            true,
        );
    }

    if let Some(rel) = profile.catalog.project_commands_dir {
        for cmd in scan_commands(&cwd.join(rel), None, "project") {
            push_command(cmd, false, false);
        }
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_commands_subpath) {
        for cmd in scan_commands(&user.join(sub), None, "user") {
            push_command(cmd, false, false);
        }
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_prompts_subpath) {
        for cmd in scan_prompts(&user.join(sub)) {
            push_command(cmd, false, false);
        }
    }

    let plugins = if profile.setup.plugins {
        if std::ptr::eq(profile, &crate::agent::antigravity::PROFILE) {
            discover_antigravity_plugins(user_dir, cwd)
        } else {
            user_dir
                .map(|u| discover_plugins(u, cwd))
                .unwrap_or_default()
        }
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
                push_command(cmd, false, false);
            }
        }
    }
    drop(push_command);

    let skill_overrides = if native_skills.is_none() && profile.catalog.writable_skills_rpc {
        codex_skill_overrides(user_dir, cwd)
    } else {
        HashMap::new()
    };

    let mut extensions = Vec::new();
    let mut prompt_skills = PromptSkills::default();
    let mut seen_skills = HashSet::new();

    let mut add_skill = |mut skill: DiscoveredSkill, writable: bool| {
        let key = skill.name.to_ascii_lowercase();
        if !seen_skills.insert(key.clone()) {
            return;
        }
        if let Some(enabled) = skill_enabled_override(&skill_overrides, &skill.path) {
            skill.enabled = enabled;
        }
        let mirrored_by_runtime = !hard_command_names.contains(&key)
            && runtime_descriptions
                .get(&key)
                .is_some_and(|desc| runtime_mirrors_skill(desc, &skill.description));
        let command_collision = non_skill_command_names.contains(&key) && !mirrored_by_runtime
            || native_skills.is_some() && RESERVED_SKILL_NAMES.contains(&key.as_str());
        let conflict = skill.user_invocable && command_collision;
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
        let already_known_by_runtime = command_names.contains(&key)
            || (skill.scope == AcpExtensionScope::Plugin
                && key
                    .split_once(':')
                    .is_some_and(|(_, bare)| command_names.contains(bare)));
        if skill.enabled
            && skill.implicit
            && !already_known_by_runtime
            && !skill.description.is_empty()
        {
            prompt_skills.descriptions.push(serde_json::json!({
                "name": skill.name, "description": skill.description, "path": skill.path.to_string_lossy()
            }));
        }
        if skill.user_invocable && !conflict && skill.enabled {
            let source = match skill.scope {
                AcpExtensionScope::Project => "project",
                AcpExtensionScope::User => "user",
                AcpExtensionScope::SharedSetup => "shared_setup",
                AcpExtensionScope::Plugin => "plugin",
            };
            if command_names.insert(key.clone()) {
                commands.push(AcpCommand {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    action: None,
                    source: Some(source.into()),
                });
            } else if let Some(existing) = commands
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&skill.name))
            {
                existing.source = Some(source.into());
                if existing.description.is_empty() {
                    existing.description = skill.description.clone();
                }
            }
            prompt_skills.paths.insert(key, skill.path.clone());
        } else if !command_collision {
            commands.retain(|c| !c.name.eq_ignore_ascii_case(&skill.name));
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
    let skills = match native_skills {
        Some(skills) => skills.to_vec(),
        None => scan_catalog_skills(profile, cwd, user_dir, &plugins),
    };
    for mut skill in skills {
        if skill.scope == AcpExtensionScope::Project
            && shared_manifest_skills.contains(&skill.name.to_ascii_lowercase())
        {
            skill.scope = AcpExtensionScope::SharedSetup;
        }
        let writable = profile.catalog.writable_skills_rpc
            && (native_skills.is_some() || skill.scope != AcpExtensionScope::Plugin);
        add_skill(skill, writable);
    }
    drop(add_skill);

    for cmd in runtime_commands {
        let name = cmd.name.trim_start_matches('/');
        let Some((prefix, _)) = name.split_once(':') else {
            continue;
        };
        if prefix.eq_ignore_ascii_case("prompts") {
            continue;
        }
        let is_mcp = mcp.iter().any(|m| m.name.eq_ignore_ascii_case(prefix));
        let key = name.to_ascii_lowercase();
        if is_mcp && seen_skills.insert(key) {
            extensions.push(AcpExtension {
                id: name.to_string(),
                name: name.to_string(),
                description: cmd.description.clone(),
                kind: AcpExtensionKind::Skill,
                scope: AcpExtensionScope::Plugin,
                enabled: true,
                writable: false,
                path: None,
                unavailable_reason: None,
                conflict_command: None,
            });
        }
    }

    for plugin in plugins {
        let local_only = plugin.key.ends_with("@local");
        extensions.push(AcpExtension {
            id: plugin.key,
            name: plugin.short_name,
            description: plugin.description,
            kind: AcpExtensionKind::Plugin,
            scope: AcpExtensionScope::Plugin,
            enabled: plugin.enabled,
            writable: profile.catalog.writable_plugins_settings && !local_only,
            path: Some(plugin.install_path.display().to_string()),
            unavailable_reason: None,
            conflict_command: None,
        });
    }

    CatalogResult {
        commands,
        extensions,
        skills: prompt_skills,
    }
}

fn shared_commands(
    profile: &'static crate::agent::Profile,
    caps: &ChatCaps,
    options: &[ConfigOption],
    mcp: &[McpServer],
) -> Vec<AcpCommand> {
    let mut list = vec![
        shared(
            "reload",
            "Reload plugins, skills and commands",
            Some("reload"),
        ),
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
        list.push(shared(
            "plugins",
            "Inspect and manage plugins",
            Some("plugins"),
        ));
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
    if profile.limits.is_some() || std::ptr::eq(profile, &crate::agent::antigravity::PROFILE) {
        list.push(shared("usage", "Show account usage limits", Some("usage")));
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

#[derive(Clone)]
pub(super) struct DiscoveredSkill {
    id: String,
    name: String,
    description: String,
    scope: AcpExtensionScope,
    enabled: bool,
    user_invocable: bool,
    implicit: bool,
    path: PathBuf,
}

pub(super) fn codex_skills(response: &Value) -> Option<Vec<DiscoveredSkill>> {
    let skills = response.pointer("/data/0/skills")?.as_array()?;
    Some(
        skills
            .iter()
            .filter_map(|skill| {
                let name = skill["name"].as_str()?.to_owned();
                let path = PathBuf::from(skill["path"].as_str()?);
                let enabled = skill["enabled"].as_bool()?;
                let scope = if skill["pluginId"].as_str().is_some() {
                    AcpExtensionScope::Plugin
                } else if skill["scope"] == "repo" {
                    AcpExtensionScope::Project
                } else {
                    AcpExtensionScope::User
                };
                let user_invocable = skill["userInvocable"].as_bool() != Some(false)
                    && fs::read_to_string(&path)
                        .ok()
                        .and_then(|text| frontmatter(&text).remove("user-invocable"))
                        .is_none_or(|value| !value.eq_ignore_ascii_case("false"));
                Some(DiscoveredSkill {
                    id: name.clone(),
                    name,
                    description: skill["shortDescription"]
                        .as_str()
                        .or_else(|| skill["description"].as_str())
                        .unwrap_or_default()
                        .chars()
                        .take(DESCRIPTION_CHARS)
                        .collect(),
                    scope,
                    enabled,
                    user_invocable,
                    implicit: false,
                    path,
                })
            })
            .collect(),
    )
}

fn scan_catalog_skills(
    profile: &crate::agent::Profile,
    cwd: &Path,
    user_dir: Option<&Path>,
    plugins: &[DiscoveredPlugin],
) -> Vec<DiscoveredSkill> {
    if std::ptr::eq(profile, &crate::agent::antigravity::PROFILE) {
        return scan_antigravity_skills(cwd, user_dir, plugins);
    }
    let mut skills = scan_skills(
        &cwd.join(profile.setup.skills),
        None,
        AcpExtensionScope::Project,
    );
    if profile.setup.skills != crate::agent::setup::AGENTS_SKILLS {
        skills.extend(scan_skills(
            &cwd.join(crate::agent::setup::AGENTS_SKILLS),
            None,
            AcpExtensionScope::Project,
        ));
    }
    if let (Some(user), Some(sub)) = (user_dir, profile.catalog.user_skills_subpath) {
        skills.extend(scan_skills(&user.join(sub), None, AcpExtensionScope::User));
        if profile.catalog.shared_user_agents_skills {
            if let Some(home) = home_from_user_dir(user) {
                skills.extend(scan_skills(
                    &home.join(crate::agent::setup::AGENTS_SKILLS),
                    None,
                    AcpExtensionScope::User,
                ));
            }
        }
    }
    for plugin in plugins.iter().filter(|plugin| plugin.enabled) {
        skills.extend(scan_skills(
            &plugin.install_path.join("skills"),
            Some(&plugin.short_name),
            AcpExtensionScope::Plugin,
        ));
    }
    skills
}

fn expand_manifest_path(raw: &str, base: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.map(|h| h.join(rest));
    }
    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        Some(path)
    } else {
        Some(base.join(path))
    }
}

fn manifest_string_set(value: Option<&Value>) -> HashSet<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn skill_matches_filter(skill: &DiscoveredSkill, set: &HashSet<String>) -> bool {
    if set.contains(&skill.name.to_ascii_lowercase()) {
        return true;
    }
    skill
        .path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|dir| set.contains(&dir))
}

fn scan_skills_manifest(
    manifest_path: &Path,
    base: &Path,
    home: Option<&Path>,
    scope: AcpExtensionScope,
    global_excludes: &mut HashSet<String>,
) -> Vec<DiscoveredSkill> {
    let Some(doc) = read_json(manifest_path) else {
        return Vec::new();
    };
    global_excludes.extend(manifest_string_set(doc.get("exclude")));
    let Some(entries) = doc.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries {
        let Some(raw_path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(resolved) = expand_manifest_path(raw_path, base, home) else {
            continue;
        };
        let include_only = manifest_string_set(entry.get("include_only"));
        let exclude = manifest_string_set(entry.get("exclude"));
        let mut found = if resolved.join("SKILL.md").is_file() {
            scan_skills_files(vec![resolved.join("SKILL.md")], None, scope)
        } else {
            scan_skills(&resolved, None, scope)
        };
        found.retain(|skill| {
            (include_only.is_empty() || skill_matches_filter(skill, &include_only))
                && !skill_matches_filter(skill, &exclude)
        });
        out.extend(found);
    }
    out
}

fn scan_antigravity_skills(
    cwd: &Path,
    user_dir: Option<&Path>,
    plugins: &[DiscoveredPlugin],
) -> Vec<DiscoveredSkill> {
    let home = user_dir.and_then(home_from_user_dir);
    let config_dir = user_dir.map(antigravity_config_dir);
    let mut global_excludes = HashSet::new();

    let mut skills = Vec::new();
    if let Some(user) = user_dir {
        skills.extend(scan_skills(
            &user.join("skills"),
            None,
            AcpExtensionScope::User,
        ));
    }

    let mut filtered = scan_skills(
        &cwd.join(crate::agent::setup::AGENTS_SKILLS),
        None,
        AcpExtensionScope::Project,
    );
    filtered.extend(scan_skills_manifest(
        &cwd.join(".agents").join("skills.json"),
        cwd,
        home,
        AcpExtensionScope::Project,
        &mut global_excludes,
    ));
    if let Some(ref cfg) = config_dir {
        filtered.extend(scan_skills(
            &cfg.join("skills"),
            None,
            AcpExtensionScope::User,
        ));
        filtered.extend(scan_skills_manifest(
            &cfg.join("skills.json"),
            cfg,
            home,
            AcpExtensionScope::User,
            &mut global_excludes,
        ));
    }
    if let Some(home) = home {
        filtered.extend(scan_skills(
            &home.join(crate::agent::setup::AGENTS_SKILLS),
            None,
            AcpExtensionScope::User,
        ));
    }
    if !global_excludes.is_empty() {
        filtered.retain(|skill| !skill_matches_filter(skill, &global_excludes));
    }
    skills.extend(filtered);

    for plugin in plugins.iter().filter(|plugin| plugin.enabled) {
        skills.extend(scan_skills(
            &plugin.install_path.join("skills"),
            Some(&plugin.short_name),
            AcpExtensionScope::Plugin,
        ));
    }
    skills
}

fn home_from_user_dir(user_dir: &Path) -> Option<&Path> {
    let parent = user_dir.parent()?;
    if parent
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(".gemini"))
    {
        return parent.parent();
    }
    Some(parent)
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

fn skill_files(dir: &Path, depth: usize) -> Vec<PathBuf> {
    if depth == 0 {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == "node_modules" || name == ".git" {
            continue;
        }
        let skill_file = path.join("SKILL.md");
        if skill_file.is_file() {
            out.push(skill_file);
        } else {
            out.extend(skill_files(&path, depth - 1));
        }
    }
    out
}

fn scan_skills(dir: &Path, plugin: Option<&str>, scope: AcpExtensionScope) -> Vec<DiscoveredSkill> {
    scan_skills_files(skill_files(dir, COMMAND_DEPTH), plugin, scope)
}

fn scan_skills_files(
    files: Vec<PathBuf>,
    plugin: Option<&str>,
    scope: AcpExtensionScope,
) -> Vec<DiscoveredSkill> {
    let mut found: Vec<DiscoveredSkill> = files
        .into_iter()
        .filter_map(|skill_file| {
            let text = fs::read_to_string(&skill_file).ok()?;
            let meta = frontmatter(&text);
            let user_invocable = !meta.get("user-invocable").is_some_and(|v| v == "false");
            let implicit = meta.contains_key("description")
                && meta.get("disable-model-invocation").is_none_or(|value| {
                    value
                        .split('#')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .eq_ignore_ascii_case("false")
                })
                && allows_implicit_invocation(skill_file.parent()?);
            let dir_name = skill_file
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let raw_name = meta.get("name").cloned().unwrap_or(dir_name);
            let name = qualified(plugin, &raw_name);
            Some(DiscoveredSkill {
                id: name.clone(),
                name,
                description: describe(&meta, &text),
                scope,
                enabled: true,
                user_invocable,
                implicit,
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

fn plugin_manifest(install_path: &Path) -> (Option<String>, String) {
    let manifest = read_json(&install_path.join(".claude-plugin").join("plugin.json"));
    let name = manifest
        .as_ref()
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let description = manifest
        .as_ref()
        .and_then(|v| v.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    (name, description)
}

fn expand_plugin_dir(raw: &str, user_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return user_dir.parent().map(|home| home.join(rest));
    }
    Some(PathBuf::from(trimmed))
}

fn discover_plugins(user_dir: &Path, cwd: &Path) -> Vec<DiscoveredPlugin> {
    let mut enabled: BTreeMap<String, bool> = BTreeMap::new();
    let mut local_dirs: Vec<PathBuf> = Vec::new();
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
        if let Some(raw_dirs) = value
            .get("env")
            .and_then(|e| e.get("CLAUDE_CODE_PLUGIN_DIRS"))
            .and_then(Value::as_str)
        {
            for dir in std::env::split_paths(raw_dirs) {
                if let Some(expanded) = expand_plugin_dir(&dir.to_string_lossy(), user_dir) {
                    local_dirs.push(expanded);
                }
            }
        }
    }
    if let Ok(raw_dirs) = std::env::var("CLAUDE_CODE_PLUGIN_DIRS") {
        for dir in std::env::split_paths(&raw_dirs) {
            if let Some(expanded) = expand_plugin_dir(&dir.to_string_lossy(), user_dir) {
                local_dirs.push(expanded);
            }
        }
    }

    let mut out: Vec<DiscoveredPlugin> = Vec::new();
    if let Some(installed) = read_json(&user_dir.join("plugins").join("installed_plugins.json")) {
        if let Some(plugins) = installed.get("plugins").and_then(Value::as_object) {
            for (key, installs) in plugins {
                let Some(path) = plugin_install_path(installs, cwd) else {
                    continue;
                };
                let short_name = key.split('@').next().unwrap_or(key).to_string();
                let is_enabled = enabled.get(key).copied().unwrap_or(false);
                let (_, description) = plugin_manifest(&path);
                out.push(DiscoveredPlugin {
                    key: key.clone(),
                    short_name,
                    description,
                    enabled: is_enabled,
                    install_path: path,
                });
            }
        }
    }

    let mut seen_local = HashSet::new();
    for dir in local_dirs {
        if !dir.is_dir() {
            continue;
        }
        let norm = normalize_path_key(&dir);
        if !seen_local.insert(norm) {
            continue;
        }
        let (manifest_name, description) = plugin_manifest(&dir);
        let short_name = manifest_name.unwrap_or_else(|| {
            dir.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        if short_name.is_empty() {
            continue;
        }
        if let Some(existing) = out
            .iter_mut()
            .find(|p| p.short_name.eq_ignore_ascii_case(&short_name))
        {
            existing.enabled = true;
            existing.install_path = dir;
            if existing.description.is_empty() {
                existing.description = description;
            }
        } else {
            out.push(DiscoveredPlugin {
                key: format!("{short_name}@local"),
                short_name,
                description,
                enabled: true,
                install_path: dir,
            });
        }
    }

    out.sort_by(|a, b| a.short_name.cmp(&b.short_name));
    out
}

fn antigravity_config_dir(user_dir: &Path) -> PathBuf {
    if user_dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("antigravity-cli"))
    {
        if let Some(parent) = user_dir.parent() {
            return parent.join("config");
        }
    }
    user_dir.to_path_buf()
}

fn antigravity_plugin_manifest(install_path: &Path) -> Option<(Option<String>, String, bool)> {
    let manifest = [
        install_path.join(".antigravity-plugin").join("plugin.json"),
        install_path.join(".gemini-plugin").join("plugin.json"),
        install_path.join("plugin.json"),
        install_path.join(".claude-plugin").join("plugin.json"),
    ]
    .into_iter()
    .find_map(|path| read_json(&path))?;
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let description = manifest
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let disabled = manifest
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some((name, description, disabled))
}

fn discover_antigravity_plugins(user_dir: Option<&Path>, cwd: &Path) -> Vec<DiscoveredPlugin> {
    let config_dir = user_dir.map(antigravity_config_dir);
    let mut enabled_overrides: HashMap<String, bool> = HashMap::new();
    if let Some(ref cfg) = config_dir {
        if let Some(plugins) = read_json(&cfg.join("config.json"))
            .and_then(|root| root.get("plugins").and_then(Value::as_object).cloned())
        {
            for (dir_name, entry) in plugins {
                if let Some(flag) = entry.get("enabled").and_then(Value::as_bool) {
                    enabled_overrides.insert(dir_name.to_ascii_lowercase(), flag);
                }
            }
        }
    }

    let mut roots = vec![cwd.join(".agents").join("plugins")];
    if let Some(cfg) = config_dir {
        roots.push(cfg.join("plugins"));
    }

    let mut out: Vec<DiscoveredPlugin> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Some((manifest_name, description, default_disabled)) =
                antigravity_plugin_manifest(&dir)
            else {
                continue;
            };
            let dir_name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let short_name = manifest_name.unwrap_or_else(|| dir_name.clone());
            if short_name.is_empty() || !seen.insert(short_name.to_ascii_lowercase()) {
                continue;
            }
            let enabled = enabled_overrides
                .get(&dir_name.to_ascii_lowercase())
                .copied()
                .unwrap_or(!default_disabled);
            out.push(DiscoveredPlugin {
                key: format!("{short_name}@local"),
                short_name,
                description,
                enabled,
                install_path: dir,
            });
        }
    }

    out.sort_by(|a, b| a.short_name.cmp(&b.short_name));
    out
}

fn normalize_path_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut text = resolved.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = text.strip_prefix("//?/") {
        text = stripped.to_string();
    }
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    if cfg!(windows) {
        text.make_ascii_lowercase();
    }
    text
}

fn codex_skill_overrides(user_dir: Option<&Path>, cwd: &Path) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    let mut files = Vec::new();
    if let Some(user) = user_dir {
        files.push(user.join("config.toml"));
    }
    files.push(cwd.join(".codex").join("config.toml"));
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        let Ok(doc) = toml::from_str::<toml::Value>(&text) else {
            continue;
        };
        let Some(entries) = doc
            .get("skills")
            .and_then(|skills| skills.get("config"))
            .and_then(toml::Value::as_array)
        else {
            continue;
        };
        for entry in entries {
            let Some(path) = entry.get("path").and_then(toml::Value::as_str) else {
                continue;
            };
            let Some(enabled) = entry.get("enabled").and_then(toml::Value::as_bool) else {
                continue;
            };
            out.insert(normalize_path_key(Path::new(path)), enabled);
        }
    }
    out
}

fn skill_enabled_override(overrides: &HashMap<String, bool>, skill_file: &Path) -> Option<bool> {
    if overrides.is_empty() {
        return None;
    }
    overrides
        .get(&normalize_path_key(skill_file))
        .copied()
        .or_else(|| {
            skill_file
                .parent()
                .and_then(|dir| overrides.get(&normalize_path_key(dir)).copied())
        })
}

fn plugin_install_path(installs: &Value, cwd: &Path) -> Option<PathBuf> {
    let list = installs.as_array()?;
    let cwd_key = normalize_path_key(cwd);
    let pick = list
        .iter()
        .find(|entry| {
            entry
                .get("projectPath")
                .and_then(Value::as_str)
                .is_some_and(|p| normalize_path_key(Path::new(p)) == cwd_key)
        })
        .or_else(|| {
            list.iter()
                .find(|entry| entry.get("scope").and_then(Value::as_str) == Some("user"))
        })?;
    let path = PathBuf::from(pick.get("installPath").and_then(Value::as_str)?);
    path.is_dir().then_some(path)
}

fn shared_setup_skills(cwd: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let Ok((git_dir, common_dir)) = crate::git_exclude::git_dirs(cwd) else {
        return names;
    };
    let Some(value) = read_json(&git_dir.join("berth-setup.json"))
        .or_else(|| read_json(&common_dir.join("berth-setup.json")))
    else {
        return names;
    };
    let entries: Vec<&str> = if let Some(files) = value.get("files").and_then(Value::as_object) {
        files.keys().map(String::as_str).collect()
    } else if let Some(files) = value.get("files").and_then(Value::as_array) {
        files.iter().filter_map(Value::as_str).collect()
    } else {
        Vec::new()
    };
    for entry in entries {
        let norm = entry.replace('\\', "/");
        if let Some(rest) = norm.split("/skills/").nth(1) {
            if let Some(skill) = rest.split('/').next() {
                if !skill.is_empty() {
                    names.insert(skill.to_ascii_lowercase());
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

fn allows_implicit_invocation(dir: &Path) -> bool {
    match fs::read_to_string(dir.join("agents/openai.yaml")) {
        Ok(yaml) => !yaml.lines().any(|line| {
            let setting = line.split('#').next().unwrap_or_default().trim();
            setting.contains("allow_implicit_invocation")
                && !setting
                    .split_once(':')
                    .is_some_and(|(_, value)| value.trim().eq_ignore_ascii_case("true"))
        }),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut lines = text.lines().peekable();
    if lines.next().map(str::trim) != Some("---") {
        return map;
    }
    while let Some(line) = lines.next() {
        if line.trim() == "---" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let raw = value.trim();
            if key.is_empty() {
                continue;
            }
            if matches!(raw, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
                let mut block = Vec::new();
                while let Some(&next) = lines.peek() {
                    if next.trim() == "---" {
                        break;
                    }
                    if !next.is_empty() && !next.starts_with([' ', '\t']) {
                        break;
                    }
                    lines.next();
                    let trimmed = next.trim();
                    if !trimmed.is_empty() {
                        block.push(trimmed);
                    }
                }
                let joined = block.join(" ");
                if !joined.is_empty() {
                    map.insert(key, joined);
                }
                continue;
            }
            let value = raw.trim_matches(|c| c == '"' || c == '\'').to_string();
            if !value.is_empty() {
                map.insert(key, value);
            }
        }
    }
    map
}

fn normalize_desc(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', '…'])
        .to_ascii_lowercase()
}

fn runtime_mirrors_skill(runtime_desc: &str, skill_desc: &str) -> bool {
    let r = normalize_desc(runtime_desc);
    let s = normalize_desc(skill_desc);
    if r.is_empty() && s.is_empty() {
        return true;
    }
    if r.is_empty() || s.is_empty() {
        return false;
    }
    r == s || (r.len() >= 12 && s.starts_with(&r)) || (s.len() >= 12 && r.starts_with(&s))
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

    fn build_with_user_dir(
        profile: &'static crate::agent::Profile,
        cwd: &Path,
        user_dir: Option<&Path>,
        caps: &ChatCaps,
        options: &[ConfigOption],
        mcp: &[McpServer],
        runtime_commands: &[AcpCommand],
    ) -> CatalogResult {
        build(
            profile,
            cwd,
            CatalogSource {
                user_dir,
                native_skills: None,
            },
            caps,
            options,
            mcp,
            runtime_commands,
        )
    }

    #[test]
    fn manual_skills_stay_callable_but_only_automatic_skills_reach_the_prompt() {
        let dir = tempdir().unwrap();
        let root = dir.path().join(".agents/skills");
        for name in ["auto", "manual", "explicit"] {
            let folder = root.join(name);
            fs::create_dir_all(folder.join("agents")).unwrap();
            let flag = if name == "manual" {
                "disable-model-invocation: true\n"
            } else {
                ""
            };
            fs::write(
                folder.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: Check {name}\n{flag}---\nPrivate body"),
            )
            .unwrap();
        }
        fs::write(
            root.join("explicit/agents/openai.yaml"),
            "policy:\n  allow_implicit_invocation: false\n",
        )
        .unwrap();
        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Acp),
            dir.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        assert_eq!(built.skills.paths.len(), 3);
        let mut blocks = Vec::new();
        crate::acp::prompt::include_descriptions(&mut blocks, &built.skills.descriptions);
        let text = blocks[0]["text"].as_str().unwrap();
        assert!(text.contains("Check auto"));
        assert!(!text.contains("Check manual"));
        assert!(!text.contains("Check explicit"));
        assert!(!text.contains("Private body"));
    }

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

    #[test]
    fn runtime_echoed_skill_does_not_collide_with_disk_skill() {
        let dir = tempdir().unwrap();
        let skill_dir = dir.path().join(".claude").join("skills").join("lint");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: lint\ndescription: Run linter\n---\nBody",
        )
        .unwrap();

        let echoed = vec![AcpCommand {
            name: "lint".into(),
            description: "Run linter".into(),
            action: None,
            source: Some("runtime-skill".into()),
        }];
        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Claude),
            dir.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &echoed,
        );
        let skill = built
            .extensions
            .iter()
            .find(|e| e.kind == AcpExtensionKind::Skill && e.name == "lint")
            .expect("skill listed");
        assert!(skill.enabled);
        assert!(skill.unavailable_reason.is_none());
        assert!(built.skills.paths.contains_key("lint"));
        assert!(built.skills.descriptions.is_empty());
        assert_eq!(
            built.commands.iter().filter(|c| c.name == "lint").count(),
            1
        );
    }

    #[test]
    fn native_runtime_command_survives_enabled_and_disabled_same_name_skill() {
        let dir = tempdir().unwrap();
        let user = tempdir().unwrap();
        let skill = dir.path().join(".agents/skills/check/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "---\nname: check\ndescription: Skill\n---\nBody").unwrap();
        let runtime = [AcpCommand {
            name: "check".into(),
            description: "Native command".into(),
            action: None,
            source: Some("runtime".into()),
        }];
        for enabled in [true, false] {
            let path = skill.display().to_string().replace('\\', "\\\\");
            fs::write(
                user.path().join("config.toml"),
                format!("[[skills.config]]\npath = \"{path}\"\nenabled = {enabled}\n"),
            )
            .unwrap();
            let built = build_with_user_dir(
                crate::agent::of(AgentKind::Codex),
                dir.path(),
                Some(user.path()),
                &ChatCaps::default(),
                &[],
                &[],
                &runtime,
            );
            assert_eq!(
                built.commands.iter().find(|c| c.name == "check"),
                runtime.first()
            );
            assert!(!built.skills.paths.contains_key("check"));
            let extension = built.extensions.iter().find(|e| e.name == "check").unwrap();
            assert!(!extension.enabled);
            assert_eq!(extension.conflict_command.as_deref(), Some("/check"));
        }
    }

    #[test]
    fn native_runtime_compact_does_not_require_a_private_rpc_capability() {
        let dir = tempdir().unwrap();
        for (kind, source, available) in [
            (AgentKind::Antigravity, "runtime", true),
            (AgentKind::Antigravity, "runtime-skill", false),
            (AgentKind::Grok, "runtime", false),
        ] {
            let runtime = [AcpCommand {
                name: "compact".into(),
                description: "Compact".into(),
                action: None,
                source: Some(source.into()),
            }];
            let built = build_with_user_dir(
                crate::agent::of(kind),
                dir.path(),
                None,
                &ChatCaps::default(),
                &[],
                &[],
                &runtime,
            );
            assert_eq!(
                built.commands.iter().any(|c| c.name == "compact"),
                available
            );
        }
    }

    #[test]
    fn codex_disabled_skill_is_omitted_from_commands_and_skill_paths() {
        let dir = tempdir().unwrap();
        let user_dir = tempdir().unwrap();
        let skill_dir = dir.path().join(".agents").join("skills").join("deploy");
        fs::create_dir_all(&skill_dir).unwrap();
        let skill_file = skill_dir.join("SKILL.md");
        fs::write(
            &skill_file,
            "---\nname: deploy\ndescription: Deploy app\n---\nBody",
        )
        .unwrap();
        let path_toml = skill_file.to_string_lossy().replace('\\', "\\\\");
        fs::write(
            user_dir.path().join("config.toml"),
            format!("[[skills.config]]\npath = \"{path_toml}\"\nenabled = false\n"),
        )
        .unwrap();

        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Codex),
            dir.path(),
            Some(user_dir.path()),
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        let skill = built
            .extensions
            .iter()
            .find(|e| e.kind == AcpExtensionKind::Skill && e.name == "deploy")
            .expect("disabled codex skill still shown in extensions");
        assert!(!skill.enabled);
        assert!(!built.commands.iter().any(|c| c.name == "deploy"));
        assert!(!built.skills.paths.contains_key("deploy"));
    }

    #[test]
    fn shared_setup_skills_reads_manifest_object_in_linked_worktree() {
        let main_repo = tempdir().unwrap();
        let wt = tempdir().unwrap();
        let wt_git_dir = main_repo.path().join(".git").join("worktrees").join("wt1");
        fs::create_dir_all(&wt_git_dir).unwrap();
        fs::write(
            wt.path().join(".git"),
            format!("gitdir: {}\n", wt_git_dir.display()),
        )
        .unwrap();
        fs::write(
            wt_git_dir.join("berth-setup.json"),
            r#"{"files":{".claude/skills/shared-one/SKILL.md":"abc123"}}"#,
        )
        .unwrap();
        let skill_dir = wt.path().join(".claude").join("skills").join("shared-one");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: shared-one\ndescription: Shared skill\n---\nBody",
        )
        .unwrap();

        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Claude),
            wt.path(),
            None,
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        let skill = built
            .extensions
            .iter()
            .find(|e| e.kind == AcpExtensionKind::Skill && e.name == "shared-one")
            .expect("shared setup skill discovered");
        assert_eq!(skill.scope, AcpExtensionScope::SharedSetup);
    }

    #[test]
    fn project_scoped_plugin_from_other_repo_does_not_leak() {
        let repo_a = tempdir().unwrap();
        let repo_b = tempdir().unwrap();
        let user_dir = tempdir().unwrap();
        let plugin_dir = user_dir.path().join("plugins").join("cache").join("other");
        fs::create_dir_all(&plugin_dir).unwrap();
        let installed = serde_json::json!({
            "plugins": {
                "other@mp": [{
                    "scope": "project",
                    "projectPath": repo_a.path().display().to_string(),
                    "installPath": plugin_dir.display().to_string()
                }]
            }
        });
        fs::create_dir_all(user_dir.path().join("plugins")).unwrap();
        fs::write(
            user_dir
                .path()
                .join("plugins")
                .join("installed_plugins.json"),
            installed.to_string(),
        )
        .unwrap();

        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Claude),
            repo_b.path(),
            Some(user_dir.path()),
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );
        assert!(!built
            .extensions
            .iter()
            .any(|e| e.kind == AcpExtensionKind::Plugin && e.id == "other@mp"));
    }

    #[test]
    fn antigravity_discovers_plugins_and_registers_namespaced_skills() {
        let home = tempdir().unwrap();
        let cwd = tempdir().unwrap();
        let user_dir = home.path().join(".gemini").join("antigravity-cli");
        let config_dir = home.path().join(".gemini").join("config");
        let jig_dir = config_dir.join("plugins").join("jig");
        let disabled_dir = config_dir.join("plugins").join("off-plugin");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(jig_dir.join("skills").join("grill")).unwrap();
        fs::create_dir_all(jig_dir.join("skills").join("jig-review")).unwrap();
        fs::create_dir_all(disabled_dir.join("skills").join("secret")).unwrap();

        fs::write(
            jig_dir.join("plugin.json"),
            r#"{"name":"jig","description":"Guardrails for AI coding agents"}"#,
        )
        .unwrap();
        fs::write(
            jig_dir.join("skills").join("grill").join("SKILL.md"),
            "---\nname: grill\ndescription: Interview the user\ndisable-model-invocation: true\n---\nGrill body",
        )
        .unwrap();
        fs::write(
            jig_dir.join("skills").join("jig-review").join("SKILL.md"),
            "---\nname: jig-review\ndescription: Review a diff\n---\nReview body",
        )
        .unwrap();
        fs::write(
            disabled_dir.join("plugin.json"),
            r#"{"name":"off-plugin","description":"Turned off"}"#,
        )
        .unwrap();
        fs::write(
            disabled_dir.join("skills").join("secret").join("SKILL.md"),
            "---\nname: secret\ndescription: Hidden skill\n---\nBody",
        )
        .unwrap();
        fs::write(
            config_dir.join("config.json"),
            r#"{"plugins":{"off-plugin":{"enabled":false}}}"#,
        )
        .unwrap();

        let runtime = [
            AcpCommand {
                name: "grill".into(),
                description: "Interview the user".into(),
                action: None,
                source: Some("runtime".into()),
            },
            AcpCommand {
                name: "jig-review".into(),
                description: "Review a diff".into(),
                action: None,
                source: Some("runtime".into()),
            },
        ];

        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Antigravity),
            cwd.path(),
            Some(&user_dir),
            &ChatCaps::default(),
            &[],
            &[],
            &runtime,
        );

        assert!(built.commands.iter().any(|c| c.name == "jig:grill"));
        assert!(built.skills.paths.contains_key("jig:grill"));
        assert!(built.extensions.iter().any(|e| {
            e.kind == AcpExtensionKind::Skill
                && e.name == "jig:grill"
                && e.scope == AcpExtensionScope::Plugin
                && e.enabled
        }));
        assert!(built.extensions.iter().any(|e| {
            e.kind == AcpExtensionKind::Plugin && e.name == "jig" && e.enabled && !e.writable
        }));
        assert!(built.extensions.iter().any(|e| {
            e.kind == AcpExtensionKind::Plugin && e.name == "off-plugin" && !e.enabled
        }));
        assert!(!built.commands.iter().any(|c| c.name == "off-plugin:secret"));
        assert!(!built.skills.paths.contains_key("off-plugin:secret"));
        assert!(
            built.skills.descriptions.is_empty(),
            "plugin skills already present in runtime commands should not be duplicated into prompt descriptions"
        );
    }

    #[test]
    fn antigravity_reads_global_and_workspace_skills_manifests_with_filters() {
        let home = tempdir().unwrap();
        let cwd = tempdir().unwrap();
        let shared = tempdir().unwrap();
        let user_dir = home.path().join(".gemini").join("antigravity-cli");
        let config_dir = home.path().join(".gemini").join("config");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(config_dir.join("skills").join("direct-user")).unwrap();
        fs::create_dir_all(shared.path().join("teach")).unwrap();
        fs::create_dir_all(shared.path().join("hidden-by-entry")).unwrap();
        fs::create_dir_all(shared.path().join("hidden-global")).unwrap();
        fs::create_dir_all(cwd.path().join(".claude").join("skills").join("kept")).unwrap();
        fs::create_dir_all(cwd.path().join(".claude").join("skills").join("skipped")).unwrap();
        fs::create_dir_all(cwd.path().join(".agents")).unwrap();

        fs::write(
            config_dir
                .join("skills")
                .join("direct-user")
                .join("SKILL.md"),
            "---\nname: direct-user\ndescription: Direct user skill\n---\nBody",
        )
        .unwrap();
        for (dir, name) in [
            (shared.path().join("teach"), "teach"),
            (shared.path().join("hidden-by-entry"), "hidden-by-entry"),
            (shared.path().join("hidden-global"), "hidden-global"),
            (
                cwd.path().join(".claude").join("skills").join("kept"),
                "kept",
            ),
            (
                cwd.path().join(".claude").join("skills").join("skipped"),
                "skipped",
            ),
        ] {
            fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: Skill {name}\n---\nBody"),
            )
            .unwrap();
        }
        fs::write(
            config_dir.join("skills.json"),
            serde_json::json!({
                "entries": [{
                    "path": shared.path().to_string_lossy().replace('\\', "/"),
                    "exclude": ["hidden-by-entry"]
                }],
                "exclude": ["hidden-global"]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            cwd.path().join(".agents").join("skills.json"),
            r#"{"entries":[{"path":".claude/skills","include_only":["kept"]}]}"#,
        )
        .unwrap();

        let built = build_with_user_dir(
            crate::agent::of(AgentKind::Antigravity),
            cwd.path(),
            Some(&user_dir),
            &ChatCaps::default(),
            &[],
            &[],
            &[],
        );

        let skill_names: Vec<&str> = built
            .extensions
            .iter()
            .filter(|e| e.kind == AcpExtensionKind::Skill && e.enabled)
            .map(|e| e.name.as_str())
            .collect();
        assert!(skill_names.contains(&"direct-user"));
        assert!(skill_names.contains(&"teach"));
        assert!(skill_names.contains(&"kept"));
        assert!(!skill_names.contains(&"hidden-by-entry"));
        assert!(!skill_names.contains(&"hidden-global"));
        assert!(!skill_names.contains(&"skipped"));
        assert!(built.skills.paths.contains_key("teach"));
        assert!(built.skills.paths.contains_key("kept"));
    }
}
