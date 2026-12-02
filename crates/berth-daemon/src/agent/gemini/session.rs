use crate::context_fill::{Reading, Source, Windows};
use crate::hooks::installer::gemini_home;
use crate::messenger::answer::{joined_text, tail};
use crate::registry::Daemon;
use berth_core::Agent;
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

const GEMINI_WINDOW: u64 = 1_048_576;
const GEMMA_WINDOW: u64 = 256_000;
const SHORT_ID_CHARS: usize = 8;

#[derive(Deserialize)]
struct MessageLine {
    #[serde(default)]
    r#type: String,
    tokens: Option<Tokens>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Tokens {
    #[serde(default)]
    input: u64,
}

pub(crate) fn reading(line: &[u8]) -> Option<Reading> {
    let entry: MessageLine = serde_json::from_slice(line).ok()?;
    if entry.r#type != "gemini" {
        return None;
    }
    let used = entry.tokens?.input;
    (used > 0).then_some(Reading {
        used,
        window_from_transcript: None,
        model: entry.model,
    })
}

pub(crate) fn model_window(model: Option<&str>) -> u64 {
    if model.is_some_and(|m| m.to_ascii_lowercase().starts_with("gemma")) {
        GEMMA_WINDOW
    } else {
        GEMINI_WINDOW
    }
}

pub(crate) fn window(reading: &Reading, _: &Source) -> Option<Windows> {
    let model = reading.model.as_deref();
    Some(Windows {
        size: model_window(model),
        model: None,
        compact_at: None,
    })
}

pub(crate) fn locate(source: &Source) -> Option<PathBuf> {
    transcript(source.hinted.as_deref(), &source.session_id)
}

fn file_suffix(session_id: &str) -> Option<String> {
    let short = session_id.get(..SHORT_ID_CHARS)?;
    (!short.contains(['/', '\\', ':', '.'])).then(|| format!("-{short}.jsonl"))
}

fn names_the_session(path: &Path, suffix: &str) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("session-") && n.ends_with(suffix))
}

pub(crate) fn transcript(hinted: Option<&Path>, session_id: &str) -> Option<PathBuf> {
    if let Some(path) = hinted.filter(|p| p.is_file()) {
        return Some(path.to_path_buf());
    }
    find_in(&gemini_home(), session_id)
}

pub(crate) fn find_in(home: &Path, session_id: &str) -> Option<PathBuf> {
    let suffix = file_suffix(session_id)?;
    std::fs::read_dir(home.join("tmp"))
        .ok()?
        .flatten()
        .filter_map(|project| std::fs::read_dir(project.path().join("chats")).ok())
        .flat_map(|chats| chats.flatten().map(|entry| entry.path()))
        .filter(|path| names_the_session(path, &suffix) && path.is_file())
        .max_by_key(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
}

pub(crate) fn answer(lines: &str) -> Option<String> {
    lines
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"].as_str() == Some("gemini"))
        .map(|line| joined_text(&line["content"]))
        .find(|text| !text.trim().is_empty())
}

pub(crate) fn last_answer(daemon: &Daemon, agent: &Agent) -> Option<String> {
    let hinted = daemon.transcript_path(&agent.id);
    let path = transcript(hinted.as_deref(), agent.session_id.as_deref()?)?;
    answer(&tail(&path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "3f2a9c1e-7b44-4d0a-9e51-0c6d2b8f1a77";

    fn fixture() -> String {
        [
            r#"{"sessionId":"3f2a9c1e-7b44-4d0a-9e51-0c6d2b8f1a77","projectHash":"ab12","startTime":"2026-12-02T10:00:00.000Z","lastUpdated":"2026-12-02T10:00:00.000Z","kind":"main"}"#,
            r#"{"id":"m1","timestamp":"2026-12-02T10:00:01.000Z","type":"user","content":[{"text":"fix the login"}]}"#,
            r#"{"$set":{"lastUpdated":"2026-12-02T10:00:01.000Z"}}"#,
            r#"{"id":"m2","timestamp":"2026-12-02T10:00:05.000Z","type":"gemini","content":"Looking at it.","thoughts":[],"tokens":null,"model":"gemini-2.5-pro"}"#,
            r#"{"id":"m2","timestamp":"2026-12-02T10:00:05.000Z","type":"gemini","content":"Looking at it.","thoughts":[],"tokens":{"input":12034,"output":210,"cached":8000,"thoughts":90,"tool":0,"total":12334},"model":"gemini-2.5-pro"}"#,
            r#"{"id":"m3","timestamp":"2026-12-02T10:01:00.000Z","type":"gemini","content":[{"text":"Fixed the redirect."},{"text":"Tests pass."}],"tokens":{"input":15500,"output":80,"cached":12000,"total":15580},"model":"gemma-4"}"#,
            r#"{"id":"m4","timestamp":"2026-12-02T10:01:01.000Z","type":"info","content":"Request cancelled."}"#,
            r#"{"$set":{"lastUpdated":"2026-12-02T10:01:01.000Z"}}"#,
        ]
        .join("\n")
            + "\n"
    }

    #[test]
    fn fill_is_the_prompt_of_the_last_gemini_message_with_tokens() {
        let readings = fixture()
            .lines()
            .filter_map(|line| reading(line.as_bytes()))
            .collect::<Vec<_>>();
        assert_eq!(readings.len(), 2, "a message without tokens yet is skipped");
        assert_eq!(readings[0].used, 12034);
        let last = readings.last().unwrap();
        assert_eq!(last.used, 15500);
        assert_eq!(last.model.as_deref(), Some("gemma-4"));
        assert_eq!(model_window(last.model.as_deref()), GEMMA_WINDOW);
        assert_eq!(model_window(Some("gemini-3-pro-preview")), GEMINI_WINDOW);
        assert_eq!(model_window(None), GEMINI_WINDOW);
    }

    #[test]
    fn the_answer_is_the_last_gemini_text() {
        assert_eq!(
            answer(&fixture()).as_deref(),
            Some("Fixed the redirect.\nTests pass.")
        );
    }

    #[test]
    fn the_session_file_is_found_by_the_ids_first_eight_chars() {
        let home = tempfile::tempdir().unwrap();
        let chats = home.path().join("tmp/my-repo/chats");
        std::fs::create_dir_all(&chats).unwrap();
        std::fs::write(chats.join("session-2026-12-02T10-00-00000000.jsonl"), "").unwrap();
        std::fs::write(chats.join(format!("{SID}.jsonl")), "").unwrap();
        assert_eq!(find_in(home.path(), SID), None);
        let file = chats.join("session-2026-12-02T10-00-3f2a9c1e.jsonl");
        std::fs::write(&file, fixture()).unwrap();
        assert_eq!(find_in(home.path(), SID), Some(file.clone()));
        assert_eq!(find_in(home.path(), "../etc/x"), None);
        assert_eq!(find_in(home.path(), "short"), None);
        assert_eq!(transcript(Some(&file), "other-id-entirely"), Some(file));
    }
}
