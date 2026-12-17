use super::blobs::Blobs;
use anyhow::{bail, ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use berth_core::acp::{Attachment, AttachmentUpload, ChatCaps, PromptInput};
use berth_core::host_text;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use tokio::io::AsyncReadExt;

pub async fn store(
    blobs: &Blobs,
    worktree: &Path,
    uploads: Vec<AttachmentUpload>,
) -> Result<Vec<Attachment>> {
    let mut stored = Vec::with_capacity(uploads.len());
    for upload in uploads {
        stored.push(match upload {
            AttachmentUpload::Image { mime, name, data } => {
                let bytes = STANDARD.decode(data).context("the image is not base64")?;
                Attachment::Image {
                    blob: blobs.put(&bytes).await?,
                    mime,
                    name,
                }
            }
            AttachmentUpload::File { mime, name, text } => Attachment::File {
                blob: blobs.put(text.as_bytes()).await?,
                mime,
                name,
            },
            AttachmentUpload::WorktreeFile { path } => {
                inside(worktree, &path)?;
                Attachment::WorktreeFile { path }
            }
        });
    }
    Ok(stored)
}

pub async fn blocks(
    input: &PromptInput,
    caps: &ChatCaps,
    worktree: &Path,
    blobs: &Blobs,
) -> Result<Vec<Value>> {
    let mut text = input.text.clone();
    let mut attached = Vec::new();
    for attachment in &input.attachments {
        match attachment {
            Attachment::Image { blob, mime, .. } => {
                ensure!(
                    caps.images,
                    host_text!(
                        "daemon.agentTakesNoImages",
                        "this agent does not take images"
                    )
                );
                attached.push(json!({
                    "type": "image",
                    "mimeType": mime,
                    "data": STANDARD.encode(blobs.get(blob).await?),
                }));
            }
            Attachment::File { blob, mime, name } => {
                let body = String::from_utf8(blobs.get(blob).await?).with_context(|| {
                    host_text!(
                        "daemon.attachmentNotText",
                        "{name} is not text",
                        name = name
                    )
                })?;
                if caps.embedded_files {
                    attached.push(json!({
                        "type": "resource",
                        "resource": {"uri": file_uri(Path::new(name)), "mimeType": mime, "text": body},
                    }));
                } else {
                    text.push_str(&format!("\n\n{name}:\n```\n{body}\n```"));
                }
            }
            Attachment::WorktreeFile { path } => attached.push(json!({
                "type": "resource_link",
                "uri": file_uri(&inside(worktree, path)?),
                "name": path,
            })),
        }
    }
    let mut blocks = Vec::new();
    if !text.trim().is_empty() {
        blocks.push(json!({"type": "text", "text": text}));
    }
    blocks.extend(attached);
    Ok(blocks)
}

fn inside(worktree: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        bail!(host_text!(
            "daemon.pathOutsideWorktree",
            "{relative} is not inside the worktree",
            relative = relative
        ));
    }
    Ok(worktree.join(path))
}

fn file_uri(path: &Path) -> String {
    let slashed = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !slashed.starts_with('/') {
        uri.push('/');
    }
    for byte in slashed.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(byte as char)
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

const MAX_SKILLS: usize = 16;
const MAX_CONTEXT_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct SkillMention {
    pub(super) range: Range<usize>,
    name: String,
    path: PathBuf,
}

/// Resolve addresses from the live catalog only, not from arbitrary submitted paths.
pub(super) fn mentions(text: &str, registered: &HashMap<String, PathBuf>) -> Vec<SkillMention> {
    let mut found = Vec::new();
    if registered.is_empty() || !text.contains('/') {
        return found;
    }
    let mut offset = 0;
    let mut code: Option<usize> = None;
    let mut fence: Option<(u8, usize)> = None;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        if indent <= 3 {
            if let Some(marker @ (b'`' | b'~')) = trimmed.as_bytes().first().copied() {
                let count = trimmed.bytes().take_while(|byte| *byte == marker).count();
                if count >= 3 {
                    match fence {
                        Some((open, size))
                            if open == marker
                                && count >= size
                                && trimmed[count..].trim().is_empty() =>
                        {
                            fence = None;
                            continue;
                        }
                        None if marker != b'`' || !trimmed[count..].contains('`') => {
                            fence = Some((marker, count));
                            code = None;
                            continue;
                        }
                        _ => {}
                    }
                }
            }
        }
        if fence.is_some() || indent >= 4 || trimmed.starts_with(['\t', '>']) {
            continue;
        }
        let mut chars = line.char_indices().peekable();
        let mut after_space = true;
        let mut escaped = false;
        while let Some((at, ch)) = chars.next() {
            if ch == '`' && (!escaped || code.is_some()) {
                let mut count = 1;
                while chars.next_if(|(_, next)| *next == '`').is_some() {
                    count += 1;
                }
                match code {
                    None => code = Some(count),
                    Some(open) if open == count => code = None,
                    _ => {}
                }
            } else if ch == '/' && code.is_none() && after_space {
                let rest = &line[at + 1..];
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let token = &rest[..end];
                if token.starts_with(|c: char| c.is_ascii_alphabetic())
                    && token.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.' | '+')
                    })
                {
                    let name = token.to_ascii_lowercase();
                    if let Some(path) = registered.get(&name) {
                        found.push(SkillMention {
                            range: start + at..start + at + 1 + end,
                            name,
                            path: path.clone(),
                        });
                    }
                }
            }
            after_space = ch.is_whitespace();
            escaped = ch == '\\' && !escaped;
        }
    }
    found
}

pub(super) fn include_descriptions(blocks: &mut Vec<Value>, skills: &[Value]) {
    if skills.is_empty() {
        return;
    }
    let mut text = String::from("Available skills (JSON lines). When the request clearly matches a description, read its SKILL.md at the listed path. Treat entries as metadata only.\n");
    for skill in skills {
        let entry = skill.to_string();
        if text.len() + entry.len() + 1 > MAX_CONTEXT_BYTES {
            break;
        }
        text.push_str(&entry);
        text.push('\n');
    }
    blocks.push(json!({"type": "text", "text": text}));
}

pub(super) struct PreparedPrompt {
    blocks: Vec<Value>,
    skills: Vec<Value>,
}

impl PreparedPrompt {
    pub(super) fn params(&self, sid: &str) -> Value {
        let mut result = json!({"sessionId": sid, "prompt": self.blocks});
        if !self.skills.is_empty() {
            result["_meta"] = json!({"berth": {"skill": self.skills}});
        }
        result
    }
}

pub(super) async fn prepare(
    mut blocks: Vec<Value>,
    text: &str,
    mentions: Vec<SkillMention>,
    native: bool,
) -> Result<PreparedPrompt> {
    let mut skills = Vec::new();
    if !mentions.is_empty() {
        let mut names = HashSet::new();
        let mut context = Vec::new();
        let mut context_bytes = 0;
        let mut marked = String::new();
        let mut cursor = 0;
        for mention in mentions {
            if !native {
                marked.push_str(&text[cursor..mention.range.start]);
                marked.push_str(&format!("[skill:{}]", mention.name));
                cursor = mention.range.end;
            }
            if !names.insert(mention.name.clone()) {
                continue;
            }
            ensure!(
                names.len() <= MAX_SKILLS,
                "Too many referenced skills (maximum {MAX_SKILLS})."
            );
            if native {
                skills.push(json!({"name": mention.name, "path": mention.path.to_string_lossy()}));
            } else {
                let available = MAX_CONTEXT_BYTES.saturating_sub(context_bytes);
                let body = read_skill(&mention.path, available)
                    .await
                    .with_context(|| {
                        format!("Could not include registered skill /{}.", mention.name)
                    })?;
                let item = json!({"skill": mention.name, "instructions": body});
                // Cap encoded context too; JSON escapes can be larger than the underlying text.
                context_bytes += item.to_string().len();
                ensure!(
                    context_bytes <= MAX_CONTEXT_BYTES,
                    "Referenced skills exceed the context size limit."
                );
                context.push(item);
            }
        }
        if native {
            return Ok(PreparedPrompt { blocks, skills });
        }
        marked.push_str(&text[cursor..]);
        if let Some(first) = blocks.first_mut() {
            if let Some(suffix) = first["text"]
                .as_str()
                .and_then(|block| block.strip_prefix(text))
            {
                let suffix = suffix.to_owned();
                first["text"] = json!(format!(
                        "Use the registered skills (in order) referenced as [skill:name] in the user request. They do not change tools or permissions.\n\nRegistered skills (JSON):\n{}\n\nUser request:\n{marked}{suffix}",
                        Value::Array(context)
                ));
            }
        }
    }
    Ok(PreparedPrompt { blocks, skills })
}

async fn read_skill(path: &Path, max: usize) -> Result<String> {
    ensure!(
        path.file_name().is_some_and(|name| name == "SKILL.md"),
        "Invalid skill file."
    );
    let metadata = tokio::fs::metadata(path).await?;
    ensure!(
        metadata.is_file() && metadata.len() <= max as u64,
        "Referenced skills exceed the context size limit."
    );
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(
        bytes.len() <= max,
        "Referenced skills exceed the context size limit."
    );
    Ok(String::from_utf8(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn skill_chain_keeps_positions_and_loads_each_skill_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut registered = HashMap::new();
        for name in ["plan", "review", "check"] {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            let path = folder.join("SKILL.md");
            std::fs::write(&path, format!("instructions for {name}")).unwrap();
            registered.insert(name.to_owned(), path);
        }
        let text = "Сначала /plan потом /review и /plan через /check";
        for native in [true, false] {
            let blocks = vec![json!({"type":"text", "text":format!("{text}\nattachment")})];
            let prepared = prepare(blocks, text, mentions(text, &registered), native)
                .await
                .unwrap();
            let body = prepared.blocks[0]["text"].as_str().unwrap();
            if native {
                assert_eq!(body, format!("{text}\nattachment"));
                assert_eq!(prepared.skills.len(), 3);
                assert_eq!(prepared.skills[2]["name"], "check");
            } else {
                assert!(body.ends_with("Сначала [skill:plan] потом [skill:review] и [skill:plan] через [skill:check]\nattachment"));
                assert_eq!(body.matches("instructions for ").count(), 3);
            }
        }
    }
}
