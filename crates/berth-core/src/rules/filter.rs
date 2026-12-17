use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::ast::{Filter, Path, SourceSpec, Trigger};
use super::template::render;
use crate::watcher::{Event, Source};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleEvent {
    pub id: String,
    #[serde(default = "no_source")]
    pub source: Source,
    pub at_ms: i64,
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

fn no_source() -> Source {
    Source::new("", "")
}

impl RuleEvent {
    pub fn from_event(event: &Event) -> RuleEvent {
        let tagged = serde_json::to_value(&event.kind).unwrap_or(Value::Null);
        RuleEvent {
            id: event.id.clone(),
            source: event.source.clone(),
            at_ms: event.at_ms,
            kind: tagged["kind"].as_str().unwrap_or_default().to_owned(),
            payload: tagged["payload"].clone(),
        }
    }

    pub fn from_json(mut value: Value) -> Result<RuleEvent, String> {
        if let Some(tagged) = value.get("kind").filter(|kind| kind.is_object()).cloned() {
            value["kind"] = tagged["kind"].clone();
            value["payload"] = tagged["payload"].clone();
        }
        serde_json::from_value(value).map_err(|e| format!("not an Event: {e}"))
    }

    fn facts(&self) -> Value {
        json!({
            "v": crate::watcher::EVENT_VERSION,
            "id": self.id,
            "kind": self.kind,
            "at_ms": self.at_ms,
            "source": { "watcher": self.source.watcher, "instance": self.source.instance },
        })
    }
}

pub fn context(event: &RuleEvent, steps: Value) -> Value {
    json!({ "event": event.facts(), "payload": event.payload, "steps": steps })
}

pub fn lookup<'a>(context: &'a Value, path: &Path) -> Option<&'a Value> {
    path.segments().try_fold(context, |node, seg| match node {
        Value::Object(map) => map.get(seg),
        Value::Array(items) => seg.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    })
}

pub fn trigger_matches(trigger: &Trigger, event: &RuleEvent) -> Result<(), String> {
    source_matches(trigger, event)?;
    filter_holds(trigger, event, None)
}

pub const WORK_ITEM_NEW: &str = "new";

pub fn work_item_key(trigger: &Trigger, event: &RuleEvent) -> Option<String> {
    let template = trigger.work_item.as_ref()?;
    let key = render(&template.0, &context(event, json!({})), false);
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_owned())
}

pub fn filter_holds(
    trigger: &Trigger,
    event: &RuleEvent,
    work_item: Option<(&str, &str)>,
) -> Result<(), String> {
    let mut context = context(event, json!({}));
    if let Some((key, state)) = work_item {
        context["work_item"] = json!({ "key": key, "state": state });
    }
    match &trigger.filter {
        Some(filter) if !holds(filter, &context) => Err("the filter does not hold".to_owned()),
        _ => Ok(()),
    }
}

pub fn source_matches(trigger: &Trigger, event: &RuleEvent) -> Result<(), String> {
    if event.kind != trigger.on {
        return Err(format!(
            "the Event is `{}`, the Trigger is on `{}`",
            event.kind, trigger.on
        ));
    }
    if let Some(watcher) = trigger
        .source
        .watcher()
        .filter(|watcher| event.source.watcher != *watcher)
    {
        return Err(format!(
            "the Event comes from `{}`, the Trigger takes `{watcher}`",
            event.source.watcher
        ));
    }
    if let SourceSpec::Blueprint(binding) = &trigger.source {
        let payload = &event.payload;
        if event.kind.starts_with("tracker.") && payload["workspace"] != binding.workspace {
            return Err("different tracker workspace".into());
        }
        if event.kind.starts_with("forge.") && payload["merge_request"]["project"] != binding.forge
        {
            return Err("different forge project".into());
        }
        let key = work_item_key(trigger, event).ok_or("missing work item key")?;
        let matches = match key.rsplit_once('!') {
            Some((project, number)) => project == binding.forge && number.parse::<u64>().is_ok(),
            None => crate::tracker::split_issue_key(&key)
                .is_some_and(|(project, _)| project == binding.tracker),
        };
        if !matches {
            return Err("work item outside blueprint binding".into());
        }
    }
    if let SourceSpec::Forge(forge) = &trigger.source {
        let project = event.payload["merge_request"]["project"].as_str();
        if let Some(want) = forge
            .project
            .as_deref()
            .filter(|want| project != Some(*want))
        {
            return Err(format!("the merge request is not in `{want}`"));
        }
    }
    Ok(())
}

pub fn holds(filter: &Filter, context: &Value) -> bool {
    match filter {
        Filter::All(items) => items.iter().all(|item| holds(item, context)),
        Filter::Any(items) => items.iter().any(|item| holds(item, context)),
        Filter::Not(inner) => !holds(inner, context),
        Filter::Eq(path, want) => same(lookup(context, path).unwrap_or(&Value::Null), want),
        Filter::In(path, list) => match lookup(context, path) {
            Some(Value::Array(items)) => items
                .iter()
                .any(|item| list.iter().any(|want| same(item, want))),
            Some(value) => list.iter().any(|want| same(value, want)),
            None => false,
        },
        Filter::Glob(path, pattern) => lookup(context, path)
            .and_then(Value::as_str)
            .is_some_and(|text| glob(pattern, text)),
        Filter::Gt(path, n) => number(context, path).is_some_and(|value| value > *n),
        Filter::Lt(path, n) => number(context, path).is_some_and(|value| value < *n),
        Filter::Exists(path) => lookup(context, path).is_some_and(|value| !value.is_null()),
    }
}

pub fn resolve(filter: &Filter, context: &Value) -> Filter {
    let text = |value: &Value| match value {
        Value::String(text) => Value::String(render(text, context, false)),
        other => other.clone(),
    };
    match filter {
        Filter::All(items) => Filter::All(items.iter().map(|f| resolve(f, context)).collect()),
        Filter::Any(items) => Filter::Any(items.iter().map(|f| resolve(f, context)).collect()),
        Filter::Not(inner) => Filter::Not(Box::new(resolve(inner, context))),
        Filter::Eq(path, value) => Filter::Eq(path.clone(), text(value)),
        Filter::In(path, list) => Filter::In(path.clone(), list.iter().map(text).collect()),
        Filter::Glob(path, pattern) => Filter::Glob(path.clone(), render(pattern, context, false)),
        other => other.clone(),
    }
}

fn number(context: &Value, path: &Path) -> Option<f64> {
    match lookup(context, path)? {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Number(n), Value::String(text)) | (Value::String(text), Value::Number(n)) => {
            text.trim().parse::<f64>().ok() == n.as_f64()
        }
        _ => a == b,
    }
}

fn glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some('?') => {
                p += 1;
                t += 1;
            }
            Some(c) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    p = sp + 1;
                    t = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}
