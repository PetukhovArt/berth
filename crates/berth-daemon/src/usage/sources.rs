use super::{agent, AgentKind, AgentTranscript, HistoryRoot, Meter};
use berth_core::{codex_profiles, paths};
use std::path::{Path, PathBuf};

impl Meter {
    pub(crate) fn home(&self, kind: AgentKind, provider: Option<&str>) -> Option<PathBuf> {
        let id = provider.unwrap_or(kind.as_str());
        if AgentKind::of_provider(id) != kind {
            return None;
        }
        let home = if id == kind.as_str() {
            (agent::of(kind).catalog.user_dir)()?
        } else {
            (self.profile_home)(id)?
        };
        home.is_absolute().then_some(home)
    }
}

fn directories(path: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|item| item.file_type().is_ok_and(|t| t.is_dir()))
        .map(|item| item.path())
}

pub(super) fn claude(source: &AgentTranscript, sid: &str) -> Option<PathBuf> {
    let projects = source.home.join("projects");
    let file = format!("{sid}.jsonl");
    if let Some(hint) = source.hinted.as_ref().filter(|p| {
        p.file_name().is_some_and(|s| s == file.as_str()) && p.starts_with(&projects) && p.is_file()
    }) {
        return Some(hint.clone());
    }
    let slug = crate::orphans::slug(&paths::canonical_or_raw(&source.cwd));
    let local = projects.join(slug).join(file);
    if local.is_file() {
        return Some(local);
    }
    crate::orphans::find_transcript_under(&projects, sid)
}

pub(super) fn antigravity(source: &AgentTranscript, sid: &str) -> Option<PathBuf> {
    agent::antigravity::session::find_in(&source.home, sid)
}

pub(super) fn codex(source: &AgentTranscript, sid: &str) -> Option<PathBuf> {
    let sessions = source.home.join("sessions");
    let suffix = format!("-{sid}.jsonl");
    let matches = |p: &Path| {
        p.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix))
    };
    if let Some(hint) = source
        .hinted
        .as_ref()
        .filter(|p| p.starts_with(&sessions) && matches(p) && p.is_file())
    {
        return Some(hint.clone());
    }
    for day in directories(&sessions)
        .flat_map(|year| directories(&year))
        .flat_map(|month| directories(&month))
    {
        let Some(files) = std::fs::read_dir(day).ok() else {
            continue;
        };
        if let Some(file) = files
            .flatten()
            .map(|f| f.path())
            .find(|p| matches(p) && p.is_file())
        {
            return Some(file);
        }
    }
    None
}

pub(super) fn grok(source: &AgentTranscript, sid: &str) -> Option<PathBuf> {
    std::fs::read_dir(source.home.join("sessions"))
        .ok()?
        .flatten()
        .map(|f| f.path())
        .map(|project| project.join(sid).join("usage.json"))
        .find(|path| path.is_file())
}

pub(super) fn scoped(meter: &Meter, source: &AgentTranscript, path: &Path) -> Option<PathBuf> {
    let home = &source.home;
    let profile = source.profile.as_deref();
    if let Some(id) = profile {
        let data = paths::data_dir();
        let base = data.canonicalize().ok()?;
        if (meter.profile_home)(id)?.as_path() != home
            || home.canonicalize().ok()? != base.join(home.strip_prefix(&data).ok()?)
        {
            return None;
        }
    }
    let root = match meter.root {
        HistoryRoot::SharedSessions => home.join("sessions"),
        _ if profile.is_some() => home.clone(),
        HistoryRoot::Synced(name) => home.join(name),
        HistoryRoot::Project => path.parent()?.parent()?.to_owned(),
    };
    let base = root.canonicalize().ok()?;
    if matches!(meter.root, HistoryRoot::SharedSessions) && profile.is_some() {
        let shared = codex_profiles::default_home()?
            .join("sessions")
            .canonicalize()
            .ok()?;
        if shared != base {
            return None;
        }
    }
    if base.components().any(|part| {
        part.as_os_str()
            .to_str()
            .is_some_and(|s| AgentKind::is_named_profile(s) && Some(s) != profile)
    }) {
        return None;
    }
    let actual = path.canonicalize().ok()?;
    let suffix = path.strip_prefix(&root).ok()?;
    (actual == base.join(suffix) && actual.is_file()).then_some(actual)
}

pub(super) fn approved_path(agent: &AgentTranscript, session_id: &str) -> Option<PathBuf> {
    if !super::valid_id(session_id) {
        return None;
    }
    let projects = agent.home.join("projects");
    let root = projects.as_path();
    if let Some(hint) = agent.hinted.as_deref() {
        if let Some(path) = inside(root, hint, session_id) {
            return Some(path);
        }
    }
    let slug = crate::orphans::slug(&berth_core::paths::canonical_or_raw(&agent.cwd));
    inside(
        root,
        &root.join(slug).join(format!("{session_id}.jsonl")),
        session_id,
    )
}

fn inside(root: &Path, path: &Path, session: &str) -> Option<PathBuf> {
    let canonical = root.canonicalize().ok()?;
    let parent = path.parent()?.parent()?;
    if parent != root && parent != canonical && parent != berth_core::paths::canonical_or_raw(root)
    {
        return None;
    }
    let root = canonical;
    let path = path.canonicalize().ok()?;
    (path.parent()?.parent()? == root
        && path.file_name()? == std::ffi::OsStr::new(&format!("{session}.jsonl"))
        && path.is_file())
    .then_some(path)
}
