use serde_json::Value;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    value[key].as_array().cloned().unwrap_or_default()
}

fn section(out: &mut String, title: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    out.push_str(&format!("\n{title}:\n"));
    for line in lines {
        out.push_str(&format!("- {line}\n"));
    }
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    list(value, key)
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn verifier(report: &Value) -> String {
    let mut out = format!("Verification: {}\n", text(report, "verdict"));
    let items = list(report, "items");
    let line = |item: &Value| {
        let set = match text(item, "set") {
            "" => String::new(),
            set => format!(" ({set})"),
        };
        format!("{}{set}: {}", text(item, "item"), text(item, "check"))
    };
    let with = |result: &str| -> Vec<String> {
        items
            .iter()
            .filter(|i| text(i, "result") == result)
            .map(line)
            .collect()
    };
    section(&mut out, "Evidence", &with("passed"));
    section(&mut out, "Failed", &with("failed"));
    let mut unchecked = with("not checked");
    unchecked.extend(strings(report, "notChecked"));
    section(&mut out, "Not checked", &unchecked);
    section(&mut out, "Questions", &with("question"));
    out
}

fn implementer(report: &Value) -> String {
    let risk = &report["risk"];
    let mut out = format!("Risk: {} ({})\n", text(risk, "level"), text(risk, "why"));
    section(&mut out, "Gaps left open", &strings(risk, "open"));
    section(&mut out, "Risk floor", &strings(risk, "floor"));
    let commits: Vec<String> = list(report, "commits")
        .iter()
        .map(|c| {
            let sha = text(c, "sha");
            format!("{} {}", &sha[..sha.len().min(8)], text(c, "subject"))
        })
        .collect();
    section(&mut out, "Commits", &commits);
    out
}

fn examiner(report: &Value) -> String {
    let mut out = String::from("jig:hidden-scenarios\n");
    for s in list(report, "scenarios") {
        out.push_str(&format!("{}: {}\n", text(&s, "id"), text(&s, "scenario")));
    }
    out
}

pub(crate) fn render(role: &str, report: &Value) -> String {
    match role.trim_start_matches("jig:") {
        "verifier" => verifier(report),
        "implementer" if report["risk"].is_object() => implementer(report),
        "examiner" => examiner(report),
        _ => text(report, "summary").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_verifier_report_reads_as_evidence_and_what_was_not_checked() {
        let report = json!({
            "verdict": "PASS+NOTES",
            "items": [
                { "item": "HP-1", "set": "visible", "check": "cargo test", "result": "passed" },
                { "item": "HID-2", "set": "hidden", "check": "live run", "result": "not checked" },
            ],
            "notChecked": ["macOS"],
        });
        assert_eq!(
            render("jig:verifier", &report),
            "Verification: PASS+NOTES\n\nEvidence:\n- HP-1 (visible): cargo test\n\nNot checked:\n- HID-2 (hidden): live run\n- macOS\n"
        );
    }

    #[test]
    fn an_implementer_report_reads_as_its_risk_and_commits() {
        let report = json!({
            "risk": { "level": "low", "why": "one module", "open": [], "floor": [] },
            "commits": [{ "sha": "0123456789ab", "subject": "fix: x" }],
        });
        assert_eq!(
            render("jig:implementer", &report),
            "Risk: low (one module)\n\nCommits:\n- 01234567 fix: x\n"
        );
    }
}
