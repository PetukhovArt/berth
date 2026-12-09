use anyhow::{anyhow, bail, Context, Result};
use berth_core::tracker::{LinkKind, TrackerComment, TrackerIssue};
use reqwest::{Method, RequestBuilder, StatusCode};
use serde_json::{json, Value};

const DOTCOM_API: &str = "https://api.github.com";
const PAGE: usize = 100;

pub(crate) struct Github {
    http: reqwest::Client,
    api: String,
    token: String,
}

impl Github {
    pub(crate) fn new(api: &str, token: String) -> Result<Github> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("berth/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Github {
            http,
            api: api.trim_end_matches('/').to_owned(),
            token,
        })
    }

    pub(crate) fn dotcom(token: String) -> Result<Github> {
        Github::new(DOTCOM_API, token)
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.api))
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn send(&self, request: RequestBuilder) -> Result<Value> {
        let response = request.send().await.context("GitHub did not answer")?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_owned))
                .unwrap_or(text);
            bail!("GitHub answered {status}: {message}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.send(self.request(Method::POST, path).json(&body))
            .await
    }

    pub(crate) async fn issue(&self, project: &str, number: u64) -> Result<TrackerIssue> {
        let raw = self
            .get(&format!("/repos/{project}/issues/{number}"))
            .await?;
        let comments = self
            .get(&format!(
                "/repos/{project}/issues/{number}/comments?per_page={PAGE}"
            ))
            .await?;
        let mut issue = to_issue(project, &raw);
        issue.comments = comments
            .as_array()
            .map(|all| all.iter().map(to_comment).collect())
            .unwrap_or_default();
        Ok(issue)
    }

    pub(crate) async fn search(&self, project: &str, query: &str) -> Result<Vec<TrackerIssue>> {
        let q = format!("repo:{project} is:issue {query}");
        let request = self
            .request(Method::GET, "/search/issues")
            .query(&[("q", q.as_str()), ("per_page", "50")]);
        let found = self.send(request).await?;
        Ok(found["items"]
            .as_array()
            .map(|items| items.iter().map(|raw| to_issue(project, raw)).collect())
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
            .post(
                &format!("/repos/{project}/issues"),
                json!({ "title": title, "body": body, "labels": labels }),
            )
            .await?;
        let id = raw["id"].as_u64().context("GitHub returned no issue id")?;
        Ok((to_issue(project, &raw), id))
    }

    async fn id_of(&self, project: &str, number: u64) -> Result<u64> {
        let raw = self
            .get(&format!("/repos/{project}/issues/{number}"))
            .await?;
        raw["id"].as_u64().context("GitHub returned no issue id")
    }

    pub(crate) async fn link(
        &self,
        project: &str,
        number: u64,
        other: (&str, u64),
        kind: LinkKind,
    ) -> Result<()> {
        let other_id = self.id_of(other.0, other.1).await?;
        self.link_id(project, number, other_id, kind).await
    }

    pub(crate) async fn link_id(
        &self,
        project: &str,
        number: u64,
        other_id: u64,
        kind: LinkKind,
    ) -> Result<()> {
        match kind {
            LinkKind::Parent => {
                self.post(
                    &format!("/repos/{project}/issues/{number}/sub_issues"),
                    json!({ "sub_issue_id": other_id }),
                )
                .await?
            }
            LinkKind::BlockedBy => {
                self.post(
                    &format!("/repos/{project}/issues/{number}/dependencies/blocked_by"),
                    json!({ "issue_id": other_id }),
                )
                .await?
            }
        };
        Ok(())
    }

    pub(crate) async fn blocking_links(&self, project: &str, number: u64) -> Result<bool> {
        let path = format!("/repos/{project}/issues/{number}/dependencies/blocked_by");
        match self.get(&path).await {
            Ok(_) => Ok(true),
            Err(e) if not_found(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn open_blockers(
        &self,
        project: &str,
        number: u64,
        body: &str,
    ) -> Result<Vec<String>> {
        let path = format!("/repos/{project}/issues/{number}/dependencies/blocked_by");
        match self.get(&path).await {
            Ok(raw) => Ok(raw
                .as_array()
                .into_iter()
                .flatten()
                .filter(|issue| issue["state"] == "open")
                .filter_map(|issue| key_of_url(issue["html_url"].as_str()?))
                .collect()),
            Err(e) if not_found(&e) => {
                let mut open = Vec::new();
                for key in super::split::blockers_in(body) {
                    let Some((other, n)) = split_key(project, &key) else {
                        continue;
                    };
                    let raw = self.get(&format!("/repos/{other}/issues/{n}")).await?;
                    if raw["state"] == "open" {
                        open.push(key);
                    }
                }
                Ok(open)
            }
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn comment(&self, project: &str, number: u64, body: &str) -> Result<String> {
        let raw = self
            .post(
                &format!("/repos/{project}/issues/{number}/comments"),
                json!({ "body": body }),
            )
            .await?;
        Ok(raw["html_url"].as_str().unwrap_or_default().to_owned())
    }

    pub(crate) async fn label(
        &self,
        project: &str,
        number: u64,
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>> {
        if !add.is_empty() {
            self.post(
                &format!("/repos/{project}/issues/{number}/labels"),
                json!({ "labels": add }),
            )
            .await?;
        }
        for label in remove {
            let path = format!("/repos/{project}/issues/{number}/labels/{}", encode(label));
            let response = self
                .request(Method::DELETE, &path)
                .send()
                .await
                .context("GitHub did not answer")?;
            let status = response.status();
            if !status.is_success() && status != StatusCode::NOT_FOUND {
                bail!("GitHub answered {status} removing the label `{label}`");
            }
        }
        let now = self
            .get(&format!("/repos/{project}/issues/{number}/labels"))
            .await?;
        Ok(names(&now))
    }
}

pub(crate) struct Seen {
    pub(crate) issue: TrackerIssue,
    pub(crate) comments: u64,
    pub(crate) updated_at: String,
}

fn seen(project: &str, raw: &Value) -> Option<Seen> {
    if raw.get("pull_request").is_some() {
        return None;
    }
    Some(Seen {
        issue: to_issue(project, raw),
        comments: raw["comments"].as_u64().unwrap_or_default(),
        updated_at: raw["updated_at"].as_str().unwrap_or_default().to_owned(),
    })
}

impl Github {
    pub(crate) async fn seen_issue(&self, project: &str, number: u64) -> Result<Seen> {
        let raw = self
            .get(&format!("/repos/{project}/issues/{number}"))
            .await?;
        seen(project, &raw).ok_or_else(|| anyhow!("{project}#{number} is a pull request"))
    }

    pub(crate) async fn login(&self) -> Result<String> {
        let me = self.get("/user").await?;
        Ok(me["login"].as_str().unwrap_or_default().to_owned())
    }

    pub(crate) async fn ensure_label(&self, project: &str, label: &str) -> Result<()> {
        let path = format!("/repos/{project}/labels/{}", encode(label));
        if self.get(&path).await.is_ok() {
            return Ok(());
        }
        self.post(
            &format!("/repos/{project}/labels"),
            json!({ "name": label, "color": "5319e7", "description": "Handed to the berth factory" }),
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn labeled(&self, project: &str, label: &str) -> Result<Vec<Seen>> {
        let request = self
            .request(Method::GET, &format!("/repos/{project}/issues"))
            .query(&[("labels", label), ("state", "open"), ("per_page", "100")]);
        let found = self.send(request).await?;
        Ok(found
            .as_array()
            .map(|all| all.iter().filter_map(|raw| seen(project, raw)).collect())
            .unwrap_or_default())
    }

    pub(crate) async fn changed_since(&self, project: &str, since: &str) -> Result<Vec<Seen>> {
        let request = self
            .request(Method::GET, &format!("/repos/{project}/issues"))
            .query(&[("state", "all"), ("since", since), ("per_page", "100")]);
        let found = self.send(request).await?;
        Ok(found
            .as_array()
            .map(|all| all.iter().filter_map(|raw| seen(project, raw)).collect())
            .unwrap_or_default())
    }

    pub(crate) async fn search_pulls(&self, query: &str) -> Result<Vec<Value>> {
        let request = self
            .request(Method::GET, "/search/issues")
            .query(&[("q", query), ("per_page", "100")]);
        let found = self.send(request).await?;
        Ok(found["items"].as_array().cloned().unwrap_or_default())
    }

    pub(crate) async fn read(&self, path: &str) -> Result<Value> {
        self.get(path).await
    }

    pub(crate) async fn open_pull(
        &self,
        project: &str,
        branch: &str,
        base: &str,
    ) -> Result<Option<(u64, String)>> {
        let owner = project.split('/').next().unwrap_or_default();
        let request = self
            .request(Method::GET, &format!("/repos/{project}/pulls"))
            .query(&[
                ("head", format!("{owner}:{branch}")),
                ("base", base.to_owned()),
                ("state", "open".to_owned()),
            ]);
        let found = self.send(request).await?;
        Ok(found.as_array().and_then(|all| all.first()).and_then(|pr| {
            Some((
                pr["number"].as_u64()?,
                pr["head"]["sha"].as_str()?.to_owned(),
            ))
        }))
    }

    pub(crate) async fn checks_not_green(
        &self,
        project: &str,
        sha: &str,
    ) -> Result<Option<String>> {
        let runs = self
            .get(&format!(
                "/repos/{project}/commits/{sha}/check-runs?per_page={PAGE}"
            ))
            .await?;
        let runs = runs["check_runs"].as_array().cloned().unwrap_or_default();
        if runs.is_empty() {
            return Ok(Some("no check ran on the head commit".to_owned()));
        }
        for run in runs {
            let name = run["name"].as_str().unwrap_or_default();
            if run["status"] != "completed" {
                return Ok(Some(format!("the check `{name}` is still running")));
            }
            let conclusion = run["conclusion"].as_str().unwrap_or_default();
            if !["success", "neutral", "skipped"].contains(&conclusion) {
                return Ok(Some(format!("the check `{name}` ended {conclusion}")));
            }
        }
        Ok(None)
    }

    pub(crate) async fn create_pull(
        &self,
        project: &str,
        (head, base): (&str, &str),
        (title, body): (&str, &str),
    ) -> Result<u64> {
        let made = self
            .post(
                &format!("/repos/{project}/pulls"),
                json!({ "head": head, "base": base, "title": title, "body": body }),
            )
            .await?;
        made["number"]
            .as_u64()
            .ok_or_else(|| anyhow!("GitHub opened a pull request with no number"))
    }

    pub(crate) async fn reply_to_thread(&self, thread: &str, body: &str) -> Result<()> {
        let query = "mutation($id: ID!, $body: String!) { addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $id, body: $body}) { comment { id } } }";
        let answer = self
            .post(
                "/graphql",
                json!({ "query": query, "variables": { "id": thread, "body": body } }),
            )
            .await?;
        if let Some(errors) = answer["errors"].as_array().filter(|e| !e.is_empty()) {
            bail!("GitHub refused the reply: {}", errors[0]["message"]);
        }
        Ok(())
    }

    pub(crate) async fn merge_pull(&self, project: &str, number: u64) -> Result<()> {
        let path = format!("/repos/{project}/pulls/{number}/merge");
        self.send(self.request(Method::PUT, &path).json(&json!({})))
            .await?;
        Ok(())
    }

    pub(crate) async fn delete_branch(&self, project: &str, branch: &str) -> Result<()> {
        let path = format!("/repos/{project}/git/refs/heads/{}", encode(branch));
        let response = self
            .request(Method::DELETE, &path)
            .send()
            .await
            .context("GitHub did not answer")?;
        let status = response.status();
        if !status.is_success() && status != StatusCode::NOT_FOUND && status.as_u16() != 422 {
            bail!("GitHub answered {status} deleting the branch `{branch}`");
        }
        Ok(())
    }

    pub(crate) async fn labeler(
        &self,
        project: &str,
        number: u64,
        label: &str,
    ) -> Result<Option<super::driver::Labeling>> {
        let events = self
            .get(&format!(
                "/repos/{project}/issues/{number}/events?per_page={PAGE}"
            ))
            .await?;
        Ok(events
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|e| e["event"] == "labeled" && e["label"]["name"] == label)
            .map(|e| super::driver::Labeling::of(&e["actor"]["login"], &e["created_at"])))
    }
}

fn encode(text: &str) -> String {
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
                .filter_map(|l| l["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn not_found(e: &anyhow::Error) -> bool {
    e.to_string().contains("answered 404")
}

fn key_of_url(url: &str) -> Option<String> {
    let path = url.split("github.com/").nth(1)?;
    let (project, number) = path.split_once("/issues/")?;
    Some(format!("{project}#{number}"))
}

fn split_key(project: &str, key: &str) -> Option<(String, u64)> {
    let (other, number) = key.rsplit_once('#')?;
    let other = if other.is_empty() { project } else { other };
    Some((other.to_owned(), number.trim().parse().ok()?))
}

fn to_issue(project: &str, raw: &Value) -> TrackerIssue {
    let text = |key: &str| raw[key].as_str().unwrap_or_default().to_owned();
    TrackerIssue {
        key: format!("{project}#{}", raw["number"].as_u64().unwrap_or_default()),
        title: text("title"),
        state: text("state"),
        body: text("body"),
        url: text("html_url"),
        labels: names(&raw["labels"]),
        comments: Vec::new(),
    }
}

fn to_comment(raw: &Value) -> TrackerComment {
    TrackerComment {
        author: raw["user"]["login"].as_str().unwrap_or_default().to_owned(),
        body: raw["body"].as_str().unwrap_or_default().to_owned(),
        at: raw["created_at"].as_str().unwrap_or_default().to_owned(),
    }
}
