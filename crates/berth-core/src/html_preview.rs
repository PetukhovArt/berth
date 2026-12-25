use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

const MAX_ROOTS: usize = 64;
const FILE_LIMIT: u64 = 25 * 1024 * 1024;
const INDEX: &str = "index.html";
const POLICY: &str = "sandbox allow-scripts allow-forms allow-popups allow-modals; default-src 'self' https: data: blob: 'unsafe-inline' 'unsafe-eval'";

pub const HEADERS: [(&str, &str); 5] = [
    ("Content-Security-Policy", POLICY),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cache-Control", "no-store"),
    ("Access-Control-Allow-Origin", "*"),
];

#[derive(Debug, Serialize)]
pub struct Opened {
    pub base: String,
    pub entry: String,
}

#[derive(Debug)]
pub struct Served {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Registry {
    roots: Mutex<Vec<(String, PathBuf)>>,
}

impl Registry {
    pub fn open_with<F>(&self, path: &str, mint: F) -> Result<Opened, String>
    where
        F: FnOnce() -> Result<String, String>,
    {
        let file = fs::canonicalize(path)
            .map_err(|error| crate::host_text!("readFailed", path = path, error = error))?;
        if !file.is_file() {
            return Err(crate::host_text!("notAFile", path = file.display()));
        }
        if !matches!(extension(&file).as_str(), "html" | "htm") {
            return Err(crate::host_text!(
                "notHtmlFile",
                "{path} is not an HTML file",
                path = file.display()
            ));
        }
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| crate::host_text!("notUtf8", path = file.display()))?;
        let root = file
            .parent()
            .ok_or_else(|| crate::host_text!("notAFile", path = file.display()))?
            .to_path_buf();
        Ok(Opened {
            base: self.register(root, mint)?,
            entry: encode_segment(name),
        })
    }

    fn register<F>(&self, root: PathBuf, mint: F) -> Result<String, String>
    where
        F: FnOnce() -> Result<String, String>,
    {
        let mut roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = roots.iter().position(|(_, known)| *known == root) {
            let known = roots.remove(index);
            let token = known.0.clone();
            roots.push(known);
            return Ok(token);
        }
        let token = mint()?;
        if roots.len() >= MAX_ROOTS {
            roots.remove(0);
        }
        roots.push((token.clone(), root));
        Ok(token)
    }

    fn root_of(&self, token: &str) -> Option<PathBuf> {
        let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        roots
            .iter()
            .find(|(known, _)| known == token)
            .map(|(_, root)| root.clone())
    }

    pub fn serve(&self, request: &str) -> Option<Served> {
        let (token, rest) = split_token(request);
        let root = self.root_of(token)?;
        let target = resolve(&root, rest)?;
        if fs::metadata(&target).ok()?.len() > FILE_LIMIT {
            return None;
        }
        Some(Served {
            mime: mime_of(&target),
            bytes: fs::read(&target).ok()?,
        })
    }
}

fn split_token(request: &str) -> (&str, &str) {
    let bytes = request.as_bytes();
    let separator = (0..bytes.len()).find_map(|index| match bytes[index] {
        b'/' => Some((index, 1)),
        b'%' if bytes
            .get(index + 1..index + 3)
            .is_some_and(|code| code.eq_ignore_ascii_case(b"2f")) =>
        {
            Some((index, 3))
        }
        _ => None,
    });
    match separator {
        Some((index, width)) => (&request[..index], &request[index + width..]),
        None => (request, ""),
    }
}

fn resolve(root: &Path, rest: &str) -> Option<PathBuf> {
    let segments: Vec<&str> = rest.split('/').collect();
    let last = segments.len() - 1;
    let mut path = root.to_path_buf();
    for (index, raw) in segments.iter().enumerate() {
        let segment = decode(raw)?;
        match segment.as_str() {
            "" if index == last => {}
            "" => return None,
            "." => {}
            _ if unsafe_segment(&segment) => return None,
            _ => path.push(&segment),
        }
    }
    let mut resolved = contained(root, &path)?;
    if resolved.is_dir() {
        resolved = contained(root, &resolved.join(INDEX))?;
    }
    resolved.is_file().then_some(resolved)
}

fn contained(root: &Path, path: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(path).ok()?;
    resolved.starts_with(root).then_some(resolved)
}

fn unsafe_segment(segment: &str) -> bool {
    segment == ".."
        || segment
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | ':' | '\0'))
}

fn decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex(*bytes.get(index + 1)?)?;
            let low = hex(*bytes.get(index + 2)?)?;
            out.push(high << 4 | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn mime_of(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "txt" | "md" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    fn test_token() -> Result<String, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Ok(format!("{:032x}", NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "berth-html-preview-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(dir.join("site/sub")).unwrap();
            fs::write(dir.join("site/index.html"), "<p>home</p>").unwrap();
            fs::write(dir.join("site/page one.html"), "<p>one</p>").unwrap();
            fs::write(dir.join("site/style.css"), "p{}").unwrap();
            fs::write(dir.join("site/sub/index.html"), "<p>sub</p>").unwrap();
            fs::write(dir.join("site/notes.txt"), "notes").unwrap();
            fs::write(dir.join("secret.txt"), "secret").unwrap();
            Self(dir)
        }

        fn site(&self, name: &str) -> String {
            self.0
                .join("site")
                .join(name)
                .to_string_lossy()
                .into_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn opened(registry: &Registry, scratch: &Scratch, name: &str) -> Opened {
        registry.open_with(&scratch.site(name), test_token).unwrap()
    }

    #[test]
    fn serves_entry_and_siblings_with_headers_source() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let page = opened(&registry, &scratch, "index.html");
        let html = registry
            .serve(&format!("{}/{}", page.base, page.entry))
            .unwrap();
        assert_eq!(html.mime, "text/html; charset=utf-8");
        assert_eq!(html.bytes, b"<p>home</p>");
        let css = registry.serve(&format!("{}/style.css", page.base)).unwrap();
        assert_eq!(css.mime, "text/css; charset=utf-8");
        let sandboxed = HEADERS
            .iter()
            .find(|(name, _)| *name == "Content-Security-Policy")
            .unwrap();
        assert!(sandboxed.1.starts_with("sandbox allow-scripts"));
    }

    #[test]
    fn entry_is_percent_encoded_and_served() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let page = opened(&registry, &scratch, "page one.html");
        assert_eq!(page.entry, "page%20one.html");
        let served = registry
            .serve(&format!("{}/{}", page.base, page.entry))
            .unwrap();
        assert_eq!(served.bytes, b"<p>one</p>");
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let token = opened(&registry, &scratch, "index.html").base;
        let secret = scratch.0.join("secret.txt").to_string_lossy().into_owned();
        for rest in [
            "../secret.txt",
            "%2e%2e/secret.txt",
            "%2E%2E/secret.txt",
            "sub/../../secret.txt",
            "sub/%2e%2e/%2e%2e/secret.txt",
            "..%2Fsecret.txt",
            "..%5Csecret.txt",
            "%2Fsecret.txt",
            "/secret.txt",
            "C:/secret.txt",
            "C%3A/secret.txt",
            "style.css%00.html",
            "style.css%",
            "style.css%zz",
        ] {
            assert!(
                registry.serve(&format!("{token}/{rest}")).is_none(),
                "{rest} was served"
            );
        }
        assert!(registry.serve(&format!("{token}/{secret}")).is_none());
        assert!(registry.serve(&format!("{token}//secret.txt")).is_none());
    }

    #[test]
    fn reuses_token_per_root_and_rejects_unknown() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let first = opened(&registry, &scratch, "index.html");
        let second = opened(&registry, &scratch, "page one.html");
        assert_eq!(first.base, second.base);
        assert_eq!(first.base.len(), 32);
        assert!(registry.serve("deadbeef/index.html").is_none());
        assert!(registry.serve("").is_none());
    }

    #[test]
    fn evicts_oldest_root_beyond_the_bound() {
        let registry = Registry::default();
        let first = registry
            .register(PathBuf::from("root-0"), test_token)
            .unwrap();
        for index in 1..MAX_ROOTS {
            registry
                .register(PathBuf::from(format!("root-{index}")), test_token)
                .unwrap();
        }
        assert!(registry.root_of(&first).is_some());
        registry
            .register(PathBuf::from("overflow"), test_token)
            .unwrap();
        assert!(registry.root_of(&first).is_none());
        assert_eq!(registry.roots.lock().unwrap().len(), MAX_ROOTS);
    }

    #[test]
    fn directory_request_serves_index_html() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let token = opened(&registry, &scratch, "index.html").base;
        for rest in ["sub", "sub/", ""] {
            let served = registry.serve(&format!("{token}/{rest}")).unwrap();
            assert_eq!(served.mime, "text/html; charset=utf-8");
        }
        assert_eq!(
            registry.serve(&format!("{token}/sub/")).unwrap().bytes,
            b"<p>sub</p>"
        );
        assert!(registry.serve(&token).is_some());
    }

    #[test]
    fn tolerates_encoded_separator_after_token() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        let token = opened(&registry, &scratch, "index.html").base;
        assert!(registry.serve(&format!("{token}%2Fstyle.css")).is_some());
        assert!(registry.serve(&format!("{token}%2fstyle.css")).is_some());
    }

    #[test]
    fn open_rejects_non_html_and_missing_files() {
        let scratch = Scratch::new();
        let registry = Registry::default();
        assert!(registry
            .open_with(&scratch.site("notes.txt"), test_token)
            .is_err());
        assert!(registry
            .open_with(&scratch.site("style.css"), test_token)
            .is_err());
        assert!(registry
            .open_with(&scratch.site("missing.html"), test_token)
            .is_err());
        assert!(registry
            .open_with(&scratch.site("sub"), test_token)
            .is_err());
    }

    #[test]
    fn mime_by_extension() {
        for (name, mime) in [
            ("a.JS", "text/javascript; charset=utf-8"),
            ("a.mjs", "text/javascript; charset=utf-8"),
            ("a.woff2", "font/woff2"),
            ("a.svg", "image/svg+xml"),
            ("a.json", "application/json"),
            ("a.wasm", "application/wasm"),
            ("a.unknown", "application/octet-stream"),
            ("noext", "application/octet-stream"),
        ] {
            assert_eq!(mime_of(Path::new(name)), mime, "{name}");
        }
    }
}
