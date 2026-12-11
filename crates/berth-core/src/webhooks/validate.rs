use super::ast::{AuthMode, Webhook, WEBHOOK_VERSION};
use crate::rules::validate::{Problem, Seg};

const NAME_MAX: usize = 64;

pub const FORBIDDEN_DELIVERY_ID_HEADERS: [&str; 9] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-auth-token",
    "x-gitlab-token",
    "x-hub-signature",
    "x-hub-signature-256",
];

pub fn validate(webhook: &Webhook, file_stem: Option<&str>) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut flag = |path: &[&str], message: String| {
        problems.push(Problem {
            path: path.iter().map(|key| Seg::Key((*key).to_owned())).collect(),
            message,
        });
    };
    if webhook.v != WEBHOOK_VERSION {
        flag(
            &["v"],
            format!(
                "`v` is {}: this berth reads Webhook format {WEBHOOK_VERSION}, a newer berth is needed",
                webhook.v
            ),
        );
    }
    match (name_problem(&webhook.name), file_stem) {
        (Some(why), _) => flag(&["name"], format!("the name `{}` {why}", webhook.name)),
        (None, Some(stem)) if stem != webhook.name => flag(
            &["name"],
            format!(
                "the name `{}` differs from the file name `{stem}.yaml`",
                webhook.name
            ),
        ),
        _ => {}
    }
    if webhook
        .note
        .as_deref()
        .is_some_and(|text| text.trim().is_empty())
    {
        flag(
            &["note"],
            "`note` is empty: leave it out instead".to_owned(),
        );
    }
    if webhook.secret_name.trim().is_empty() || webhook.secret_name.chars().any(char::is_whitespace)
    {
        flag(
            &["secret_name"],
            "`secret_name` must be a non-empty name with no whitespace".to_owned(),
        );
    } else if webhook.secret_name.contains('=') {
        flag(
            &["secret_name"],
            "`secret_name` holds a secret name, not a `key=value` assignment".to_owned(),
        );
    }
    match (webhook.auth_mode, webhook.signature_scheme) {
        (AuthMode::Signature, None) => flag(
            &["signature_scheme"],
            "`signature_scheme` is required when `auth_mode` is `signature`".to_owned(),
        ),
        (AuthMode::Token | AuthMode::UrlToken, Some(_)) => flag(
            &["signature_scheme"],
            "`signature_scheme` is only allowed when `auth_mode` is `signature`".to_owned(),
        ),
        _ => {}
    }
    if let Some(header) = &webhook.delivery_id_header {
        if header.is_empty() || !header.bytes().all(is_http_token_char) {
            flag(
                &["delivery_id_header"],
                format!("`{header}` is not a valid HTTP header name"),
            );
        } else {
            let lower = header.to_ascii_lowercase();
            if FORBIDDEN_DELIVERY_ID_HEADERS.contains(&lower.as_str()) {
                flag(
                    &["delivery_id_header"],
                    format!(
                        "credential-bearing header `{header}` cannot be used as `delivery_id_header`"
                    ),
                );
            }
        }
    }
    problems
}

fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("is empty".to_owned());
    }
    if name.len() > NAME_MAX {
        return Some(format!("is longer than {NAME_MAX} characters"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some("may hold only lowercase letters, digits and `-`".to_owned());
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Some("may not start or end with `-`".to_owned());
    }
    None
}

fn is_http_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}
