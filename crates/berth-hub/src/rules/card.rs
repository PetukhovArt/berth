use std::collections::BTreeMap;

use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::{CardAnswer, CardOverride, Source, WorkItemAnswered};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::frame::Out;
use crate::store::{
    now_ms, Store, EVENT_TAG, KIND_ANSWER, KIND_MESSAGE, KIND_SETTLED, RULE_TAG, VIA_COORDINATOR,
};
use crate::work_items;

pub(crate) const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS work_item_cards (
      work_item TEXT NOT NULL, seq INTEGER NOT NULL, channel TEXT NOT NULL, owner TEXT NOT NULL,
      run TEXT NOT NULL, report TEXT NOT NULL, text TEXT NOT NULL, status TEXT NOT NULL,
      source TEXT, handled INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, stage TEXT,
      reports TEXT,
      PRIMARY KEY (work_item, seq));";

pub(crate) fn prepare(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(TABLE)?;
    let has_stage: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('work_item_cards') WHERE name = 'stage')",
        [],
        |r| r.get(0),
    )?;
    if !has_stage {
        db.execute_batch("ALTER TABLE work_item_cards ADD COLUMN stage TEXT;")?;
    }
    let has_reports: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('work_item_cards') WHERE name = 'reports')",
        [],
        |r| r.get(0),
    )?;
    if !has_reports {
        db.execute_batch("ALTER TABLE work_item_cards ADD COLUMN reports TEXT;")?;
    }
    Ok(())
}

pub(crate) const OPEN: &str = "open";
const ANSWERED: &str = "answered";
const SUPERSEDED: &str = "superseded";
const INBOX: &str = "Inbox";
const ISSUE: &str = "issue";
const COORDINATOR: &str = VIA_COORDINATOR[1];
pub(super) const OPTIONS: [&str; 2] = ["approve", "reject"];
const ANSWERED_KIND: &str = "work_item.answered";

fn origin(source: &str) -> String {
    if source == COORDINATOR {
        "with the coordinator's proposal".to_owned()
    } else {
        format!("from the {source}")
    }
}

fn strings(report: &Value, key: &str, field: &str) -> Vec<String> {
    report[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            item => item[field].as_str().unwrap_or_default().to_owned(),
        })
        .collect()
}

fn is_split(report: &Value) -> bool {
    report["slices"].is_array()
}

fn is_plan(report: &Value) -> bool {
    report["goal"].is_string() || report["card"].is_string()
}

pub(super) fn form(report: &Value) -> Option<String> {
    if !is_plan(report) {
        return None;
    }
    let field = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let questions: Vec<Value> = report["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            json!({
                "question": field(q, "question"),
                "options": strings(q, "options", ""),
                "recommendation": field(q, "recommendation"),
                "why": field(q, "why"),
            })
        })
        .collect();
    let decisions: Vec<Value> = report["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| json!({ "decision": field(d, "decision"), "why": field(d, "why") }))
        .collect();
    if questions.is_empty() && decisions.is_empty() {
        return None;
    }
    Some(json!({ "questions": questions, "decisions": decisions }).to_string())
}

fn drafts(report: &Value) -> Vec<&Value> {
    report["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["draft"].as_bool() == Some(true))
        .collect()
}

fn merge_request_name(report: &Value) -> String {
    let mr = &report["mr"];
    let sign = if mr["forge"] == "github" { "#" } else { "!" };
    format!(
        "{}{sign}{}",
        mr["project"].as_str().unwrap_or_default(),
        mr["iid"]
    )
}

fn render_drafts(work_item: &str, report: &Value) -> String {
    let mut card = format!(
        "Replies on {} for {work_item} wait for you\n\n",
        merge_request_name(report)
    );
    for (i, thread) in drafts(report).iter().enumerate() {
        card.push_str(&format!(
            "T{}. {} ({})\n   Reply: {}\n",
            i + 1,
            thread["detail"].as_str().unwrap_or_default(),
            thread["decision"].as_str().unwrap_or_default(),
            thread["reply"].as_str().unwrap_or_default()
        ));
    }
    card.push_str(
        "\nAnswer with the card's buttons, or in its field with a line `approve` to send them, a line `T<n>: <text>` to send your text instead, or `reject` to let the factory fix them. To ask about them, talk to the coordinator in the Channel.",
    );
    card
}

pub(super) fn title(work_item: &str, report: &Value) -> String {
    if is_split(report) {
        return format!("Split of {work_item}: approve or reject");
    }
    if !drafts(report).is_empty() {
        return format!("Replies on {work_item} wait for you: approve or reject");
    }
    if report["merge_request"].is_object() {
        return format!("The merge request of {work_item}: hand back or return");
    }
    if !is_plan(report) {
        return format!("{work_item} waits for you: approve or reject");
    }
    format!("Plan for {work_item}: approve or reject")
}

fn render_report(work_item: &str, report: &Value) -> String {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        value => value.to_string(),
    };
    let mut card = format!("{work_item} waits for you\n\n");
    if let Some(url) = report["merge_request"]["url"].as_str() {
        card = format!("The merge request of {work_item}: {url}\n\n");
    }
    for (label, value) in [
        ("Status", &report["status"]),
        ("Summary", &report["summary"]),
        ("Verdict", &report["verdict"]),
        ("Risk", &report["risk"]["level"]),
        ("Why", &report["risk"]["why"]),
    ] {
        if !text(value).is_empty() {
            card.push_str(&format!("{label}: {}\n", text(value)));
        }
    }
    let not_checked = strings(report, "notChecked", "item");
    if !not_checked.is_empty() {
        card.push_str("\nNot checked:\n");
        for item in not_checked {
            card.push_str(&format!("- {item}\n"));
        }
    }
    let questions = report["questions"].as_array().cloned().unwrap_or_default();
    if !questions.is_empty() {
        card.push_str("\nQuestions (answer with a line `Q<n>: <answer>`):\n");
        for (i, q) in questions.iter().enumerate() {
            card.push_str(&format!("Q{}. {}\n", i + 1, text(&q["question"])));
        }
    }
    if report["merge_request"].is_object() {
        card.push_str("\nAnswer with the card's buttons, or in its field with a line `approve` to hand it back for review, or `reject` with a note to return it to the factory. To ask about it, talk to the coordinator in the Channel.");
    } else {
        card.push_str("\nAnswer with the card's buttons, or in its field with a line `approve` or `reject` and any Q lines. To ask about it, talk to the coordinator in the Channel.");
    }
    card
}

fn render_split(work_item: &str, report: &Value) -> String {
    let mut card = format!(
        "Split of {work_item}

"
    );
    for slice in report["slices"].as_array().into_iter().flatten() {
        let after: Vec<String> = slice["blockedBy"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .map(|n| format!("S{n}"))
            .collect();
        let after = match after.is_empty() {
            true => String::new(),
            false => format!(", after {}", after.join(", ")),
        };
        card.push_str(&format!(
            "S{}. {} [{}{after}]
",
            slice["n"].as_u64().unwrap_or_default(),
            slice["title"].as_str().unwrap_or_default(),
            slice["for"].as_str().unwrap_or("factory"),
        ));
        if let Some(why) = slice["why"].as_str().filter(|w| !w.is_empty()) {
            card.push_str(&format!(
                "   {why}
"
            ));
        }
    }
    card.push_str(
        "
factory: the factory takes the issue once the issues before it are closed; person: it is created for a person.
Change a mark with a line `S<n>: factory` or `S<n>: person`.
Answer with the card's buttons, or in its field with a line `approve` or `reject`. To ask about it, talk to the coordinator in the Channel.",
    );
    card
}

pub(super) fn render(work_item: &str, report: &Value) -> String {
    if is_split(report) {
        return render_split(work_item, report);
    }
    if !drafts(report).is_empty() {
        return render_drafts(work_item, report);
    }
    if !is_plan(report) {
        return render_report(work_item, report);
    }
    let text = |key: &str| report[key].as_str().unwrap_or_default().to_owned();
    let mut card = format!(
        "Plan for {work_item}\n\nGoal: {}\nDone when: {}\n",
        text("goal"),
        text("doneWhen")
    );
    let decisions = report["decisions"].as_array().cloned().unwrap_or_default();
    if !decisions.is_empty() {
        card.push_str(
            "\nDecisions the agent made (override one with a line `D<n>: <your choice>`):\n",
        );
        for (i, d) in decisions.iter().enumerate() {
            let why = d["why"].as_str().unwrap_or_default();
            card.push_str(&format!(
                "D{}. {} ({why})\n",
                i + 1,
                d["decision"].as_str().unwrap_or_default()
            ));
        }
    }
    let questions = report["questions"].as_array().cloned().unwrap_or_default();
    if !questions.is_empty() {
        card.push_str(
            "\nQuestions (answer with a line `Q<n>: <answer>`; one left open takes the recommendation):\n",
        );
        for (i, q) in questions.iter().enumerate() {
            card.push_str(&format!(
                "Q{}. {}\n",
                i + 1,
                q["question"].as_str().unwrap_or_default()
            ));
            let options = strings(q, "options", "");
            if !options.is_empty() {
                card.push_str(&format!("   Options: {}\n", options.join(" / ")));
            }
            if let Some(recommended) = q["recommendation"].as_str() {
                card.push_str(&format!("   Recommended: {recommended}\n"));
            }
        }
    }
    let topics = strings(report, "openTopics", "");
    if !topics.is_empty() {
        card.push_str("\nOpen topics to discuss:\n");
        for topic in topics {
            card.push_str(&format!("- {topic}\n"));
        }
    }
    let checks = report["validation"].as_array().cloned().unwrap_or_default();
    if !checks.is_empty() {
        card.push_str("\nAcceptance:\n");
        for check in checks {
            card.push_str(&format!(
                "- {}: {}\n",
                check["id"].as_str().unwrap_or_default(),
                check["scenario"].as_str().unwrap_or_default()
            ));
        }
    }
    card.push_str("\nAnswer with the card's buttons, or in its field with a line `approve` or `reject` and any Q and D lines. To ask about it, talk to the coordinator in the Channel.");
    card
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Parsed {
    pub(crate) approved: Option<bool>,
    pub(crate) answers: BTreeMap<usize, String>,
    pub(crate) overrides: BTreeMap<usize, String>,
    pub(crate) marks: BTreeMap<u64, String>,
    pub(crate) edits: BTreeMap<usize, String>,
}

fn marked_line(line: &str) -> Option<(&str, &str)> {
    let mut chars = line.char_indices();
    let (_, first) = chars.next()?;
    if !matches!(first.to_ascii_lowercase(), 'q' | 'd' | 't' | 's') {
        return None;
    }
    let end = chars
        .find(|(_, c)| !c.is_ascii_digit())
        .map_or(line.len(), |(i, _)| i);
    if end < 2 {
        return None;
    }
    let rest = line[end..]
        .trim_start_matches(|c: char| c.is_whitespace() || c == '-' || c == '.' || c == ')');
    (end < line.len()
        && line[end..].starts_with(|c: char| c.is_whitespace() || c == '-' || c == '.' || c == ')'))
    .then_some((&line[..end], rest))
}

pub(crate) fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('/');
        let word = line
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let option = line
            .parse::<usize>()
            .ok()
            .and_then(|n| OPTIONS.get(n.wrapping_sub(1)));
        match option.copied().unwrap_or(word.as_str()) {
            "approve" | "approved" => {
                parsed.approved.get_or_insert(true);
                continue;
            }
            "reject" | "rejected" => {
                parsed.approved.get_or_insert(false);
                continue;
            }
            _ => {}
        }
        let Some((head, rest)) = line.split_once(':').or_else(|| marked_line(line)) else {
            continue;
        };
        let head = head.trim().to_ascii_lowercase();
        let rest = rest.trim();
        let (kind, n) = head.split_at(head.len().min(1));
        let Ok(n) = n.trim().parse::<usize>() else {
            continue;
        };
        if rest.is_empty() || n == 0 {
            continue;
        }
        match kind {
            "q" => parsed.answers.insert(n, rest.to_owned()),
            "d" => parsed.overrides.insert(n, rest.to_owned()),
            "t" => parsed.edits.insert(n, rest.to_owned()),
            "s" => {
                let mark = rest.to_ascii_lowercase();
                if mark == "factory" || mark == "person" {
                    parsed.marks.insert(n as u64, mark);
                }
                None
            }
            _ => None,
        };
    }
    parsed
}

struct Card {
    work_item: String,
    seq: i64,
    channel: String,
    owner: String,
    report: Value,
    status: String,
    source: Option<String>,
    handled: i64,
    stage: Option<String>,
    reports: Value,
}

fn card_row(r: &rusqlite::Row) -> rusqlite::Result<Card> {
    Ok(Card {
        work_item: r.get(0)?,
        seq: r.get(1)?,
        channel: r.get(2)?,
        owner: r.get(3)?,
        report: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or(Value::Null),
        status: r.get(5)?,
        source: r.get(6)?,
        handled: r.get(7)?,
        stage: r.get(8)?,
        reports: r
            .get::<_, Option<String>>(9)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null),
    })
}

const CARD_COLUMNS: &str =
    "SELECT work_item, seq, channel, owner, report, status, source, handled, stage, reports FROM work_item_cards";

fn names_option(option: &str, answer: &str) -> bool {
    let answer = answer.trim();
    option.eq_ignore_ascii_case(answer)
        || option
            .split_once([':', ')', '.'])
            .is_some_and(|(label, _)| label.trim().eq_ignore_ascii_case(answer))
}

fn answered(card: &Card, parsed: &Parsed, source: &str, text: &str) -> WorkItemAnswered {
    let questions = card.report["questions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let answers = questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let given = parsed.answers.get(&(i + 1)).map(|answer| {
                let options = strings(q, "options", "");
                let by_number = answer
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| options.get(n.wrapping_sub(1)).cloned());
                by_number
                    .or_else(|| options.into_iter().find(|o| names_option(o, answer)))
                    .unwrap_or_else(|| answer.clone())
            });
            CardAnswer {
                n: i + 1,
                question: q["question"].as_str().unwrap_or_default().to_owned(),
                recommended: given.is_none(),
                answer: given
                    .unwrap_or_else(|| q["recommendation"].as_str().unwrap_or_default().to_owned()),
            }
        })
        .collect();
    let decisions = strings(&card.report, "decisions", "decision");
    let overrides = parsed
        .overrides
        .iter()
        .map(|(n, to)| CardOverride {
            n: *n,
            decision: decisions.get(n - 1).cloned().unwrap_or_default(),
            to: to.clone(),
        })
        .collect();
    WorkItemAnswered {
        work_item: card.work_item.clone(),
        approved: parsed.approved.unwrap_or(false),
        rejected: false,
        source: source.to_owned(),
        text: text.to_owned(),
        answers,
        overrides,
        plan: marked(&card.report, parsed),
        stage: card.stage.clone(),
        reports: card.reports.clone(),
    }
}

fn marked(report: &Value, parsed: &Parsed) -> Value {
    let mut report = report.clone();
    if let Some(slices) = report["slices"].as_array_mut() {
        for slice in slices {
            let mark = slice["n"].as_u64().and_then(|n| parsed.marks.get(&n));
            if let Some(mark) = mark {
                slice["for"] = Value::String(mark.clone());
            }
        }
    }
    if let Some(threads) = report["threads"].as_array_mut() {
        let held = threads
            .iter_mut()
            .filter(|t| t["draft"].as_bool() == Some(true));
        for (i, thread) in held.enumerate() {
            if let Some(text) = parsed.edits.get(&(i + 1)) {
                thread["reply"] = Value::String(text.clone());
            }
        }
    }
    report
}

pub(super) fn last_reports(db: &rusqlite::Connection, work_item: &str) -> Result<Option<Value>> {
    let text: Option<Option<String>> = db
        .query_row(
            "SELECT reports FROM work_item_cards WHERE work_item = ?1 ORDER BY seq DESC LIMIT 1",
            [work_item],
            |r| r.get(0),
        )
        .optional()?;
    Ok(text
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object))
}

pub(super) fn issue_title(db: &rusqlite::Connection, work_item: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT json_extract(state, '$.event.payload.issue.title') AS title FROM rule_runs
             WHERE work_item = ?1 AND title <> '' ORDER BY created_at DESC LIMIT 1",
            [work_item],
            |r| r.get(0),
        )
        .optional()?)
}

impl Store {
    pub(super) fn open_card(
        &self,
        work_item: &str,
        seq: i64,
        (owner, run): (&str, &str),
        (stage, reports): (Option<&str>, &Value),
        report: &Value,
        text: &str,
    ) -> Result<()> {
        self.db.execute(
            "UPDATE work_item_cards SET status = ?2 WHERE work_item = ?1 AND status = ?3",
            params![work_item, SUPERSEDED, OPEN],
        )?;
        self.db.execute(
            "INSERT OR IGNORE INTO work_item_cards
             (work_item, seq, channel, owner, run, report, text, status, created_at, stage, reports)
             VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                work_item,
                seq,
                owner,
                run,
                report.to_string(),
                text,
                OPEN,
                now_ms(),
                stage,
                reports.to_string()
            ],
        )?;
        work_items::note(
            &self.db,
            work_item,
            "card",
            Some(run),
            json!({ "seq": seq, "card": report["card"] }),
        )
    }

    fn inbox_answers(&self, card: &Card, after: i64) -> Result<Vec<(i64, String, &'static str)>> {
        let needle = serde_json::to_string(&[EVENT_TAG, &card.seq.to_string()])?;
        let via = serde_json::to_string(&VIA_COORDINATOR)?;
        self.rows(
            "SELECT seq, content, instr(tags, ?6) > 0 FROM events
             WHERE channel = ?1 AND seq > ?2 AND author = ?4
             AND kind = ?3 AND instr(tags, ?5) > 0
             ORDER BY seq",
            params![card.channel, after, KIND_ANSWER, card.owner, needle, via],
            |r| {
                let source = if r.get(2)? { COORDINATOR } else { INBOX };
                Ok((r.get(0)?, r.get(1)?, source))
            },
        )
    }

    pub(super) fn settle_cards(&self, out: &mut Out) -> Result<()> {
        let cards = self.rows(
            &format!("{CARD_COLUMNS} WHERE status IN (?1, ?2)"),
            params![OPEN, ANSWERED],
            card_row,
        )?;
        for card in cards {
            let after = card.handled.max(card.seq);
            for (seq, text, source) in self.inbox_answers(&card, after)? {
                self.atomic(out, |s, out| {
                    s.take_answer(&card.work_item, card.seq, &text, source, seq, out)
                })?;
            }
        }
        Ok(())
    }

    fn take_answer(
        &self,
        work_item: &str,
        seq: i64,
        text: &str,
        source: &str,
        handled: i64,
        out: &mut Out,
    ) -> Result<()> {
        let Some(card) = self
            .db
            .query_row(
                &format!("{CARD_COLUMNS} WHERE work_item = ?1 AND seq = ?2"),
                params![work_item, seq],
                card_row,
            )
            .optional()?
        else {
            return Ok(());
        };
        self.db.execute(
            "UPDATE work_item_cards SET handled = MAX(handled, ?3) WHERE work_item = ?1 AND seq = ?2",
            params![work_item, seq, handled],
        )?;
        if card.status != OPEN {
            let first = card.source.as_deref().unwrap_or(INBOX);
            let note = format!(
                "A later answer {} came after the plan card was settled {}: it is not used.",
                origin(source),
                origin(first)
            );
            let key = format!("{work_item}/{seq}/late/{handled}");
            let tags = [vec![RULE_TAG.to_owned(), key]];
            let event = self.post(&card.channel, &card.owner, KIND_MESSAGE, &note, &tags)?;
            out.push(event);
            return work_items::note(
                &self.db,
                work_item,
                "late_answer",
                None,
                json!({ "seq": seq, "source": source, "text": text }),
            );
        }
        let mut parsed = parse(text);
        let rejected = parsed.approved == Some(false);
        if source != ISSUE && parsed.approved.is_none() {
            parsed.approved = Some(!parsed.answers.is_empty() || !parsed.overrides.is_empty());
        }
        let answer = WorkItemAnswered {
            rejected,
            ..answered(&card, &parsed, source, text)
        };
        self.db.execute(
            "UPDATE work_item_cards SET status = ?3, source = ?4 WHERE work_item = ?1 AND seq = ?2",
            params![work_item, seq, ANSWERED, source],
        )?;
        let verdict = if answer.approved {
            OPTIONS[0]
        } else {
            OPTIONS[1]
        };
        let tags = vec![
            vec![EVENT_TAG.to_owned(), seq.to_string()],
            vec!["answer".to_owned(), verdict.to_owned()],
            vec!["by".to_owned(), source.to_owned()],
        ];
        let settled = format!("The plan card was answered {}: {verdict}.", origin(source));
        let event = self.post(&card.channel, &card.owner, KIND_SETTLED, &settled, &tags)?;
        out.push(event);
        work_items::note(
            &self.db,
            work_item,
            work_items::ANSWERED,
            None,
            json!(answer),
        )?;
        for change in &answer.overrides {
            work_items::note(
                &self.db,
                work_item,
                "decision",
                None,
                json!({
                    "decision": change.to,
                    "why": if change.decision.is_empty() {
                        format!("the owner added D{}", change.n)
                    } else {
                        format!("overrides D{}: {}", change.n, change.decision)
                    },
                    "reversible": true,
                    "by": "human",
                }),
            )?;
        }
        let event = RuleEvent {
            id: format!("{work_item}:{ANSWERED_KIND}@{seq}"),
            source: Source::new("hub", "card"),
            at_ms: now_ms(),
            kind: ANSWERED_KIND.to_owned(),
            payload: json!(answer),
        };
        self.inbound(&card.owner, event, None, out)?;
        Ok(())
    }

    pub(super) fn answer_from_issue(
        &self,
        from: &str,
        event: &RuleEvent,
        out: &mut Out,
    ) -> Result<()> {
        if event.payload["allowed"].as_bool() != Some(true) {
            return Ok(());
        }
        let Some(text) = event.payload["comment"]["body"].as_str() else {
            return Ok(());
        };
        let Some(work_item) = event.payload["issue"]["key"].as_str() else {
            return Ok(());
        };
        if parse(text).approved.is_none() {
            return Ok(());
        }
        let card: Option<i64> = self
            .db
            .query_row(
                "SELECT seq FROM work_item_cards WHERE work_item = ?1 AND owner = ?2
                 AND status IN (?3, ?4) ORDER BY seq DESC LIMIT 1",
                params![work_item, from, OPEN, ANSWERED],
                |r| r.get(0),
            )
            .optional()?;
        match card {
            Some(seq) => self.take_answer(work_item, seq, text, ISSUE, 0, out),
            None => Ok(()),
        }
    }
}
