use std::fmt;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use super::ast::{AuthMode, SignatureScheme, Webhook};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    Disabled,
    EmptySecret,
    MissingSignatureScheme,
    MissingCredentials,
    InvalidSignatureFormat,
    Unauthorized,
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VerifyError::Disabled => f.write_str("webhook is disabled"),
            VerifyError::EmptySecret => f.write_str("webhook secret is empty"),
            VerifyError::MissingSignatureScheme => {
                f.write_str("signature auth mode requires a signature_scheme")
            }
            VerifyError::MissingCredentials => f.write_str("missing webhook credentials"),
            VerifyError::InvalidSignatureFormat => f.write_str("invalid webhook signature format"),
            VerifyError::Unauthorized => f.write_str("webhook authentication failed"),
        }
    }
}

impl std::error::Error for VerifyError {}

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn ct_eq_secret(provided: &[u8], expected: &[u8]) -> bool {
    let a = Sha256::digest(provided);
    let b = Sha256::digest(expected);
    bool::from(a.as_slice().ct_eq(b.as_slice()))
}

fn ct_eq_digest(provided: &[u8; 32], expected: &[u8; 32]) -> bool {
    bool::from(provided.ct_eq(expected))
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], VerifyError> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return Err(VerifyError::InvalidSignatureFormat);
    }
    let mut out = [0u8; 32];
    let (chunks, _) = bytes.as_chunks::<2>();
    for (i, chunk) in chunks.iter().enumerate() {
        let hi = hex_nibble(chunk[0]).ok_or(VerifyError::InvalidSignatureFormat)?;
        let lo = hex_nibble(chunk[1]).ok_or(VerifyError::InvalidSignatureFormat)?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn header_value<'a, K: AsRef<str>, V: AsRef<str>>(
    headers: &'a [(K, V)],
    name: &str,
) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.as_ref().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_ref().trim())
        .filter(|v| !v.is_empty())
}

fn strip_bearer(value: &str) -> &str {
    if value.len() > 7 && value[..7].eq_ignore_ascii_case("bearer ") {
        value[7..].trim()
    } else {
        value
    }
}

pub fn verify_delivery<K: AsRef<str>, V: AsRef<str>>(
    webhook: &Webhook,
    secret: &str,
    headers: &[(K, V)],
    query_token: Option<&str>,
    body: &[u8],
) -> Result<Option<String>, VerifyError> {
    if !webhook.enabled {
        return Err(VerifyError::Disabled);
    }
    if secret.is_empty() {
        return Err(VerifyError::EmptySecret);
    }
    match webhook.auth_mode {
        AuthMode::Token => {
            let provided = header_value(headers, "authorization")
                .map(strip_bearer)
                .or_else(|| header_value(headers, "x-berth-secret"))
                .or_else(|| header_value(headers, "x-webhook-token"))
                .filter(|v| !v.is_empty())
                .ok_or(VerifyError::MissingCredentials)?;
            if !ct_eq_secret(provided.as_bytes(), secret.as_bytes()) {
                return Err(VerifyError::Unauthorized);
            }
        }
        AuthMode::UrlToken => {
            let provided = query_token
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or(VerifyError::MissingCredentials)?;
            if !ct_eq_secret(provided.as_bytes(), secret.as_bytes()) {
                return Err(VerifyError::Unauthorized);
            }
        }
        AuthMode::Signature => {
            let scheme = webhook
                .signature_scheme
                .ok_or(VerifyError::MissingSignatureScheme)?;
            match scheme {
                SignatureScheme::Github => {
                    let raw = header_value(headers, "x-hub-signature-256")
                        .ok_or(VerifyError::MissingCredentials)?;
                    let hex = raw
                        .strip_prefix("sha256=")
                        .ok_or(VerifyError::InvalidSignatureFormat)?;
                    let provided = decode_hex_32(hex)?;
                    let expected = hmac_sha256(secret.as_bytes(), body);
                    if !ct_eq_digest(&provided, &expected) {
                        return Err(VerifyError::Unauthorized);
                    }
                }
                SignatureScheme::Gitlab => {
                    let provided = header_value(headers, "x-gitlab-token")
                        .ok_or(VerifyError::MissingCredentials)?;
                    if !ct_eq_secret(provided.as_bytes(), secret.as_bytes()) {
                        return Err(VerifyError::Unauthorized);
                    }
                }
                SignatureScheme::Sentry => {
                    let raw = header_value(headers, "sentry-hook-signature")
                        .ok_or(VerifyError::MissingCredentials)?;
                    let provided = decode_hex_32(raw)?;
                    let expected = hmac_sha256(secret.as_bytes(), body);
                    if !ct_eq_digest(&provided, &expected) {
                        return Err(VerifyError::Unauthorized);
                    }
                }
                SignatureScheme::HmacSha256 => {
                    let raw = header_value(headers, "x-signature-256")
                        .or_else(|| header_value(headers, "x-hub-signature-256"))
                        .or_else(|| header_value(headers, "x-berth-signature"))
                        .ok_or(VerifyError::MissingCredentials)?;
                    let hex = raw.strip_prefix("sha256=").unwrap_or(raw);
                    let provided = decode_hex_32(hex)?;
                    let expected = hmac_sha256(secret.as_bytes(), body);
                    if !ct_eq_digest(&provided, &expected) {
                        return Err(VerifyError::Unauthorized);
                    }
                }
            }
        }
    }
    let delivery_id = webhook
        .delivery_id_header
        .as_deref()
        .and_then(|name| header_value(headers, name))
        .map(str::to_owned);
    Ok(delivery_id)
}
