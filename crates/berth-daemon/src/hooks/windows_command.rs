use berth_core::env::{AGENT_ID, API_TOKEN, API_URL};

use super::installer::HOOK_CURL_TIMEOUT_SECS;

const TIMEOUT_MS: u32 = HOOK_CURL_TIMEOUT_SECS * 1000;

pub fn cmd_command(endpoint: &str, event: &str, passthrough: bool) -> String {
    let redirect = if passthrough { "2>nul" } else { ">nul 2>&1" };
    format!(
        "if defined {AGENT_ID} if defined {API_URL} \
         (curl.exe -sS -m {HOOK_CURL_TIMEOUT_SECS} --noproxy \"*\" -X POST \
         -H \"Authorization: Bearer %{API_TOKEN}%\" \
         -H \"Content-Type: application/json\" --data-binary @- \
         \"%{API_URL}%/api/hooks/{endpoint}?agentId=%{AGENT_ID}%&hookEvent={event}\" \
         {redirect} || exit /b 0)"
    )
}

pub fn script(endpoint: &str, event: &str, passthrough: bool) -> String {
    let out = if passthrough {
        "$s = New-Object IO.StreamReader($r.GetResponseStream(), [Text.UTF8Encoding]::new($false)); \
         [Console]::Out.Write($s.ReadToEnd()); "
    } else {
        ""
    };
    format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; try {{ \
         if (-not $env:{AGENT_ID} -or -not $env:{API_URL}) {{ exit 0 }}; \
         [Console]::InputEncoding = [Text.UTF8Encoding]::new($false); \
         [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); \
         $b = [Console]::In.ReadToEnd(); \
         $q = [Net.WebRequest]::Create($env:{API_URL} + '/api/hooks/{endpoint}?agentId=' + $env:{AGENT_ID} + '&hookEvent={event}'); \
         $q.Method = 'POST'; $q.Timeout = {TIMEOUT_MS}; $q.Proxy = $null; \
         $q.ContentType = 'application/json'; \
         $q.Headers.Add('Authorization', 'Bearer ' + $env:{API_TOKEN}); \
         $d = [Text.UTF8Encoding]::new($false).GetBytes($b); \
         $q.ContentLength = $d.Length; \
         $w = $q.GetRequestStream(); $w.Write($d, 0, $d.Length); $w.Close(); \
         $r = $q.GetResponse(); {out}$r.Close() \
         }} catch {{ }}; exit 0"
    )
}

pub fn command(endpoint: &str, event: &str, passthrough: bool) -> String {
    let utf16: Vec<u8> = script(endpoint, event, passthrough)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    format!(
        "powershell -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -EncodedCommand {}",
        base64(&utf16)
    )
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn run_cmd(cmd: &str, stdin: &str, env: &[(&str, &str)]) -> std::process::Output {
        let mut child = Command::new("cmd")
            .raw_arg(format!("/s /c \"{cmd}\""))
            .env_remove(AGENT_ID)
            .env_remove(API_URL)
            .env_remove(API_TOKEN)
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn cmd");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    #[test]
    fn cmd_command_skips_when_env_unset() {
        let cmd = cmd_command("antigravity", "Stop", false);
        let out = run_cmd(&cmd, r#"{"ok":true}"#, &[]);
        assert!(out.status.success());
        assert!(out.stdout.is_empty());
    }

    #[test]
    fn cmd_command_posts_body_and_honours_passthrough() {
        for passthrough in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
                stream.write_all(resp.as_bytes()).unwrap();
                req
            });

            let event = if passthrough { "SessionStart" } else { "Stop" };
            let cmd = cmd_command("antigravity", event, passthrough);
            let url = format!("http://{addr}");
            let out = run_cmd(
                &cmd,
                r#"{"msg":"hi"}"#,
                &[
                    (AGENT_ID, "agent-42"),
                    (API_URL, &url),
                    (API_TOKEN, "secret-tok"),
                ],
            );
            let req = server.join().unwrap();
            assert!(
                out.status.success(),
                "stderr: {:?}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                req.contains(&format!(
                    "POST /api/hooks/antigravity?agentId=agent-42&hookEvent={event}"
                )),
                "{req}"
            );
            assert!(
                req.to_ascii_lowercase()
                    .contains("authorization: bearer secret-tok"),
                "{req}"
            );
            assert!(req.ends_with(r#"{"msg":"hi"}"#), "{req}");
            if passthrough {
                assert_eq!(String::from_utf8_lossy(&out.stdout), r#"{"ok":true}"#);
            } else {
                assert!(
                    out.stdout.is_empty(),
                    "stdout: {:?}",
                    String::from_utf8_lossy(&out.stdout)
                );
            }
        }
    }
}
