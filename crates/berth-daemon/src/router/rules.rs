use std::collections::BTreeMap;

use berth_core::{
    AgentKind, AgentStatus, ProviderError, ProviderErrorKind, RouteAction, RouteSuggestion,
    UsageWindow,
};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

pub const SCHEMA_VERSION: u32 = 1;
pub const FULL_PERCENT: f32 = 95.0;
pub const DEFAULT_COOLDOWN_SECS: u64 = 600;
pub const AUTO_MODE: &str = "auto";

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    ProviderError {
        kinds: Vec<ProviderErrorKind>,
        for_secs: u64,
    },
    LimitUsed {
        pct: f32,
        window_minutes: Option<u32>,
    },
    Status(Vec<AgentStatus>),
    Kind(Vec<AgentKind>),
    Model(Vec<String>),
    Unknown(Value),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    NextInChain,
    SwitchModel {
        model: String,
    },
    ContinueIn {
        kind: AgentKind,
        model: Option<String>,
    },
    Unknown(Value),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_cooldown_secs: Option<u64>,
    pub when: ExprValue,
    #[serde(default)]
    pub then: Vec<ActionValue>,
    #[serde(flatten)]
    pub extra: Table,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub struct ExprValue(pub Expr);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub struct ActionValue(pub Action);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteTarget {
    pub kind: AgentKind,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FactoryRouting {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stages: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub roles: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "PreReviewExecutor::is_cli")]
    pub pre_review_executor: PreReviewExecutor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_reviewer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_reviewer_name: Option<String>,
    #[serde(
        default,
        alias = "dot_reviewer_public_key",
        skip_serializing_if = "Option::is_none"
    )]
    pub external_reviewer_public_key: Option<String>,
    #[serde(flatten)]
    pub extra: Table,
}

impl FactoryRouting {
    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
            && self.roles.is_empty()
            && self.pre_review_executor.is_cli()
            && self.external_reviewer_id.is_none()
            && self.external_reviewer_name.is_none()
            && self.external_reviewer_public_key.is_none()
            && self.extra.is_empty()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreReviewExecutor {
    #[default]
    Cli,
    #[serde(alias = "dot")]
    External,
}

impl PreReviewExecutor {
    fn is_cli(&self) -> bool {
        *self == Self::Cli
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterFile {
    pub schema_version: u32,
    #[serde(default = "suggest_mode")]
    pub mode: String,
    #[serde(default)]
    pub fallback: Vec<String>,
    #[serde(default, skip_serializing_if = "FactoryRouting::is_empty")]
    pub factory: FactoryRouting,
    #[serde(default, rename = "rule")]
    pub rules: Vec<Rule>,
    #[serde(flatten)]
    pub extra: Table,
}

fn yes() -> bool {
    true
}

fn suggest_mode() -> String {
    "suggest".into()
}

impl Default for RouterFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            mode: suggest_mode(),
            fallback: vec!["claude".into(), "codex".into(), "grok".into()],
            factory: FactoryRouting::default(),
            rules: vec![Rule {
                id: "fallback".into(),
                name: "Next agent in the fallback chain".into(),
                enabled: true,
                auto_cooldown_secs: None,
                when: ExprValue(Expr::Any(vec![
                    Expr::ProviderError {
                        kinds: vec![
                            ProviderErrorKind::UsageLimit,
                            ProviderErrorKind::Overloaded,
                            ProviderErrorKind::Server,
                            ProviderErrorKind::Network,
                            ProviderErrorKind::Model,
                        ],
                        for_secs: 0,
                    },
                    Expr::LimitUsed {
                        pct: FULL_PERCENT,
                        window_minutes: None,
                    },
                ])),
                then: vec![ActionValue(Action::NextInChain)],
                extra: Table::new(),
            }],
            extra: Table::new(),
        }
    }
}

fn single(value: &Value) -> Option<(&str, &Value)> {
    let table = value.as_table()?;
    if table.len() != 1 {
        return None;
    }
    table.iter().next().map(|(k, v)| (k.as_str(), v))
}

fn strings(value: &Value) -> Option<Vec<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}

fn parse_list<T>(value: &Value, parse: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    strings(value)?.into_iter().map(parse).collect()
}

fn error_kind(s: &str) -> Option<ProviderErrorKind> {
    Value::String(s.into()).try_into().ok()
}

fn error_kind_name(kind: ProviderErrorKind) -> String {
    match Value::try_from(kind) {
        Ok(Value::String(s)) => s,
        _ => "other".into(),
    }
}

fn table_with<'a>(body: &'a Value, keys: &[&str]) -> Option<&'a Table> {
    let t = body.as_table()?;
    t.keys().all(|k| keys.contains(&k.as_str())).then_some(t)
}

fn parse_expr(value: &Value) -> Option<Expr> {
    let (key, body) = single(value)?;
    Some(match key {
        "all" => Expr::All(body.as_array()?.iter().map(expr_of).collect()),
        "any" => Expr::Any(body.as_array()?.iter().map(expr_of).collect()),
        "not" => Expr::Not(Box::new(expr_of(body))),
        "provider_error" => {
            let t = table_with(body, &["kinds", "for_secs"])?;
            Expr::ProviderError {
                kinds: match t.get("kinds") {
                    Some(v) => parse_list(v, error_kind)?,
                    None => Vec::new(),
                },
                for_secs: match t.get("for_secs") {
                    Some(v) => u64::try_from(v.as_integer()?).ok()?,
                    None => 0,
                },
            }
        }
        "limit_used" => {
            let t = table_with(body, &["pct", "window_minutes"])?;
            let pct = t.get("pct")?;
            Expr::LimitUsed {
                pct: pct
                    .as_float()
                    .or_else(|| pct.as_integer().map(|i| i as f64))? as f32,
                window_minutes: match t.get("window_minutes") {
                    Some(v) => Some(u32::try_from(v.as_integer()?).ok()?),
                    None => None,
                },
            }
        }
        "status" => Expr::Status(parse_list(body, AgentStatus::parse)?),
        "kind" => Expr::Kind(parse_list(body, AgentKind::parse)?),
        "model" => Expr::Model(parse_list(body, |s| Some(s.to_string()))?),
        _ => return None,
    })
}

fn expr_of(value: &Value) -> Expr {
    parse_expr(value).unwrap_or_else(|| Expr::Unknown(value.clone()))
}

fn one(key: &str, body: Value) -> Value {
    let mut t = Table::new();
    t.insert(key.into(), body);
    Value::Table(t)
}

fn list<T>(items: &[T], name: impl Fn(&T) -> String) -> Value {
    Value::Array(items.iter().map(|i| Value::String(name(i))).collect())
}

fn expr_value(expr: &Expr) -> Value {
    match expr {
        Expr::All(items) => one("all", Value::Array(items.iter().map(expr_value).collect())),
        Expr::Any(items) => one("any", Value::Array(items.iter().map(expr_value).collect())),
        Expr::Not(inner) => one("not", expr_value(inner)),
        Expr::ProviderError { kinds, for_secs } => {
            let mut t = Table::new();
            t.insert("kinds".into(), list(kinds, |k| error_kind_name(*k)));
            if *for_secs > 0 {
                t.insert("for_secs".into(), Value::Integer(*for_secs as i64));
            }
            one("provider_error", Value::Table(t))
        }
        Expr::LimitUsed {
            pct,
            window_minutes,
        } => {
            let mut t = Table::new();
            t.insert("pct".into(), Value::Float(*pct as f64));
            if let Some(w) = window_minutes {
                t.insert("window_minutes".into(), Value::Integer(*w as i64));
            }
            one("limit_used", Value::Table(t))
        }
        Expr::Status(items) => one("status", list(items, |s| s.as_str().to_string())),
        Expr::Kind(items) => one("kind", list(items, |k| k.as_str().to_string())),
        Expr::Model(items) => one("model", list(items, String::clone)),
        Expr::Unknown(raw) => raw.clone(),
    }
}

fn parse_action(value: &Value) -> Option<Action> {
    let (key, body) = single(value)?;
    let keys: &[&str] = match key {
        "next_in_chain" => &[],
        "switch_model" => &["model"],
        "continue_in" => &["kind", "model"],
        _ => return None,
    };
    let t = table_with(body, keys)?;
    let model = match t.get("model") {
        Some(v) => Some(v.as_str()?.to_string()),
        None => None,
    };
    Some(match key {
        "switch_model" => Action::SwitchModel { model: model? },
        "continue_in" => Action::ContinueIn {
            kind: AgentKind::parse(t.get("kind")?.as_str()?)?,
            model,
        },
        _ => Action::NextInChain,
    })
}

fn action_value(action: &Action) -> Value {
    let mut t = Table::new();
    let key = match action {
        Action::NextInChain => "next_in_chain",
        Action::SwitchModel { model } => {
            t.insert("model".into(), Value::String(model.clone()));
            "switch_model"
        }
        Action::ContinueIn { kind, model } => {
            t.insert("kind".into(), Value::String(kind.as_str().into()));
            if let Some(m) = model {
                t.insert("model".into(), Value::String(m.clone()));
            }
            "continue_in"
        }
        Action::Unknown(raw) => return raw.clone(),
    };
    one(key, Value::Table(t))
}

impl From<Value> for ExprValue {
    fn from(value: Value) -> Self {
        ExprValue(expr_of(&value))
    }
}

impl From<ExprValue> for Value {
    fn from(e: ExprValue) -> Self {
        expr_value(&e.0)
    }
}

impl From<Value> for ActionValue {
    fn from(value: Value) -> Self {
        ActionValue(parse_action(&value).unwrap_or(Action::Unknown(value)))
    }
}

impl From<ActionValue> for Value {
    fn from(a: ActionValue) -> Self {
        action_value(&a.0)
    }
}

pub fn parse(text: &str) -> Result<RouterFile, String> {
    let file: RouterFile = toml::from_str(text).map_err(|e| e.to_string())?;
    if file.schema_version > SCHEMA_VERSION {
        return Err(format!(
            "schema_version {} is newer than this berth understands ({SCHEMA_VERSION})",
            file.schema_version
        ));
    }
    if let Some(id) = &file.factory.external_reviewer_id {
        let valid = !id.is_empty()
            && id.len() <= 64
            && id.as_bytes()[0].is_ascii_alphanumeric()
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
        if !valid {
            return Err("factory.external_reviewer_id must be 1–64 letters, digits, hyphens or underscores and start with a letter or digit".into());
        }
    }
    if let Some(name) = &file.factory.external_reviewer_name {
        if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control)
        {
            return Err("factory.external_reviewer_name must be 1–80 printable characters".into());
        }
    }
    if let Some(key) = &file.factory.external_reviewer_public_key {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let valid = STANDARD.decode(key).is_ok_and(|der| {
            der.len() == 44
                && der.starts_with(&[
                    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
                ])
        });
        if !valid {
            return Err("factory.external_reviewer_public_key must be a base64-encoded Ed25519 public key (DER SPKI)".into());
        }
    }
    Ok(file)
}

fn line(out: &mut String, key: &str, value: Value) {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        out.push_str(key);
    } else {
        out.push_str(&Value::String(key.to_string()).to_string());
    }
    out.push_str(" = ");
    out.push_str(&value.to_string());
    out.push('\n');
}

fn extra_lines(out: &mut String, extra: &Table) {
    for (k, v) in extra {
        line(out, k, v.clone());
    }
}

pub fn render(file: &RouterFile) -> Result<String, String> {
    let mut out = String::new();
    line(
        &mut out,
        "schema_version",
        Value::Integer(file.schema_version.into()),
    );
    line(&mut out, "mode", Value::String(file.mode.clone()));
    line(
        &mut out,
        "fallback",
        Value::Array(file.fallback.iter().cloned().map(Value::String).collect()),
    );
    extra_lines(&mut out, &file.extra);
    if !file.factory.pre_review_executor.is_cli()
        || file.factory.external_reviewer_id.is_some()
        || file.factory.external_reviewer_name.is_some()
        || file.factory.external_reviewer_public_key.is_some()
        || !file.factory.extra.is_empty()
    {
        out.push_str("\n[factory]\n");
        if file.factory.pre_review_executor == PreReviewExecutor::External {
            line(
                &mut out,
                "pre_review_executor",
                Value::String("external".into()),
            );
        }
        for (field, value) in [
            ("external_reviewer_id", &file.factory.external_reviewer_id),
            (
                "external_reviewer_name",
                &file.factory.external_reviewer_name,
            ),
            (
                "external_reviewer_public_key",
                &file.factory.external_reviewer_public_key,
            ),
        ] {
            if let Some(value) = value {
                line(&mut out, field, Value::String(value.clone()));
            }
        }
        extra_lines(&mut out, &file.factory.extra);
    }
    if !file.factory.stages.is_empty() {
        out.push_str("\n[factory.stages]\n");
        for (stage, chain) in &file.factory.stages {
            line(
                &mut out,
                stage,
                Value::Array(chain.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    if !file.factory.roles.is_empty() {
        out.push_str("\n[factory.roles]\n");
        for (role, chain) in &file.factory.roles {
            line(
                &mut out,
                role,
                Value::Array(chain.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    for rule in &file.rules {
        out.push_str("\n[[rule]]\n");
        line(&mut out, "id", Value::String(rule.id.clone()));
        if !rule.name.is_empty() {
            line(&mut out, "name", Value::String(rule.name.clone()));
        }
        if !rule.enabled {
            line(&mut out, "enabled", Value::Boolean(false));
        }
        if let Some(secs) = rule.auto_cooldown_secs {
            let secs = i64::try_from(secs).map_err(|e| e.to_string())?;
            line(&mut out, "auto_cooldown_secs", Value::Integer(secs));
        }
        line(&mut out, "when", expr_value(&rule.when.0));
        line(
            &mut out,
            "then",
            Value::Array(rule.then.iter().map(|a| action_value(&a.0)).collect()),
        );
        extra_lines(&mut out, &rule.extra);
    }
    parse(&out).map_err(|e| format!("rendered router.toml does not parse: {e}"))?;
    Ok(out)
}

pub struct Facts<'a> {
    pub kind: AgentKind,
    pub model: Option<&'a str>,
    pub status: AgentStatus,
    pub error: Option<&'a ProviderError>,
    pub windows: &'a [UsageWindow],
    pub now_ms: i64,
}

fn used(windows: &[UsageWindow], kind: AgentKind, minutes: Option<u32>) -> f32 {
    windows
        .iter()
        .filter(|w| w.kind == kind && minutes.is_none_or(|m| m == w.window_minutes))
        .map(|w| w.used_percent)
        .fold(0.0, f32::max)
}

fn eval(expr: &Expr, f: &Facts) -> bool {
    match expr {
        Expr::All(items) => items.iter().all(|e| eval(e, f)),
        Expr::Any(items) => items.iter().any(|e| eval(e, f)),
        Expr::Not(inner) => !matches!(**inner, Expr::Unknown(_)) && !eval(inner, f),
        Expr::ProviderError { kinds, for_secs } => f.error.is_some_and(|e| {
            (kinds.is_empty() || kinds.contains(&e.kind))
                && f.now_ms - e.since_ms >= *for_secs as i64 * 1000
        }),
        Expr::LimitUsed {
            pct,
            window_minutes,
        } => used(f.windows, f.kind, *window_minutes) >= *pct,
        Expr::Status(items) => items.contains(&f.status),
        Expr::Kind(items) => items.contains(&f.kind),
        Expr::Model(items) => f
            .model
            .is_some_and(|m| items.iter().any(|i| i.eq_ignore_ascii_case(m))),
        Expr::Unknown(_) => false,
    }
}

pub fn parse_target(entry: &str) -> Option<RouteTarget> {
    let mut parts = entry.splitn(3, ':');
    let kind_raw = parts.next()?.trim();
    let kind = AgentKind::parse(kind_raw).filter(|kind| kind.program().is_some())?;
    let model = parts
        .next()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    let effort = parts
        .next()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_owned);
    Some(RouteTarget {
        kind,
        model,
        effort,
    })
}

fn pick_from_chain(
    chain: &[String],
    windows: &[UsageWindow],
    installed: &impl Fn(AgentKind) -> bool,
) -> (Option<RouteTarget>, Option<RouteTarget>) {
    let candidates: Vec<RouteTarget> = chain
        .iter()
        .filter_map(|entry| parse_target(entry))
        .filter(|t| AgentKind::NATIVE.contains(&t.kind) && installed(t.kind))
        .collect();
    let free = candidates
        .iter()
        .find(|t| used(windows, t.kind, None) < FULL_PERCENT)
        .cloned();
    let first = candidates.into_iter().next();
    (free, first)
}

pub fn pick_start_for(
    file: &RouterFile,
    stage: Option<&str>,
    role: Option<&str>,
    windows: &[UsageWindow],
    installed: impl Fn(AgentKind) -> bool,
) -> RouteTarget {
    let mut first_installed = None;
    for chain in route_chains(file, stage, role) {
        let (free, first) = pick_from_chain(chain, windows, &installed);
        if let Some(found) = free {
            return found;
        }
        if first_installed.is_none() {
            first_installed = first;
        }
    }
    if let Some(found) = first_installed {
        return found;
    }
    let fallback = AgentKind::NATIVE
        .into_iter()
        .find(|kind| installed(*kind))
        .unwrap_or_default();
    RouteTarget {
        kind: fallback,
        model: None,
        effort: None,
    }
}

pub fn pick_start(
    file: &RouterFile,
    windows: &[UsageWindow],
    installed: impl Fn(AgentKind) -> bool,
) -> (AgentKind, Option<String>) {
    let picked = pick_start_for(file, None, None, windows, installed);
    (picked.kind, picked.model)
}

fn route_chains<'a>(
    file: &'a RouterFile,
    stage: Option<&str>,
    role: Option<&str>,
) -> impl Iterator<Item = &'a [String]> {
    [
        stage.and_then(|s| file.factory.stages.get(s)),
        role.and_then(|r| file.factory.roles.get(r)),
        Some(&file.fallback),
    ]
    .into_iter()
    .flatten()
    .map(Vec::as_slice)
}

fn next_in_chain(
    targets: &[RouteTarget],
    f: &Facts,
    available: &impl Fn(AgentKind, Option<&str>) -> bool,
) -> Option<(RouteAction, Option<String>)> {
    let here = targets
        .iter()
        .position(|target| target.kind == f.kind && target.model.as_deref() == f.model)
        .or_else(|| {
            targets
                .iter()
                .position(|target| target.kind == f.kind && target.model.is_none())
        });
    let start = here.map_or(0, |i| i + 1);
    targets[start..]
        .iter()
        .find(|target| {
            available(target.kind, target.model.as_deref())
                && !(target.kind == f.kind
                    && (target.model.is_none() || target.model.as_deref() == f.model))
                && used(f.windows, target.kind, None) < FULL_PERCENT
        })
        .map(|target| {
            let model = target.model.clone();
            let route = if target.kind == f.kind {
                RouteAction::SwitchModel { model }
            } else {
                RouteAction::ContinueIn {
                    kind: target.kind,
                    model,
                }
            };
            (route, target.effort.clone())
        })
}

pub struct Picked<'a> {
    pub rule: &'a Rule,
    pub suggestion: RouteSuggestion,
    pub effort: Option<String>,
}

impl Picked<'_> {
    pub fn cooldown_ms(&self) -> i64 {
        let secs = self
            .rule
            .auto_cooldown_secs
            .unwrap_or(DEFAULT_COOLDOWN_SECS);
        i64::try_from(secs).unwrap_or(i64::MAX / 1000) * 1000
    }
}

impl RouterFile {
    pub fn is_auto(&self) -> bool {
        self.mode == AUTO_MODE
    }

    pub fn hop_cap_for(&self, stage: Option<&str>, role: Option<&str>) -> u32 {
        u32::try_from(
            route_chains(self, stage, role)
                .map(<[String]>::len)
                .sum::<usize>(),
        )
        .unwrap_or(u32::MAX)
        .max(1)
    }
}

#[cfg(test)]
fn suggest(file: &RouterFile, f: &Facts) -> Option<RouteSuggestion> {
    pick(file, f).map(|p| p.suggestion)
}

#[cfg(test)]
fn pick<'a>(file: &'a RouterFile, f: &Facts) -> Option<Picked<'a>> {
    pick_for(file, f, None, None)
}

pub fn pick_for<'a>(
    file: &'a RouterFile,
    f: &Facts,
    stage: Option<&str>,
    role: Option<&str>,
) -> Option<Picked<'a>> {
    pick_for_available(file, f, stage, role, |_, _| true)
}

pub fn pick_for_available<'a>(
    file: &'a RouterFile,
    f: &Facts,
    stage: Option<&str>,
    role: Option<&str>,
    available: impl Fn(AgentKind, Option<&str>) -> bool,
) -> Option<Picked<'a>> {
    let mut targets = Vec::new();
    for target in route_chains(file, stage, role)
        .flatten()
        .filter_map(|entry| parse_target(entry))
    {
        if !targets.iter().any(|existing: &RouteTarget| {
            existing.kind == target.kind && existing.model == target.model
        }) {
            targets.push(target);
        }
    }
    file.rules
        .iter()
        .filter(|rule| rule.enabled && eval(&rule.when.0, f))
        .find_map(|rule| {
            let (action, effort) = rule.then.iter().find_map(|a| match &a.0 {
                Action::NextInChain => next_in_chain(&targets, f, &available),
                Action::SwitchModel { model } => (f.model != Some(model.as_str())
                    && available(f.kind, Some(model.as_str())))
                .then(|| {
                    (
                        RouteAction::SwitchModel {
                            model: Some(model.clone()),
                        },
                        None,
                    )
                }),
                Action::ContinueIn { kind, model }
                    if *kind != f.kind && available(*kind, model.as_deref()) =>
                {
                    Some((
                        RouteAction::ContinueIn {
                            kind: *kind,
                            model: model.clone(),
                        },
                        None,
                    ))
                }
                Action::ContinueIn { .. } | Action::Unknown(_) => None,
            })?;
            Some(Picked {
                rule,
                suggestion: RouteSuggestion {
                    rule: if rule.name.is_empty() {
                        rule.id.clone()
                    } else {
                        rule.name.clone()
                    },
                    action,
                },
                effort,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(kind: AgentKind, pct: f32) -> UsageWindow {
        UsageWindow {
            kind,
            window_minutes: 300,
            used_percent: pct,
            resets_at_ms: 10_000,
        }
    }

    fn facts<'a>(
        kind: AgentKind,
        error: Option<&'a ProviderError>,
        windows: &'a [UsageWindow],
    ) -> Facts<'a> {
        Facts {
            kind,
            model: None,
            status: AgentStatus::Finished,
            error,
            windows,
            now_ms: 1_000,
        }
    }

    #[test]
    fn fallback_uses_stage_then_role_then_global_and_keeps_effort() {
        let mut file = RouterFile::default();
        file.factory.stages.insert(
            "verify".into(),
            vec!["claude".into(), "antigravity:gemini:high".into()],
        );
        file.factory
            .roles
            .insert("jig:verifier".into(), vec!["codex:verify:medium".into()]);
        let limited = [window(AgentKind::Claude, 100.0)];
        let known_role = Some("jig:verifier");
        let picked = pick_for(
            &file,
            &facts(AgentKind::Claude, None, &limited),
            Some("verify"),
            known_role,
        )
        .unwrap();
        assert_eq!(
            picked.suggestion.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Antigravity,
                model: Some("gemini".into())
            }
        );
        assert_eq!(picked.effort.as_deref(), Some("high"));
        let both_limited = [
            window(AgentKind::Claude, 100.0),
            window(AgentKind::Antigravity, 100.0),
        ];
        let picked = pick_for(
            &file,
            &facts(AgentKind::Claude, None, &both_limited),
            Some("verify"),
            known_role,
        )
        .unwrap();
        assert_eq!(
            picked.suggestion.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Codex,
                model: Some("verify".into())
            }
        );
        assert_eq!(picked.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn limit_at_95_suggests_the_next_chain_target() {
        let file = RouterFile::default();
        let windows = [window(AgentKind::Claude, 96.0)];
        let s = suggest(&file, &facts(AgentKind::Claude, None, &windows)).unwrap();
        assert_eq!(
            s.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Codex,
                model: None
            }
        );
        let calm = [window(AgentKind::Claude, 40.0)];
        assert!(suggest(&file, &facts(AgentKind::Claude, None, &calm)).is_none());
    }

    #[test]
    fn exhausted_targets_are_skipped_and_the_chain_does_not_wrap() {
        let file = RouterFile::default();
        let windows = [
            window(AgentKind::Claude, 100.0),
            window(AgentKind::Codex, 99.0),
        ];
        let s = suggest(&file, &facts(AgentKind::Claude, None, &windows)).unwrap();
        assert_eq!(
            s.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Grok,
                model: None
            }
        );
        let error = ProviderError {
            kind: ProviderErrorKind::Overloaded,
            since_ms: 0,
            message: String::new(),
            resets_at_ms: None,
        };
        assert!(suggest(&file, &facts(AgentKind::Grok, Some(&error), &[])).is_none());
    }

    #[test]
    fn model_downgrade_only_through_an_explicit_rule() {
        let text = r#"
schema_version = 1
fallback = ["claude:opus", "claude:sonnet", "codex"]

[[rule]]
id = "opus-overloaded"
when = { all = [{ model = ["opus"] }, { provider_error = { kinds = ["overloaded"], for_secs = 60 } }] }
then = [{ switch_model = { model = "sonnet" } }]
"#;
        let file = parse(text).unwrap();
        let error = ProviderError {
            kind: ProviderErrorKind::Overloaded,
            since_ms: 0,
            message: String::new(),
            resets_at_ms: None,
        };
        let mut f = facts(AgentKind::Claude, Some(&error), &[]);
        f.model = Some("opus");
        assert!(suggest(&file, &f).is_none());
        f.now_ms = 61_000;
        assert_eq!(
            suggest(&file, &f).unwrap().action,
            RouteAction::SwitchModel {
                model: Some("sonnet".into())
            }
        );
    }

    #[test]
    fn unknown_nodes_survive_a_round_trip() {
        let text = r#"
schema_version = 1
future_key = "kept"
fallback = ["claude", "codex"]

[[rule]]
id = "r"
note = "kept too"
when = { any = [{ time_of_day = { from = "22:00", to = "06:00" } }, { not = { status = ["running"] } }] }
then = [{ page_me = { channel = "x" } }, { next_in_chain = {} }]
"#;
        let file = parse(text).unwrap();
        let Expr::Any(items) = &file.rules[0].when.0 else {
            panic!("any")
        };
        assert!(matches!(items[0], Expr::Unknown(_)));
        assert!(matches!(file.rules[0].then[0].0, Action::Unknown(_)));
        let again = parse(&render(&file).unwrap()).unwrap();
        assert_eq!(again, file);
        let rendered = render(&again).unwrap();
        assert!(rendered.contains("time_of_day") && rendered.contains("page_me"));
        assert!(rendered.contains("future_key") && rendered.contains("kept too"));
    }

    #[test]
    fn render_is_compact_and_keeps_unknown_fields_of_known_nodes() {
        let text = r#"
schema_version = 1
mode = "auto"
fallback = ["claude", "codex"]

[[rule]]
id = "r"
auto_cooldown_secs = 30
when = { any = [{ provider_error = { kinds = ["overloaded"], level = 3 } }, { limit_used = { pct = 90 } }] }
then = [{ switch_model = { model = "sonnet", effort = "high" } }]
"#;
        let file = parse(text).unwrap();
        let Expr::Any(items) = &file.rules[0].when.0 else {
            panic!("any")
        };
        assert!(matches!(items[0], Expr::Unknown(_)));
        assert!(matches!(file.rules[0].then[0].0, Action::Unknown(_)));
        let rendered = render(&file).unwrap();
        assert!(!rendered.contains("[rule.when"), "{rendered}");
        assert!(rendered.contains("when = { any = ["), "{rendered}");
        assert!(rendered.contains("level = 3") && rendered.contains("effort = \"high\""));
        assert_eq!(parse(&rendered).unwrap(), file);
        assert_eq!(render(&parse(&rendered).unwrap()).unwrap(), rendered);
        assert!(file.is_auto());
        assert_eq!(file.rules[0].auto_cooldown_secs, Some(30));
    }

    #[test]
    fn default_file_round_trips_and_newer_schema_is_refused() {
        let file = RouterFile::default();
        assert_eq!(parse(&render(&file).unwrap()).unwrap(), file);
        assert!(parse("schema_version = 2").is_err());
    }

    #[test]
    fn pick_start_prefers_first_installed_and_available_from_fallback_chain() {
        let file = RouterFile {
            fallback: vec![
                "antigravity:pro".into(),
                "claude:opus".into(),
                "codex".into(),
            ],
            ..RouterFile::default()
        };
        assert_eq!(
            pick_start(&file, &[], |_| true),
            (AgentKind::Antigravity, Some("pro".into()))
        );
        assert_eq!(
            pick_start(&file, &[], |k| k != AgentKind::Antigravity),
            (AgentKind::Claude, Some("opus".into()))
        );
        let limited = [UsageWindow {
            kind: AgentKind::Antigravity,
            window_minutes: 300,
            used_percent: 100.0,
            resets_at_ms: 0,
        }];
        assert_eq!(
            pick_start(&file, &limited, |_| true),
            (AgentKind::Claude, Some("opus".into()))
        );
        let all_limited = [
            UsageWindow {
                kind: AgentKind::Antigravity,
                window_minutes: 300,
                used_percent: 100.0,
                resets_at_ms: 0,
            },
            UsageWindow {
                kind: AgentKind::Claude,
                window_minutes: 300,
                used_percent: 100.0,
                resets_at_ms: 0,
            },
            UsageWindow {
                kind: AgentKind::Codex,
                window_minutes: 300,
                used_percent: 100.0,
                resets_at_ms: 0,
            },
        ];
        assert_eq!(
            pick_start(&file, &all_limited, |_| true),
            (AgentKind::Antigravity, Some("pro".into()))
        );
    }

    #[test]
    fn factory_stage_and_role_routing_parses_effort_and_degrades_to_fallback() {
        let text = r#"
schema_version = 1
mode = "auto"
fallback = ["antigravity:Gemini 4 Neon:medium", "claude:opus:high"]

[factory.stages]
triage = ["antigravity:Gemini 4 Hydrogen:low"]
verify = ["claude:sonnet:high", "antigravity::high"]

[factory.roles]
"jig:implementer" = ["antigravity:Gemini 4 Carbon:high"]
"#;
        let file = parse(text).unwrap();
        let again = parse(&render(&file).unwrap()).unwrap();
        assert_eq!(again, file);

        assert_eq!(
            pick_start_for(&file, Some("triage"), Some("jig:triage"), &[], |_| true),
            RouteTarget {
                kind: AgentKind::Antigravity,
                model: Some("Gemini 4 Hydrogen".into()),
                effort: Some("low".into()),
            }
        );
        assert_eq!(
            pick_start_for(&file, Some("verify"), Some("jig:verifier"), &[], |k| k
                == AgentKind::Antigravity),
            RouteTarget {
                kind: AgentKind::Antigravity,
                model: None,
                effort: Some("high".into()),
            }
        );
        assert_eq!(
            pick_start_for(
                &file,
                Some("implement"),
                Some("jig:implementer"),
                &[],
                |_| true
            ),
            RouteTarget {
                kind: AgentKind::Antigravity,
                model: Some("Gemini 4 Carbon".into()),
                effort: Some("high".into()),
            }
        );
        assert_eq!(
            pick_start_for(&file, Some("plan"), None, &[], |_| true),
            RouteTarget {
                kind: AgentKind::Antigravity,
                model: Some("Gemini 4 Neon".into()),
                effort: Some("medium".into()),
            }
        );
    }

    #[test]
    fn rerouting_skips_missing_clis_and_provider_wide_limits_before_counting_a_hop() {
        let file = RouterFile {
            fallback: vec![
                "claude:opus".into(),
                "claude:sonnet".into(),
                "antigravity:gemini-4-neon-medium".into(),
                "codex:gpt-6:high".into(),
            ],
            ..RouterFile::default()
        };
        let limited = [window(AgentKind::Claude, 100.)];
        let mut f = facts(AgentKind::Claude, None, &limited);
        f.model = Some("opus");
        let picked = pick_for_available(&file, &f, None, None, |kind, _| {
            kind != AgentKind::Antigravity
        })
        .unwrap();
        assert_eq!(
            picked.suggestion.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Codex,
                model: Some("gpt-6".into()),
            }
        );
        assert_eq!(picked.effort.as_deref(), Some("high"));
    }

    #[test]
    fn a_named_target_is_not_confused_with_the_earlier_default_model() {
        let file = RouterFile {
            fallback: vec![
                "claude".into(),
                "claude:opus".into(),
                "claude:sonnet".into(),
                "codex".into(),
            ],
            ..RouterFile::default()
        };
        let error = ProviderError {
            kind: ProviderErrorKind::Model,
            message: "model not found".into(),
            since_ms: 0,
            resets_at_ms: None,
        };
        let mut f = facts(AgentKind::Claude, Some(&error), &[]);
        f.model = Some("sonnet");
        assert_eq!(
            pick_for(&file, &f, None, None).unwrap().suggestion.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Codex,
                model: None
            }
        );
        f.model = Some("opus");
        let next = pick_for_available(&file, &f, None, None, |kind, model| {
            !(kind == AgentKind::Claude && model == Some("sonnet"))
        })
        .unwrap();
        assert_eq!(
            next.suggestion.action,
            RouteAction::ContinueIn {
                kind: AgentKind::Codex,
                model: None
            }
        );
    }
}
