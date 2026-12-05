use crate::models::SecretKey;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;

#[derive(Clone, Default)]
pub struct AuthConfig {
    pub public_url: Option<Url>,
    pub lifetimes: Lifetimes,
    pub providers: Vec<ProviderConfig>,
    pub secret_key: SecretKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifetimes {
    pub access: Duration,
    pub idle: Duration,
    pub absolute: Duration,
    pub refresh_reuse_grace: Duration,
    pub sign_in_flow: Duration,
    pub hub_code: Duration,
    pub jwks_refetch_after: Duration,
}

impl Default for Lifetimes {
    fn default() -> Self {
        Self {
            access: Duration::from_secs(15 * MINUTE),
            idle: Duration::from_secs(14 * DAY),
            absolute: Duration::from_secs(30 * DAY),
            refresh_reuse_grace: Duration::from_secs(10),
            sign_in_flow: Duration::from_secs(10 * MINUTE),
            hub_code: Duration::from_secs(60),
            jwks_refetch_after: Duration::from_secs(60),
        }
    }
}

#[derive(Clone)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub(crate) client_secret: String,
    pub scopes: Vec<String>,
    pub groups_claim: Option<String>,
    pub ca: Option<PathBuf>,
    pub allow: Allow,
    pub default_role: Option<String>,
    pub roles: Vec<RoleRule>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    #[serde(default)]
    pub email_domains: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRule {
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub claim: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    pub role: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    auth: AuthSection,
    #[serde(default)]
    provider: Vec<ProviderSection>,
    #[serde(default)]
    secrets: Option<SecretsSection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretsSection {
    key_env: Option<String>,
    key_file: Option<PathBuf>,
}

fn read_secret_key(section: &SecretsSection, base: &Path) -> Result<SecretKey> {
    let text = match (&section.key_env, &section.key_file) {
        (Some(var), None) => std::env::var(var)
            .with_context(|| format!("[secrets]: the environment variable {var} is not set"))?,
        (None, Some(file)) => {
            let path = base.join(file);
            std::fs::read_to_string(&path)
                .with_context(|| format!("[secrets]: cannot read the key {}", path.display()))?
        }
        _ => bail!("[secrets]: set exactly one of key_env and key_file"),
    };
    SecretKey::parse_base64(&text).context("[secrets]")
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthSection {
    public_url: Option<String>,
    access_minutes: Option<u64>,
    idle_days: Option<u64>,
    absolute_days: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderSection {
    id: String,
    name: Option<String>,
    issuer: String,
    client_id: String,
    client_secret_env: Option<String>,
    client_secret_file: Option<PathBuf>,
    #[serde(default)]
    scopes: Vec<String>,
    groups_claim: Option<String>,
    ca: Option<PathBuf>,
    #[serde(default)]
    allow: Allow,
    default_role: Option<String>,
    #[serde(default)]
    roles: Vec<RoleRule>,
}

pub(crate) fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

fn read_secret(section: &ProviderSection, base: &Path) -> Result<String> {
    let secret = match (&section.client_secret_env, &section.client_secret_file) {
        (Some(var), None) => std::env::var(var).with_context(|| {
            format!(
                "provider `{}`: the environment variable {var} is not set",
                section.id
            )
        })?,
        (None, Some(file)) => {
            let path = base.join(file);
            std::fs::read_to_string(&path).with_context(|| {
                format!(
                    "provider `{}`: cannot read the client secret {}",
                    section.id,
                    path.display()
                )
            })?
        }
        _ => bail!(
            "provider `{}`: set exactly one of client_secret_env and client_secret_file",
            section.id
        ),
    };
    let secret = secret.trim().to_string();
    if secret.is_empty() {
        bail!("provider `{}`: the client secret is empty", section.id);
    }
    Ok(secret)
}

fn provider(section: ProviderSection, base: &Path) -> Result<ProviderConfig> {
    let id = section.id.trim();
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        bail!(
            "provider id `{}` must be lowercase letters, digits, - or _",
            section.id
        );
    }
    let issuer = Url::parse(&section.issuer)
        .with_context(|| format!("provider `{id}`: the issuer is not a URL"))?;
    match issuer.scheme() {
        "https" => {}
        "http" if is_loopback_host(&issuer) => {}
        _ => bail!("provider `{id}`: the issuer must be https (plain http only on loopback)"),
    }
    for rule in &section.roles {
        if rule.group.is_some() == rule.claim.is_some() {
            bail!("provider `{id}`: each [[provider.roles]] names either group or claim");
        }
        if rule.claim.is_some() && rule.value.is_none() {
            bail!("provider `{id}`: a claim rule needs a value");
        }
    }
    let client_secret = read_secret(&section, base)?;
    Ok(ProviderConfig {
        id: id.to_string(),
        name: section.name.unwrap_or_else(|| id.to_string()),
        issuer: section.issuer,
        client_id: section.client_id,
        client_secret,
        scopes: section.scopes,
        groups_claim: section.groups_claim,
        ca: section.ca.map(|ca| base.join(ca)),
        allow: section.allow,
        default_role: section.default_role,
        roles: section.roles,
    })
}

impl AuthConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        Self::parse(&text, base).with_context(|| format!("in {}", path.display()))
    }

    pub fn parse(text: &str, base: &Path) -> Result<Self> {
        let file: File = toml::from_str(text)?;
        let mut lifetimes = Lifetimes::default();
        if let Some(m) = file.auth.access_minutes {
            lifetimes.access = Duration::from_secs(m.max(1) * MINUTE);
        }
        if let Some(d) = file.auth.idle_days {
            lifetimes.idle = Duration::from_secs(d.max(1) * DAY);
        }
        if let Some(d) = file.auth.absolute_days {
            lifetimes.absolute = Duration::from_secs(d.max(1) * DAY);
        }
        let public_url = file
            .auth
            .public_url
            .map(|u| Url::parse(&u).map_err(|e| anyhow!("[auth] public_url: {e}")))
            .transpose()?;
        if let Some(url) = &public_url {
            if !matches!(url.scheme(), "http" | "https") {
                bail!("[auth] public_url must be http or https");
            }
        }
        let mut providers = Vec::new();
        let (mut ids, mut issuers) = (HashSet::new(), HashSet::new());
        for section in file.provider {
            let p = provider(section, base)?;
            if !ids.insert(p.id.clone()) {
                bail!("two providers have the id `{}`", p.id);
            }
            if !issuers.insert(p.issuer.trim_end_matches('/').to_string()) {
                bail!("two providers have the issuer {}", p.issuer);
            }
            providers.push(p);
        }
        if !providers.is_empty() && public_url.is_none() {
            bail!("[auth] public_url is needed once a provider is set: the provider sends people back to it");
        }
        let secret_key = match &file.secrets {
            Some(section) => read_secret_key(section, base)?,
            None => SecretKey::Unset,
        };
        Ok(Self {
            public_url,
            lifetimes,
            providers,
            secret_key,
        })
    }

    pub(crate) fn check_transport(&self, serves_tls: bool) -> Result<()> {
        let Some(url) = &self.public_url else {
            return Ok(());
        };
        if self.providers.is_empty() || serves_tls || url.scheme() == "https" {
            return Ok(());
        }
        if is_loopback_host(url) {
            return Ok(());
        }
        bail!("sign-in providers need HTTPS: serve with --cert and --key, put the hub behind an HTTPS proxy and set public_url to https, or use a loopback public_url to try it on one machine")
    }

    pub(crate) fn callback_url(&self) -> Option<String> {
        let url = self.public_url.as_ref()?;
        Some(format!(
            "{}/auth/callback",
            url.as_str().trim_end_matches('/')
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("secret"), "s3cret\n").unwrap();
        dir
    }

    fn one(issuer: &str) -> String {
        format!(
            "[auth]\npublic_url = \"https://hub.example\"\n\n[[provider]]\nid = \"corp\"\nissuer = \"{issuer}\"\nclient_id = \"berth\"\nclient_secret_file = \"secret\"\n"
        )
    }

    #[test]
    fn a_provider_reads_its_secret_from_a_file_beside_the_config() {
        let dir = secret_dir();
        let c = AuthConfig::parse(&one("https://sso.example"), dir.path()).unwrap();
        assert_eq!(c.providers[0].client_secret, "s3cret");
        assert_eq!(c.providers[0].name, "corp");
        assert_eq!(
            c.callback_url().as_deref(),
            Some("https://hub.example/auth/callback")
        );
    }

    #[test]
    fn a_plain_http_issuer_off_loopback_is_refused() {
        let dir = secret_dir();
        let e = AuthConfig::parse(&one("http://sso.example"), dir.path()).err();
        assert!(format!("{e:?}").contains("https"));
        assert!(AuthConfig::parse(&one("http://127.0.0.1:5556"), dir.path()).is_ok());
    }

    #[test]
    fn two_providers_with_one_issuer_or_one_id_are_refused() {
        let dir = secret_dir();
        let twice = format!(
            "{}\n[[provider]]\nid = \"other\"\nissuer = \"https://sso.example/\"\nclient_id = \"x\"\nclient_secret_file = \"secret\"\n",
            one("https://sso.example")
        );
        assert!(AuthConfig::parse(&twice, dir.path()).is_err());
        let same_id = format!(
            "{}\n[[provider]]\nid = \"corp\"\nissuer = \"https://b.example\"\nclient_id = \"x\"\nclient_secret_file = \"secret\"\n",
            one("https://sso.example")
        );
        assert!(AuthConfig::parse(&same_id, dir.path()).is_err());
    }

    #[test]
    fn a_plain_http_hub_takes_providers_only_on_a_loopback_public_url() {
        let dir = secret_dir();
        let text = one("https://sso.example").replace("https://hub.example", "http://hub.example");
        let c = AuthConfig::parse(&text, dir.path()).unwrap();
        assert!(c.check_transport(false).is_err());
        assert!(c.check_transport(true).is_ok());
        let local = text.replace("http://hub.example", "http://127.0.0.1:7843");
        let c = AuthConfig::parse(&local, dir.path()).unwrap();
        assert!(c.check_transport(false).is_ok());
    }

    #[test]
    fn a_provider_needs_a_public_url() {
        let dir = secret_dir();
        let text = one("https://sso.example").replace("public_url = \"https://hub.example\"\n", "");
        assert!(AuthConfig::parse(&text, dir.path()).is_err());
    }
}
