use crate::rights::Refusal;
use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SECRET_KEY_LEN: usize = 32;
const TAIL_CHARS: usize = 4;
const NO_KEY: &str = "this hub keeps no Model Account secrets until its hub.toml sets `key_env` or `key_file` under `[secrets]`";

#[derive(Clone, Default)]
pub enum SecretKey {
    #[default]
    Unset,
    Bytes([u8; SECRET_KEY_LEN]),
    BesideDatabase,
}

impl SecretKey {
    pub fn parse_base64(text: &str) -> Result<Self> {
        let bytes = STANDARD
            .decode(text.trim())
            .map_err(|_| anyhow!("the secrets key is not base64"))?;
        let key: [u8; SECRET_KEY_LEN] = bytes.try_into().map_err(|_| {
            anyhow!("the secrets key must be {SECRET_KEY_LEN} bytes in base64 (`openssl rand -base64 32`)")
        })?;
        Ok(Self::Bytes(key))
    }
}

pub(crate) enum Keyring {
    Unset,
    Bytes([u8; SECRET_KEY_LEN]),
    File(PathBuf),
}

impl Keyring {
    pub(crate) fn of(key: SecretKey, db: &Path) -> Self {
        match key {
            SecretKey::Unset => Self::Unset,
            SecretKey::Bytes(bytes) => Self::Bytes(bytes),
            SecretKey::BesideDatabase => Self::File(db.with_extension("key")),
        }
    }

    pub(crate) fn keeps_secrets(&self) -> bool {
        !matches!(self, Self::Unset)
    }

    fn key(&self) -> Result<[u8; SECRET_KEY_LEN], Refusal> {
        match self {
            Self::Unset => Err(Refusal::Conflict(NO_KEY.into())),
            Self::Bytes(bytes) => Ok(*bytes),
            Self::File(path) => Ok(key_file(path)?),
        }
    }

    pub(crate) fn seal(&self, account: &str, secret: &str) -> Result<Vec<u8>, Refusal> {
        let key = aead_key(&self.key()?)?;
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow!("no random bytes for a nonce"))?;
        let mut sealed = secret.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(account.as_bytes()),
            &mut sealed,
        )
        .map_err(|_| anyhow!("cannot encrypt the secret"))?;
        let mut nonce_then_sealed = nonce.to_vec();
        nonce_then_sealed.extend_from_slice(&sealed);
        Ok(nonce_then_sealed)
    }

    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "the lease route opens secrets; until then only tests do"
        )
    )]
    pub(crate) fn open(&self, account: &str, nonce_then_sealed: &[u8]) -> Result<String, Refusal> {
        let key = aead_key(&self.key()?)?;
        if nonce_then_sealed.len() < NONCE_LEN {
            return Err(anyhow!("the stored secret of `{account}` is cut short").into());
        }
        let (nonce, sealed) = nonce_then_sealed.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce)
            .map_err(|_| anyhow!("the stored secret of `{account}` has a bad nonce"))?;
        let mut in_out = sealed.to_vec();
        let plain = key
            .open_in_place(nonce, Aad::from(account.as_bytes()), &mut in_out)
            .map_err(|_| {
                anyhow!(
                    "the secret of `{account}` does not open with this hub's key: enter it again"
                )
            })?;
        Ok(String::from_utf8(plain.to_vec()).context("the secret is not UTF-8")?)
    }
}

pub(crate) fn tail(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    chars[chars.len().saturating_sub(TAIL_CHARS)..]
        .iter()
        .collect()
}

fn aead_key(bytes: &[u8; SECRET_KEY_LEN]) -> Result<LessSafeKey> {
    let unbound = UnboundKey::new(&AES_256_GCM, bytes)
        .map_err(|_| anyhow!("the secrets key is not an AES-256 key"))?;
    Ok(LessSafeKey::new(unbound))
}

fn key_file(path: &Path) -> Result<[u8; SECRET_KEY_LEN]> {
    match std::fs::read_to_string(path) {
        Ok(text) => match SecretKey::parse_base64(&text)
            .with_context(|| format!("in {}", path.display()))?
        {
            SecretKey::Bytes(bytes) => Ok(bytes),
            _ => bail!("{} holds no key", path.display()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => make_key_file(path),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

fn make_key_file(path: &Path) -> Result<[u8; SECRET_KEY_LEN]> {
    let mut key = [0u8; SECRET_KEY_LEN];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| anyhow!("no random bytes for the secrets key"))?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    berth_core::platform::owner_only(&mut options);
    let mut file = options
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    file.write_all(STANDARD.encode(key).as_bytes())?;
    file.sync_all()?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_secret_opens_only_under_its_own_account() {
        let keyring = Keyring::Bytes([7; SECRET_KEY_LEN]);
        let sealed = keyring.seal("a-1", "plain-value-1234").unwrap();
        assert!(!sealed.windows(5).any(|w| w == b"plain"));
        assert_eq!(keyring.open("a-1", &sealed).unwrap(), "plain-value-1234");
        assert!(keyring.open("a-2", &sealed).is_err());
        assert_eq!(tail("plain-value-1234"), "1234");
    }

    #[test]
    fn the_key_beside_the_database_is_made_once_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let keyring = Keyring::of(
            SecretKey::BesideDatabase,
            &dir.path().join("embedded-hub.db"),
        );
        let sealed = keyring.seal("a-1", "value").unwrap();
        assert!(dir.path().join("embedded-hub.key").exists());
        assert_eq!(keyring.open("a-1", &sealed).unwrap(), "value");
    }
}
