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
