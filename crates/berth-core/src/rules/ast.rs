use std::borrow::Cow;
use std::fmt;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::machines::Isolation;

pub const RULE_VERSION: u16 = 1;
pub const MAX_STEPS_IN_REACTION: usize = 50;
pub const MIN_INTERVAL_FLOOR_SECS: u64 = 5;
pub const DEFAULT_MIN_INTERVAL_SECS: u64 = 60;
pub const MIN_SCHEDULE_EVERY_SECS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "A berth rule: a Trigger that picks Events and a Reaction that runs steps. Comments live in `note` fields."
)]
pub struct Rule {
    #[schemars(description = "The rule format version, 1.")]
    pub v: u16,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub scope: Scope,
    pub trigger: Trigger,
    pub reaction: Reaction,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Personal,
    Workspace(String),
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Scope::Personal => f.write_str("personal"),
            Scope::Workspace(id) => write!(f, "workspace:{id}"),
        }
    }
}

impl Serialize for Scope {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        match text.split_once(':') {
            None if text == "personal" => Ok(Scope::Personal),
            Some(("workspace", id)) if !id.trim().is_empty() => {
                Ok(Scope::Workspace(id.trim().to_owned()))
            }
            _ => Err(serde::de::Error::custom(format!(
                "scope `{text}` is not `personal` or `workspace:<id>`"
            ))),
        }
    }
}

impl JsonSchema for Scope {
    fn schema_name() -> Cow<'static, str> {
        "Scope".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^(personal|workspace:.+)$",
            "description": "`personal`, or `workspace:<id>` for a team rule."
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Span {
    pub secs: u64,
}

impl Span {
    pub fn parse(text: &str) -> Result<Span, String> {
        let text = text.trim();
        let bad = || format!("`{text}` is not a span like 30s, 10m, 2h or 1d");
        let (digits, unit) = text.split_at(text.len().saturating_sub(1));
        let n: u64 = digits.parse().map_err(|_| bad())?;
        let unit = match unit {
            "s" => 1,
            "m" => 60,
            "h" => 3_600,
            "d" => 86_400,
            _ => return Err(bad()),
        };
        n.checked_mul(unit)
            .map(|secs| Span { secs })
            .ok_or_else(bad)
    }

    pub fn millis(self) -> i64 {
        i64::try_from(self.secs.saturating_mul(1000)).unwrap_or(i64::MAX)
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secs = self.secs;
        match secs {
            0 => f.write_str("0s"),
            _ if secs.is_multiple_of(86_400) => write!(f, "{}d", secs / 86_400),
            _ if secs.is_multiple_of(3_600) => write!(f, "{}h", secs / 3_600),
            _ if secs.is_multiple_of(60) => write!(f, "{}m", secs / 60),
            _ => write!(f, "{secs}s"),
        }
    }
}

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Span::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Span {
    fn schema_name() -> Cow<'static, str> {
        "Span".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^[0-9]+[smhd]$",
            "description": "A duration such as `30s`, `10m`, `2h` or `1d`."
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
#[schemars(
    description = "A dotted path: `payload.<field>` of the Event, `event.<id|kind|at_ms|source>`, `work_item.<key|state>` when the Trigger names a `work_item`, or `steps.<step id>.<field>` of an earlier step's output."
)]
pub struct Path(pub String);

impl Path {
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('.')
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
#[schemars(description = "Text where each `{{path}}` is replaced by the value at that path.")]
pub struct Template(pub String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    #[schemars(description = "The Event kind, such as `forge.pipeline_failed`.")]
    pub on: String,
    #[serde(default)]
    pub source: SourceSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The least time between two starts: 60s when left out, 5s at the least."
    )]
    pub min_interval: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The key of the Work Item the Event is about, such as `{{payload.issue.key}}`. The hub makes the Work Item in state `new` the first time it sees the key, the filter can read `work_item.state`, and only one run per key is live, across all rules."
    )]
    pub work_item: Option<Template>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceSpec {
    #[default]
    Any,
    Schedule(ScheduleSource),
    Webhook(WebhookSource),
    Forge(ForgeSource),
    Blueprint(BlueprintSource),
}

impl SourceSpec {
    pub fn watcher(&self) -> Option<&'static str> {
        match self {
            SourceSpec::Any | SourceSpec::Blueprint(_) => None,
            SourceSpec::Schedule(_) => Some("schedule"),
            SourceSpec::Webhook(_) => Some("webhook"),
            SourceSpec::Forge(_) => Some("forge"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The first run, in Unix milliseconds.")]
    pub at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Repeat every span, 60s at the least.")]
    pub every: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookSource {}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForgeSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Only merge requests of this forge project, such as `org/app`.")]
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlueprintSource {
    pub workspace: String,
    pub tracker: String,
    pub forge: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The profile the blueprint declares for its runs.")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    Not(Box<Filter>),
    Eq(Path, Value),
    In(Path, Vec<Value>),
    #[schemars(description = "`*` matches any run of characters, `?` one character.")]
    Glob(Path, String),
    Gt(Path, f64),
    Lt(Path, f64),
    Exists(Path),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reaction {
    pub steps: Vec<Step>,
    #[serde(default)]
    pub on_error: OnError,
    #[serde(default)]
    pub on_restart: OnRestart,
    #[serde(default)]
    pub concurrency: Concurrency,
}

impl Reaction {
    pub fn step_count(&self) -> usize {
        fn count(steps: &[Step]) -> usize {
            steps
                .iter()
                .map(|step| match step {
                    Step::If(branch) => 1 + count(&branch.then) + count(&branch.otherwise),
                    _ => 1,
                })
                .sum()
        }
        count(&self.steps)
    }

    pub fn runs_an_agent_in(&self, isolation: Isolation) -> bool {
        fn any(steps: &[Step], isolation: Isolation) -> bool {
            steps.iter().any(|step| match step {
                Step::If(branch) => {
                    any(&branch.then, isolation) || any(&branch.otherwise, isolation)
                }
                Step::RunAgent(run) => run.isolation == Some(isolation),
                _ => false,
            })
        }
        any(&self.steps, isolation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    Stop,
    #[default]
    NotifyOwner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnRestart {
    #[default]
    Resume,
    Abandon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "`single` skips an Event while a run of the rule is live; `queue` starts it after."
)]
pub enum Concurrency {
    #[default]
    Single,
    Queue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Post(Post),
    Ask(Ask),
    Wait(Wait),
    If(If),
    SendPrompt(SendPrompt),
    RunAgent(Box<RunAgent>),
    Transition(Transition),
    Card(Card),
    Deliver(Deliver),
    CreateIssues(CreateIssues),
    ReplyThreads(ReplyThreads),
}

impl Step {
    pub fn name(&self) -> &'static str {
        match self {
            Step::Post(_) => "post",
            Step::Ask(_) => "ask",
            Step::Wait(_) => "wait",
            Step::If(_) => "if",
            Step::SendPrompt(_) => "send_prompt",
            Step::RunAgent(_) => "run_agent",
            Step::Transition(_) => "transition",
            Step::Card(_) => "card",
            Step::Deliver(_) => "deliver",
            Step::CreateIssues(_) => "create_issues",
            Step::ReplyThreads(_) => "reply_threads",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Step::Post(s) => s.id.as_deref(),
            Step::Ask(s) => s.id.as_deref(),
            Step::Wait(s) => s.id.as_deref(),
            Step::If(s) => s.id.as_deref(),
            Step::SendPrompt(s) => s.id.as_deref(),
            Step::RunAgent(s) => s.id.as_deref(),
            Step::Transition(s) => s.id.as_deref(),
            Step::Card(s) => s.id.as_deref(),
            Step::Deliver(s) => s.id.as_deref(),
            Step::CreateIssues(s) => s.id.as_deref(),
            Step::ReplyThreads(s) => s.id.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "Posts a message to a Channel.")]
pub struct Post {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Names the step, so later steps read `steps.<id>.outcome`.")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub channel: Template,
    pub text: Template,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Asks the rule's owner in the Inbox; the outcome is the chosen option, or `timeout`."
)]
pub struct Ask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub text: Template,
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Waits `for` a span, or `until` an Event matches up to `timeout`; the outcome is `elapsed`, `matched` or `timeout`."
)]
pub struct Wait {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
    pub for_span: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Until>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Until {
    pub on: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "Runs `then` when `cond` holds, `else` otherwise.")]
pub struct If {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub cond: Filter,
    pub then: Vec<Step>,
    #[serde(rename = "else", default, skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Types a prompt into an Agent, at most once: a lost delivery ends as `unknown`, never as a second prompt."
)]
pub struct SendPrompt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub to: Target,
    pub text: Template,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Starts an Agent on a Machine the hub picks; the outcome is `done` once it started, with `agent`, `machine` and `channel`; with `role` it is `done` once the Agent ends that role with its report, which the output holds as `report`. A workspace rule runs it in a container unless `isolation` says `host`; `project` names the hub Project by id or name."
)]
pub struct RunAgent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub project: Template,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<Template>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The branch a new `branch` starts from, the one its work is delivered to, such as `develop`: the Machine fetches it from origin first. The Project's configured base when left out."
    )]
    pub base: Option<Template>,
    pub prompt: Template,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The Agent Kind, `claude` when left out.")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Box<AgentTarget>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviewers: Vec<Reviewer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collector: Option<Box<ReviewCollector>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<RunOn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<Isolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The role the Agent plays, such as `jig:triage`: the harness starts as that agent, and the step waits for the role report (a `STATUS:` line and one JSON block ending the last message). A failed run is retried twice."
    )]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The stage of the Work Item this run belongs to: a later run of the same stage resumes the same session. Needs `role` and the Trigger's `work_item`."
    )]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Named semaphores the run takes one permit of each, such as `cargo` or `stand`, on the Machine that runs it. A Machine grants as many permits of a name as its `machine_semaphores` setting says and any number of a name it does not list; the run waits for a Machine with a free permit and gives it back when its work is done."
    )]
    pub semaphores: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Hosts the run must reach, such as a tracker behind a VPN or an SSH stand host: `host`, `host:port` (443 when left out) or a git remote. The host of the Project's remote is always added. The run goes only to a Machine that reached them all at its last check, and waits with the unreachable host named otherwise."
    )]
    pub reaches: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_roles: Option<Box<super::follow::FollowRoles>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentTarget {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reviewer {
    pub role: String,
    #[serde(flatten)]
    pub target: AgentTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewCollector {
    pub field: String,
    pub pass: String,
    pub revise: String,
    pub findings: String,
    pub optional: String,
    #[serde(default)]
    pub same_revision: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Moves the run's Work Item from state `from` to state `to` only while it is still in `from`; the outcome is `done` with `from` and `to`. A Work Item in another state refuses it: the refusal goes to its log and the step fails."
)]
pub struct Transition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Posts a card of the role report of step `from` (a plan card: goal, done criterion, decisions, questions, validation; or the report's summary, verdict, risk and what was not checked) to the Work Item's Channel and the Inbox, and goes on without waiting. The first answer, from the Inbox or a comment in the issue that starts a line with `approve` or `reject`, settles the card and makes a `work_item.answered` Event with the card's `stage`; a later answer is logged as late."
)]
pub struct Card {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The id of an earlier `run_agent` step with a `role`.")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Paths of more reports, such as `payload.reports.implement.report`, whose fields fill in what the shown report lacks."
    )]
    pub also: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Instead of `from`: the path of a report to show again, such as `payload.plan`."
    )]
    pub report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The stage the answer's `work_item.answered` Event names; the stage of step `from` when left out."
    )]
    pub stage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Delivers the work of the Agent of step `from` to `to` on that Agent's Machine, only when the rule is personal and every `require` condition holds. Left out, `to` is the base branch new Worktrees of the Project start from: its `worktree_base` setting, or the first of `develop`, `main` and `master` it has. The branch is the one checked out in the Agent's Worktree. `via: push` rebases the Agent's branch on `to` and pushes it fast-forward, so the repository's pre-push checks run, then deletes the branch; `via: merge_request` merges the open pull request of the branch once its checks are green; `via: open` pushes the branch and opens a merge request into `to` with `title` and `body` (outcome `opened` with `merge_request`: `forge`, `project`, `iid`, `url`); `via: hand_back` runs the `review_process` setting's command with `handback <iid> --json` on the branch's open merge request, which sends it back for review the team's way (outcome `handed_back`, or `not_configured` when no `review_process` is set or it has no handback); `via: discard` drops the work. A Worktree a rule's run made is removed with its branch once its work is delivered by push or discarded. The outcome is `delivered`, `held` (with `failed`, the names of the conditions that do not hold), `conflict` (the rebase conflicts) or `checks_failed`; nothing is pushed unless it is `delivered`."
)]
pub struct Deliver {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[schemars(
        description = "The id of an earlier `run_agent` step whose Agent made the change, or the path of a stage's entry in `payload.reports`, such as `payload.reports.implement`."
    )]
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default)]
    pub via: Via,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The merge request's title, for `via: open`.")]
    pub title: Option<Template>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The merge request's description, for `via: open`.")]
    pub body: Option<Template>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require: Vec<Condition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Creates the slices of a split as child issues of `parent` on the owner's daemon that binds its tracker: in their order, each linked to the parent, blocked by the issues of its `blockedBy` slices with the tracker's own link (or, where the tracker has none, a `Blocked by:` line in its body), and a slice `for: factory` labelled with the intake label, so the tracker Watcher takes it once its blockers are closed. The outcome is `created` with `issues` (`n`, `key`, `for`), `order_in_body` and `text`."
)]
pub struct CreateIssues {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[schemars(description = "The issue the slices belong to, such as `{{work_item.key}}`.")]
    pub parent: Template,
    #[schemars(
        description = "The path of the slices, such as `payload.plan.slices`: each with `n`, `title`, `body`, `blockedBy` and `for`."
    )]
    pub slices: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    #[default]
    Push,
    MergeRequest,
    Open,
    HandBack,
    #[schemars(
        description = "Delivers nothing: stops the Agents in the Worktree of step `from`, removes the Worktree and its branch; the outcome is `discarded`."
    )]
    Discard,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "Posts the replies of a review-thread report (`mr`: `forge`, `project`, `iid`; `threads`: `thread`, `decision`, `reply`, `draft`) on the merge request's threads, on the owner's daemon: with `drafts: false` the replies that do not wait for the owner, with `drafts: true` the drafts the owner approved. A thread with no reply is left alone. The outcome is `replied` with `posted` and `waiting`, the drafts still held."
)]
pub struct ReplyThreads {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[schemars(
        description = "The path of the report, such as `steps.fix.report` or `payload.plan`."
    )]
    pub report: String,
    #[serde(default)]
    pub drafts: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "A named condition: `failed` lists its `name` when `cond` does not hold.")]
pub struct Condition {
    pub name: String,
    pub cond: Filter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunOn {
    #[schemars(
        description = "A Machine, by name; `{{steps.<id>.machine}}` names the Machine an earlier `run_agent` step ran on."
    )]
    Machine(String),
    #[schemars(description = "Any Machine of the publisher or of the team that has every label.")]
    Label(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    #[schemars(description = "An existing Agent, by id.")]
    Agent(String),
    #[schemars(description = "The Agent working on this branch.")]
    AgentOnBranch(Template),
    #[schemars(description = "A new Agent in this Worktree.")]
    NewAgent(NewAgent),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAgent {
    pub worktree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The Agent Kind, `claude` when left out.")]
    pub kind: Option<String>,
}
