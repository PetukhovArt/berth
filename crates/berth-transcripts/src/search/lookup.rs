use rusqlite::{params, Connection, Params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedConversation {
    pub harness: String,
    pub session: String,
    pub path: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub mtime: i64,
}

const BY_SESSION: &str =
    "SELECT harness, session, path, title, cwd, branch, max(mtime) FROM files \
     WHERE session = ?1 GROUP BY harness, session ORDER BY max(mtime) DESC";
const BY_PREFIX: &str = "SELECT harness, session, path, title, cwd, branch, max(mtime) FROM files \
     WHERE substr(session, 1, ?2) = ?1 GROUP BY harness, session ORDER BY max(mtime) DESC";

fn rows(
    conn: &Connection,
    sql: &str,
    args: impl Params,
) -> rusqlite::Result<Vec<IndexedConversation>> {
    let mut stmt = conn.prepare(sql)?;
    let found = stmt.query_map(args, |row| {
        Ok(IndexedConversation {
            harness: row.get(0)?,
            session: row.get(1)?,
            path: row.get(2)?,
            title: row.get(3)?,
            cwd: row.get(4)?,
            branch: row.get(5)?,
            mtime: row.get(6)?,
        })
    })?;
    found.collect()
}

pub fn find_conversations_by_session(
    conn: &Connection,
    query: &str,
) -> rusqlite::Result<Vec<IndexedConversation>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let exact = rows(conn, BY_SESSION, params![query])?;
    if !exact.is_empty() {
        return Ok(exact);
    }
    let chars = i64::try_from(query.chars().count()).unwrap_or(i64::MAX);
    rows(conn, BY_PREFIX, params![query, chars])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedMessage {
    pub key: String,
    pub role: String,
    pub text: String,
    pub at: Option<String>,
}

pub fn indexed_file_offset(conn: &Connection, path: &str) -> rusqlite::Result<Option<u64>> {
    let mut stmt = conn.prepare("SELECT MAX(offset) FROM files WHERE path = ?1")?;
    let val: Option<i64> = stmt.query_row(params![path], |row| row.get(0))?;
    Ok(val.and_then(|v| u64::try_from(v).ok()))
}

pub fn read_indexed_messages(
    conn: &Connection,
    path: &str,
) -> rusqlite::Result<Vec<IndexedMessage>> {
    let mut stmt = conn
        .prepare("SELECT key, role, text, at FROM messages WHERE path = ?1 ORDER BY rowid ASC")?;
    let rows = stmt.query_map(params![path], |row| {
        Ok(IndexedMessage {
            key: row.get(0)?,
            role: row.get(1)?,
            text: row.get(2)?,
            at: row.get(3)?,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::store;

    type File<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, Option<&'a str>);

    fn index_with(files: &[File<'_>]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(store::SCHEMA).unwrap();
        for (path, harness, session, title, cwd) in files {
            conn.execute(
                "INSERT INTO files(path, harness, session, size, mtime, offset, title, cwd, branch) \
                 VALUES (?1, ?2, ?3, 0, 1, 0, ?4, ?5, NULL)",
                params![path, harness, session, title, cwd],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn a_session_id_or_a_prefix_finds_the_conversation_with_its_cwd() {
        let conn = index_with(&[
            ("/a.jsonl", "claude", "abc-1", Some("fix"), Some("/repo")),
            ("/b.jsonl", "codex", "abd-2", None, Some("/repo/wt")),
        ]);
        assert_eq!(
            find_conversations_by_session(&conn, "abc-1").unwrap(),
            [IndexedConversation {
                harness: "claude".into(),
                session: "abc-1".into(),
                path: "/a.jsonl".into(),
                title: Some("fix".into()),
                cwd: Some("/repo".into()),
                branch: None,
                mtime: 1,
            }]
        );
        let by_prefix = find_conversations_by_session(&conn, "abd").unwrap();
        assert_eq!(by_prefix[0].session, "abd-2");
        assert_eq!(find_conversations_by_session(&conn, "ab").unwrap().len(), 2);
        assert!(find_conversations_by_session(&conn, "zz")
            .unwrap()
            .is_empty());
        assert!(find_conversations_by_session(&conn, " ")
            .unwrap()
            .is_empty());
    }
}
