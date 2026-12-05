use berth_core::rules::filter::RuleEvent;
use serde_json::Value;

const CAUSE_TAG: &str = "rule-run";
const MAX_DEPTH: u32 = 3;

pub(super) struct Cause {
    pub(super) run: String,
    pub(super) rule: String,
    pub(super) depth: u32,
}

impl Cause {
    pub(super) fn refusal(&self, rule: &str) -> Option<String> {
        if self.rule == rule {
            return Some(format!(
                "it came from a post of this rule's own run {}, and a rule does not start itself",
                self.run
            ));
        }
        (self.depth >= MAX_DEPTH).then(|| {
            format!(
                "it came from a chain of {} rule runs, and rules chain at most {MAX_DEPTH} deep",
                self.depth
            )
        })
    }
}

pub(super) fn of(event: &RuleEvent) -> Option<Cause> {
    let tags = event.payload.pointer("/mention/event/tags")?.as_array()?;
    tags.iter().find_map(|tag| {
        let part = |i: usize| tag.get(i).and_then(Value::as_str);
        if part(0)? != CAUSE_TAG {
            return None;
        }
        Some(Cause {
            run: part(1)?.to_owned(),
            rule: part(2)?.to_owned(),
            depth: part(3)?.parse().ok()?,
        })
    })
}

pub(super) fn tag(run: &str, rule: &str, started_by: Option<&RuleEvent>) -> Vec<String> {
    let depth = started_by.and_then(of).map_or(0, |cause| cause.depth) + 1;
    vec![
        CAUSE_TAG.to_owned(),
        run.to_owned(),
        rule.to_owned(),
        depth.to_string(),
    ]
}
