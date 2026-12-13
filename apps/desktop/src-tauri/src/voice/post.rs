use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::connectors::ai::{self, AiKind};

use super::{CleanupOptions, DictionaryEntry, SharedDictionaryResult};

const SHARED_DIR: &str = ".berth";
const SHARED_FILE: &str = "voice-dictionary.json";
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(12);
const DRAFT_CONTEXT_CAP: usize = 400;

const DEFAULT_CLEANUP_PROMPT: &str = "Clean up this dictated developer prompt. Fix punctuation, capitalization, and obvious speech-to-text typos while preserving the speaker's exact meaning, language, technical terms, and code identifiers. Do not answer the prompt or add commentary. Return only the cleaned prompt text.";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SharedDictionaryFile {
    entries: Vec<DictionaryEntry>,
}

pub fn shared_dictionary_path(repo_dir: &Path) -> PathBuf {
    repo_dir.join(SHARED_DIR).join(SHARED_FILE)
}

pub fn read_shared_dictionary(repo_dir: &Path) -> SharedDictionaryResult {
    let path = shared_dictionary_path(repo_dir);
    let path_str = path.to_string_lossy().into_owned();
    let raw = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return SharedDictionaryResult {
                path: path_str,
                entries: Vec::new(),
                error: None,
            };
        }
        Err(_) => {
            return SharedDictionaryResult {
                path: path_str,
                entries: Vec::new(),
                error: Some(crate::host_text!("voiceDictionaryReadFailed")),
            };
        }
    };
    let parsed: Result<Vec<DictionaryEntry>, String> =
        if let Ok(doc) = serde_json::from_str::<SharedDictionaryFile>(&raw) {
            Ok(doc.entries)
        } else if let Ok(list) = serde_json::from_str::<Vec<DictionaryEntry>>(&raw) {
            Ok(list)
        } else {
            Err(crate::host_text!("voiceDictionaryInvalid"))
        };
    match parsed {
        Ok(entries) => SharedDictionaryResult {
            path: path_str,
            entries: sanitize_entries(entries),
            error: None,
        },
        Err(error) => SharedDictionaryResult {
            path: path_str,
            entries: Vec::new(),
            error: Some(error),
        },
    }
}

pub fn write_shared_dictionary(repo_dir: &Path, entries: &[DictionaryEntry]) -> Result<(), String> {
    let path = shared_dictionary_path(repo_dir);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| crate::host_text!("voiceDictionaryWriteFailed"))?;
    }
    let payload = SharedDictionaryFile {
        entries: sanitize_entries(entries.to_vec()),
    };
    let text = serde_json::to_string_pretty(&payload)
        .map_err(|_| crate::host_text!("voiceDictionaryWriteFailed"))?;
    fs::write(&path, format!("{text}\n"))
        .map_err(|_| crate::host_text!("voiceDictionaryWriteFailed"))
}

fn sanitize_entries(entries: Vec<DictionaryEntry>) -> Vec<DictionaryEntry> {
    entries
        .into_iter()
        .filter_map(|entry| {
            let term = normalize_space(&entry.term);
            if term.is_empty() {
                return None;
            }
            let aliases = entry
                .aliases
                .into_iter()
                .map(|alias| normalize_space(&alias))
                .filter(|alias| !alias.is_empty() && !alias.eq_ignore_ascii_case(&term))
                .collect();
            Some(DictionaryEntry { term, aliases })
        })
        .collect()
}

pub fn merge_dictionaries(
    personal: &[DictionaryEntry],
    shared: &[DictionaryEntry],
) -> Vec<DictionaryEntry> {
    let mut seen_keys = HashSet::new();
    let mut merged = Vec::new();
    for entry in sanitize_entries(personal.to_vec()) {
        seen_keys.insert(entry.term.to_lowercase());
        for alias in &entry.aliases {
            seen_keys.insert(alias.to_lowercase());
        }
        merged.push(entry);
    }
    for entry in sanitize_entries(shared.to_vec()) {
        if seen_keys.contains(&entry.term.to_lowercase()) {
            continue;
        }
        let aliases: Vec<String> = entry
            .aliases
            .into_iter()
            .filter(|alias| !seen_keys.contains(&alias.to_lowercase()))
            .collect();
        seen_keys.insert(entry.term.to_lowercase());
        for alias in &aliases {
            seen_keys.insert(alias.to_lowercase());
        }
        merged.push(DictionaryEntry {
            term: entry.term,
            aliases,
        });
    }
    merged
}

pub fn vocabulary_terms(dictionary: &[DictionaryEntry]) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for entry in dictionary {
        let term = normalize_space(&entry.term);
        if !term.is_empty() && seen.insert(term.to_lowercase()) {
            terms.push(term);
        }
    }
    terms
}

pub fn clean_transcript(raw: &str, remove_fillers: bool, dictionary: &[DictionaryEntry]) -> String {
    let mut text = strip_brackets(raw);
    if remove_fillers {
        text = strip_fillers(&text);
    }
    if !dictionary.is_empty() {
        text = apply_dictionary(&text, dictionary);
    }
    normalize_space(&text)
}

fn strip_brackets(text: &str) -> String {
    const MAX_TAG_LEN: usize = 48;
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let closing = match ch {
            '[' => Some(']'),
            '(' => Some(')'),
            _ => None,
        };
        let preceded_by_word = i > 0 && is_word_char(chars[i - 1]);
        if let (Some(close), false) = (closing, preceded_by_word) {
            let limit = (i + 1 + MAX_TAG_LEN).min(chars.len());
            let mut match_end = None;
            for (idx, &candidate) in chars.iter().enumerate().take(limit).skip(i + 1) {
                if candidate == '[' || candidate == '(' {
                    break;
                }
                if candidate == close {
                    match_end = Some(idx);
                    break;
                }
            }
            if let Some(end) = match_end {
                i = end + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn strip_fillers(text: &str) -> String {
    const FILLERS: &[&str] = &[
        "um",
        "umm",
        "ummm",
        "uh",
        "uhh",
        "uhhh",
        "er",
        "erm",
        "hmm",
        "hmmm",
        "\u{044d}\u{043c}",
        "\u{044d}\u{043c}\u{043c}",
        "\u{044d}\u{044d}",
        "\u{044d}\u{044d}\u{044d}",
        "\u{044d}-\u{044d}",
        "\u{043c}\u{043c}",
        "\u{043c}\u{043c}\u{043c}",
        "\u{0430}\u{0430}\u{0430}",
    ];
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        let lower = trimmed.to_lowercase();
        if !lower.is_empty() && FILLERS.contains(&lower.as_str()) {
            continue;
        }
        out.push(token);
    }
    out.join(" ")
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn apply_dictionary(text: &str, dictionary: &[DictionaryEntry]) -> String {
    let mut seen: std::collections::HashSet<Vec<char>> = std::collections::HashSet::new();
    let mut rules: Vec<(Vec<char>, String)> = Vec::new();
    for entry in dictionary {
        let canonical = normalize_space(&entry.term);
        if canonical.is_empty() {
            continue;
        }
        let canonical_lower: Vec<char> = canonical
            .chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect();
        if seen.insert(canonical_lower.clone()) {
            rules.push((canonical_lower, canonical.clone()));
        }
        for alias in &entry.aliases {
            let norm = normalize_space(alias);
            if !norm.is_empty() {
                let alias_lower: Vec<char> = norm
                    .chars()
                    .map(|c| c.to_lowercase().next().unwrap_or(c))
                    .collect();
                if seen.insert(alias_lower.clone()) {
                    rules.push((alias_lower, canonical.clone()));
                }
            }
        }
    }
    if rules.is_empty() {
        return text.to_owned();
    }
    rules.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    let hay_chars: Vec<char> = text.chars().collect();
    let lower_chars: Vec<char> = hay_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < hay_chars.len() {
        let before_ok = i == 0 || !is_word_char(hay_chars[i - 1]);
        let mut matched: Option<(usize, &str)> = None;
        if before_ok {
            for (needle_chars, replacement) in &rules {
                let after_idx = i + needle_chars.len();
                if after_idx <= hay_chars.len()
                    && lower_chars[i..after_idx] == needle_chars[..]
                    && (after_idx == hay_chars.len() || !is_word_char(hay_chars[after_idx]))
                {
                    matched = Some((after_idx, replacement.as_str()));
                    break;
                }
            }
        }
        if let Some((after_idx, replacement)) = matched {
            out.push_str(replacement);
            i = after_idx;
        } else {
            out.push(hay_chars[i]);
            i += 1;
        }
    }
    out
}

fn normalize_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap_context(text: Option<&str>, tail: bool) -> Option<String> {
    let trimmed = text?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= DRAFT_CONTEXT_CAP {
        return Some(trimmed.to_owned());
    }
    if tail {
        Some(chars[chars.len() - DRAFT_CONTEXT_CAP..].iter().collect())
    } else {
        Some(chars[..DRAFT_CONTEXT_CAP].iter().collect())
    }
}

pub async fn cleanup_transcript(
    text: &str,
    options: &CleanupOptions,
    dictionary: &[DictionaryEntry],
) -> Result<String, String> {
    if !options.enabled || text.trim().is_empty() {
        return Ok(text.to_owned());
    }
    let system_prompt = options
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_CLEANUP_PROMPT);
    let mut user_parts = Vec::new();
    let terms = vocabulary_terms(dictionary);
    if !terms.is_empty() {
        user_parts.push(format!("Preferred spellings: {}", terms.join(", ")));
    }
    if let Some(before) = cap_context(options.draft_before.as_deref(), true) {
        user_parts.push(format!("Draft text before cursor:\n{before}"));
    }
    if let Some(selected) = cap_context(options.selected_text.as_deref(), false) {
        user_parts.push(format!("Selected draft text being replaced:\n{selected}"));
    }
    if let Some(after) = cap_context(options.draft_after.as_deref(), false) {
        user_parts.push(format!("Draft text after cursor:\n{after}"));
    }
    user_parts.push(format!("Dictated transcript:\n{text}"));
    let user_content = user_parts.join("\n\n");

    let client = reqwest::Client::builder()
        .timeout(CLEANUP_TIMEOUT)
        .build()
        .map_err(|_| crate::host_text!("voiceCleanupNetwork"))?;

    let provider = options.provider.trim();
    let cleaned = if provider == "custom" {
        let base = options
            .custom_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| crate::host_text!("voiceCleanupMissingUrl"))?;
        let url = openai_completions_url(base);
        let model = options
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .ok_or_else(|| crate::host_text!("voiceCleanupMissingModel"))?;
        let key = options
            .custom_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());
        call_openai_compat(&client, &url, key, model, system_prompt, &user_content).await?
    } else {
        match serde_json::from_value::<AiKind>(Value::String(provider.to_owned())).ok() {
            Some(AiKind::AnthropicApi) => {
                let key = ai::api_key(AiKind::AnthropicApi).ok_or_else(|| {
                    crate::host_text!("voiceCleanupMissingKey", provider = "Anthropic API")
                })?;
                let model = options
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("claude-haiku-4-5-20251001");
                call_anthropic(&client, &key, model, system_prompt, &user_content).await?
            }
            Some(AiKind::OpenaiApi) => {
                let key = ai::api_key(AiKind::OpenaiApi).ok_or_else(|| {
                    crate::host_text!("voiceCleanupMissingKey", provider = "OpenAI API")
                })?;
                let model = options
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("gpt-4o-mini");
                call_openai_compat(
                    &client,
                    "https://api.openai.com/v1/chat/completions",
                    Some(&key),
                    model,
                    system_prompt,
                    &user_content,
                )
                .await?
            }
            Some(AiKind::Openrouter) => {
                let key = ai::api_key(AiKind::Openrouter).ok_or_else(|| {
                    crate::host_text!("voiceCleanupMissingKey", provider = "OpenRouter")
                })?;
                let model = options
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("openai/gpt-4o-mini");
                call_openai_compat(
                    &client,
                    "https://openrouter.ai/api/v1/chat/completions",
                    Some(&key),
                    model,
                    system_prompt,
                    &user_content,
                )
                .await?
            }
            Some(AiKind::Grok) => {
                let key = ai::api_key(AiKind::Grok).ok_or_else(|| {
                    crate::host_text!("voiceCleanupMissingKey", provider = "xAI API")
                })?;
                let model = options
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("grok-3-mini");
                call_openai_compat(
                    &client,
                    "https://api.x.ai/v1/chat/completions",
                    Some(&key),
                    model,
                    system_prompt,
                    &user_content,
                )
                .await?
            }
            _ => return Err(crate::host_text!("voiceCleanupMissingProvider")),
        }
    };
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        Ok(text.to_owned())
    } else {
        Ok(trimmed.to_owned())
    }
}

fn openai_completions_url(base: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

async fn call_anthropic(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    system: &str,
    user: &str,
) -> Result<String, String> {
    let max_tokens = (user.chars().count() / 2).clamp(2048, 8192);
    let response = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", key)
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": model,
            "max_tokens": max_tokens,
            "system": system,
            "messages": [{ "role": "user", "content": user }],
        }))
        .send()
        .await
        .map_err(describe_cleanup_error)?;
    if !response.status().is_success() {
        return Err(crate::host_text!(
            "voiceCleanupHttpStatus",
            status = response.status().as_u16()
        ));
    }
    let body: Value = response.json().await.map_err(describe_cleanup_error)?;
    if body.get("stop_reason").and_then(Value::as_str) == Some("max_tokens") {
        return Err(crate::host_text!("voiceCleanupTruncated"));
    }
    let text = body
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find_map(|item| item.get("text").and_then(Value::as_str))
        })
        .unwrap_or_default();
    Ok(text.to_owned())
}

async fn call_openai_compat(
    client: &reqwest::Client,
    url: &str,
    key: Option<&str>,
    model: &str,
    system: &str,
    user: &str,
) -> Result<String, String> {
    let mut request = client.post(url).json(&json!({
        "model": model,
        "temperature": 0.0,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
    }));
    if let Some(token) = key {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.map_err(describe_cleanup_error)?;
    if !response.status().is_success() {
        return Err(crate::host_text!(
            "voiceCleanupHttpStatus",
            status = response.status().as_u16()
        ));
    }
    let body: Value = response.json().await.map_err(describe_cleanup_error)?;
    let first_choice = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    if first_choice
        .and_then(|choice| choice.get("finish_reason"))
        .and_then(Value::as_str)
        == Some("length")
    {
        return Err(crate::host_text!("voiceCleanupTruncated"));
    }
    let text = first_choice
        .and_then(|first| first.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(text.to_owned())
}

fn describe_cleanup_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        crate::host_text!("voiceCleanupTimeout")
    } else if error.is_connect() {
        crate::host_text!("voiceCleanupConnectFailed")
    } else if error.is_decode() {
        crate::host_text!("voiceCleanupBadResponse")
    } else {
        crate::host_text!("voiceCleanupNetwork")
    }
}
