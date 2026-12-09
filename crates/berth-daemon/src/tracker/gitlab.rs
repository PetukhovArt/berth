use anyhow::{bail, Context, Result};
use berth_core::tracker::{LinkKind, TrackerComment, TrackerIssue};
use reqwest::{Method, RequestBuilder};
use serde_json::{json, Value};

use super::github::Seen;

const PAGE: &str = "100";
const SEARCH_PAGE: &str = "50";
const LABEL_COLOR: &str = "#5319e7";

pub(crate) struct Gitlab {
    http: reqwest::Client,
    api: String,
    token: String,
}

impl Gitlab {
    pub(crate) fn new(api: &str, token: String) -> Result<Gitlab> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("berth/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Gitlab {
            http,
            api: api.trim_end_matches('/').to_owned(),
            token,
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.api))
            .header("PRIVATE-TOKEN", &self.token)
    }

    async fn send(&self, request: RequestBuilder) -> Result<Value> {
        let response = request.send().await.context("GitLab did not answer")?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    let m = if v["message"].is_null() {
                        &v["error"]
                    } else {
                        &v["message"]
                    };
                    m.as_str()
                        .map(str::to_owned)
                        .or_else(|| (!m.is_null()).then(|| m.to_string()))
                })
                .unwrap_or(text);
            bail!("GitLab answered {status}: {message}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub(crate) async fn read(&self, path: &str) -> Result<Value> {
        self.get(path).await
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn write(&self, method: Method, path: &str, body: Value) -> Result<Value> {
        self.send(self.request(method, path).json(&body)).await
    }

    fn issue_path(project: &str, number: u64) -> String {
        format!("/projects/{}/issues/{number}", encode(project))
    }

    pub(crate) async fn issue(&self, project: &str, number: u64) -> Result<TrackerIssue> {
        let raw = self.get(&Self::issue_path(project, number)).await?;
        let notes = self
            .get(&format!(
                "{}/notes?sort=asc&order_by=created_at&per_page={PAGE}",
                Self::issue_path(project, number)
            ))
            .await?;
        let mut issue = to_issue(project, &raw);
        issue.comments = notes
            .as_array()
            .into_iter()
            .flatten()
            .filter(|note| note["system"] != true)
            .map(to_comment)
            .collect();
        Ok(issue)
    }

    pub(crate) async fn search(&self, project: &str, query: &str) -> Result<Vec<TrackerIssue>> {
        let mut params: Vec<(&str, String)> = vec![("per_page", SEARCH_PAGE.to_owned())];
        let mut labels = Vec::new();
        let mut words = Vec::new();
        for word in query.split_whitespace() {
            match word {
                "is:open" => params.push(("state", "opened".to_owned())),
                "is:closed" => params.push(("state", "closed".to_owned())),
                "is:issue" => {}
                _ => match word.strip_prefix("label:") {
                    Some(label) => labels.push(label.trim_matches('"').to_owned()),
                    None => words.push(word),
                },
            }
        }
        if !labels.is_empty() {
            params.push(("labels", labels.join(",")));
        }
        if !words.is_empty() {
            params.push(("search", words.join(" ")));
        }
        let request = self
            .request(
                Method::GET,
                &format!("/projects/{}/issues", encode(project)),
            )
            .query(&params);
        let found = self.send(request).await?;
        Ok(found
            .as_array()
            .map(|all| all.iter().map(|raw| to_issue(project, raw)).collect())
            .unwrap_or_default())
    }

    pub(crate) async fn create(
        &self,
        project: &str,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<(TrackerIssue, u64)> {
        let raw = self
            .write(
                Method::POST,
                &format!("/projects/{}/issues", encode(project)),
                json!({ "title": title, "description": body, "labels": labels.join(",") }),
            )
            .await?;
        let iid = raw["iid"]
            .as_u64()
            .context("GitLab returned no issue iid")?;
        Ok((to_issue(project, &raw), iid))
    }

    pub(crate) async fn link(
        &self,
        project: &str,
        number: u64,
        other: (&str, u64),
        kind: LinkKind,
    ) -> Result<()> {
        let link_type = match kind {
            LinkKind::Parent => "relates_to",
            LinkKind::BlockedBy => "is_blocked_by",
        };
        self.write(
            Method::POST,
            &format!("{}/links", Self::issue_path(project, number)),
            json!({
                "target_project_id": other.0,
                "target_issue_iid": other.1,
                "link_type": link_type,
            }),
        )
        .await
        .with_context(|| match kind {
            LinkKind::BlockedBy => "a blocking link needs a GitLab tier that has one".to_owned(),
            LinkKind::Parent => "GitLab refused the link".to_owned(),
        })?;
        Ok(())
    }

    pub(crate) async fn open_blockers(
        &self,
        project: &str,
        _number: u64,
        body: &str,
    ) -> Result<Vec<String>> {
        let mut open = Vec::new();
        for key in super::split::blockers_in(body) {
            let Some((other, number)) = key.rsplit_once('#') else {
                continue;
            };
            let other = if other.is_empty() { project } else { other };
            let Ok(number) = number.trim().parse::<u64>() else {
                continue;
            };
            let raw = self.get(&Self::issue_path(other, number)).await?;
            if raw["state"] == "opened" {
                open.push(key);
            }
        }
        Ok(open)
    }

    pub(crate) async fn comment(&self, project: &str, number: u64, body: &str) -> Result<String> {
        let raw = self
            .write(
                Method::POST,
                &format!("{}/notes", Self::issue_path(project, number)),
                json!({ "body": body }),
            )
            .await?;
        let issue = self.get(&Self::issue_path(project, number)).await?;
        let page = issue["web_url"].as_str().unwrap_or_default();
        Ok(format!(
            "{page}#note_{}",
            raw["id"].as_u64().unwrap_or_default()
        ))
    }

    pub(crate) async fn label(
        &self,
        project: &str,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>> {
        let raw = self
            .write(
                Method::PUT,
                &Self::issue_path(project, number),
                json!({ "add_labels": add.join(","), "remove_labels": remove.join(",") }),
            )
            .await?;
        Ok(names(&raw["labels"]))
    }

    pub(crate) async fn seen_issue(&self, project: &str, number: u64) -> Result<Seen> {
        let raw = self.get(&Self::issue_path(project, number)).await?;
        Ok(seen(project, &raw))
    }

    pub(crate) async fn login(&self) -> Result<String> {
        let me = self.get("/user").await?;
        Ok(me["username"].as_str().unwrap_or_default().to_owned())
    }

    pub(crate) async fn ensure_label(&self, project: &str, label: &str) -> Result<()> {
        let path = format!("/projects/{}/labels/{}", encode(project), encode(label));
        if self.get(&path).await.is_ok() {
            return Ok(());
        }
        self.write(
            Method::POST,
            &format!("/projects/{}/labels", encode(project)),
            json!({ "name": label, "color": LABEL_COLOR, "description": "Handed to the berth factory" }),
        )
        .await?;
        Ok(())
    }

    async fn issues(&self, project: &str, params: &[(&str, &str)]) -> Result<Vec<Seen>> {
        let request = self
            .request(
                Method::GET,
                &format!("/projects/{}/issues", encode(project)),
            )
            .query(params)
            .query(&[("per_page", PAGE)]);
        let found = self.send(request).await?;
        Ok(found
            .as_array()
            .map(|all| all.iter().map(|raw| seen(project, raw)).collect())
            .unwrap_or_default())
    }

    pub(crate) async fn labeled(&self, project: &str, label: &str) -> Result<Vec<Seen>> {
        self.issues(project, &[("labels", label), ("state", "opened")])
            .await
    }

    pub(crate) async fn changed_since(&self, project: &str, since: &str) -> Result<Vec<Seen>> {
        self.issues(project, &[("updated_after", since), ("state", "all")])
            .await
    }

    pub(crate) async fn labeler(
        &self,
        project: &str,
        number: u64,
        label: &str,
    ) -> Result<Option<super::driver::Labeling>> {
        let events = self
            .get(&format!(
                "{}/resource_label_events?per_page={PAGE}",
                Self::issue_path(project, number)
            ))
            .await?;
        Ok(events
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|e| e["action"] == "add" && e["label"]["name"] == label)
            .map(|e| super::driver::Labeling::of(&e["user"]["username"], &e["created_at"])))
    }

    #[cfg(test)]
    pub(crate) async fn remove_note(&self, project: &str, number: u64, url: &str) -> Result<()> {
        let id = url
            .rsplit_once("#note_")
            .map(|(_, id)| id)
            .unwrap_or_default();
        self.send(self.request(
            Method::DELETE,
            &format!("{}/notes/{id}", Self::issue_path(project, number)),
        ))
        .await
        .map(|_| ())
    }

    #[cfg(test)]
    pub(crate) async fn has_label(&self, project: &str, label: &str) -> bool {
        let path = format!("/projects/{}/labels/{}", encode(project), encode(label));
        self.get(&path).await.is_ok()
    }

    #[cfg(test)]
    pub(crate) async fn remove_label(&self, project: &str, label: &str) -> Result<()> {
        self.send(self.request(
            Method::DELETE,
            &format!("/projects/{}/labels/{}", encode(project), encode(label)),
        ))
        .await
        .map(|_| ())
    }
}

pub(crate) fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn names(labels: &Value) -> Vec<String> {
    labels
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|l| l.as_str().or_else(|| l["name"].as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn state_of(raw: &Value) -> String {
    match raw["state"].as_str().unwrap_or_default() {
        "opened" => "open".to_owned(),
        other => other.to_owned(),
    }
}

fn to_issue(project: &str, raw: &Value) -> TrackerIssue {
    let text = |key: &str| raw[key].as_str().unwrap_or_default().to_owned();
    TrackerIssue {
        key: format!("{project}#{}", raw["iid"].as_u64().unwrap_or_default()),
        title: text("title"),
        state: state_of(raw),
        body: text("description"),
        url: text("web_url"),
        labels: names(&raw["labels"]),
        comments: Vec::new(),
    }
}

fn seen(project: &str, raw: &Value) -> Seen {
    Seen {
        issue: to_issue(project, raw),
        comments: raw["user_notes_count"].as_u64().unwrap_or_default(),
        updated_at: raw["updated_at"].as_str().unwrap_or_default().to_owned(),
    }
}

fn to_comment(raw: &Value) -> TrackerComment {
    TrackerComment {
        author: raw["author"]["username"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        body: raw["body"].as_str().unwrap_or_default().to_owned(),
        at: raw["created_at"].as_str().unwrap_or_default().to_owned(),
    }
}
