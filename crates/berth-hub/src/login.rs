use crate::auth::flow::{s256, APP_CALLBACK_PATH};
use crate::auth::sessions::random_b64;
use anyhow::{anyhow, bail, Context, Result};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

const MAX_REQUEST: usize = 16 * 1024;

pub struct Loopback {
    listener: TcpListener,
    redirect_uri: String,
    state: String,
    verifier: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callback {
    pub code: String,
    pub code_verifier: String,
    pub redirect_uri: String,
}

enum Answer {
    Code(String),
    Refused(String),
    Stray,
}

impl Loopback {
    pub async fn bind() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("cannot listen on a loopback port for the sign-in")?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}{APP_CALLBACK_PATH}"),
            state: random_b64(),
            verifier: random_b64(),
        })
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    pub fn start_url(&self, hub_url: &str, provider: &str, session_label: &str) -> Result<String> {
        let mut url = Url::parse(&format!("{}/auth/start", hub_url.trim_end_matches('/')))
            .with_context(|| format!("{hub_url} is not a hub address"))?;
        url.query_pairs_mut()
            .append_pair("provider", provider)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &s256(&self.verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("label", session_label);
        Ok(url.into())
    }

    pub async fn callback(self) -> Result<Callback> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            match self.answer(stream).await {
                Ok(Answer::Code(code)) => {
                    return Ok(Callback {
                        code,
                        code_verifier: self.verifier,
                        redirect_uri: self.redirect_uri,
                    })
                }
                Ok(Answer::Refused(why)) => bail!("the hub did not sign you in: {why}"),
                Ok(Answer::Stray) => {}
                Err(e) => tracing::debug!("sign-in loopback request: {e:#}"),
            }
        }
    }

    async fn answer(&self, mut stream: TcpStream) -> Result<Answer> {
        let target = read_target(&mut stream).await?;
        let url = Url::parse(&format!("http://127.0.0.1{target}"))?;
        let pick = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let ours = url.path() == APP_CALLBACK_PATH
            && pick("state").is_some_and(|s| bool::from(s.as_bytes().ct_eq(self.state.as_bytes())));
        let answer = match (ours, pick("code"), pick("error")) {
            (false, _, _) => Answer::Stray,
            (true, Some(code), None) if !code.is_empty() => Answer::Code(code),
            (true, _, error) => Answer::Refused(
                pick("error_description")
                    .or(error)
                    .unwrap_or_else(|| "no code came back".into()),
            ),
        };
        let (status, text) = match &answer {
            Answer::Code(_) => (
                "200 OK",
                "Signed in to the hub. You can close this tab and go back to berth.".to_string(),
            ),
            Answer::Refused(why) => ("200 OK", format!("The hub did not sign you in: {why}")),
            Answer::Stray => (
                "404 Not Found",
                "This is not the sign-in berth is waiting for.".to_string(),
            ),
        };
        let body = format!(
            "<!doctype html><meta charset=\"utf-8\"><title>berth sign-in</title><p>{}</p>",
            escape(&text)
        );
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).await?;
        stream.shutdown().await.ok();
        Ok(answer)
    }
}

async fn read_target(stream: &mut TcpStream) -> Result<String> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 2048];
    while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.len() > MAX_REQUEST {
            bail!("the request is too large");
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let line = text.lines().next().unwrap_or_default();
    let mut parts = line.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) if target.starts_with('/') => Ok(target.to_string()),
        _ => Err(anyhow!("not a GET request: {line}")),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
