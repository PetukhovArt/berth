#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemote {
    pub host: String,
    pub path: String,
}

impl GitRemote {
    pub fn parse(remote: &str) -> Option<Self> {
        let remote = remote.trim();
        let (host, path) = match remote.split_once("://") {
            Some((_, rest)) => {
                let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
                let path = path.split(['?', '#']).next().unwrap_or("");
                (without_port(without_user(authority)), path)
            }
            None => {
                let (left, path) = remote.split_once(':')?;
                if left.contains('/') {
                    return None;
                }
                let host = without_user(left);
                if host.len() < 2 {
                    return None;
                }
                (host, path)
            }
        };
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path).trim_matches('/');
        if host.is_empty() || path.is_empty() {
            return None;
        }
        Some(Self {
            host: host.to_ascii_lowercase(),
            path: path.to_owned(),
        })
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.host, self.path.to_lowercase())
    }
}

pub fn normalize_git_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.');
    if host.is_empty()
        || host.len() > 253
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

const GITHUB_HOST: &str = "github.com";

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct GitOriginScope {
    pub host: String,
    pub github_owner: Option<String>,
    pub path: String,
}

fn github_owner(value: &str) -> Option<String> {
    if value.contains('.') || value.len() > 39 {
        return None;
    }
    normalize_git_host(value)
}

fn canonical_scope_path(host: &str, path: &str, namespace: bool) -> Option<String> {
    let mut segments = path.split('/');
    if !segments.clone().enumerate().all(|(index, segment)| {
        let segment = if index == 0 && host != GITHUB_HOST {
            match segment.strip_prefix('~') {
                Some(user)
                    if (namespace || path.contains('/'))
                        && user
                            .bytes()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') =>
                {
                    user
                }
                Some(_) => return false,
                None => segment,
            }
        } else {
            segment
        };
        !segment.is_empty()
            && !matches!(segment, "." | "..")
            && segment
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    }) {
        return None;
    }
    if host == GITHUB_HOST {
        github_owner(segments.next()?)?;
        if segments.count() != usize::from(!namespace) {
            return None;
        }
        Some(path.to_ascii_lowercase())
    } else {
        Some(path.to_owned())
    }
}

pub fn normalize_git_scope(value: &str) -> Option<String> {
    let value = value.trim();
    if let Some((host, scope)) = value.split_once('/') {
        let host = normalize_git_host(host)?;
        let (path, namespace) = scope
            .strip_suffix("/*")
            .map_or((scope, false), |path| (path, true));
        let path = canonical_scope_path(&host, path, namespace)?;
        let suffix = if namespace { "/*" } else { "" };
        return Some(format!("{host}/{path}{suffix}"));
    }
    normalize_git_host(value)
}

impl GitOriginScope {
    fn from_remote(remote: GitRemote) -> Option<Self> {
        let host = normalize_git_host(&remote.host)?;
        let host = if host == "ssh.github.com" {
            GITHUB_HOST.into()
        } else {
            host
        };
        let path = canonical_scope_path(&host, &remote.path, false)?;
        let github_owner = if host == GITHUB_HOST {
            Some(path.split_once('/')?.0.to_owned())
        } else {
            None
        };
        Some(Self {
            host,
            github_owner,
            path,
        })
    }

    fn parse(remote: &str) -> Option<Self> {
        let raw = remote.trim();
        if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let (authority, path, has_port, home_relative) =
            if let Some((scheme, rest)) = raw.split_once("://") {
                if !matches!(scheme, "http" | "https" | "ssh" | "git") {
                    return None;
                }
                let (authority, path) = rest.split_once('/')?;
                (authority, path, true, matches!(scheme, "ssh" | "git"))
            } else {
                let (authority, path) = raw.split_once(':')?;
                if authority.contains(['/', '\\']) || authority.len() < 2 {
                    return None;
                }
                (
                    authority,
                    path.strip_prefix('/').unwrap_or(path),
                    false,
                    !path.starts_with('/'),
                )
            };
        let host_port = match authority.rsplit_once('@') {
            Some((user, host)) if !user.is_empty() && !user.contains(['@', '\\', '?', '#']) => host,
            Some(_) => return None,
            None => authority,
        };
        let host = if has_port {
            match host_port.split_once(':') {
                Some((host, port)) => {
                    if port.is_empty()
                        || !port.bytes().all(|c| c.is_ascii_digit())
                        || port.parse::<u16>().ok().filter(|port| *port > 0).is_none()
                    {
                        return None;
                    }
                    host
                }
                None => host_port,
            }
        } else {
            if host_port.len() < 2 {
                return None;
            }
            host_port
        };
        let path = path.strip_suffix('/').unwrap_or(path);
        let path = path.strip_suffix(".git").unwrap_or(path);
        if path.starts_with('~') && !home_relative {
            return None;
        }
        Self::from_remote(GitRemote {
            host: host.into(),
            path: path.into(),
        })
    }

    fn matches_canonical(&self, scope: &str) -> bool {
        let Some((host, path)) = scope.split_once('/') else {
            return scope == self.host;
        };
        host == self.host
            && if let Some(namespace) = path.strip_suffix("/*") {
                self.path
                    .strip_prefix(namespace)
                    .is_some_and(|tail| tail.starts_with('/'))
            } else {
                path == self.path
            }
    }

    pub fn matches(&self, scope: &str) -> bool {
        normalize_git_scope(scope).is_some_and(|scope| self.matches_canonical(&scope))
    }
}

pub fn git_scopes_allow(scopes: Option<&[String]>, origin: Option<&GitOriginScope>) -> bool {
    let Some(scopes) = scopes else {
        return true;
    };
    let Some(origin) = origin else {
        return false;
    };
    let mut allowed = false;
    for scope in scopes {
        let Some(canonical) = normalize_git_scope(scope) else {
            return false;
        };
        allowed |= origin.matches_canonical(&canonical);
    }
    allowed
}

pub fn git_origin_scope(repo: &std::path::Path) -> Option<GitOriginScope> {
    use crate::platform::NoWindow;
    let result = std::process::Command::new("git")
        .current_dir(repo)
        .args(["--git-dir=.git", "remote", "get-url", "origin"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    GitOriginScope::parse(std::str::from_utf8(&result.stdout).ok()?)
}

pub fn remote_key(remote: &str) -> Option<String> {
    GitRemote::parse(remote).map(|r| r.key())
}

fn without_user(authority: &str) -> &str {
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

fn without_port(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split_once(']').map_or(host, |(ip, _)| ip);
    }
    host.split_once(':').map_or(host, |(name, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_owner_is_exact_and_independent_of_login() {
        for raw in [
            "https://github.com/Vipaks/repo.git",
            "git@github.com:VIPAKS/repo.git",
            "ssh://git@ssh.github.com:443/vipaks/repo.git",
        ] {
            let origin = GitOriginScope::from_remote(GitRemote::parse(raw).unwrap()).unwrap();
            assert!(origin.matches("github.com/Vipaks/*"));
            assert!(origin.matches("github.com"));
            assert!(!origin.matches("github.com/vipaks-copy/*"));
            assert!(!origin.matches("github.com/*"));
            assert!(!origin.matches("gitlab.com/vipaks/*"));
        }
        for raw in [
            "https://github.com/Vipaks-other/repo.git",
            "https://github.com/Vipaks/../repo.git",
            "https://gitlab.com/Vipaks/repo.git",
        ] {
            let origin = GitOriginScope::from_remote(GitRemote::parse(raw).unwrap());
            assert!(origin.is_none_or(|origin| !origin.matches("github.com/vipaks/*")));
        }
    }

    #[test]
    fn repository_and_namespace_scopes_use_complete_path_segments() {
        let github = GitOriginScope::from_remote(
            GitRemote::parse("ssh://git@ssh.github.com:443/Team/Repo.git").unwrap(),
        )
        .unwrap();
        assert!(github.matches("github.com/team/repo"));
        assert!(github.matches("github.com/Team/*"));
        assert!(!github.matches("github.com/team/other"));
        assert!(!github.matches("github.com/team-copy/*"));
        for (raw, exact, namespace) in [
            (
                "https://GitLab.example.com/Group/Sub/Repo.git",
                "gitlab.example.com/Group/Sub/Repo",
                "gitlab.example.com/Group/Sub/*",
            ),
            (
                "git@gitlab.example.com:Group/Sub/Future.git",
                "gitlab.example.com/Group/Sub/Future",
                "gitlab.example.com/Group/Sub/*",
            ),
        ] {
            let origin = GitOriginScope::from_remote(GitRemote::parse(raw).unwrap()).unwrap();
            assert!(origin.matches(exact), "{raw}");
            assert!(origin.matches(namespace), "{raw}");
            assert!(origin.matches("gitlab.example.com/Group/*"));
            assert!(!origin.matches("gitlab.example.com/group/*"));
            assert!(!origin.matches("gitlab.example.com/Group/Su/*"));
            assert!(!origin.matches("gitlab.example.com/Group/Sub/Other"));
        }
        let sibling = GitOriginScope::from_remote(
            GitRemote::parse("https://gitlab.example.com/Group/Sub-Other/Repo.git").unwrap(),
        )
        .unwrap();
        assert!(!sibling.matches("gitlab.example.com/Group/Sub/*"));
    }

    #[test]
    fn scopes_are_canonical_and_reject_ambiguous_path_syntax() {
        for (raw, expected) in [
            (" GitHub.COM/Owner/Repo ", "github.com/owner/repo"),
            (
                "GitLab.EXAMPLE.com./Group/Sub/Repo",
                "gitlab.example.com/Group/Sub/Repo",
            ),
            (
                "GitLab.EXAMPLE.com/Group/Sub/*",
                "gitlab.example.com/Group/Sub/*",
            ),
            ("github.com/Owner/*", "github.com/owner/*"),
        ] {
            assert_eq!(normalize_git_scope(raw).as_deref(), Some(expected));
            assert_eq!(normalize_git_scope(expected).as_deref(), Some(expected));
        }
        for invalid in [
            "host.com/*",
            "host.com/Group//Repo",
            "host.com/Group/../Repo",
            "host.com/Group/%2e%2e/Repo",
            "host.com/Group/*/Repo",
            "host.com/Group/Repo/",
            "https://host.com/Group/Repo",
            "host.com:443/Group/Repo",
            "host.com/Group/Repo?x",
            "github.com/owner/subgroup/*",
            "github.com/owner",
            "github.com/owner/repo/extra",
        ] {
            assert!(normalize_git_scope(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn restricted_origins_reject_non_remote_and_ambiguous_paths() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "-q"]);
        assert!(git_origin_scope(dir.path()).is_none());
        git(&[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.com/Group/Sub/Repo.git",
        ]);
        let nested = dir.path().join("not-a-checkout");
        std::fs::create_dir(&nested).unwrap();
        assert!(git_origin_scope(&nested).is_none());
        for raw in [
            "https://GitHub.com/Owner/Repo.git",
            "git@github.com:Owner/Repo.git",
            "ssh://git@ssh.github.com:443/OWNER/REPO.git/",
        ] {
            git(&["remote", "set-url", "origin", raw]);
            let origin = git_origin_scope(dir.path()).unwrap();
            assert_eq!(origin.path, "owner/repo");
            assert!(origin.matches("github.com/owner/repo"));
        }
        for raw in [
            "https://gitlab.example.com:8443/Group/Sub/Repo.git",
            "git@gitlab.example.com:Group/Sub/Repo.git",
            "ssh://git@gitlab.example.com:2222/Group/Sub/Repo.git/",
        ] {
            git(&["remote", "set-url", "origin", raw]);
            let origin = git_origin_scope(dir.path()).unwrap();
            assert_eq!(origin.path, "Group/Sub/Repo");
            assert!(origin.matches("gitlab.example.com/Group/Sub/Repo"));
        }
        for invalid in [
            "https://gitlab.example.com/Group/../Repo.git",
            "https://gitlab.example.com/Group//Repo.git",
            "https://gitlab.example.com/Group/%2e%2e/Repo.git",
            "https://gitlab.example.com:bad/Group/Repo.git",
            "https://github.com/owner/repo/extra.git",
            "file:///srv/git/repo.git",
            "C:/tmp/repo",
            "../local.git",
        ] {
            git(&["remote", "set-url", "origin", invalid]);
            assert!(git_origin_scope(dir.path()).is_none(), "{invalid}");
        }
    }

    #[test]
    fn home_relative_git_origins_keep_legacy_host_and_exact_project_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&[
            "remote",
            "add",
            "origin",
            "ssh://git@git.example.test/~User/Repo.git",
        ]);
        for raw in [
            "ssh://git@git.example.test/~User/Repo.git",
            "git://git.example.test/~User/Repo.git",
            "git@git.example.test:~User/Repo.git",
        ] {
            git(&["remote", "set-url", "origin", raw]);
            let origin = git_origin_scope(dir.path());
            let legacy = ["git.example.test".to_owned()];
            assert!(
                git_scopes_allow(Some(&legacy), origin.as_ref()),
                "legacy host denied for {raw}"
            );
            let origin = origin.unwrap();
            assert_eq!(origin.path, "~User/Repo");
            assert!(origin.matches("git.example.test/~User/Repo"));
            assert!(origin.matches("git.example.test/~User/*"));
            assert!(!origin.matches("git.example.test/~user/Repo"));
            assert!(!origin.matches("git.example.test/~User/Other"));
        }
        for raw in [
            "https://git.example.test/~User/Repo.git",
            "ssh://git@git.example.test/Group/~User/Repo.git",
            "ssh://git@git.example.test/~User/../Repo.git",
            "ssh://git@git.example.test/~User/%2e%2e/Repo.git",
            "ssh://git@git.example.test/~/Repo.git",
            "git@git.example.test:/~User/Repo.git",
            "ssh://git@git.example.test/~User",
            "ssh://git@git.example.test/~../Repo.git",
            "ssh://git@github.com/~User/Repo.git",
        ] {
            git(&["remote", "set-url", "origin", raw]);
            assert!(git_origin_scope(dir.path()).is_none(), "{raw}");
        }
        for invalid in [
            "git.example.test/Group/~User/Repo",
            "git.example.test/~User/../Repo",
            "git.example.test/~User/%2e%2e/Repo",
            "git.example.test/~/Repo",
            "github.com/~User/Repo",
        ] {
            assert!(normalize_git_scope(invalid).is_none(), "{invalid}");
        }
    }
    #[test]
    fn exact_git_host_does_not_accept_urls_or_wildcards() {
        assert_eq!(
            normalize_git_host(" Git.Vipaks.Local. ").as_deref(),
            Some("git.vipaks.local")
        );
        for invalid in [
            "",
            "*.vipaks.local",
            "https://git.vipaks.local",
            "git.vipaks.local:443",
            "bad..local",
            "foo@vipaks.local",
        ] {
            assert!(normalize_git_host(invalid).is_none());
        }
    }

    #[test]
    fn every_form_of_one_repo_gives_one_key() {
        for remote in [
            "git@GitLab.example.com:Group/Sub/Repo.git",
            "ssh://git@gitlab.example.com:2222/group/sub/repo",
            "ssh://gitlab.example.com/group/sub/repo.git/",
            "https://gitlab.example.com/group/sub/repo.git",
            "https://user@gitlab.example.com/group/sub/repo",
            "https://user:secret@gitlab.example.com:8443/group/sub/repo/\n",
            "git://gitlab.example.com/group/sub/repo.git",
        ] {
            assert_eq!(
                remote_key(remote).as_deref(),
                Some("gitlab.example.com/group/sub/repo"),
                "{remote}"
            );
        }
    }

    #[test]
    fn parse_keeps_the_path_as_the_remote_spells_it() {
        assert_eq!(
            GitRemote::parse("git@GitHub.com:Owner/Repo.git"),
            Some(GitRemote {
                host: "github.com".into(),
                path: "Owner/Repo".into(),
            })
        );
    }

    #[test]
    fn different_repos_keep_different_keys() {
        assert_ne!(
            remote_key("git@host.com:group/repo.git"),
            remote_key("git@host.com:group/other.git")
        );
        assert_ne!(
            remote_key("git@host.com:group/repo.git"),
            remote_key("git@other.com:group/repo.git")
        );
    }

    #[test]
    fn a_local_path_or_a_bare_host_names_no_repo() {
        for remote in [
            "",
            "/srv/git/repo.git",
            "C:\\src\\repo",
            "C:/src/repo",
            "./dir:with/colon",
            "file:///srv/git/repo.git",
            "https://host.com/",
            "git@host.com:",
        ] {
            assert_eq!(remote_key(remote), None, "{remote}");
        }
    }

    #[test]
    fn an_ipv6_host_drops_its_port() {
        assert_eq!(
            remote_key("ssh://git@[::1]:2222/group/repo.git").as_deref(),
            Some("::1/group/repo")
        );
    }
}
