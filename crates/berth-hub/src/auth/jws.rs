use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey, VerificationAlgorithm};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Jwk {
    pub(crate) kty: String,
    #[serde(default)]
    pub(crate) kid: Option<String>,
    #[serde(default, rename = "use")]
    pub(crate) usage: Option<String>,
    #[serde(default)]
    pub(crate) alg: Option<String>,
    #[serde(default)]
    pub(crate) crv: Option<String>,
    #[serde(default)]
    pub(crate) n: Option<String>,
    #[serde(default)]
    pub(crate) e: Option<String>,
    #[serde(default)]
    pub(crate) x: Option<String>,
    #[serde(default)]
    pub(crate) y: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct JwkSet {
    pub(crate) keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

pub(crate) struct Parsed<'a> {
    alg: String,
    kid: Option<String>,
    signed: &'a [u8],
    signature: Vec<u8>,
    pub(crate) claims: Value,
}

fn b64(part: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| anyhow!("the ID token is not base64url"))
}

pub(crate) fn parse(token: &str) -> Result<Parsed<'_>> {
    let mut parts = token.split('.');
    let (Some(head), Some(body), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        bail!("the ID token is not a signed JWT");
    };
    let header: Header = serde_json::from_slice(&b64(head)?)?;
    let claims: Value = serde_json::from_slice(&b64(body)?)?;
    Ok(Parsed {
        alg: header.alg,
        kid: header.kid,
        signed: &token.as_bytes()[..head.len() + 1 + body.len()],
        signature: b64(sig)?,
        claims,
    })
}

fn kty_of(alg: &str) -> Option<&'static str> {
    match alg {
        "RS256" | "PS256" => Some("RSA"),
        "ES256" | "ES384" => Some("EC"),
        "EdDSA" => Some("OKP"),
        _ => None,
    }
}

fn fits(jwk: &Jwk, alg: &str, kty: &str) -> bool {
    jwk.kty == kty
        && jwk.usage.as_deref().is_none_or(|u| u == "sig")
        && jwk.alg.as_deref().is_none_or(|a| a == alg)
}

impl Parsed<'_> {
    pub(crate) fn key<'k>(&self, set: &'k JwkSet) -> Result<Option<&'k Jwk>> {
        let Some(kty) = kty_of(&self.alg) else {
            bail!(
                "the ID token is signed with {}, which berth does not accept",
                self.alg
            );
        };
        let candidates: Vec<&Jwk> = set
            .keys
            .iter()
            .filter(|k| fits(k, &self.alg, kty))
            .collect();
        let found = match &self.kid {
            Some(kid) => candidates
                .into_iter()
                .find(|k| k.kid.as_deref() == Some(kid.as_str())),
            None if candidates.len() == 1 => candidates.into_iter().next(),
            None => None,
        };
        Ok(found)
    }

    pub(crate) fn verify(&self, jwk: &Jwk) -> Result<()> {
        let field = |v: &Option<String>, name: &str| {
            v.as_deref()
                .ok_or_else(|| anyhow!("the signing key has no `{name}`"))
                .and_then(b64)
        };
        let ok = match self.alg.as_str() {
            "RS256" | "PS256" => {
                let parameters = if self.alg == "RS256" {
                    &signature::RSA_PKCS1_2048_8192_SHA256
                } else {
                    &signature::RSA_PSS_2048_8192_SHA256
                };
                RsaPublicKeyComponents {
                    n: field(&jwk.n, "n")?,
                    e: field(&jwk.e, "e")?,
                }
                .verify(parameters, self.signed, &self.signature)
                .is_ok()
            }
            "ES256" | "ES384" => {
                let (curve, alg): (&str, &dyn VerificationAlgorithm) = if self.alg == "ES256" {
                    ("P-256", &signature::ECDSA_P256_SHA256_FIXED)
                } else {
                    ("P-384", &signature::ECDSA_P384_SHA384_FIXED)
                };
                if jwk.crv.as_deref() != Some(curve) {
                    bail!("the signing key is not on {curve}");
                }
                let mut point = vec![4u8];
                point.extend(field(&jwk.x, "x")?);
                point.extend(field(&jwk.y, "y")?);
                UnparsedPublicKey::new(alg, point)
                    .verify(self.signed, &self.signature)
                    .is_ok()
            }
            "EdDSA" => {
                if jwk.crv.as_deref() != Some("Ed25519") {
                    bail!("the signing key is not Ed25519");
                }
                UnparsedPublicKey::new(&signature::ED25519, field(&jwk.x, "x")?)
                    .verify(self.signed, &self.signature)
                    .is_ok()
            }
            other => bail!("the ID token is signed with {other}, which berth does not accept"),
        };
        if !ok {
            bail!("the ID token signature does not verify");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(header: &str, claims: &str, sig: &[u8]) -> String {
        format!(
            "{}.{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims),
            URL_SAFE_NO_PAD.encode(sig)
        )
    }

    #[test]
    fn alg_none_and_hs256_find_no_key() {
        let set = JwkSet::default();
        for alg in ["none", "HS256"] {
            let t = token(&format!("{{\"alg\":\"{alg}\"}}"), "{}", b"");
            let parsed = parse(&t).unwrap();
            assert!(parsed.key(&set).is_err(), "{alg} must be refused");
        }
    }

    #[test]
    fn a_two_part_token_is_not_a_jws() {
        assert!(parse("abc.def").is_err());
    }
}
