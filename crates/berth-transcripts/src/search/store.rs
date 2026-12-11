use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};

pub(super) const LOWER: &str = "berth_lower";
pub(super) const PATH_UNDER: &str = "berth_path_under";
pub(super) const SCHEMA_VERSION: i64 = 4;
const BUSY: Duration = Duration::from_secs(5);

pub(super) const SCHEMA: &str = "
BEGIN;
CREATE TABLE files(
    path TEXT PRIMARY KEY,
    harness TEXT NOT NULL,
    session TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    offset INTEGER NOT NULL,
    title TEXT,
    cwd TEXT,
    branch TEXT
);
CREATE TABLE progress(indexed INTEGER NOT NULL, total INTEGER NOT NULL);
INSERT INTO progress VALUES(0, 0);
CREATE VIRTUAL TABLE messages USING fts5(
    text,
    harness UNINDEXED,
    session UNINDEXED,
    key UNINDEXED,
    role UNINDEXED,
    at UNINDEXED,
    path UNINDEXED,
    tokenize='trigram'
);
PRAGMA user_version=4;
COMMIT;
";

pub fn fts5_ready() -> Result<(), String> {
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
            conn.execute_batch("CREATE VIRTUAL TABLE probe USING fts5(text, tokenize='trigram')")
                .map_err(|e| {
                    format!("the bundled SQLite lacks FTS5 with the trigram tokenizer: {e}")
                })
        })
        .clone()
}

pub fn is_corrupt(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

pub fn remove_files(path: &Path) -> io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.to_path_buf().into_os_string();
        name.push(suffix);
        match fs::remove_file(PathBuf::from(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn prepare(path: &Path) -> rusqlite::Result<Option<Connection>> {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY)?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0))?;
    conn.execute_batch("PRAGMA synchronous=NORMAL")?;
    let found = version(&conn)?;
    if found == SCHEMA_VERSION {
        return Ok(Some(conn));
    }
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
    if found == 0 && tables == 0 {
        conn.execute_batch(SCHEMA)?;
        return Ok(Some(conn));
    }
    Ok(None)
}

pub fn open_writer(path: &Path) -> Result<Connection, String> {
    fts5_ready()?;
    match prepare(path) {
        Ok(Some(conn)) => return Ok(conn),
        Ok(None) => {}
        Err(e) if is_corrupt(&e) => {}
        Err(e) => return Err(e.to_string()),
    }
    remove_files(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match prepare(path) {
        Ok(Some(conn)) => Ok(conn),
        Ok(None) => Err("search index: schema did not initialise".to_owned()),
        Err(e) => Err(e.to_string()),
    }
}

fn normalize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    if let Some(stripped) = normalized.strip_prefix("//?/") {
        normalized = stripped.to_owned();
    }
    if normalized.len() > 1 {
        let trimmed = normalized.trim_end_matches('/');
        if trimmed.is_empty() {
            normalized = "/".to_owned();
        } else {
            normalized.truncate(trimmed.len());
        }
    }
    if berth_core::platform::CAPABILITIES.paths_case_insensitive {
        normalized = normalized.to_lowercase();
    }
    normalized
}

pub(super) fn path_under(candidate: &str, root: &str) -> bool {
    let candidate = normalize_path(candidate);
    let root = normalize_path(root);
    if root.is_empty() {
        return false;
    }
    if root == "/" {
        return candidate.starts_with('/');
    }
    candidate == root
        || candidate
            .strip_prefix(&root)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn add_lower(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        LOWER,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| match ctx.get_raw(0) {
            ValueRef::Null => Ok(None),
            value => value
                .as_str()
                .map(|text| Some(text.to_lowercase()))
                .map_err(|e| rusqlite::Error::UserFunctionError(e.into())),
        },
    )
}

fn add_path_under(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        PATH_UNDER,
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let candidate = match ctx.get_raw(0) {
                ValueRef::Null => return Ok(0i64),
                value => value
                    .as_str()
                    .map_err(|e| rusqlite::Error::UserFunctionError(e.into()))?,
            };
            let root = match ctx.get_raw(1) {
                ValueRef::Null => return Ok(0i64),
                value => value
                    .as_str()
                    .map_err(|e| rusqlite::Error::UserFunctionError(e.into()))?,
            };
            Ok(i64::from(path_under(candidate, root)))
        },
    )
}

pub(super) fn register_functions(conn: &Connection) -> rusqlite::Result<()> {
    add_lower(conn)?;
    add_path_under(conn)
}

pub fn open_reader(path: &Path) -> Result<Option<Connection>, String> {
    fts5_ready()?;
    if !path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    conn.busy_timeout(BUSY).map_err(|e| e.to_string())?;
    register_functions(&conn).map_err(|e| e.to_string())?;
    match version(&conn).map_err(|e| format!("{}: {e}", path.display()))? {
        SCHEMA_VERSION => Ok(Some(conn)),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_under_normalizes_slashes_verbatim_prefix_and_boundaries() {
        assert!(path_under("/repo/sub/file", "/repo"));
        assert!(path_under("/repo", "/repo/"));
        assert!(!path_under("/repo-two", "/repo"));
        assert!(path_under(
            r"\\?\C:\Users\dev\repo\src",
            r"C:\Users\dev\repo"
        ));
        assert!(path_under(r"C:\Users\dev\repo", "C:/Users/dev/repo/"));
        assert!(!path_under(r"C:\Users\dev\repo2", r"C:\Users\dev\repo"));
        assert!(path_under("/any/path", "/"));
        assert!(!path_under("/repo", ""));
        if berth_core::platform::CAPABILITIES.paths_case_insensitive {
            assert!(path_under(
                r"d:\Web-Projects\Berth\crates",
                r"D:\web-projects\berth"
            ));
        }
    }

    #[test]
    fn open_reader_registers_berth_path_under_udf() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.db");
        let writer = open_writer(&db).unwrap();
        drop(writer);
        let reader = open_reader(&db).unwrap().unwrap();
        let inside: i64 = reader
            .query_row(
                "SELECT berth_path_under(?1, ?2)",
                rusqlite::params![r"\\?\C:\work\repo\sub", "C:/work/repo/"],
                |r| r.get(0),
            )
            .unwrap();
        let outside: i64 = reader
            .query_row(
                "SELECT berth_path_under(?1, ?2)",
                rusqlite::params!["C:/work/repo2", "C:/work/repo"],
                |r| r.get(0),
            )
            .unwrap();
        let null_val: i64 = reader
            .query_row(
                "SELECT berth_path_under(NULL, ?1)",
                rusqlite::params!["C:/work/repo"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(inside, 1);
        assert_eq!(outside, 0);
        assert_eq!(null_val, 0);
    }
}
