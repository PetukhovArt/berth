#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ask {
    Help,
    Reset,
    Take(String),
    Issue(String),
    Talk,
}

pub(crate) const HELP: &str = "This Channel is the front door of the project. Write a question and the foreman answers. A message that names a taken issue (`#12`, `owner/repo#12` or its link) goes to that issue's run. Commands:\n/issue <text>: draft an issue in the bound tracker, shown as a card first\n/take <key>: hand an existing issue to the factory\n/new: start the foreman afresh\n/help: this list";

pub(crate) fn ask(text: &str) -> Ask {
    let text = text.trim();
    let Some(command) = text.strip_prefix('/') else {
        return Ask::Talk;
    };
    let (name, rest) = command
        .split_once(char::is_whitespace)
        .map_or((command, ""), |(n, r)| (n, r.trim()));
    match (name, rest) {
        ("help", _) => Ask::Help,
        ("new", _) => Ask::Reset,
        ("take", key) if !key.is_empty() => Ask::Take(key.to_owned()),
        ("issue", text) if !text.is_empty() => Ask::Issue(text.to_owned()),
        _ => Ask::Help,
    }
}

fn is_project(text: &str) -> bool {
    let mut parts = text.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

pub(crate) fn named_keys(text: &str, tracker: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "(),;<>\"'`".contains(c)) {
        let word = word.trim_end_matches(['.', ':', '!', '?']);
        let key = if let Some(rest) = word.split_once("github.com/").map(|(_, r)| r) {
            let parts: Vec<&str> = rest.split('/').collect();
            match parts.as_slice() {
                [owner, repo, "issues" | "pull", number, ..]
                    if number.chars().all(|c| c.is_ascii_digit()) && !number.is_empty() =>
                {
                    Some(format!("{owner}/{repo}#{number}"))
                }
                _ => None,
            }
        } else if let Some((project, number)) = word.rsplit_once('#') {
            let digits = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
            match project {
                "" if digits && !tracker.is_empty() => Some(format!("{tracker}#{number}")),
                p if digits && is_project(p) => Some(format!("{p}#{number}")),
                _ => None,
            }
        } else {
            None
        };
        if let Some(key) = key.filter(|k| !keys.contains(k)) {
            keys.push(key);
        }
    }
    keys
}

pub(crate) fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= 80 {
        return line.to_owned();
    }
    let cut: String = line.chars().take(77).collect();
    format!("{}...", cut.trim_end())
}

pub(crate) fn project_for<'a>(
    channel_project: &str,
    candidates: &'a [String],
) -> Option<(&'a str, &'static str)> {
    if let [only] = candidates {
        return Some((only, "it is the only project of this Workspace's tracker"));
    }
    let wanted = channel_project.to_lowercase();
    candidates
        .iter()
        .find(|c| c.rsplit('/').next().unwrap_or(c).to_lowercase() == wanted)
        .map(|c| (c.as_str(), "it has the name of this Channel's project"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_and_anything_else_is_talk() {
        assert_eq!(
            ask("/issue  fix the login\nmore"),
            Ask::Issue("fix the login\nmore".into())
        );
        assert_eq!(ask("/take #12"), Ask::Take("#12".into()));
        assert_eq!(ask("/new"), Ask::Reset);
        assert_eq!(
            ask("/take"),
            Ask::Help,
            "a command without its argument shows the help"
        );
        assert_eq!(ask("/whatever"), Ask::Help);
        assert_eq!(ask("why is the build slow?"), Ask::Talk);
    }

    #[test]
    fn keys_come_from_full_keys_bare_numbers_and_links() {
        let text = "see #12, org/app#3 and https://github.com/org/web/pull/7/files; not a#b or #x";
        assert_eq!(
            named_keys(text, "org/app"),
            vec!["org/app#12", "org/app#3", "org/web#7"]
        );
        assert!(
            named_keys("#12", "").is_empty(),
            "a bare number needs a tracker"
        );
    }

    #[test]
    fn the_project_is_clear_when_it_is_the_only_one_or_named_like_the_channel() {
        let one = vec!["org/app".to_owned()];
        let two = vec!["org/app".to_owned(), "org/web".to_owned()];
        assert_eq!(project_for("anything", &one).map(|p| p.0), Some("org/app"));
        assert_eq!(project_for("Web", &two).map(|p| p.0), Some("org/web"));
        assert_eq!(project_for("docs", &two), None);
    }
}
