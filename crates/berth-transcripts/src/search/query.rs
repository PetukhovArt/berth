use std::collections::HashMap;

use berth_core::AgentKind;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};
use serde::Serialize;

use super::store;
use crate::transcript::Role;

const SNIPPETS_PER_CONVERSATION: u32 = 3;
const TERM_CHARS: usize = 3;

pub const SEARCHABLE_KINDS: [AgentKind; 5] = [
    AgentKind::Claude,
    AgentKind::Codex,
    AgentKind::Grok,
    AgentKind::Antigravity,
    AgentKind::Acp,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
enum HitHarness {
    Claude,
    Codex,
    Grok,
    Antigravity,
    Acp,
}

#[derive(Debug, Serialize)]
pub struct MessageSnippet {
    key: String,
    role: Role,
    at: Option<String>,
    snippet: String,
}

#[derive(Debug, Serialize)]
pub struct ConversationHit {
    harness: HitHarness,
    session: String,
    title: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    matches: u32,
    at: Option<String>,
    snippets: Vec<MessageSnippet>,
}

#[derive(Debug, Default, Serialize)]
pub struct SearchReply {
    conversations: Vec<ConversationHit>,
    total: u32,
    indexed: u32,
    total_files: u32,
    remote: bool,
}

struct Terms {
    fts: String,
    like: Vec<String>,
}

impl Terms {
    fn filter(&self) -> String {
        let mut sql = String::from("messages MATCH ?");
        for _ in &self.like {
            sql.push_str(&format!(" AND {}(text) LIKE ? ESCAPE '\\'", store::LOWER));
        }
        sql
    }

    fn values(&self) -> Vec<Value> {
        let mut values = vec![Value::Text(self.fts.clone())];
        values.extend(self.like.iter().cloned().map(Value::Text));
        values
    }
}

fn terms(query: &str) -> Option<Terms> {
    let mut quoted = Vec::new();
    let mut like = Vec::new();
    for word in query.split_whitespace() {
        if word.chars().count() >= TERM_CHARS {
            quoted.push(format!("\"{}\"", word.replace('"', "\"\"")));
        } else {
            let escaped = word
                .to_lowercase()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            like.push(format!("%{escaped}%"));
        }
    }
    if quoted.is_empty() {
        return None;
    }
    Some(Terms {
        fts: quoted.join(" AND "),
        like,
    })
}

fn harness_of(name: &str) -> Option<HitHarness> {
    match name {
        "claude" => Some(HitHarness::Claude),
        "codex" => Some(HitHarness::Codex),
        "grok" => Some(HitHarness::Grok),
        "antigravity" => Some(HitHarness::Antigravity),
        "acp" => Some(HitHarness::Acp),
        _ => None,
    }
}

fn harness_name(harness: HitHarness) -> &'static str {
    match harness {
        HitHarness::Claude => "claude",
        HitHarness::Codex => "codex",
        HitHarness::Grok => "grok",
        HitHarness::Antigravity => "antigravity",
        HitHarness::Acp => "acp",
    }
}

fn role_of(name: &str) -> Role {
    if name == "user" {
        Role::User
    } else {
        Role::Assistant
    }
}

fn progress(conn: &Connection) -> rusqlite::Result<(u32, u32)> {
    conn.query_row("SELECT indexed, total FROM progress", [], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })
}

fn newest_conversations(
    conn: &Connection,
    terms: &Terms,
    limit: u32,
) -> rusqlite::Result<(Vec<ConversationHit>, u32)> {
    let sql = format!(
        "SELECT harness, session, COUNT(*), MAX(at), COUNT(*) OVER () FROM messages \
         WHERE {} GROUP BY harness, session ORDER BY MAX(at) DESC LIMIT ?",
        terms.filter()
    );
    let mut values = terms.values();
    values.push(Value::Integer(i64::from(limit)));
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut conversations = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        total = row.get(4)?;
        let harness: String = row.get(0)?;
        if let Some(harness) = harness_of(&harness) {
            conversations.push(ConversationHit {
                harness,
                session: row.get(1)?,
                title: None,
                cwd: None,
                branch: None,
                matches: row.get(2)?,
                at: row.get(3)?,
                snippets: Vec::new(),
            });
        }
    }
    Ok((conversations, total))
}

fn add_snippets(
    conn: &Connection,
    terms: &Terms,
    conversations: &mut [ConversationHit],
) -> rusqlite::Result<()> {
    let wanted = vec!["(?, ?)"; conversations.len()].join(", ");
    let sql = format!(
        "SELECT messages.harness, messages.session, messages.key, messages.role, messages.at, \
         snippet(messages, 0, char(1), char(2), '…', 64), files.title, files.cwd, files.branch \
         FROM messages LEFT JOIN files ON files.path = messages.path \
         WHERE messages.rowid IN (SELECT id FROM (SELECT rowid AS id, \
         ROW_NUMBER() OVER (PARTITION BY harness, session ORDER BY at DESC) AS n \
         FROM messages WHERE {} AND (harness, session) IN (VALUES {wanted})) WHERE n <= ?) \
         AND messages MATCH ? ORDER BY messages.at DESC",
        terms.filter()
    );
    let mut values = terms.values();
    for conversation in conversations.iter() {
        values.push(Value::Text(harness_name(conversation.harness).to_string()));
        values.push(Value::Text(conversation.session.clone()));
    }
    values.push(Value::Integer(i64::from(SNIPPETS_PER_CONVERSATION)));
    values.push(Value::Text(terms.fts.clone()));
    let positions: HashMap<(HitHarness, String), usize> = conversations
        .iter()
        .enumerate()
        .map(|(at, conversation)| ((conversation.harness, conversation.session.clone()), at))
        .collect();
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    while let Some(row) = rows.next()? {
        let harness: String = row.get(0)?;
        let session: String = row.get(1)?;
        let role: String = row.get(3)?;
        let Some(harness) = harness_of(&harness) else {
            continue;
        };
        let Some(&at) = positions.get(&(harness, session)) else {
            continue;
        };
        let conversation = &mut conversations[at];
        if conversation.snippets.is_empty() {
            conversation.title = row.get(6)?;
            conversation.cwd = row.get(7)?;
            conversation.branch = row.get(8)?;
        }
        conversation.snippets.push(MessageSnippet {
            key: row.get(2)?,
            role: role_of(&role),
            at: row.get(4)?,
            snippet: row.get(5)?,
        });
    }
    Ok(())
}

fn conversations(
    conn: &Connection,
    terms: &Terms,
    limit: u32,
) -> rusqlite::Result<(Vec<ConversationHit>, u32)> {
    let (mut conversations, total) = newest_conversations(conn, terms, limit)?;
    if !conversations.is_empty() {
        add_snippets(conn, terms, &mut conversations)?;
    }
    Ok((conversations, total))
}

impl SearchReply {
    pub fn remote() -> Self {
        Self {
            remote: true,
            ..Self::default()
        }
    }
}

pub fn search(conn: &Connection, query: &str, limit: u32) -> rusqlite::Result<SearchReply> {
    let (indexed, total_files) = progress(conn)?;
    let (conversations, total) = match terms(query) {
        Some(terms) => conversations(conn, &terms, limit)?,
        None => (Vec::new(), 0),
    };
    Ok(SearchReply {
        conversations,
        total,
        indexed,
        total_files,
        remote: false,
    })
}

const DEFAULT_FILTERED_LIMIT: u32 = 20;
const MAX_FILTERED_LIMIT: u32 = 200;
const FALLBACK_SNIPPET_CHARS: usize = 200;

#[derive(Debug, Default, Clone)]
pub struct SearchFilter<'a> {
    pub query: Option<&'a str>,
    pub kind: Option<AgentKind>,
    pub cwd: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub session: Option<&'a str>,
    pub since_ms: Option<i64>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranscriptSnippet {
    pub key: String,
    pub role: Role,
    pub at: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranscriptHit {
    pub kind: AgentKind,
    pub session: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub path: String,
    pub at: Option<String>,
    pub mtime: i64,
    pub matches: u32,
    pub snippets: Vec<TranscriptSnippet>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct TranscriptSearch {
    pub conversations: Vec<TranscriptHit>,
    pub total: u32,
    pub indexed: u32,
    pub total_files: u32,
}

enum QueryTerms {
    None,
    Fts(Terms),
    LikeOnly {
        patterns: Vec<String>,
        raw_words: Vec<String>,
    },
}

fn parse_query_terms(query: Option<&str>) -> QueryTerms {
    let Some(query) = query.map(str::trim).filter(|q| !q.is_empty()) else {
        return QueryTerms::None;
    };
    let mut quoted = Vec::new();
    let mut like = Vec::new();
    let mut raw_words = Vec::new();
    for word in query.split_whitespace() {
        if word.chars().count() >= TERM_CHARS {
            quoted.push(format!("\"{}\"", word.replace('"', "\"\"")));
        } else {
            let lowered = word.to_lowercase();
            let escaped = lowered
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            like.push(format!("%{escaped}%"));
            raw_words.push(lowered);
        }
    }
    if !quoted.is_empty() {
        QueryTerms::Fts(Terms {
            fts: quoted.join(" AND "),
            like,
        })
    } else if !like.is_empty() {
        QueryTerms::LikeOnly {
            patterns: like,
            raw_words,
        }
    } else {
        QueryTerms::None
    }
}

fn kind_of(name: &str) -> Option<AgentKind> {
    match name {
        "claude" => Some(AgentKind::Claude),
        "codex" => Some(AgentKind::Codex),
        "grok" => Some(AgentKind::Grok),
        "antigravity" => Some(AgentKind::Antigravity),
        "acp" => Some(AgentKind::Acp),
        _ => None,
    }
}

fn effective_mtime_sql(alias: &str) -> String {
    format!(
        "CASE WHEN {alias}.harness = 'acp' \
         THEN COALESCE(CAST(strftime('%s', (SELECT MAX(m.at) FROM messages m WHERE m.path = {alias}.path)) AS INTEGER) * 1000, 0) \
         ELSE {alias}.mtime END"
    )
}

fn append_meta_filters(
    filter: &SearchFilter<'_>,
    alias: &str,
    clauses: &mut Vec<String>,
    values: &mut Vec<Value>,
) {
    if let Some(kind) = filter.kind {
        clauses.push(format!("{alias}.harness = ?"));
        values.push(Value::Text(kind.as_str().to_owned()));
    }
    if let Some(cwd) = filter.cwd.map(str::trim).filter(|s| !s.is_empty()) {
        clauses.push(format!("{}({alias}.cwd, ?) = 1", store::PATH_UNDER));
        values.push(Value::Text(cwd.to_owned()));
    }
    if let Some(branch) = filter.branch.map(str::trim).filter(|s| !s.is_empty()) {
        clauses.push(format!("{alias}.branch = ?"));
        values.push(Value::Text(branch.to_owned()));
    }
    if let Some(session) = filter.session.map(str::trim).filter(|s| !s.is_empty()) {
        let chars = i64::try_from(session.chars().count()).unwrap_or(i64::MAX);
        clauses.push(format!(
            "({alias}.session = ? OR substr({alias}.session, 1, ?) = ?)"
        ));
        values.push(Value::Text(session.to_owned()));
        values.push(Value::Integer(chars));
        values.push(Value::Text(session.to_owned()));
    }
    if let Some(since_ms) = filter.since_ms {
        clauses.push(format!("({}) >= ?", effective_mtime_sql(alias)));
        values.push(Value::Integer(since_ms));
    }
}

fn recent_conversations(
    conn: &Connection,
    filter: &SearchFilter<'_>,
    limit: u32,
) -> rusqlite::Result<(Vec<TranscriptHit>, u32)> {
    let mut clauses = Vec::new();
    let mut values = Vec::new();
    append_meta_filters(filter, "f", &mut clauses, &mut values);
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {} ", clauses.join(" AND "))
    };
    let mtime_expr = effective_mtime_sql("f");
    let sql = format!(
        "SELECT f.harness, f.session, f.path, f.title, f.cwd, f.branch, MAX({mtime_expr}), COUNT(*) OVER () \
         FROM files f {where_sql}\
         GROUP BY f.harness, f.session \
         ORDER BY MAX({mtime_expr}) DESC LIMIT ?"
    );
    values.push(Value::Integer(i64::from(limit)));
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut hits = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        total = row.get(7)?;
        let harness: String = row.get(0)?;
        if let Some(kind) = kind_of(&harness) {
            hits.push(TranscriptHit {
                kind,
                session: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                cwd: row.get(4)?,
                branch: row.get(5)?,
                mtime: row.get(6)?,
                at: None,
                matches: 0,
                snippets: Vec::new(),
            });
        }
    }
    Ok((hits, total))
}

fn fts_filtered_conversations(
    conn: &Connection,
    terms: &Terms,
    filter: &SearchFilter<'_>,
    limit: u32,
) -> rusqlite::Result<(Vec<TranscriptHit>, u32)> {
    let mut clauses = vec![terms.filter()];
    let mut values = terms.values();
    append_meta_filters(filter, "f", &mut clauses, &mut values);
    let where_sql = clauses.join(" AND ");
    let mtime_expr = effective_mtime_sql("f");
    let sql = format!(
        "SELECT messages.harness, messages.session, f.path, f.title, f.cwd, f.branch, \
         MAX({mtime_expr}), COUNT(*), MAX(messages.at), COUNT(*) OVER () \
         FROM messages JOIN files f ON f.path = messages.path \
         WHERE {where_sql} \
         GROUP BY messages.harness, messages.session \
         ORDER BY COALESCE(MAX(messages.at), '') DESC, MAX({mtime_expr}) DESC LIMIT ?"
    );
    values.push(Value::Integer(i64::from(limit)));
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut hits = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        total = row.get(9)?;
        let harness: String = row.get(0)?;
        if let Some(kind) = kind_of(&harness) {
            hits.push(TranscriptHit {
                kind,
                session: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                cwd: row.get(4)?,
                branch: row.get(5)?,
                mtime: row.get(6)?,
                matches: row.get(7)?,
                at: row.get(8)?,
                snippets: Vec::new(),
            });
        }
    }
    if !hits.is_empty() {
        add_clean_fts_snippets(conn, terms, &mut hits)?;
    }
    Ok((hits, total))
}

fn add_clean_fts_snippets(
    conn: &Connection,
    terms: &Terms,
    hits: &mut [TranscriptHit],
) -> rusqlite::Result<()> {
    let wanted = vec!["(?, ?)"; hits.len()].join(", ");
    let sql = format!(
        "SELECT messages.harness, messages.session, messages.key, messages.role, messages.at, \
         snippet(messages, 0, '', '', '…', 64) \
         FROM messages \
         WHERE messages.rowid IN (SELECT id FROM (SELECT rowid AS id, \
         ROW_NUMBER() OVER (PARTITION BY harness, session ORDER BY at DESC, rowid DESC) AS n \
         FROM messages WHERE {} AND (harness, session) IN (VALUES {wanted})) WHERE n <= ?) \
         AND messages MATCH ? ORDER BY messages.at DESC, messages.rowid DESC",
        terms.filter()
    );
    let mut values = terms.values();
    for hit in hits.iter() {
        values.push(Value::Text(hit.kind.as_str().to_owned()));
        values.push(Value::Text(hit.session.clone()));
    }
    values.push(Value::Integer(i64::from(SNIPPETS_PER_CONVERSATION)));
    values.push(Value::Text(terms.fts.clone()));
    let positions: HashMap<(AgentKind, String), usize> = hits
        .iter()
        .enumerate()
        .map(|(at, hit)| ((hit.kind, hit.session.clone()), at))
        .collect();
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    while let Some(row) = rows.next()? {
        let harness: String = row.get(0)?;
        let session: String = row.get(1)?;
        let role: String = row.get(3)?;
        let Some(kind) = kind_of(&harness) else {
            continue;
        };
        let Some(&at) = positions.get(&(kind, session)) else {
            continue;
        };
        hits[at].snippets.push(TranscriptSnippet {
            key: row.get(2)?,
            role: role_of(&role),
            at: row.get(4)?,
            snippet: row.get(5)?,
        });
    }
    Ok(())
}

fn clip_snippet(text: &str, words: &[String]) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= FALLBACK_SNIPPET_CHARS {
        return collapsed;
    }
    let lowered = collapsed.to_lowercase();
    let focus_char = words
        .iter()
        .filter_map(|w| lowered.find(w.as_str()))
        .min()
        .map(|byte_idx| lowered[..byte_idx].chars().count())
        .unwrap_or(0);
    let half = FALLBACK_SNIPPET_CHARS / 2;
    let start = focus_char.saturating_sub(half);
    let end = (start + FALLBACK_SNIPPET_CHARS).min(chars.len());
    let start = end.saturating_sub(FALLBACK_SNIPPET_CHARS);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for &ch in &chars[start..end] {
        out.push(ch);
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn like_filtered_conversations(
    conn: &Connection,
    patterns: &[String],
    raw_words: &[String],
    filter: &SearchFilter<'_>,
    limit: u32,
) -> rusqlite::Result<(Vec<TranscriptHit>, u32)> {
    let like_clause = patterns
        .iter()
        .map(|_| format!("{}(messages.text) LIKE ? ESCAPE '\\'", store::LOWER))
        .collect::<Vec<_>>()
        .join(" AND ");
    let mut clauses = vec![like_clause.clone()];
    let mut values: Vec<Value> = patterns.iter().cloned().map(Value::Text).collect();
    append_meta_filters(filter, "f", &mut clauses, &mut values);
    let where_sql = clauses.join(" AND ");
    let mtime_expr = effective_mtime_sql("f");
    let sql = format!(
        "SELECT messages.harness, messages.session, f.path, f.title, f.cwd, f.branch, \
         MAX({mtime_expr}), COUNT(*), MAX(messages.at), COUNT(*) OVER () \
         FROM messages JOIN files f ON f.path = messages.path \
         WHERE {where_sql} \
         GROUP BY messages.harness, messages.session \
         ORDER BY COALESCE(MAX(messages.at), '') DESC, MAX({mtime_expr}) DESC LIMIT ?"
    );
    values.push(Value::Integer(i64::from(limit)));
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    let mut hits = Vec::new();
    let mut total = 0;
    while let Some(row) = rows.next()? {
        total = row.get(9)?;
        let harness: String = row.get(0)?;
        if let Some(kind) = kind_of(&harness) {
            hits.push(TranscriptHit {
                kind,
                session: row.get(1)?,
                path: row.get(2)?,
                title: row.get(3)?,
                cwd: row.get(4)?,
                branch: row.get(5)?,
                mtime: row.get(6)?,
                matches: row.get(7)?,
                at: row.get(8)?,
                snippets: Vec::new(),
            });
        }
    }
    if !hits.is_empty() {
        let wanted = vec!["(?, ?)"; hits.len()].join(", ");
        let snip_sql = format!(
            "SELECT harness, session, key, role, at, text FROM (\
             SELECT harness, session, key, role, at, text, rowid, \
             ROW_NUMBER() OVER (PARTITION BY harness, session ORDER BY at DESC, rowid DESC) AS n \
             FROM messages WHERE {like_clause} AND (harness, session) IN (VALUES {wanted})\
             ) WHERE n <= ? ORDER BY at DESC, rowid DESC"
        );
        let mut snip_values: Vec<Value> = patterns.iter().cloned().map(Value::Text).collect();
        for hit in hits.iter() {
            snip_values.push(Value::Text(hit.kind.as_str().to_owned()));
            snip_values.push(Value::Text(hit.session.clone()));
        }
        snip_values.push(Value::Integer(i64::from(SNIPPETS_PER_CONVERSATION)));
        let positions: HashMap<(AgentKind, String), usize> = hits
            .iter()
            .enumerate()
            .map(|(at, hit)| ((hit.kind, hit.session.clone()), at))
            .collect();
        let mut stmt = conn.prepare(&snip_sql)?;
        let mut srows = stmt.query(params_from_iter(snip_values))?;
        while let Some(row) = srows.next()? {
            let harness: String = row.get(0)?;
            let session: String = row.get(1)?;
            let role: String = row.get(3)?;
            let text: String = row.get(5)?;
            let Some(kind) = kind_of(&harness) else {
                continue;
            };
            let Some(&at) = positions.get(&(kind, session)) else {
                continue;
            };
            hits[at].snippets.push(TranscriptSnippet {
                key: row.get(2)?,
                role: role_of(&role),
                at: row.get(4)?,
                snippet: clip_snippet(&text, raw_words),
            });
        }
    }
    Ok((hits, total))
}

pub fn search_filtered(
    conn: &Connection,
    filter: &SearchFilter<'_>,
) -> rusqlite::Result<TranscriptSearch> {
    let (indexed, total_files) = progress(conn)?;
    let limit = if filter.limit == 0 {
        DEFAULT_FILTERED_LIMIT
    } else {
        filter.limit.clamp(1, MAX_FILTERED_LIMIT)
    };
    let (conversations, total) = match parse_query_terms(filter.query) {
        QueryTerms::None => recent_conversations(conn, filter, limit)?,
        QueryTerms::Fts(terms) => fts_filtered_conversations(conn, &terms, filter, limit)?,
        QueryTerms::LikeOnly {
            patterns,
            raw_words,
        } => like_filtered_conversations(conn, &patterns, &raw_words, filter, limit)?,
    };
    Ok(TranscriptSearch {
        conversations,
        total,
        indexed,
        total_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn sample_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(store::SCHEMA).unwrap();
        store::register_functions(&conn).unwrap();
        conn.execute("UPDATE progress SET indexed = 3, total = 3", [])
            .unwrap();
        let files = [
            (
                "/a.jsonl",
                "claude",
                "sess-alpha",
                1_000_000i64,
                Some("Alpha work"),
                Some(r"D:\web-projects\berth\crates"),
                Some("main"),
            ),
            (
                "/b.jsonl",
                "codex",
                "sess-beta",
                2_000_000i64,
                Some("Beta work"),
                Some(r"D:\web-projects\other"),
                Some("feat/x"),
            ),
            (
                "acp:agent-1",
                "acp",
                "agent-1",
                42i64,
                Some("ACP chat"),
                Some(r"D:\web-projects\berth"),
                Some("main"),
            ),
        ];
        for (path, harness, session, mtime, title, cwd, branch) in files {
            conn.execute(
                "INSERT INTO files(path, harness, session, size, mtime, offset, title, cwd, branch) \
                 VALUES (?1, ?2, ?3, 100, ?4, 100, ?5, ?6, ?7)",
                params![path, harness, session, mtime, title, cwd, branch],
            )
            .unwrap();
        }
        let msgs = [
            (
                "lanterns drift across the db",
                "claude",
                "sess-alpha",
                "0:0",
                "user",
                "2026-11-01T10:00:00Z",
                "/a.jsonl",
            ),
            (
                "go check the lantern",
                "codex",
                "sess-beta",
                "0:0",
                "assistant",
                "2026-11-02T10:00:00Z",
                "/b.jsonl",
            ),
            (
                "acp says db is ready",
                "acp",
                "agent-1",
                "acp:1",
                "assistant",
                "2026-11-03T10:00:00Z",
                "acp:agent-1",
            ),
        ];
        for (text, harness, session, key, role, at, path) in msgs {
            conn.execute(
                "INSERT INTO messages(text, harness, session, key, role, at, path) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![text, harness, session, key, role, at, path],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn empty_query_lists_recent_with_metadata_filters() {
        let conn = sample_db();
        let all = search_filtered(
            &conn,
            &SearchFilter {
                limit: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.total, 3);
        assert_eq!(all.conversations[0].session, "agent-1");
        assert_eq!(all.conversations[0].kind, AgentKind::Acp);
        assert_eq!(all.conversations[2].session, "sess-alpha");

        let under_berth = search_filtered(
            &conn,
            &SearchFilter {
                cwd: Some(r"D:/web-projects/berth/"),
                since_ms: Some(1_500_000),
                limit: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(under_berth.conversations.len(), 1);
        assert_eq!(under_berth.conversations[0].session, "agent-1");
    }

    #[test]
    fn fts_query_returns_clean_snippets_and_applies_filters() {
        let conn = sample_db();
        let res = search_filtered(
            &conn,
            &SearchFilter {
                query: Some("lantern"),
                kind: Some(AgentKind::Claude),
                branch: Some("main"),
                limit: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.conversations.len(), 1);
        let hit = &res.conversations[0];
        assert_eq!(hit.kind, AgentKind::Claude);
        assert_eq!(hit.session, "sess-alpha");
        assert_eq!(hit.snippets.len(), 1);
        assert!(!hit.snippets[0].snippet.contains('\x01'));
        assert!(!hit.snippets[0].snippet.contains('\x02'));
        assert!(hit.snippets[0].snippet.contains("lanterns"));
    }

    #[test]
    fn short_query_uses_like_fallback() {
        let conn = sample_db();
        let res = search_filtered(
            &conn,
            &SearchFilter {
                query: Some("db"),
                session: Some("sess-"),
                limit: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.conversations.len(), 1);
        assert_eq!(res.conversations[0].session, "sess-alpha");
        assert!(res.conversations[0].snippets[0].snippet.contains("db"));
    }
}
