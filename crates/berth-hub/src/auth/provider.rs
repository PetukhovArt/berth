use super::config::{Lifetimes, ProviderConfig};
use super::identities::Claims;
use super::jws::{self, JwkSet};
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);
const DISCOVERY_FOR: Duration = Duration::from_secs(60 * 60);
const CLOCK_LEEWAY_SECS: i64 = 60;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Discovery {
    pub(crate) issuer: String,
    pub(crate) authorization_endpoint: String,
    pub(crate) token_endpoint: String,
    pub(crate) jwks_uri: String,
    #[serde(default)]
    pub(crate) userinfo_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TokenReply {
    id_token: Option<String>,
    #[serde(default)]
    access_token: Option<String>,
}

pub(crate) struct Provider {
    pub(crate) config: ProviderConfig,
    http: reqwest::Client,
    discovery: Mutex<Option<(Discovery, Instant)>>,
    jwks: Mutex<Option<(JwkSet, Instant)>>,
}

fn form_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn take_issuer_scheme(issuer: &Url, endpoint: &mut String) {
    let Ok(mut url) = Url::parse(endpoint) else {
        return;
    };
    let same_port = issuer.port().is_none_or(|port| url.port() == Some(port));
    if url.host_str() == issuer.host_str() && same_port && url.set_scheme(issuer.scheme()).is_ok() {
        *endpoint = url.to_string();
    }
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|i| i.as_str().map(String::from))
            .collect(),
        _ => Vec::new(),
    }
}

impl Provider {
    pub(crate) fn new(config: ProviderConfig) -> Result<Self> {
        let mut http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PROVIDER_TIMEOUT);
        if let Some(ca) = &config.ca {
            let pem = std::fs::read(ca).with_context(|| {
                format!("provider `{}`: cannot read {}", config.id, ca.display())
            })?;
            for cert in reqwest::Certificate::from_pem_bundle(&pem)? {
                http = http.add_root_certificate(cert);
            }
        }
        Ok(Self {
            http: http.build()?,
            config,
            discovery: Mutex::new(None),
            jwks: Mutex::new(None),
        })
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let reply = self.http.get(url).send().await?;
        let status = reply.status();
        if !status.is_success() {
            bail!("{url} answered {status}");
        }
        Ok(reply.json().await?)
    }

    pub(crate) async fn discovery(&self) -> Result<Discovery> {
        if let Some((d, at)) = self.discovery.lock().unwrap().as_ref() {
            if at.elapsed() < DISCOVERY_FOR {
                return Ok(d.clone());
            }
        }
        let base = self.config.issuer.trim_end_matches('/');
        let mut d: Discovery = self
            .get_json(&format!("{base}/.well-known/openid-configuration"))
            .await
            .with_context(|| format!("provider `{}`: discovery failed", self.config.id))?;
        if d.issuer.trim_end_matches('/') != base {
            bail!(
                "provider `{}`: discovery names the issuer {}, not {}",
                self.config.id,
                d.issuer,
                self.config.issuer
            );
        }
        if self.config.insecure_http {
            let issuer = Url::parse(&self.config.issuer)?;
            for endpoint in [
                &mut d.authorization_endpoint,
                &mut d.token_endpoint,
                &mut d.jwks_uri,
            ]
            .into_iter()
            .chain(d.userinfo_endpoint.as_mut())
            {
                take_issuer_scheme(&issuer, endpoint);
            }
        }
        *self.discovery.lock().unwrap() = Some((d.clone(), Instant::now()));
        Ok(d)
    }

    async fn keys(&self, d: &Discovery, refetch_older_than: Option<Duration>) -> Result<JwkSet> {
        if let Some((set, at)) = self.jwks.lock().unwrap().as_ref() {
            let fresh_enough = refetch_older_than.is_none_or(|limit| at.elapsed() < limit);
            if fresh_enough {
                return Ok(set.clone());
            }
        }
        let set: JwkSet = self
            .get_json(&d.jwks_uri)
            .await
            .with_context(|| format!("provider `{}`: cannot read its keys", self.config.id))?;
        *self.jwks.lock().unwrap() = Some((set.clone(), Instant::now()));
        Ok(set)
    }

    async fn exchange(
        &self,
        d: &Discovery,
        code: &str,
        callback: &str,
        verifier: &str,
    ) -> Result<TokenReply> {
        let post_only = d
            .token_endpoint_auth_methods_supported
            .as_ref()
            .is_some_and(|m| !m.iter().any(|m| m == "client_secret_basic"));
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", callback),
            ("code_verifier", verifier),
        ];
        let mut request = self.http.post(&d.token_endpoint);
        if post_only {
            form.push(("client_id", &self.config.client_id));
            form.push(("client_secret", &self.config.client_secret));
        } else {
            request = request.basic_auth(
                form_encode(&self.config.client_id),
                Some(form_encode(&self.config.client_secret)),
            );
        }
        let reply = request.form(&form).send().await?;
        let status = reply.status();
        if !status.is_success() {
            let body = reply.text().await.unwrap_or_default();
            bail!("the provider refused the code ({status}): {}", body.trim());
        }
        Ok(reply.json().await?)
    }

    fn check(&self, d: &Discovery, claims: &Value, nonce: &str) -> Result<()> {
        if claims["iss"].as_str() != Some(d.issuer.as_str()) {
            bail!("the ID token comes from another issuer");
        }
        let audiences = strings(&claims["aud"]);
        let client = self.config.client_id.as_str();
        if !audiences.iter().any(|a| a == client) {
            bail!("the ID token is not for this hub");
        }
        match claims["azp"].as_str() {
            Some(azp) if azp != client => bail!("the ID token was issued to another client"),
            None if audiences.len() > 1 => bail!("the ID token names several audiences and no azp"),
            _ => {}
        }
        let now = unix_now();
        let exp = claims["exp"]
            .as_i64()
            .ok_or_else(|| anyhow!("the ID token has no exp"))?;
        if now > exp + CLOCK_LEEWAY_SECS {
            bail!("the ID token expired");
        }
        let iat = claims["iat"]
            .as_i64()
            .ok_or_else(|| anyhow!("the ID token has no iat"))?;
        if iat > now + CLOCK_LEEWAY_SECS {
            bail!("the ID token was issued in the future");
        }
        if claims["nonce"].as_str() != Some(nonce) {
            bail!("the ID token does not answer this sign-in");
        }
        if claims["sub"].as_str().is_none_or(str::is_empty) {
            bail!("the ID token names no subject");
        }
        Ok(())
    }

    async fn verify(
        &self,
        d: &Discovery,
        id_token: &str,
        nonce: &str,
        l: &Lifetimes,
    ) -> Result<Value> {
        let parsed = jws::parse(id_token)?;
        let set = self.keys(d, None).await?;
        let key = match parsed.key(&set)? {
            Some(key) => key.clone(),
            None => {
                let set = self.keys(d, Some(l.jwks_refetch_after)).await?;
                match parsed.key(&set)? {
                    Some(key) => key.clone(),
                    None => bail!("the ID token is signed with a key the provider does not list"),
                }
            }
        };
        parsed.verify(&key)?;
        self.check(d, &parsed.claims, nonce)?;
        Ok(parsed.claims)
    }

    async fn userinfo_groups(
        &self,
        d: &Discovery,
        access: &str,
        subject: &str,
    ) -> Result<Vec<String>> {
        let (Some(endpoint), Some(claim)) = (&d.userinfo_endpoint, &self.config.groups_claim)
        else {
            return Ok(Vec::new());
        };
        let reply = self.http.get(endpoint).bearer_auth(access).send().await?;
        if !reply.status().is_success() {
            bail!("the provider's userinfo answered {}", reply.status());
        }
        let info: Value = reply.json().await?;
        if info["sub"].as_str() != Some(subject) {
            bail!("the provider's userinfo names another subject");
        }
        Ok(strings(&info[claim]))
    }

    pub(crate) async fn claims(
        &self,
        code: &str,
        callback: &str,
        verifier: &str,
        nonce: &str,
        l: &Lifetimes,
    ) -> Result<Claims> {
        let d = self.discovery().await?;
        let reply = self.exchange(&d, code, callback, verifier).await?;
        let id_token = reply
            .id_token
            .ok_or_else(|| anyhow!("the provider sent no ID token"))?;
        let raw = self.verify(&d, &id_token, nonce, l).await?;
        let subject = raw["sub"].as_str().unwrap_or_default().to_string();
        let mut groups = self
            .config
            .groups_claim
            .as_ref()
            .map(|claim| strings(&raw[claim.as_str()]))
            .unwrap_or_default();
        let groups_missing = self
            .config
            .groups_claim
            .as_ref()
            .is_some_and(|claim| raw.get(claim.as_str()).is_none());
        if groups_missing {
            if let Some(access) = &reply.access_token {
                groups = self.userinfo_groups(&d, access, &subject).await?;
            }
        }
        let email_verified = match &raw["email_verified"] {
            Value::Bool(b) => *b,
            Value::String(s) => s == "true",
            _ => false,
        };
        Ok(Claims {
            issuer: d.issuer,
            subject,
            email: raw["email"].as_str().map(String::from),
            email_verified,
            name: raw["name"].as_str().map(String::from),
            groups,
            raw,
        })
    }
}
