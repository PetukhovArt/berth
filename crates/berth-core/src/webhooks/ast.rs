use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const WEBHOOK_VERSION: u16 = 1;

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "A declarative webhook endpoint specification: how incoming deliveries are authenticated and deduplicated."
)]
pub struct Webhook {
    #[schemars(description = "The Webhook format version, 1.")]
    pub v: u16,
    #[schemars(
        description = "Lowercase letters, digits and `-`; equals the file name without `.yaml`."
    )]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default = "default_enabled")]
    #[schemars(description = "Whether deliveries are accepted; defaults to `true`.")]
    pub enabled: bool,
    pub auth_mode: AuthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Signature scheme to verify; required when `auth_mode` is `signature`, forbidden otherwise."
    )]
    pub signature_scheme: Option<SignatureScheme>,
    #[schemars(
        description = "Name of the secret used to authenticate deliveries; name only, never the value."
    )]
    pub secret_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "HTTP header carrying the delivery id for deduplication; credential-bearing headers are refused."
    )]
    pub delivery_id_header: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "How an incoming webhook delivery proves authenticity.")]
pub enum AuthMode {
    Token,
    UrlToken,
    Signature,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Signature verification scheme for `auth_mode: signature`.")]
pub enum SignatureScheme {
    Github,
    Gitlab,
    Sentry,
    HmacSha256,
}
