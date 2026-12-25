use crate::router::detect::{
    classify, classify_status, explicit_usage_limit, retry_after_secs, transient_chat_rate,
};
use berth_core::{
    acp::{
        AcpItem, ProviderDiagnostic, ProviderDiagnosticCode as Code, ProviderDiagnosticKind as Kind,
    },
    ProviderErrorKind,
};
use serde_json::{json, Value};

const UPDATE: &str = "_berth/provider_retry";

fn reason(kind: ProviderErrorKind) -> &'static str {
    match kind {
        ProviderErrorKind::UsageLimit => "The provider's quota or rate limit was reached.",
        ProviderErrorKind::Auth => "The provider rejected the credentials or access.",
        ProviderErrorKind::Model => "The provider rejected the selected model.",
        ProviderErrorKind::Overloaded => "The provider is overloaded.",
        ProviderErrorKind::Network => "The connection to the provider failed.",
        ProviderErrorKind::Server => "The provider returned a server error.",
        ProviderErrorKind::Other => "The request to the provider failed.",
    }
}

fn classify_failure(status: Option<u64>, message: &str) -> ProviderErrorKind {
    status
        .and_then(classify_status)
        .or_else(|| {
            if message.to_ascii_lowercase().contains("budget exceeded") {
                Some(ProviderErrorKind::UsageLimit)
            } else {
                classify(message)
            }
        })
        .or_else(|| explicit_usage_limit(message).then_some(ProviderErrorKind::UsageLimit))
        .unwrap_or(ProviderErrorKind::Other)
}

pub(super) fn retry_update(status: Option<u64>, message: &str) -> Value {
    json!({"sessionUpdate": UPDATE, "kind": classify_failure(status, message), "rate": transient_chat_rate(status, message)})
}

pub(super) fn retry_notice(params: &Value) -> Option<AcpItem> {
    let update = params.get("update")?;
    if update.get("sessionUpdate")?.as_str()? != UPDATE {
        return None;
    }
    let kind = serde_json::from_value(update.get("kind")?.clone()).ok()?;
    Some(notice(
        Kind::ProviderRetry,
        kind,
        update.get("rate").and_then(Value::as_bool).unwrap_or(false),
        format!("{} The agent is retrying automatically.", reason(kind)),
        None,
    ))
}

pub(super) fn failure_notice(code: i64, message: &str) -> AcpItem {
    let kind = classify_failure(u64::try_from(code).ok(), message);
    notice(
        Kind::ProviderError,
        kind,
        transient_chat_rate(u64::try_from(code).ok(), message),
        format!("Turn failed. {}", reason(kind)),
        retry_after_secs(message),
    )
}

fn notice(
    kind: Kind,
    error: ProviderErrorKind,
    rate: bool,
    text: String,
    retry_after_secs: Option<i64>,
) -> AcpItem {
    let code = match error {
        ProviderErrorKind::UsageLimit if rate => Code::RateLimit,
        ProviderErrorKind::UsageLimit => Code::UsageLimit,
        ProviderErrorKind::Auth => Code::Auth,
        ProviderErrorKind::Network | ProviderErrorKind::Overloaded | ProviderErrorKind::Server => {
            Code::ProviderUnavailable
        }
        ProviderErrorKind::Model | ProviderErrorKind::Other => Code::Unknown,
    };
    AcpItem::Notice {
        text,
        diagnostic: Some(ProviderDiagnostic {
            kind,
            code,
            retry_after_secs,
        }),
    }
}
