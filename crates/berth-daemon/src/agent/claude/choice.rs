use crate::agent::SessionChoice;
use serde::Deserialize;

const EFFORT_SET: &str = "<local-command-stdout>Set effort level to ";
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const ONE_MILLION: &str = "[1m]";

pub(crate) fn read(transcript_tail: &[u8], row_model: Option<&str>) -> SessionChoice {
    let mut model = None;
    let mut effort = None;
    for line in transcript_tail.split(|b| *b == b'\n').rev() {
        if model.is_some() && effort.is_some() {
            break;
        }
        let Ok(entry) = serde_json::from_slice::<Line>(line) else {
            continue;
        };
        if entry.is_sidechain {
            continue;
        }
        let Some(message) = entry.message else {
            continue;
        };
        match entry.r#type.as_str() {
            "assistant" if model.is_none() => {
                model = message.model.filter(|m| m != "<synthetic>");
            }
            "user" if effort.is_none() => effort = effort_set(&message.content),
            _ => {}
        }
    }
    SessionChoice {
        model: model.map(|seen| keep_one_million(row_model, seen)),
        effort,
    }
}

fn effort_set(content: &serde_json::Value) -> Option<String> {
    let level = content
        .as_str()?
        .strip_prefix(EFFORT_SET)?
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()?;
    EFFORTS.contains(&level).then(|| level.to_string())
}

fn keep_one_million(row_model: Option<&str>, seen: String) -> String {
    let Some(base) = row_model.and_then(|m| m.strip_suffix(ONE_MILLION)) else {
        return seen;
    };
    let same_model = base == seen || seen.split('-').any(|part| part.eq_ignore_ascii_case(base));
    if same_model {
        format!("{seen}{ONE_MILLION}")
    } else {
        seen
    }
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    r#type: String,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: bool,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    model: Option<String>,
    #[serde(default)]
    content: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant(model: &str) -> String {
        format!(r#"{{"type":"assistant","message":{{"model":"{model}"}}}}"#)
    }

    fn effort(text: &str) -> String {
        format!(
            r#"{{"type":"user","message":{{"content":"{EFFORT_SET}{text}</local-command-stdout>"}}}}"#
        )
    }

    #[test]
    fn the_newest_effort_and_assistant_model_win() {
        let lines = [
            effort("high (this session only): deeper reasoning"),
            assistant("claude-opus-4-7"),
            effort("low (saved as your default for new sessions): fast"),
            assistant("<synthetic>"),
        ]
        .join("\n");
        assert_eq!(
            read(lines.as_bytes(), None),
            SessionChoice {
                model: Some("claude-opus-4-7".into()),
                effort: Some("low".into()),
            }
        );
    }

    #[test]
    fn a_one_million_row_keeps_its_window_on_the_same_model() {
        let lines = assistant("claude-opus-4-7");
        let model = |row| read(lines.as_bytes(), Some(row)).model.unwrap();
        assert_eq!(model("claude-opus-4-7[1m]"), "claude-opus-4-7[1m]");
        assert_eq!(model("opus[1m]"), "claude-opus-4-7[1m]");
        assert_eq!(model("sonnet[1m]"), "claude-opus-4-7");
        assert_eq!(model("opus"), "claude-opus-4-7");
    }

    #[test]
    fn a_typed_phrase_or_unknown_level_is_not_an_effort() {
        let typed = r#"{"type":"user","message":{"content":"Set effort level to max"}}"#;
        assert_eq!(read(typed.as_bytes(), None).effort, None);
        assert_eq!(read(effort("turbo").as_bytes(), None).effort, None);
    }
}
