use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Serialize;
use tokio::task::{spawn_blocking, JoinHandle};

use crate::sink::BoxSink;

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const TEXT_LIMIT: u64 = 20 * 1024 * 1024;
const BINARY_LIMIT: u64 = 25 * 1024 * 1024;
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
pub const CHANGED_ON_DISK: &str = "changed-on-disk";
const LIST_LIMIT: usize = 2000;
const DIRS_LIMIT: usize = 500;
const SKIPPED_DIRS: [&str; 4] = ["node_modules", ".git", "target", "dist"];
const MARKDOWN_EXTENSIONS: [&str; 5] = ["md", "markdown", "mdx", "mmd", "mermaid"];
const EXECUTABLE_EXTENSIONS: [&str; 24] = [
    "exe", "bat", "cmd", "com", "ps1", "psm1", "msi", "scr", "vbs", "vbe", "js", "jse", "wsf",
    "wsh", "lnk", "hta", "reg", "jar", "sh", "bash", "command", "app", "pif", "cpl",
];

static NEXT_WATCH: AtomicU32 = AtomicU32::new(1);

#[derive(Default)]
pub struct FileWatches(Mutex<HashMap<u32, JoinHandle<()>>>);

impl FileWatches {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<u32, JoinHandle<()>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for FileWatches {
    fn drop(&mut self) {
        for (_, task) in self.slots().drain() {
            task.abort();
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BinaryFile {
    mime: String,
    base64: String,
}

#[derive(Debug, Serialize)]
pub struct FileChanged {
    text: String,
    signature: String,
}

#[derive(Debug, Serialize)]
pub struct FileDoc {
    text: String,
    signature: String,
}

#[derive(Debug, PartialEq, Eq)]
struct Signature {
    modified: Option<SystemTime>,
    len: u64,
}

fn signature(path: &Path) -> Option<Signature> {
    let meta = fs::metadata(path).ok()?;
    Some(Signature {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let describe =
        |error: io::Error| crate::host_text!("readFailed", path = path.display(), error = error);
    let len = fs::metadata(path).map_err(describe)?.len();
    if len > limit {
        return Err(crate::host_text!("fileTooLargeAt", path = path.display()));
    }
    fs::read(path).map_err(describe)
}

fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}:{hash:016x}", bytes.len())
}

fn decode(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
}

fn read_doc(path: &Path) -> Result<FileDoc, String> {
    let bytes = read_limited(path, TEXT_LIMIT)?;
    Ok(FileDoc {
        text: decode(&bytes),
        signature: fingerprint(&bytes),
    })
}

fn read_text(path: &Path) -> Result<String, String> {
    read_doc(path).map(|doc| doc.text)
}

fn write_text(path: &Path, text: &str, expected: &str) -> Result<String, String> {
    if !MARKDOWN_EXTENSIONS.contains(&extension(path).as_str()) {
        return Err(crate::host_text!("markdownOnly", path = path.display()));
    }
    if text.len() as u64 > TEXT_LIMIT {
        return Err(crate::host_text!("fileTooLargeAt", path = path.display()));
    }
    let target = fs::canonicalize(path)
        .map_err(|e| crate::host_text!("openFailed", path = path.display(), error = e))?;
    if !target.is_file() {
        return Err(crate::host_text!("notAFile", path = path.display()));
    }
    let current = read_limited(&target, TEXT_LIMIT)?;
    if std::str::from_utf8(&current).is_err() {
        return Err(crate::host_text!("notUtf8", path = path.display()));
    }
    if fingerprint(&current) != expected {
        return Err(CHANGED_ON_DISK.to_owned());
    }
    let mut out = Vec::with_capacity(text.len() + BOM.len());
    if current.starts_with(&BOM) {
        out.extend_from_slice(&BOM);
    }
    out.extend_from_slice(text.as_bytes());
    let dir = target
        .parent()
        .ok_or_else(|| crate::host_text!("noFolder", path = path.display()))?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(".{name}.berth-{}.tmp", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(&out)?;
        file.sync_all()?;
        drop(file);
        if let Ok(meta) = fs::metadata(&target) {
            let _ = fs::set_permissions(&temp, meta.permissions());
        }
        fs::rename(&temp, &target)
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(crate::host_text!(
            "writeFailed",
            path = path.display(),
            error = error
        ));
    }
    Ok(fingerprint(&out))
}

fn mime_of(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

pub async fn fs_read_text(path: String) -> Result<String, String> {
    spawn_blocking(move || read_text(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn fs_read_doc(path: String) -> Result<FileDoc, String> {
    spawn_blocking(move || read_doc(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn fs_write_text(path: String, text: String, expected: String) -> Result<String, String> {
    spawn_blocking(move || write_text(Path::new(&path), &text, &expected))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn fs_read_binary(path: String) -> Result<BinaryFile, String> {
    spawn_blocking(move || {
        let path = PathBuf::from(path);
        let bytes = read_limited(&path, BINARY_LIMIT)?;
        Ok(BinaryFile {
            mime: mime_of(&path).to_owned(),
            base64: STANDARD.encode(bytes),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn fs_watch(watches: &FileWatches, path: String, on_event: BoxSink<FileChanged>) -> u32 {
    let id = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
    let task = tokio::spawn(async move {
        let path = PathBuf::from(path);
        let mut seen = signature(&path);
        loop {
            tokio::time::sleep(POLL_INTERVAL).await;
            let current = signature(&path);
            if current == seen {
                continue;
            }
            let Ok(FileDoc { text, signature }) = read_doc(&path) else {
                continue;
            };
            seen = current;
            if !on_event.send(FileChanged { text, signature }) {
                return;
            }
        }
    });
    watches.slots().insert(id, task);
    id
}

pub fn fs_unwatch(watches: &FileWatches, id: u32) {
    let task = watches.slots().remove(&id);
    if let Some(task) = task {
        task.abort();
    }
}

fn collect_markdown(root: &Path) -> Vec<String> {
    let mut found: Vec<(Option<SystemTime>, String)> = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    'walk: while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                if !SKIPPED_DIRS.iter().any(|skipped| name == *skipped) {
                    pending.push(path);
                }
            } else if kind.is_file() && MARKDOWN_EXTENSIONS.contains(&extension(&path).as_str()) {
                let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
                found.push((modified, path.to_string_lossy().replace('\\', "/")));
                if found.len() >= LIST_LIMIT {
                    break 'walk;
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, path)| path).collect()
}

pub async fn fs_list_markdown(root: String) -> Result<Vec<String>, String> {
    spawn_blocking(move || {
        let root = PathBuf::from(root);
        if !root.is_dir() {
            return Err(crate::host_text!("notAFolder", path = root.display()));
        }
        Ok(collect_markdown(&root))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn collect_dirs(root: &Path) -> Result<Vec<String>, String> {
    let entries = fs::read_dir(root)
        .map_err(|e| crate::host_text!("readFailed", path = root.display(), error = e))?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names.truncate(DIRS_LIMIT);
    Ok(names)
}

pub async fn fs_list_dirs(root: String) -> Result<Vec<String>, String> {
    spawn_blocking(move || {
        let root = berth_core::env::expand_home_dir(Path::new(&root));
        if !root.is_dir() {
            return Err(crate::host_text!("notAFolder", path = root.display()));
        }
        collect_dirs(&root)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn fs_open_external(
    path: String,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.exists() {
        return Err(crate::host_text!("fileNotFound", path = path.display()));
    }
    if EXECUTABLE_EXTENSIONS.contains(&extension(&path).as_str()) {
        return Err(crate::host_text!(
            "executableBlocked",
            path = path.display()
        ));
    }
    open_in_editor(&path, line, column)
        .map_err(|e| crate::host_text!("openFailed", path = path.display(), error = e))
}

pub(crate) fn open_in_editor(
    path: &Path,
    line: Option<u32>,
    column: Option<u32>,
) -> io::Result<()> {
    let settings = serde_json::from_str::<serde_json::Value>(&crate::settings::settings_text())
        .unwrap_or_default();
    if !path.is_file()
        || settings["app.externalEditor"].as_str() != Some("notepad++")
        || !berth_core::platform::wants_text_editor(path, line)
    {
        return berth_core::platform::open_path(path);
    }
    let editor = berth_core::platform::resolve_program("notepad++.exe")
        .or_else(|| {
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|dir| PathBuf::from(dir).join("Notepad++").join("notepad++.exe"))
                .find(|path| path.is_file())
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Notepad++"))?;
    let mut command = std::process::Command::new(editor);
    if let Some(line) = line {
        command.arg(format!("-n{line}"));
    }
    if let Some(column) = column {
        command.arg(format!("-c{column}"));
    }
    command.arg(std::path::absolute(path)?).spawn().map(drop)
}
