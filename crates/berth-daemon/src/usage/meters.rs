mod events;
use super::capture;
use super::{sources, Cursor, Evidence, HistoryRoot, Meter, ModelTokens, Reader};
use berth_core::model_access::usage::UsageBuckets;
use berth_core::{claude_profiles, cli_profiles, codex_profiles};
use serde::Deserialize;

pub(crate) static CLAUDE: Meter = Meter {
    profile_home: claude_profiles::config_dir,
    locate: sources::claude,
    capture: capture::claude,
    root: HistoryRoot::Synced("projects"),
    reader: Reader::Lines(claude),
};
pub(crate) static ANTIGRAVITY: Meter = Meter {
    profile_home: |id| cli_profiles::home(id).map(|p| cli_profiles::antigravity_data_dir(&p)),
    locate: sources::antigravity,
    capture: events::antigravity,
    root: HistoryRoot::Synced("brain"),
    reader: Reader::Lines(antigravity),
};
pub(crate) static CODEX: Meter = Meter {
    profile_home: codex_profiles::home,
    locate: sources::codex,
    capture: events::codex,
    root: HistoryRoot::SharedSessions,
    reader: Reader::Lines(codex),
};
pub(crate) static GROK: Meter = Meter {
    profile_home: cli_profiles::home,
    locate: sources::grok,
    capture: events::grok,
    root: HistoryRoot::Project,
    reader: Reader::Snapshot(grok),
};

#[derive(Deserialize)]
struct Step {
    created_at: Option<String>,
    step_index: u64,
    model: Option<String>,
    input_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

impl Step {
    fn completed(line: &[u8]) -> serde_json::Result<Option<Self>> {
        #[derive(Deserialize)]
        struct Header {
            #[serde(default)]
            r#type: String,
            status: Option<String>,
        }
        let header: Header = serde_json::from_slice(line)?;
        if header.r#type != "PLANNER_RESPONSE" || header.status.is_some_and(|s| s != "DONE") {
            return Ok(None);
        }
        serde_json::from_slice(line).map(Some)
    }
}

fn antigravity(cursor: &mut Cursor, line: &[u8]) {
    let step = match Step::completed(line) {
        Ok(Some(step)) => step,
        Ok(None) => return,
        Err(_) => {
            cursor.missing |= !line.trim_ascii().is_empty();
            return;
        }
    };
    let (Some(input), Some(output)) = (step.input_tokens, step.output_tokens) else {
        cursor.missing = true;
        return;
    };
    if step.cache_read_tokens.is_none() {
        cursor.missing = true;
        if input == 0 && output == 0 {
            return;
        }
    }
    let amount = ModelTokens {
        input,
        cache_read: step.cache_read_tokens.unwrap_or_default(),
        output,
        ..Default::default()
    };
    cursor.record(
        Evidence::Step(step.step_index),
        step.cache_read_tokens.and(step.model),
        amount,
        None,
    );
}

#[derive(Deserialize, Clone, Copy)]
pub(super) struct Counts {
    #[serde(alias = "inputTokens")]
    input_tokens: Option<u64>,
    #[serde(alias = "cachedReadTokens")]
    cached_input_tokens: Option<u64>,
    #[serde(alias = "outputTokens")]
    output_tokens: Option<u64>,
    #[serde(alias = "reasoningTokens")]
    reasoning_output_tokens: Option<u64>,
    #[serde(default, alias = "cacheCreationTokens")]
    cache_write_input_tokens: u64,
    #[serde(alias = "totalTokens")]
    total_tokens: Option<u64>,
}

impl Counts {
    fn total(self) -> Option<u64> {
        self.input_tokens?.checked_add(self.output_tokens?)
    }

    fn valid(self) -> bool {
        if self.input_tokens.is_some_and(|n| {
            n.checked_sub(self.cache_write_input_tokens)
                .is_none_or(|left| self.cached_input_tokens.is_some_and(|c| c > left))
        }) || self
            .output_tokens
            .zip(self.reasoning_output_tokens)
            .is_some_and(|(o, r)| r > o)
        {
            return false;
        }
        match (self.input_tokens, self.output_tokens) {
            (Some(i), Some(o)) => i
                .checked_add(o)
                .is_some_and(|n| self.total_tokens.is_none_or(|t| t == n)),
            _ => true,
        }
    }

    fn amount(self) -> Option<ModelTokens> {
        if !self.valid() {
            return None;
        }
        let cache_read = self.cached_input_tokens?;
        Some(ModelTokens {
            input: self.input_tokens? - cache_read - self.cache_write_input_tokens,
            output: self.output_tokens?,
            cache_read,
            cache_write_5m: self.cache_write_input_tokens,
            ..Default::default()
        })
    }

    fn confirms(self, (min, max): (u64, u64), last: Option<Self>) -> bool {
        let (min, max) = match self.reasoning_output_tokens {
            Some(r) if (min..=max).contains(&r) => (r, r),
            Some(_) => return false,
            None => (min, max),
        };
        let Some(last) = last else {
            return true;
        };
        let Some(rest) = self.delta(last).and_then(Self::amount) else {
            return false;
        };
        last.amount().is_some()
            && last
                .reasoning_output_tokens
                .is_none_or(|r| r <= max && r + rest.output >= min)
    }

    fn delta(self, previous: Self) -> Option<Self> {
        Some(Self {
            input_tokens: Some(self.input_tokens?.checked_sub(previous.input_tokens?)?),
            cached_input_tokens: Some(
                self.cached_input_tokens?
                    .checked_sub(previous.cached_input_tokens?)?,
            ),
            output_tokens: Some(self.output_tokens?.checked_sub(previous.output_tokens?)?),
            reasoning_output_tokens: None,
            cache_write_input_tokens: self
                .cache_write_input_tokens
                .checked_sub(previous.cache_write_input_tokens)?,
            total_tokens: None,
        })
    }
}

#[derive(Deserialize)]
struct CodexLine {
    timestamp: Option<String>,
    r#type: String,
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    r#type: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    #[serde(default)]
    info: Measurement<Info>,
    #[serde(default)]
    rate_limits: serde_json::Value,
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Measurement<T> {
    Data(T),
    Null(()),
    Invalid(serde::de::IgnoredAny),
    #[default]
    #[serde(skip)]
    Missing,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Counts>,
    last_token_usage: Option<Counts>,
}

fn codex(cursor: &mut Cursor, line: &[u8]) {
    let Ok(row) = serde_json::from_slice::<CodexLine>(line) else {
        return;
    };
    let pl = row.payload;
    if row.r#type == "turn_context" {
        cursor.model = pl.model;
        cursor.effort = pl.effort.filter(|s| {
            matches!(
                s.as_str(),
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent"
            )
        });
        return;
    }
    if row.r#type != "event_msg" || pl.r#type.as_deref() != Some("token_count") {
        return;
    }
    let info = match pl.info {
        Measurement::Null(()) if pl.rate_limits.is_object() => return,
        Measurement::Data(info) => info,
        _ => {
            cursor.pending = true;
            return;
        }
    };
    let Some(endpoint) = info.total_token_usage.filter(|s| s.amount().is_some()) else {
        cursor.pending = true;
        return;
    };
    let previous = cursor.previous;
    let diff = match previous {
        Some(prev) => endpoint.delta(prev),
        None => Some(endpoint),
    };
    let Some((diff, delta)) = diff.and_then(|d| Some((d, d.amount()?))) else {
        cursor.pending = true;
        return;
    };
    let last = info.last_token_usage;
    if delta == ModelTokens::default() {
        cursor.pending = !endpoint.confirms(cursor.reasoning, last);
        if previous.is_none() && !cursor.pending {
            cursor.previous = Some(endpoint);
            cursor.record(Evidence::Counter, cursor.model.clone(), delta, None);
        }
        return;
    }
    cursor.pending = false;
    cursor.previous = Some(endpoint);
    let split = last.and_then(|l| Some((l.amount()?, diff.delta(l)?.amount()?)));
    let last_reasoning = last.and_then(|l| l.reasoning_output_tokens);
    let (min, max) = cursor.reasoning;
    let mut bounds = (min, max + delta.output);
    if let (Some((recent, _)), Some(value)) = (&split, last_reasoning) {
        bounds.0 += value;
        bounds.1 -= recent.output - value;
    }
    let reasoning_ok = match endpoint.reasoning_output_tokens {
        Some(value) if (bounds.0..=bounds.1).contains(&value) => {
            cursor.reasoning = (value, value);
            true
        }
        Some(_) => {
            cursor.reasoning = (min, max + delta.output);
            false
        }
        None => {
            cursor.reasoning = bounds;
            cursor.partial = true;
            true
        }
    };
    let Some((recent, gap)) = split.filter(|_| reasoning_ok) else {
        if previous.is_some() {
            cursor.record(Evidence::Counter, None, delta, None);
        } else {
            cursor.missing = true;
        }
        return;
    };
    if gap != ModelTokens::default() {
        if previous.is_some() {
            cursor.record(Evidence::Counter, None, gap, None);
        } else {
            cursor.missing = true;
        }
    }
    cursor.record(
        Evidence::Counter,
        cursor.model.clone(),
        recent,
        last_reasoning,
    );
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grok {
    session_id: Option<String>,
    session: Option<Counts>,
    #[serde(default)]
    turns: Vec<Turn>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    ended_at: Option<String>,
    turn_number: Option<u64>,
    primary_model_id: Option<String>,
    #[serde(flatten)]
    counts: Counts,
}

fn grok_summary(data: &[u8], id: &str) -> Option<(Grok, bool)> {
    let mut summary = serde_json::from_slice::<Grok>(data).ok()?;
    if summary.session_id.as_deref().is_some_and(|s| s != id) {
        return None;
    }
    let mut partial = summary.session.is_none() || summary.session_id.is_none();
    let mut seen = std::collections::HashSet::new();
    summary.turns.retain(|turn| {
        let unique = turn.counts.amount() == Some(ModelTokens::default())
            || turn.turn_number.is_none_or(|id| seen.insert(id));
        partial |= !unique;
        unique
    });
    if let Some(session) = summary.session {
        if !session.valid()
            || session.total().is_none()
            || !summary.turns.is_empty() && !reconciles(session, &summary.turns)
        {
            return None;
        }
        partial |=
            session.cached_input_tokens.is_none() || session.reasoning_output_tokens.is_none();
    }
    Some((summary, partial))
}

fn grok(cursor: &mut Cursor, data: &[u8]) -> bool {
    let Some((summary, partial)) = grok_summary(data, &cursor.session_id) else {
        return false;
    };
    cursor.partial |= partial;
    let turns = summary.turns;
    let incomplete = turns
        .iter()
        .any(|t| t.turn_number.is_none() || t.counts.amount().is_none());
    if let Some(session) = summary.session {
        if turns.is_empty() || incomplete {
            cursor.partial = true;
            if let Some(amount) = session.amount() {
                cursor.record(
                    Evidence::Counter,
                    None,
                    amount,
                    session.reasoning_output_tokens,
                );
            } else {
                cursor.missing = true;
            }
            return true;
        }
    }
    for turn in turns {
        let counts = turn.counts;
        if !counts.valid() {
            return false;
        }
        let (Some(id), Some(amount)) = (turn.turn_number, counts.amount()) else {
            cursor.missing = true;
            continue;
        };
        cursor.partial |= counts.reasoning_output_tokens.is_none();
        cursor.record(
            Evidence::Turn(id),
            turn.primary_model_id,
            amount,
            counts.reasoning_output_tokens,
        );
    }
    true
}

fn reconciles(session: Counts, turns: &[Turn]) -> bool {
    if turns.iter().any(|t| !t.counts.valid())
        || turns.iter().try_fold(0u64, |sum, t| {
            sum.checked_add(t.counts.cache_write_input_tokens)
        }) != Some(session.cache_write_input_tokens)
    {
        return false;
    }
    let fits = |budget: u64,
                expected: Option<u64>,
                parent: fn(Counts) -> Option<u64>,
                child: fn(Counts) -> Option<u64>| {
        let mut left = budget;
        let mut known = 0u64;
        let mut capacity = 0u64;
        let mut parent_missing = false;
        let mut both_missing = false;
        for turn in turns {
            let (total, part) = (parent(turn.counts), child(turn.counts));
            let Some(rest) = left.checked_sub(total.or(part).unwrap_or_default()) else {
                return false;
            };
            left = rest;
            parent_missing |= total.is_none();
            match (total, part) {
                (_, Some(value)) => known += value,
                (Some(max), None) => capacity += max,
                (None, None) => both_missing = true,
            }
        }
        if both_missing {
            capacity += left;
        }
        (parent_missing || left == 0)
            && expected.is_none_or(|n| (known..=known + capacity).contains(&n))
    };
    fits(
        session.input_tokens.unwrap() - session.cache_write_input_tokens,
        session.cached_input_tokens,
        |c| c.input_tokens.map(|n| n - c.cache_write_input_tokens),
        |c| c.cached_input_tokens,
    ) && fits(
        session.output_tokens.unwrap(),
        session.reasoning_output_tokens,
        |c| c.output_tokens,
        |c| c.reasoning_output_tokens,
    )
}

pub(super) fn claude(cursor: &mut Cursor, line: &[u8]) {
    let Ok(entry) = serde_json::from_slice::<Entry>(line) else {
        cursor.missing |= !line.trim_ascii().is_empty();
        return;
    };
    if entry.r#type == "custom-title" {
        if let Some(t) = entry.custom_title.filter(|t| !t.trim().is_empty()) {
            cursor.title = Some(t);
        }
        return;
    }
    match entry.measured() {
        Ok(Some(assistant)) => assistant.record(cursor),
        Err(()) => cursor.missing = true,
        Ok(None) => {}
    }
}

#[derive(Deserialize)]
struct OutputDetails {
    thinking_tokens: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Entry {
    pub(super) timestamp: Option<String>,
    pub(super) session_id: Option<String>,
    pub(super) agent_id: Option<String>,
    pub(super) is_sidechain: Option<bool>,
    #[serde(default)]
    r#type: String,
    message: Option<Message>,
    custom_title: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<Box<str>>,
    model: Option<String>,
    usage: Option<Measurement<Usage>>,
}

fn present_count<'de, D: serde::Deserializer<'de>>(field: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(field).map(Some)
}

#[derive(Deserialize)]
struct Usage {
    output_tokens_details: Option<OutputDetails>,
    #[serde(default, deserialize_with = "present_count")]
    input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    output_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    cache_read_input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    cache_creation_input_tokens: Option<u64>,
    cache_creation: Option<CacheCreation>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default, deserialize_with = "present_count")]
    ephemeral_5m_input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    ephemeral_1h_input_tokens: Option<u64>,
}

pub(super) struct Assistant {
    pub(super) id: Option<Box<str>>,
    pub(super) model: Option<String>,
    pub(super) buckets: UsageBuckets,
    pub(super) incomplete: bool,
    inconsistent: bool,
}

impl Entry {
    pub(super) fn measured(self) -> Result<Option<Assistant>, ()> {
        if self.r#type != "assistant" {
            return Ok(None);
        }
        let Some(message) = self.message else {
            return Ok(None);
        };
        if message.model.as_deref() == Some("<synthetic>") {
            return Ok(None);
        }
        match message.usage {
            Some(Measurement::Data(usage)) => Ok(Some(usage.assistant(message.id, message.model))),
            Some(_) => Err(()),
            None => Ok(None),
        }
    }
}

impl Usage {
    fn assistant(self, id: Option<Box<str>>, model: Option<String>) -> Assistant {
        let (cache_write_5m, cache_write_1h) = match &self.cache_creation {
            Some(c) => (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens),
            None => (self.cache_creation_input_tokens, None),
        };
        let buckets = UsageBuckets {
            input: self.input_tokens,
            output: self.output_tokens,
            cache_read: self.cache_read_input_tokens,
            cache_write_5m,
            cache_write_1h,
            reasoning: self
                .output_tokens_details
                .as_ref()
                .and_then(|d| d.thinking_tokens),
        };
        let inconsistent = self.cache_creation.is_some()
            && self.cache_creation_input_tokens.is_some_and(|total| {
                cache_write_5m.and_then(|m| m.checked_add(cache_write_1h?)) != Some(total)
            });
        let incomplete = inconsistent
            || buckets.input.is_none()
            || buckets.output.is_none()
            || buckets.cache_read.is_none()
            || buckets.cache_write_5m.is_none()
            || (self.cache_creation.is_some() && buckets.cache_write_1h.is_none());
        Assistant {
            id: id.filter(|id| !id.trim().is_empty()),
            model,
            buckets,
            incomplete,
            inconsistent,
        }
    }
}

impl Assistant {
    fn record(self, cursor: &mut Cursor) {
        let buckets = self.buckets;
        let amount = ModelTokens {
            model: String::new(),
            input: buckets.input.unwrap_or_default(),
            output: buckets.output.unwrap_or_default(),
            cache_read: buckets.cache_read.unwrap_or_default(),
            cache_write_5m: buckets.cache_write_5m.unwrap_or_default(),
            cache_write_1h: buckets.cache_write_1h.unwrap_or_default(),
        };
        if self.incomplete {
            if amount == ModelTokens::default() {
                cursor.missing = true;
                return;
            }
            cursor.missing |= self.inconsistent;
            cursor.omitted |= !self.inconsistent;
        }
        cursor.record(
            self.id.map_or(Evidence::Unidentified, Evidence::Message),
            self.model,
            amount,
            buckets.reasoning,
        );
    }
}
