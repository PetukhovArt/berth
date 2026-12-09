use anyhow::{bail, Context, Result};
use berth_core::tracker::{LinkKind, TrackerComment, TrackerIssue};
use reqwest::{Method, RequestBuilder};
use serde_json::{json, Value};

use super::github::Seen;

const FIELDS: &str = "summary,status,description,labels,comment,updated,issuelinks";
const PAGE: u64 = 100;
const SEARCH_PAGE: u64 = 50;
const BLOCKS: &str = "Blocks";
const PARENT_LINKS: [&str; 2] = ["Parent-Child", "Relates"];
const TASK_TYPE: &str = "Task";
pub(crate) const LABELS_HIDDEN: &str = "labels are hidden on this Jira project's screens";

pub(crate) enum JiraAuth {
    Token(String),
    Basic { email: String, token: String },
}

pub(crate) struct Jira {
    http: reqwest::Client,
    api: String,
    auth: JiraAuth,
}

impl Jira {
    pub(crate) fn new(api: &str, auth: JiraAuth) -> Result<Jira> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("berth/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Jira {
            http,
            api: api.trim_end_matches('/').to_owned(),
            auth,
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.http.request(method, format!("{}{path}", self.api));
        match &self.auth {
            JiraAuth::Token(token) => request.bearer_auth(token),
            JiraAuth::Basic { email, token } => request.basic_auth(email, Some(token)),
        }
    }

    async fn send(&self, request: RequestBuilder) -> Result<Value> {
        let response = request.send().await.context("Jira did not answer")?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
            let messages: Vec<String> = body["errorMessages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .chain(
                    body["errors"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(field, m)| format!("{field}: {}", m.as_str().unwrap_or_default())),
                )
                .collect();
            let message = if messages.is_empty() {
                text
            } else {
                messages.join("; ")
            };
            if body["errors"]["labels"].is_string() {
                bail!("{LABELS_HIDDEN}: Jira answered {status}: {message}");
            }
            bail!("Jira answered {status}: {message}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn write(&self, method: Method, path: &str, body: Value) -> Result<Value> {
        self.send(self.request(method, path).json(&body)).await
    }

    fn browse(&self, key: &str) -> String {
        let site = self.api.trim_end_matches("/rest/api/2");
        format!("{site}/browse/{key}")
    }

    fn key(project: &str, number: u64) -> String {
        format!("{project}-{number}")
    }

    async fn raw(&self, key: &str, extra: &str) -> Result<Value> {
        self.get(&format!("/issue/{key}?fields={FIELDS}{extra}"))
            .await
    }

    fn to_issue(&self, raw: &Value) -> TrackerIssue {
        let fields = &raw["fields"];
        let key = raw["key"].as_str().unwrap_or_default().to_owned();
        TrackerIssue {
            url: self.browse(&key),
            key,
            title: fields["summary"].as_str().unwrap_or_default().to_owned(),
            state: state_of(fields),
            body: fields["description"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            labels: fields["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect(),
            comments: Vec::new(),
        }
    }

    fn seen(&self, raw: &Value) -> Seen {
        Seen {
            issue: self.to_issue(raw),
            comments: raw["fields"]["comment"]["total"]
                .as_u64()
                .unwrap_or_default(),
            updated_at: raw["fields"]["updated"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    pub(crate) async fn issue(&self, project: &str, number: u64) -> Result<TrackerIssue> {
        let raw = self.raw(&Self::key(project, number), "").await?;
        let mut issue = self.to_issue(&raw);
        issue.comments = raw["fields"]["comment"]["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(to_comment)
            .collect();
        Ok(issue)
    }

    async fn jql(&self, jql: &str, max: u64) -> Result<Vec<Value>> {
        let found = self
            .write(
                Method::POST,
                "/search",
                json!({ "jql": jql, "maxResults": max, "fields": FIELDS.split(',').collect::<Vec<_>>() }),
            )
            .await?;
        Ok(found["issues"].as_array().cloned().unwrap_or_default())
    }

    pub(crate) async fn search(&self, project: &str, query: &str) -> Result<Vec<TrackerIssue>> {
        let found = self.jql(&search_jql(project, query), SEARCH_PAGE).await?;
        Ok(found.iter().map(|raw| self.to_issue(raw)).collect())
    }

    async fn task_type(&self, project: &str) -> Result<Value> {
        let types = self
            .get(&format!("/issue/createmeta/{project}/issuetypes"))
            .await?;
        let all = types["values"].as_array().cloned().unwrap_or_default();
        let task = all
            .iter()
            .find(|t| t["name"] == TASK_TYPE)
            .or_else(|| all.iter().find(|t| t["subtask"] != true))
            .context("this Jira project has no issue type berth can create")?;
        Ok(json!({ "id": task["id"] }))
    }

    pub(crate) async fn create(
        &self,
        project: &str,
        title: &str,
        body: &str,
        labels: &[String],
    ) -> Result<(TrackerIssue, u64)> {
        let issuetype = self.task_type(project).await?;
        let made = self
            .write(
                Method::POST,
                "/issue",
                json!({ "fields": {
                    "project": { "key": project },
                    "summary": title,
                    "description": body,
                    "issuetype": issuetype,
                    "labels": labels,
                } }),
            )
            .await?;
        let key = made["key"].as_str().context("Jira returned no issue key")?;
        let number = berth_core::tracker::split_issue_key(key)
            .map(|(_, n)| n)
            .context("Jira returned a key with no number")?;
        let raw = self.raw(key, "").await?;
        Ok((self.to_issue(&raw), number))
    }

    async fn link_types(&self) -> Result<Vec<String>> {
        let types = self.get("/issueLinkType").await?;
        Ok(types["issueLinkTypes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(str::to_owned))
            .collect())
    }

    pub(crate) async fn link(
        &self,
        project: &str,
        number: u64,
        other: (&str, u64),
        kind: LinkKind,
    ) -> Result<()> {
        let types = self.link_types().await?;
        let this = Self::key(project, number);
        let that = Self::key(other.0, other.1);
        let (name, subject, object) = match kind {
            LinkKind::Parent => {
                let name = PARENT_LINKS
                    .iter()
                    .find(|n| types.iter().any(|t| t == *n))
                    .context("this Jira has neither a Parent-Child nor a Relates link type")?;
                (*name, this, that)
            }
            LinkKind::BlockedBy => {
                if !types.iter().any(|t| t == BLOCKS) {
                    bail!("this Jira has no Blocks link type");
                }
                (BLOCKS, that, this)
            }
        };
        self.write(
            Method::POST,
            "/issueLink",
            json!({
                "type": { "name": name },
                "inwardIssue": { "key": subject },
                "outwardIssue": { "key": object },
            }),
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn blocking_links(&self) -> Result<bool> {
        Ok(self.link_types().await?.iter().any(|t| t == BLOCKS))
    }

    pub(crate) async fn open_blockers(
        &self,
        project: &str,
        number: u64,
        body: &str,
    ) -> Result<Vec<String>> {
        let raw = self.raw(&Self::key(project, number), "").await?;
        let mut open: Vec<String> = raw["fields"]["issuelinks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|link| link["type"]["name"] == BLOCKS)
            .filter_map(|link| link.get("inwardIssue"))
            .filter(|issue| state_of(&issue["fields"]) == "open")
            .filter_map(|issue| issue["key"].as_str().map(str::to_owned))
            .collect();
        for key in super::split::blockers_in(body) {
            if open.contains(&key) {
                continue;
            }
            let raw = self.raw(&key, "").await?;
            if state_of(&raw["fields"]) == "open" {
                open.push(key);
            }
        }
        Ok(open)
    }

    pub(crate) async fn comment(&self, project: &str, number: u64, body: &str) -> Result<String> {
        let key = Self::key(project, number);
        let raw = self
            .write(
                Method::POST,
                &format!("/issue/{key}/comment"),
                json!({ "body": body }),
            )
            .await?;
        let id = raw["id"].as_str().unwrap_or_default();
        Ok(format!("{}?focusedCommentId={id}", self.browse(&key)))
    }

    pub(crate) async fn label(
        &self,
        project: &str,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>> {
        let key = Self::key(project, number);
        let changes: Vec<Value> = add
            .iter()
            .map(|l| json!({ "add": l }))
            .chain(remove.iter().map(|l| json!({ "remove": l })))
            .collect();
        if !changes.is_empty() {
            self.write(
                Method::PUT,
                &format!("/issue/{key}"),
                json!({ "update": { "labels": changes } }),
            )
            .await?;
        }
        Ok(self.to_issue(&self.raw(&key, "").await?).labels)
    }

    pub(crate) async fn seen_issue(&self, project: &str, number: u64) -> Result<Seen> {
        Ok(self.seen(&self.raw(&Self::key(project, number), "").await?))
    }

    pub(crate) async fn login(&self) -> Result<String> {
        let me = self.get("/myself").await?;
        Ok(me["name"]
            .as_str()
            .or_else(|| me["accountId"].as_str())
            .unwrap_or_default()
            .to_owned())
    }

    pub(crate) async fn labeled(&self, project: &str, label: &str) -> Result<Vec<Seen>> {
        let jql = format!(
            "project = {} AND labels = {} AND statusCategory != Done",
            quote(project),
            quote(label)
        );
        let found = self.jql(&jql, PAGE).await?;
        Ok(found.iter().map(|raw| self.seen(raw)).collect())
    }

    pub(crate) async fn changed_since(&self, project: &str, since: &str) -> Result<Vec<Seen>> {
        let Some(at) = unix_seconds(since) else {
            bail!("`{since}` is not a time Jira reads");
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(at);
        let minutes = (now - at).max(0) / 60 + 2;
        let jql = format!(
            "project = {} AND updated >= -{minutes}m ORDER BY updated ASC",
            quote(project)
        );
        let found = self.jql(&jql, PAGE).await?;
        Ok(found.iter().map(|raw| self.seen(raw)).collect())
    }

    pub(crate) async fn labeler(
        &self,
        project: &str,
        number: u64,
        label: &str,
    ) -> Result<Option<super::driver::Labeling>> {
        let raw = self
            .get(&format!(
                "/issue/{}?fields=labels&expand=changelog",
                Self::key(project, number)
            ))
            .await?;
        let added = |item: &Value| {
            let words = |v: &Value| {
                v.as_str()
                    .unwrap_or_default()
                    .split_whitespace()
                    .any(|w| w == label)
            };
            item["field"] == "labels" && words(&item["toString"]) && !words(&item["fromString"])
        };
        Ok(raw["changelog"]["histories"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|h| h["items"].as_array().into_iter().flatten().any(added))
            .map(|h| super::driver::Labeling::of(&h["author"]["name"], &h["created"])))
    }

    #[cfg(test)]
    pub(crate) async fn remove_comment(&self, key: &str, url: &str) -> Result<()> {
        let id = url
            .rsplit_once("focusedCommentId=")
            .map(|(_, id)| id)
            .unwrap_or_default();
        self.send(self.request(Method::DELETE, &format!("/issue/{key}/comment/{id}")))
            .await
            .map(|_| ())
    }
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn search_jql(project: &str, query: &str) -> String {
    let mut clauses = vec![format!("project = {}", quote(project))];
    let mut words = Vec::new();
    for word in query.split_whitespace() {
        match word {
            "is:open" => clauses.push("statusCategory != Done".to_owned()),
            "is:closed" => clauses.push("statusCategory = Done".to_owned()),
            "is:issue" => {}
            _ => match word.strip_prefix("label:") {
                Some(label) => clauses.push(format!("labels = {}", quote(label.trim_matches('"')))),
                None => words.push(word),
            },
        }
    }
    if !words.is_empty() {
        clauses.push(format!("text ~ {}", quote(&words.join(" "))));
    }
    clauses.join(" AND ")
}

pub(crate) fn unix_seconds(at: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| at.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let zone = at[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone {
        "" | "Z" => 0,
        _ => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let digits: String = zone.chars().filter(char::is_ascii_digit).collect();
            let hours: i64 = digits.get(0..2)?.parse().ok()?;
            let minutes: i64 = digits.get(2..4).unwrap_or("0").parse().ok()?;
            sign * (hours * 3600 + minutes * 60)
        }
    };
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

fn state_of(fields: &Value) -> String {
    match fields["status"]["statusCategory"]["key"].as_str() {
        Some("done") => "closed".to_owned(),
        _ => "open".to_owned(),
    }
}

fn to_comment(raw: &Value) -> TrackerComment {
    TrackerComment {
        author: raw["author"]["name"]
            .as_str()
            .or_else(|| raw["author"]["accountId"].as_str())
            .unwrap_or_default()
            .to_owned(),
        body: raw["body"].as_str().unwrap_or_default().to_owned(),
        at: raw["created"].as_str().unwrap_or_default().to_owned(),
    }
}

#[cfg(test)]
pub(super) fn jql_of(project: &str, query: &str) -> String {
    search_jql(project, query)
}
