use crate::admin::{AdminChange, AdminView, MemberStatus};
use crate::auth::flow::ProviderView;
use crate::ceiling::{Ceiling, CeilingBody, CeilingReply};
use crate::context::Touching;
use crate::factory::FactoryActor;
use crate::factory::FactoryView;
use crate::hub_store::{StoreChange, StoreCommitted, StoreFile};
use crate::machine_work::{MachineWork, PlacedWork, Placement, QueuedWork, WorkDone};
use crate::machines::{MachineChange, MachineRegistration, MachineView};
use crate::models::{Lease, LeaseAsk, ModelChange, ModelsView, UsageQuery, UsageReport, UsageView};
use crate::org::{OrgChange, OrgProposal, OrgView, ResolvedRemote};
use crate::presence::Present;
use crate::protocol::{
    HubVersion, Peer, BERTH_VERSION, CAPABILITY_APPS, CAPABILITY_BLUEPRINT_PROFILE,
    CAPABILITY_FACTORY_ACTIONS, CAPABILITY_MACHINES, CAPABILITY_MODEL_ACCESS, CAPABILITY_RULES,
    CAPABILITY_RULE_CANVAS, CAPABILITY_RULE_EDIT, CAPABILITY_RULE_STREAM, CAPABILITY_STORE,
    CAPABILITY_USAGE_V2, CAPABILITY_WORK_ITEMS, HUB_PROTOCOL, PROTOCOL_HEADER, VERSION_HEADER,
};
use crate::rights::Me;
use crate::rules::canvas::{RuleCanvas, CANVAS_RUNS};
pub use crate::rules::run::{DispatchAccess, DispatchDone, DispatchStep, RuleDispatch};
use crate::rules::{Published, RuleView};
use crate::store::{ChannelSummary, Event, Mention, KIND_MESSAGE};
use crate::stream::{RuleSubscription, Subscription};
use crate::tls::Endpoint;
use crate::work_items::{WorkItemDetail, WorkItemView};
use anyhow::{anyhow, bail, Result};
use berth_core::model_access::usage;
use berth_core::rules::filter::RuleEvent;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct HubSession {
    pub session: String,
    pub member: String,
    pub status: MemberStatus,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StoreProposal {
    pub branch: String,
    pub agent: String,
    pub owner: String,
    pub title: String,
    pub status: String,
    pub channel: String,
    pub seq: i64,
    #[serde(default)]
    pub options: Vec<String>,
}

static KNOWN_HUBS: LazyLock<Mutex<HashMap<String, HubVersion>>> = LazyLock::new(Default::default);

#[derive(Clone)]
pub struct HubClient {
    endpoint: Endpoint,
    token: String,
    channel_write_check: Option<fn() -> Result<()>>,
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn refusing_hub(head: &str) -> Option<HubVersion> {
    let header = |name: &str| {
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    };
    let mut hub = HubVersion::of(header(PROTOCOL_HEADER)?.parse().ok()?);
    hub.version = header(VERSION_HEADER)?;
    Some(hub)
}

fn compatible(hub: &HubVersion) -> Result<()> {
    match hub.refusal_for(Peer::this_build()) {
        Some(refusal) => Err(refusal.into()),
        None => Ok(()),
    }
}

impl HubClient {
    pub fn new(url: &str, token: &str) -> Result<Self> {
        Self::trusting(url, token, None)
    }

    pub fn trusting(url: &str, token: &str, extra_ca: Option<&Path>) -> Result<Self> {
        Ok(Self {
            endpoint: Endpoint::parse(url, extra_ca)?,
            token: token.to_string(),
            channel_write_check: None,
        })
    }

    pub fn with_channel_write_check(mut self, check: fn() -> Result<()>) -> Self {
        self.channel_write_check = Some(check);
        self
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        if let Some(check) = self.channel_write_check {
            if method == "POST" && matches!(path, "/channels" | "/events" | "/notes") {
                check()?;
            }
        }
        let (status, body) = self.exchange(method, path, body).await?;
        if status >= 300 {
            bail!("hub: {} ({status})", body.trim());
        }
        Ok(serde_json::from_str(&body)?)
    }

    fn hub_key(&self) -> String {
        let scheme = if self.endpoint.tls { "https" } else { "http" };
        format!("{scheme}://{}", self.endpoint.authority)
    }

    pub fn url_with_port(&self) -> String {
        self.hub_key()
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub async fn hub_version(&self) -> Result<HubVersion> {
        let known = KNOWN_HUBS.lock().unwrap().get(&self.hub_key()).cloned();
        match known {
            Some(known) => Ok(known),
            None => self.probe().await,
        }
    }

    async fn probe(&self) -> Result<HubVersion> {
        let (status, body) = self.send("GET", "/version", None).await?;
        let version = match status {
            404 => HubVersion::without_version_route(),
            300.. => bail!("hub: {} ({status})", body.trim()),
            _ => serde_json::from_str(&body)?,
        };
        self.remember(version.clone());
        Ok(version)
    }

    fn remember(&self, version: HubVersion) {
        KNOWN_HUBS.lock().unwrap().insert(self.hub_key(), version);
    }

    fn refused(&self, head: &str, body: &str) -> anyhow::Error {
        let Some(hub) = refusing_hub(head) else {
            return anyhow!("hub: {} (426)", body.trim());
        };
        let refusal = compatible(&hub)
            .err()
            .unwrap_or_else(|| anyhow!("hub: {} (426)", body.trim()));
        self.remember(hub);
        refusal
    }

    async fn exchange(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, String)> {
        compatible(&self.hub_version().await?)?;
        self.send(method, path, body).await
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, String)> {
        let mut stream = self.endpoint.connect().await?;
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
             {PROTOCOL_HEADER}: {HUB_PROTOCOL}\r\n{VERSION_HEADER}: {BERTH_VERSION}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.endpoint.authority,
            self.token,
            payload.len()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut raw = Vec::new();
        if let Err(e) = stream.read_to_end(&mut raw).await {
            let closed_without_tls_goodbye = e.kind() == std::io::ErrorKind::UnexpectedEof;
            if !closed_without_tls_goodbye || raw.is_empty() {
                return Err(e.into());
            }
        }
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text
            .split_once("\r\n\r\n")
            .ok_or_else(|| anyhow!("the hub sent no response"))?;
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow!("the hub sent a malformed response"))?;
        if status == 426 {
            return Err(self.refused(head, body));
        }
        Ok((status, body.to_string()))
    }

    pub async fn pair(url: &str, name: &str) -> Result<(String, String)> {
        Self::new(url, "")?.pair_device(name).await
    }

    pub async fn pair_device(&self, name: &str) -> Result<(String, String)> {
        let v = self
            .call("POST", "/pair", Some(json!({ "name": name })))
            .await?;
        Ok((
            v["id"].as_str().unwrap_or("").into(),
            v["token"].as_str().unwrap_or("").into(),
        ))
    }

    pub async fn providers(&self) -> Result<Vec<ProviderView>> {
        let (status, body) = self.exchange("GET", "/auth/providers", None).await?;
        match status {
            404 => Ok(Vec::new()),
            300.. => bail!("hub: {} ({status})", body.trim()),
            _ => Ok(serde_json::from_str(&body)?),
        }
    }

    pub async fn redeem(
        &self,
        code: &str,
        code_verifier: &str,
        redirect_uri: &str,
    ) -> Result<HubSession> {
        let body = json!({
            "grant_type": "authorization_code",
            "code": code,
            "code_verifier": code_verifier,
            "redirect_uri": redirect_uri,
        });
        Ok(serde_json::from_value(
            self.call("POST", "/auth/token", Some(body)).await?,
        )?)
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<HubSession> {
        let body = json!({ "grant_type": "refresh_token", "refresh_token": refresh_token });
        Ok(serde_json::from_value(
            self.call("POST", "/auth/token", Some(body)).await?,
        )?)
    }

    pub async fn revoke_session(&self, refresh_token: &str) -> Result<()> {
        self.call(
            "POST",
            "/auth/revoke",
            Some(json!({ "refresh_token": refresh_token })),
        )
        .await?;
        Ok(())
    }

    pub async fn agent(&self, name: &str) -> Result<String> {
        self.register_agent(name, None).await
    }

    pub async fn register_agent(&self, name: &str, display: Option<&str>) -> Result<String> {
        let v = self
            .call(
                "POST",
                "/agents",
                Some(json!({ "name": name, "display": display })),
            )
            .await?;
        Ok(v["id"].as_str().unwrap_or("").into())
    }

    pub async fn create_channel(&self, key: &str) -> Result<()> {
        self.call("POST", "/channels", Some(json!({ "key": key })))
            .await?;
        Ok(())
    }

    /// Creates the channel, or takes an existing one, as a Shared Channel: every approved
    /// person on the hub is in it, and each one approved later joins it. Needs `admin.manage`.
    pub async fn create_shared_channel(&self, key: &str) -> Result<()> {
        self.call(
            "POST",
            "/channels",
            Some(json!({ "key": key, "shared": true })),
        )
        .await?;
        Ok(())
    }

    /// Takes the caller and its Agents out of a channel. A Shared Channel cannot be left.
    pub async fn leave_channel(&self, key: &str) -> Result<()> {
        self.call("POST", "/channels/leave", Some(json!({ "key": key })))
            .await?;
        Ok(())
    }

    /// Deletes a channel with its messages for everyone. Allowed to the member that made
    /// it and to a role with `channels.delete`.
    pub async fn delete_channel(&self, key: &str) -> Result<()> {
        self.call("POST", "/channels/delete", Some(json!({ "key": key })))
            .await?;
        Ok(())
    }

    pub async fn add_member(&self, key: &str, member: &str) -> Result<()> {
        self.call(
            "POST",
            "/channels/members",
            Some(json!({ "key": key, "member": member })),
        )
        .await?;
        Ok(())
    }

    pub async fn channels(&self) -> Result<Vec<ChannelSummary>> {
        Ok(serde_json::from_value(
            self.call("GET", "/channels", None).await?,
        )?)
    }

    pub async fn post(
        &self,
        channel: &str,
        content: &str,
        as_agent: Option<&str>,
    ) -> Result<Event> {
        self.publish(channel, KIND_MESSAGE, content, &[], as_agent)
            .await
    }

    pub async fn publish(
        &self,
        channel: &str,
        kind: u32,
        content: &str,
        tags: &[Vec<String>],
        as_agent: Option<&str>,
    ) -> Result<Event> {
        let v = self
            .call(
                "POST",
                "/events",
                Some(json!({
                    "channel": channel,
                    "kind": kind,
                    "content": content,
                    "tags": tags,
                    "as_agent": as_agent,
                })),
            )
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    pub async fn me(&self) -> Result<Me> {
        Ok(serde_json::from_value(
            self.call("GET", "/me", None).await?,
        )?)
    }

    pub async fn org(&self) -> Result<OrgView> {
        Ok(serde_json::from_value(
            self.call("GET", "/org", None).await?,
        )?)
    }

    pub async fn org_change(&self, change: &OrgChange) -> Result<OrgView> {
        Ok(serde_json::from_value(
            self.call("POST", "/org/change", Some(json!(change)))
                .await?,
        )?)
    }

    pub async fn org_proposals(&self) -> Result<Vec<OrgProposal>> {
        Ok(serde_json::from_value(
            self.call("GET", "/org/proposals", None).await?,
        )?)
    }

    pub async fn propose_org(&self, changes: &[OrgChange]) -> Result<OrgProposal> {
        Ok(serde_json::from_value(
            self.call(
                "POST",
                "/org/proposals",
                Some(json!({ "changes": changes })),
            )
            .await?,
        )?)
    }

    pub async fn apply_org_proposal(
        &self,
        id: &str,
        edited: Option<&[OrgChange]>,
    ) -> Result<OrgView> {
        Ok(serde_json::from_value(
            self.call(
                "POST",
                "/org/proposals/apply",
                Some(json!({ "id": id, "changes": edited })),
            )
            .await?,
        )?)
    }

    pub async fn resolve_projects(&self, remotes: &[String]) -> Result<Vec<ResolvedRemote>> {
        Ok(serde_json::from_value(
            self.call(
                "POST",
                "/org/projects/resolve",
                Some(json!({ "remotes": remotes })),
            )
            .await?,
        )?)
    }

    pub async fn admin_view(&self) -> Result<AdminView> {
        Ok(serde_json::from_value(
            self.call("GET", "/admin", None).await?,
        )?)
    }

    async fn models_call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let hub = self.hub_version().await?;
        if !hub
            .capabilities
            .iter()
            .any(|c| c == CAPABILITY_MODEL_ACCESS)
        {
            bail!(
                "the hub runs berth {}, which keeps no Model Access: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        self.call(method, path, body).await
    }

    pub async fn models(&self) -> Result<ModelsView> {
        Ok(serde_json::from_value(
            self.models_call("GET", "/models", None).await?,
        )?)
    }

    pub async fn models_change(&self, change: &ModelChange) -> Result<ModelsView> {
        Ok(serde_json::from_value(
            self.models_call("POST", "/models/change", Some(json!(change)))
                .await?,
        )?)
    }

    pub async fn models_lease(&self, ask: &LeaseAsk) -> Result<Lease> {
        Ok(serde_json::from_value(
            self.models_call("POST", "/models/lease", Some(json!(ask)))
                .await?,
        )?)
    }

    async fn usage_call(&self, path: &str, body: Value) -> Result<Value> {
        let hub = self.probe().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_USAGE_V2) {
            bail!("the hub does not support usage_v2");
        }
        self.call("POST", path, Some(body)).await
    }

    pub async fn usage_ingest(&self, batch: &usage::UsageBatch) -> Result<usage::UsageReceipt> {
        if !batch.valid() {
            bail!("invalid usage batch");
        }
        let receipt: usage::UsageReceipt =
            serde_json::from_value(self.usage_call("/models/usage/v2", json!(batch)).await?)?;
        if receipt.id != batch.id {
            bail!("usage receipt does not match the batch");
        }
        Ok(receipt)
    }

    pub async fn usage_view(&self, query: &usage::UsageQuery) -> Result<usage::UsageView> {
        if !query.valid() {
            bail!("invalid usage query");
        }
        Ok(serde_json::from_value(
            self.usage_call("/models/usage/v2/view", json!(query))
                .await?,
        )?)
    }

    pub async fn models_usage_report(&self, report: &UsageReport) -> Result<()> {
        self.models_call("POST", "/models/usage", Some(json!(report)))
            .await?;
        Ok(())
    }

    pub async fn models_usage(&self, query: &UsageQuery) -> Result<UsageView> {
        let mut path = format!("/models/usage?group={}", query.group.as_str());
        if let Some(from) = query.from_ms {
            path.push_str(&format!("&from={from}"));
        }
        if let Some(to) = query.to_ms {
            path.push_str(&format!("&to={to}"));
        }
        if query.mine {
            path.push_str("&mine=1");
        }
        Ok(serde_json::from_value(
            self.models_call("GET", &path, None).await?,
        )?)
    }

    async fn machines_call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_MACHINES) {
            bail!(
                "the hub runs berth {}, which keeps no Machines: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        self.call(method, path, body).await
    }

    async fn work_items_call(&self, path: &str) -> Result<Value> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_WORK_ITEMS) {
            bail!(
                "the hub runs berth {}, which keeps no Work Items: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        self.call("GET", path, None).await
    }

    pub async fn work_items(&self) -> Result<Vec<WorkItemView>> {
        Ok(serde_json::from_value(
            self.work_items_call("/work-items").await?,
        )?)
    }

    pub async fn factory(&self) -> Result<FactoryView> {
        Ok(serde_json::from_value(
            self.work_items_call("/factory").await?,
        )?)
    }

    pub async fn retry_work_item(&self, key: &str, by: FactoryActor) -> Result<Value> {
        let body = json!({ "key": key, "by": by });
        self.rules_call("POST", "/work-items/retry", Some(body))
            .await
    }

    pub async fn decide_work_item(&self, key: &str, text: &str, by: FactoryActor) -> Result<Value> {
        self.rules_call(
            "POST",
            "/work-items/decision",
            Some(json!({ "key": key, "text": text, "by": by })),
        )
        .await
    }

    pub async fn work_item(&self, key: &str) -> Result<WorkItemDetail> {
        let path = format!("/work-items/log?key={}", percent_encode(key));
        Ok(serde_json::from_value(self.work_items_call(&path).await?)?)
    }

    pub async fn register_machine(&self, machine: &MachineRegistration) -> Result<MachineView> {
        Ok(serde_json::from_value(
            self.machines_call("POST", "/machines/register", Some(json!(machine)))
                .await?,
        )?)
    }

    pub async fn machines(&self) -> Result<Vec<MachineView>> {
        Ok(serde_json::from_value(
            self.machines_call("GET", "/machines", None).await?,
        )?)
    }

    pub async fn machine_change(&self, change: &MachineChange) -> Result<Vec<MachineView>> {
        Ok(serde_json::from_value(
            self.machines_call("POST", "/machines/change", Some(json!(change)))
                .await?,
        )?)
    }

    pub async fn place(&self, placement: &Placement) -> Result<PlacedWork> {
        Ok(serde_json::from_value(
            self.machines_call("POST", "/machines/place", Some(json!(placement)))
                .await?,
        )?)
    }

    pub async fn placed(&self) -> Result<Vec<PlacedWork>> {
        Ok(serde_json::from_value(
            self.machines_call("GET", "/machines/placed", None).await?,
        )?)
    }

    pub async fn machine_work(&self, machine: &str) -> Result<Vec<QueuedWork>> {
        let path = format!("/machines/work?machine={}", percent_encode(machine));
        let rows: Vec<Value> =
            serde_json::from_value(self.machines_call("GET", &path, None).await?)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let id = row["id"].as_str()?.to_owned();
                Some(serde_json::from_value(row).unwrap_or(QueuedWork {
                    id,
                    work: MachineWork::Unknown,
                }))
            })
            .collect())
    }

    pub async fn machine_work_done(&self, done: &WorkDone) -> Result<()> {
        self.machines_call("POST", "/machines/work/done", Some(json!(done)))
            .await?;
        Ok(())
    }

    pub async fn role_signal(&self, signal: &crate::RoleSignal) -> Result<Value> {
        self.subagent_signal(signal, None).await
    }

    pub async fn subagent_signal(
        &self,
        signal: &crate::RoleSignal,
        subagent: Option<&str>,
    ) -> Result<Value> {
        let mut body = json!(signal);
        if let Some(id) = subagent {
            body["subagent"] = json!(id);
        }
        self.call("POST", "/work-items/role", Some(body)).await
    }

    pub async fn sandbox_ended(&self, work: &str, outcome: &str) -> Result<()> {
        self.call(
            "POST",
            "/sandboxes/ended",
            Some(json!({ "work": work, "outcome": outcome })),
        )
        .await?;
        Ok(())
    }

    pub async fn require_apps(&self) -> Result<()> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_APPS) {
            bail!(
                "the hub runs berth {}, which does not check Apps on save: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        Ok(())
    }

    async fn store_call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_STORE) {
            bail!(
                "the hub runs berth {}, which keeps no Hub Store: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        self.call(method, path, body).await
    }

    pub async fn store_commit(
        &self,
        changes: &[StoreChange],
        base: Option<&str>,
    ) -> Result<StoreCommitted> {
        self.store_commit_as(changes, base, None).await
    }

    pub async fn store_commit_as(
        &self,
        changes: &[StoreChange],
        base: Option<&str>,
        as_agent: Option<&str>,
    ) -> Result<StoreCommitted> {
        Ok(serde_json::from_value(
            self.store_call(
                "POST",
                "/store/commit",
                Some(json!({ "changes": changes, "base": base, "as_agent": as_agent })),
            )
            .await?,
        )?)
    }

    pub async fn store_proposals(&self) -> Result<Vec<StoreProposal>> {
        let view = self.store_call("GET", "/store", None).await?;
        match view.get("proposals") {
            Some(proposals) => Ok(serde_json::from_value(proposals.clone())?),
            None => Ok(Vec::new()),
        }
    }

    pub async fn store_file(&self, path: &str) -> Result<StoreFile> {
        Ok(serde_json::from_value(
            self.store_call(
                "GET",
                &format!("/store/file?path={}", percent_encode(path)),
                None,
            )
            .await?,
        )?)
    }

    async fn rules_call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_RULES) {
            bail!(
                "the hub runs berth {}, which keeps no rules: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        self.call(method, path, body).await
    }

    pub async fn rules(&self) -> Result<Vec<RuleView>> {
        Ok(serde_json::from_value(
            self.rules_call("GET", "/rules", None).await?,
        )?)
    }

    pub async fn rule_canvas(&self) -> Result<RuleCanvas> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_RULE_CANVAS) {
            bail!(
                "the hub runs berth {}, which draws no rule canvas: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        Ok(serde_json::from_value(
            self.call("GET", &format!("/rules/canvas?runs={CANVAS_RUNS}"), None)
                .await?,
        )?)
    }

    pub async fn publish_rule(&self, ast: &Value) -> Result<Published> {
        self.publish_rule_as(ast, None).await
    }

    async fn rule_this_hub_reads(&self, ast: &Value) -> Result<Value> {
        let mut ast = ast.clone();
        let hub = self.hub_version().await?;
        let reads_profile = hub
            .capabilities
            .iter()
            .any(|c| c == CAPABILITY_BLUEPRINT_PROFILE);
        if !reads_profile {
            if let Some(source) = ast
                .pointer_mut("/trigger/source/blueprint")
                .and_then(Value::as_object_mut)
            {
                source.remove("profile");
            }
        }
        Ok(ast)
    }

    pub async fn publish_rule_as(&self, ast: &Value, as_agent: Option<&str>) -> Result<Published> {
        let ast = self.rule_this_hub_reads(ast).await?;
        let body = json!({ "rule": ast, "as_agent": as_agent });
        Ok(serde_json::from_value(
            self.rules_call("POST", "/rules", Some(body)).await?,
        )?)
    }

    pub async fn publish_rule_edit(
        &self,
        ast: &Value,
        id: &str,
        base: Option<&str>,
    ) -> Result<Published> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_RULE_EDIT) {
            bail!(
                "the hub runs berth {}, which cannot edit a rule in place: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        let ast = self.rule_this_hub_reads(ast).await?;
        let body = json!({ "rule": ast, "id": id, "base": base });
        Ok(serde_json::from_value(
            self.call("POST", "/rules", Some(body)).await?,
        )?)
    }

    pub async fn set_rule_status(&self, id: &str, enabled: bool) -> Result<RuleView> {
        let hub = self.hub_version().await?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_RULE_EDIT) {
            bail!(
                "the hub runs berth {}, which cannot turn a rule off or on: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        let body = json!({ "id": id, "enabled": enabled });
        Ok(serde_json::from_value(
            self.call("POST", "/rules/status", Some(body)).await?,
        )?)
    }

    pub async fn delete_rule(&self, id: &str) -> Result<()> {
        self.rules_call("POST", "/rules/delete", Some(json!({ "id": id })))
            .await?;
        Ok(())
    }

    pub async fn takes_factory_actions(&self) -> Result<bool> {
        let hub = self.probe().await?;
        Ok(hub
            .capabilities
            .iter()
            .any(|c| c == CAPABILITY_FACTORY_ACTIONS))
    }

    pub async fn rule_inbound(&self, event: &RuleEvent) -> Result<u64> {
        self.rule_inbound_of(event, None).await
    }

    pub async fn rule_inbound_of(&self, event: &RuleEvent, project: Option<&str>) -> Result<u64> {
        let mut body = json!(event);
        if let Some(project) = project {
            body["project"] = json!(project);
        }
        let taken = self
            .rules_call("POST", "/rules/inbound", Some(body))
            .await?;
        Ok(taken["taken"].as_u64().unwrap_or(0))
    }

    pub async fn rule_dispatch(&self) -> Result<Vec<RuleDispatch>> {
        self.dispatch_rows("/rules/dispatch").await
    }

    pub async fn rule_dispatch_with_access(&self) -> Result<Vec<RuleDispatch>> {
        self.dispatch_rows("/rules/dispatch?access=1").await
    }

    async fn dispatch_rows(&self, path: &str) -> Result<Vec<RuleDispatch>> {
        let rows: Vec<Value> = serde_json::from_value(self.rules_call("GET", path, None).await?)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let key = row["key"].as_str()?.to_owned();
                Some(serde_json::from_value(row).unwrap_or(RuleDispatch {
                    key,
                    step: DispatchStep::Unknown,
                    access: None,
                }))
            })
            .collect())
    }

    pub async fn rule_dispatch_output(
        &self,
        key: &str,
        outcome: std::result::Result<Value, &str>,
    ) -> Result<()> {
        let done = DispatchDone {
            key: key.to_owned(),
            agent: None,
            error: outcome.as_ref().err().map(|e| (*e).to_owned()),
            output: outcome.ok(),
        };
        self.rules_call("POST", "/rules/dispatch/done", Some(json!(done)))
            .await?;
        Ok(())
    }

    pub async fn rule_dispatch_done(
        &self,
        key: &str,
        outcome: std::result::Result<Option<&str>, &str>,
    ) -> Result<()> {
        let done = DispatchDone {
            key: key.to_owned(),
            agent: outcome.ok().flatten().map(str::to_owned),
            error: outcome.err().map(str::to_owned),
            output: None,
        };
        self.rules_call("POST", "/rules/dispatch/done", Some(json!(done)))
            .await?;
        Ok(())
    }

    pub async fn admin_change(&self, change: &AdminChange) -> Result<AdminView> {
        Ok(serde_json::from_value(
            self.call("POST", "/admin/change", Some(json!(change)))
                .await?,
        )?)
    }

    pub async fn ceiling(&self, members: &[String]) -> Result<Ceiling> {
        let body = json!(CeilingBody {
            members: members.to_vec()
        });
        let (status, reply) = self
            .exchange("POST", "/instruct/ceiling", Some(body))
            .await?;
        match status {
            404 => Ok(Ceiling::Unlimited),
            300.. => bail!("hub: {} ({status})", reply.trim()),
            _ => Ok(Ceiling::Only(
                serde_json::from_str::<CeilingReply>(&reply)?.allowed,
            )),
        }
    }

    pub async fn mentions(&self, after: i64) -> Result<Vec<Mention>> {
        let path = format!("/mentions?after={after}");
        Ok(serde_json::from_value(
            self.call("GET", &path, None).await?,
        )?)
    }

    pub async fn read(
        &self,
        channel: &str,
        after: i64,
        as_agent: Option<&str>,
    ) -> Result<Vec<Event>> {
        let mut path = format!("/events?channel={}&after={after}", percent_encode(channel));
        if let Some(a) = as_agent {
            path.push_str(&format!("&as_agent={}", percent_encode(a)));
        }
        Ok(serde_json::from_value(
            self.call("GET", &path, None).await?,
        )?)
    }

    pub async fn subscribe(&self, after: Option<i64>) -> Result<Subscription> {
        compatible(&self.probe().await?)?;
        Subscription::open(&self.endpoint, &self.token, after).await
    }

    pub async fn subscribe_rules(&self) -> Result<RuleSubscription> {
        let hub = self.probe().await?;
        compatible(&hub)?;
        if !hub.capabilities.iter().any(|c| c == CAPABILITY_RULE_STREAM) {
            bail!(
                "the hub runs berth {}, which sends no live rule runs: update it to {BERTH_VERSION} or newer",
                hub.version
            );
        }
        RuleSubscription::open(&self.endpoint, &self.token).await
    }

    pub async fn report_presence(&self, channels: &HashMap<String, Vec<String>>) -> Result<()> {
        self.call("POST", "/presence", Some(json!({ "channels": channels })))
            .await?;
        Ok(())
    }

    pub async fn post_note(
        &self,
        channel: &str,
        content: &str,
        as_agent: Option<&str>,
    ) -> Result<Event> {
        let v = self
            .call(
                "POST",
                "/notes",
                Some(json!({ "channel": channel, "content": content, "as_agent": as_agent })),
            )
            .await?;
        Ok(serde_json::from_value(v)?)
    }

    pub async fn notes(&self) -> Result<Vec<Event>> {
        Ok(serde_json::from_value(
            self.call("GET", "/notes", None).await?,
        )?)
    }

    pub async fn report_touched(
        &self,
        channels: &HashMap<String, BTreeMap<String, Vec<String>>>,
    ) -> Result<()> {
        self.call("POST", "/touched", Some(json!({ "channels": channels })))
            .await?;
        Ok(())
    }

    pub async fn touched(&self, channel: &str) -> Result<Vec<Touching>> {
        let path = format!("/touched?channel={}", percent_encode(channel));
        Ok(serde_json::from_value(
            self.call("GET", &path, None).await?,
        )?)
    }

    pub async fn presence(&self, channel: &str) -> Result<Vec<Present>> {
        let path = format!("/presence?channel={}", percent_encode(channel));
        Ok(serde_json::from_value(
            self.call("GET", &path, None).await?,
        )?)
    }
}
