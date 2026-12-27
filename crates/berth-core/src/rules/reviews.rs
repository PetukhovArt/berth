use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::{ReviewCollector, RunAgent};

impl ReviewCollector {
    pub fn check(&self) -> Result<(), &'static str> {
        let mut keys = BTreeSet::from([
            "status",
            "questions",
            "summary",
            "decisions",
            "evidence",
            "notChecked",
            "head",
            "base",
        ]);
        for field in [&self.field, &self.findings, &self.optional] {
            if field.trim().is_empty() || field.contains('.') || !keys.insert(field.as_str()) {
                return Err("collector fields must be distinct, non-reserved report keys");
            }
        }
        if self.pass.trim().is_empty() || self.revise.trim().is_empty() || self.pass == self.revise
        {
            return Err("the collector needs distinct, non-empty pass and revise values");
        }
        Ok(())
    }
}

pub(super) fn collect<'a>(
    run: &RunAgent,
    results: impl Iterator<Item = &'a Result<Value, String>>,
) -> Result<Value, String> {
    let c = run.collector.as_ref().ok_or("missing review collector")?;
    let mut fixes = BTreeSet::new();
    let mut consider = BTreeSet::new();
    let mut status = "done";
    let mut summaries = Vec::new();
    let mut questions = Vec::new();
    let mut decisions = Vec::new();
    let mut evidence = BTreeSet::new();
    let mut unchecked = BTreeSet::new();
    let mut revision = None;
    let mut machine = Value::Null;
    for (reviewer, result) in run.reviewers.iter().zip(results) {
        let output = result
            .as_ref()
            .map_err(|why| format!("{}: {why}", reviewer.role))?;
        let report = &output["report"];
        let invalid = || format!("invalid review report from {}", reviewer.role);
        if machine.is_null() {
            machine = output["machine"].clone();
        }
        let state = report["status"].as_str().ok_or_else(invalid)?;
        match state {
            "blocked" => status = "blocked",
            "question" if status != "blocked" => status = "question",
            "issues" if status == "done" => status = "issues",
            "question" | "issues" | "done" => {}
            _ => return Err(invalid()),
        }
        if let Some(summary) = report["summary"].as_str() {
            summaries.push(format!("{}: {summary}", reviewer.role));
        }
        if let Some(items) = report["questions"].as_array() {
            questions.extend(items.iter().cloned());
        }
        if let Some(items) = report["decisions"].as_array() {
            decisions.extend(items.iter().cloned());
        }
        let strings = |name: &str| -> Result<Vec<&str>, String> {
            let Some(values) = report.get(name) else {
                return Ok(Vec::new());
            };
            values
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(invalid)
                })
                .collect()
        };
        let findings = strings(&c.findings)?;
        let checks = strings("evidence")?;
        let gaps = strings("notChecked")?;
        if state == "done" {
            let expected = if findings.is_empty() {
                &c.pass
            } else {
                &c.revise
            };
            if report[&c.field].as_str() != Some(expected) {
                return Err(invalid());
            }
            if c.same_revision {
                if report.get(&c.findings).is_none()
                    || checks.is_empty()
                    || (findings.is_empty() && !gaps.is_empty())
                {
                    return Err(invalid());
                }
                let hash = |key: &str| {
                    report[key]
                        .as_str()
                        .filter(|s| {
                            matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        .ok_or_else(invalid)
                };
                let pair = (hash("head")?, hash("base")?);
                if revision.replace(pair).is_some_and(|prev| prev != pair) {
                    return Err("reviewers checked different revisions".to_owned());
                }
            }
        }
        evidence.extend(checks);
        unchecked.extend(gaps);
        fixes.extend(findings);
        consider.extend(strings(&c.optional)?);
    }
    consider.retain(|entry| !fixes.contains(entry));
    if status == "done" && fixes.is_empty() && !unchecked.is_empty() {
        status = "blocked";
    }
    let verdict = if status == "done" && fixes.is_empty() {
        &c.pass
    } else {
        &c.revise
    };
    let mut report = json!({
        "status": status, (&c.field): verdict, (&c.findings): fixes, (&c.optional): consider,
        "questions": questions, "decisions": decisions, "summary": summaries.join("\n"),
        "evidence": evidence, "notChecked": unchecked,
    });
    if let Some((head, base)) = revision {
        report["head"] = json!(head);
        report["base"] = json!(base);
    }
    Ok(json!({
        "stage": run.stage, "status": status, "machine": machine, "report": report, "text": report.to_string()
    }))
}
