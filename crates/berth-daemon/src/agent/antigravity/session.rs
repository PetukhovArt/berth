use crate::agent::TitleKind;
use crate::context_fill::{Reading, Source, Windows};
use crate::hooks::installer::antigravity_data_dir;
use crate::messenger::answer::tail;
use crate::registry::Daemon;
use berth_core::Agent;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const GEMINI_WINDOW: u64 = 1_048_576;
const CLAUDE_WINDOW: u64 = 1_000_000;
const GEMMA_WINDOW: u64 = 256_000;

#[derive(Deserialize)]
struct StepLine {
    #[serde(default)]
    r#type: String,
    model: Option<String>,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_read_tokens: u64,
    content: Option<String>,
}

pub(crate) fn reading(line: &[u8]) -> Option<Reading> {
    let entry: StepLine = serde_json::from_slice(line).ok()?;
    if entry.r#type != "PLANNER_RESPONSE" {
        return None;
    }
    let used = entry.input_tokens + entry.cache_read_tokens;
    (used > 0).then_some(Reading {
        used,
        window_from_transcript: None,
        model: entry.model,
    })
}

pub(crate) fn model_window(model: Option<&str>) -> u64 {
    let Some(name) = model.map(str::to_ascii_lowercase) else {
        return GEMINI_WINDOW;
    };
    if name.starts_with("gemma") {
        GEMMA_WINDOW
    } else if name.starts_with("claude") {
        CLAUDE_WINDOW
    } else {
        GEMINI_WINDOW
    }
}

pub(crate) fn window(reading: &Reading, _: &Source) -> Option<Windows> {
    Some(Windows {
        size: model_window(reading.model.as_deref()),
        model: None,
        compact_at: None,
    })
}

pub(crate) fn locate(source: &Source) -> Option<PathBuf> {
    transcript(source.hinted.as_deref(), &source.session_id)
}

fn valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty() && !session_id.contains(['/', '\\', ':', '.'])
}

pub(crate) fn transcript(hinted: Option<&Path>, session_id: &str) -> Option<PathBuf> {
    if let Some(path) = hinted.filter(|p| p.is_file()) {
        return Some(path.to_path_buf());
    }
    find_in(&antigravity_data_dir(), session_id)
}

pub(crate) fn find_in(data_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if !valid_session_id(session_id) {
        return None;
    }
    let logs = data_dir
        .join("brain")
        .join(session_id)
        .join(".system_generated")
        .join("logs");
    ["transcript_full.jsonl", "transcript.jsonl"]
        .into_iter()
        .map(|name| logs.join(name))
        .find(|path| path.is_file())
}

pub(crate) fn answer(lines: &str) -> Option<String> {
    lines
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<StepLine>(line).ok())
        .filter(|entry| entry.r#type == "PLANNER_RESPONSE")
        .filter_map(|entry| entry.content)
        .find(|text| !text.trim().is_empty())
}

pub(crate) fn last_answer(daemon: &Daemon, agent: &Agent) -> Option<String> {
    let hinted = daemon.transcript_path(&agent.id);
    let path = transcript(hinted.as_deref(), agent.session_id.as_deref()?)?;
    answer(&tail(&path)?)
}

pub(crate) fn role_answer(daemon: &Daemon, agent: &Agent, prompt: &str) -> Option<String> {
    let hinted = daemon.transcript_path(&agent.id);
    let path = transcript(hinted.as_deref(), agent.session_id.as_deref()?)?;
    crate::messenger::answer::terminal_answer_after(&tail(&path)?, role_turn, prompt)
}

pub(crate) fn role_turn(
    line: &serde_json::Value,
) -> Option<crate::messenger::answer::TerminalTurn> {
    use crate::messenger::answer::TerminalTurn;
    let text = line["content"].as_str().unwrap_or_default();
    match line["type"].as_str() {
        Some("USER_INPUT") => {
            let text = text
                .trim()
                .strip_prefix("<USER_REQUEST>")
                .and_then(|inner| inner.strip_suffix("</USER_REQUEST>"))
                .unwrap_or(text);
            Some(TerminalTurn::Prompt(text.to_owned()))
        }
        Some("PLANNER_RESPONSE") if line["status"] == "DONE" => {
            Some(TerminalTurn::Reply(text.to_owned()))
        }
        _ => None,
    }
}

pub(crate) fn parse_history_renames(text: &str) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Line {
        display: Option<String>,
        #[serde(rename = "conversationId")]
        conversation_id: Option<String>,
        r#type: Option<String>,
    }
    let mut names = HashMap::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Line>(line) else {
            continue;
        };
        if entry.r#type.as_deref() != Some("slash_command") {
            continue;
        }
        let Some(cid) = entry.conversation_id.filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(display) = entry.display else {
            continue;
        };
        let Some(rest) = display.trim_start().strip_prefix("/rename") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let name = rest.trim();
        if !name.is_empty() {
            names.insert(cid, name.to_owned());
        }
    }
    names
}

#[derive(Default)]
pub struct AntigravityRenames {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    names: HashMap<String, String>,
}

impl AntigravityRenames {
    pub fn title_in(&mut self, data_dir: &Path, session_id: &str) -> Option<String> {
        let path = data_dir.join("history.jsonl");
        let stamp = std::fs::metadata(&path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if path != self.path || stamp != self.stamp {
            self.names = std::fs::read_to_string(&path)
                .map(|text| parse_history_renames(&text))
                .unwrap_or_default();
            self.path = path;
            self.stamp = stamp;
        }
        self.names.get(session_id).cloned()
    }
}

pub(crate) fn title(
    hinted: Option<&Path>,
    session_id: &str,
    renames: &mut AntigravityRenames,
) -> Option<(String, TitleKind)> {
    if session_id.is_empty() {
        return None;
    }
    let dir = hinted
        .and_then(|p| p.ancestors().nth(5))
        .filter(|d| {
            d.join("conversation_summaries.db").is_file() || d.join("history.jsonl").is_file()
        })
        .map(Path::to_path_buf)
        .unwrap_or_else(antigravity_data_dir);
    if let Some(name) = renames.title_in(&dir, session_id) {
        return Some((name, TitleKind::User));
    }
    title_in(&dir, session_id).map(|name| (name, TitleKind::Auto))
}

pub(crate) fn title_in(data_dir: &Path, session_id: &str) -> Option<String> {
    if session_id.is_empty() {
        return None;
    }
    let db = data_dir.join("conversation_summaries.db");
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let raw: String = conn
        .query_row(
            "SELECT title FROM conversation_summaries WHERE conversation_id = ?1",
            [session_id],
            |row| row.get(0),
        )
        .ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "eef4720e-1333-4798-96e3-fd7e1e21028f";

    fn fixture() -> String {
        [
            r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\nfix auth\n</USER_REQUEST>"}"#,
            r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-neon-high","input_tokens":13053,"cache_read_tokens":0,"output_tokens":244,"tool_calls":[{"name":"read_file"}]}"#,
            r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","content":"file body"}"#,
            r#"{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"claude-sonnet-5-5-high","input_tokens":2894,"cache_read_tokens":21013,"output_tokens":312,"content":"Fixed the redirect."}"#,
        ]
        .join("\n")
            + "\n"
    }

    #[test]
    fn fill_sums_input_and_cache_read_tokens_from_planner_responses() {
        let readings = fixture()
            .lines()
            .filter_map(|line| reading(line.as_bytes()))
            .collect::<Vec<_>>();
        assert_eq!(readings.len(), 2);
        assert_eq!(readings[0].used, 13053);
        assert_eq!(readings[0].model.as_deref(), Some("gemini-4-neon-high"));
        let last = readings.last().unwrap();
        assert_eq!(last.used, 2894 + 21013);
        assert_eq!(last.model.as_deref(), Some("claude-sonnet-5-5-high"));
        assert_eq!(model_window(last.model.as_deref()), CLAUDE_WINDOW);
        assert_eq!(model_window(Some("gemini-4-neon-high")), GEMINI_WINDOW);
        assert_eq!(model_window(Some("gemma-4")), GEMMA_WINDOW);
        assert_eq!(model_window(None), GEMINI_WINDOW);
    }

    #[test]
    fn the_answer_is_the_last_planner_response_with_content() {
        assert_eq!(answer(&fixture()).as_deref(), Some("Fixed the redirect."));
    }

    #[test]
    fn locates_transcript_full_first_and_rejects_traversal() {
        let data = tempfile::tempdir().unwrap();
        let logs = data
            .path()
            .join("brain")
            .join(SID)
            .join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        assert_eq!(find_in(data.path(), SID), None);

        let compact = logs.join("transcript.jsonl");
        std::fs::write(&compact, fixture()).unwrap();
        assert_eq!(find_in(data.path(), SID), Some(compact.clone()));

        let full = logs.join("transcript_full.jsonl");
        std::fs::write(&full, fixture()).unwrap();
        assert_eq!(find_in(data.path(), SID), Some(full.clone()));

        assert_eq!(find_in(data.path(), "../etc"), None);
        assert_eq!(find_in(data.path(), ""), None);
        assert_eq!(transcript(Some(&compact), "other-id"), Some(compact));
    }

    #[test]
    fn title_reads_conversation_summaries_and_tracks_renames() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(title_in(data.path(), SID), None);

        let db = data.path().join("conversation_summaries.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT NOT NULL DEFAULT '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries (conversation_id, title) VALUES (?1, '')",
            [SID],
        )
        .unwrap();
        assert_eq!(title_in(data.path(), SID), None);

        conn.execute(
            "UPDATE conversation_summaries SET title = '  WC-2635  ' WHERE conversation_id = ?1",
            [SID],
        )
        .unwrap();
        assert_eq!(title_in(data.path(), SID).as_deref(), Some("WC-2635"));

        let transcript_path = data
            .path()
            .join("brain")
            .join(SID)
            .join(".system_generated/logs/transcript_full.jsonl");
        let mut renames = AntigravityRenames::default();
        assert_eq!(
            title(Some(&transcript_path), SID, &mut renames),
            Some(("WC-2635".to_owned(), TitleKind::Auto))
        );
        assert_eq!(title(Some(&transcript_path), "unknown", &mut renames), None);

        std::fs::write(
            data.path().join("history.jsonl"),
            format!(
                "{{\"display\":\"/rename   first-name  \",\"conversationId\":\"{SID}\",\"type\":\"slash_command\"}}\n\
                 {{\"display\":\"/rename\",\"conversationId\":\"{SID}\",\"type\":\"slash_command\"}}\n\
                 {{\"display\":\"/renamefoo bar\",\"conversationId\":\"{SID}\",\"type\":\"slash_command\"}}\n\
                 {{\"display\":\"/rename second-name\",\"conversationId\":\"{SID}\",\"type\":\"slash_command\"}}\n"
            ),
        )
        .unwrap();
        assert_eq!(
            title(Some(&transcript_path), SID, &mut renames),
            Some(("second-name".to_owned(), TitleKind::User))
        );
    }
}
