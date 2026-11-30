use std::fmt::Display;

use serde_json::{Map, Value};

const OPEN: char = '\u{1e}';
const CLOSE: char = '\u{1f}';
const FALLBACK: &str = "fallback";

pub fn coded(code: &str, params: &[(&str, &dyn Display)]) -> String {
    let params: Map<String, Value> = params
        .iter()
        .map(|(name, value)| ((*name).to_owned(), Value::String(value.to_string())))
        .collect();
    let body = serde_json::json!({ "code": code, "params": params });
    format!("{OPEN}{body}{CLOSE}")
}

pub fn coded_with_english_fallback(
    code: &str,
    english: &str,
    params: &[(&str, &dyn Display)],
) -> String {
    let mut all = params.to_vec();
    all.push((FALLBACK, &english));
    coded(code, &all)
}

pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        let after = &rest[start + OPEN.len_utf8()..];
        let Some(end) = after.find(CLOSE) else {
            out.push_str(after);
            return out;
        };
        out.push_str(&english_of_span(&after[..end]));
        rest = &after[end + CLOSE.len_utf8()..];
    }
    out.push_str(rest);
    out.replace(CLOSE, "")
}

fn english_of_span(body: &str) -> String {
    let Ok(Value::Object(span)) = serde_json::from_str::<Value>(body) else {
        return body.to_owned();
    };
    let fallback = span
        .get("params")
        .and_then(|params| params.get(FALLBACK))
        .and_then(Value::as_str);
    match (fallback, span.get("code").and_then(Value::as_str)) {
        (Some(fallback), _) => plain(fallback),
        (None, Some(code)) => code.to_owned(),
        (None, None) => body.to_owned(),
    }
}

#[macro_export]
macro_rules! host_text {
    ($code:literal, $english:literal $(, $name:ident = $value:expr)* $(,)?) => {
        match ($(&$value,)*) {
            ($($name,)*) => $crate::host_text::coded_with_english_fallback(
                $code,
                &::std::format!($english $(, $name = $name)*),
                &[$((::std::stringify!($name), $name as &dyn ::std::fmt::Display)),*],
            ),
        }
    };
    ($code:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::host_text::coded($code, &[$((::std::stringify!($name), &$value as &dyn ::std::fmt::Display)),*])
    };
}
