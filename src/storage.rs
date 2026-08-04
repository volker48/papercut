use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A single logged papercut.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Papercut {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub model: String,
    pub author: String,
    pub message: String,
    pub category: String,
    pub status: Status,
    /// A stable fingerprint used to detect duplicate entries.
    pub fingerprint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Open,
    Done,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Done => "done",
        }
    }
}

/// Resolve the database path: either the `--db`/`PAPERCUT_DB` value or a repo-local default.
pub fn db_path(override_path: Option<&std::path::Path>) -> Result<std::path::PathBuf> {
    if let Some(p) = override_path {
        return Ok(p.to_path_buf());
    }
    if let Ok(p) = std::env::var("PAPERCUT_DB") {
        if !p.is_empty() {
            return Ok(std::path::PathBuf::from(p));
        }
    }
    // Default to ./papercuts.sqlite in the current repo.
    Ok(std::path::PathBuf::from("papercuts.sqlite"))
}

pub fn open(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path)
        .with_context(|| format!("opening database {:?}", path))?;
    init(&conn)?;
    Ok(conn)
}

fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS papercuts (
            id          TEXT PRIMARY KEY,
            created_at  TEXT NOT NULL,
            model       TEXT NOT NULL,
            author      TEXT NOT NULL,
            message     TEXT NOT NULL,
            category    TEXT NOT NULL DEFAULT 'misc',
            status      TEXT NOT NULL DEFAULT 'open',
            fingerprint TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_papercuts_created ON papercuts(created_at);
        CREATE INDEX IF NOT EXISTS idx_papercuts_status ON papercuts(status);
        CREATE INDEX IF NOT EXISTS idx_papercuts_category ON papercuts(category);",
    )?;
    Ok(())
}

/// Derive a stable fingerprint from the normalized message so near-duplicates collapse.
pub fn fingerprint_of(message: &str) -> String {
    let norm: String = message
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    norm
}

/// Insert a papercut. Returns `None` if a near-duplicate (by prefix of the normalized
/// message) already exists as open, or `Some(inserted)` otherwise.
pub fn insert(
    conn: &Connection,
    message: &str,
    model: &str,
    author: &str,
    category: &str,
    fingerprint: &str,
) -> Result<Option<Papercut>> {
    let probe = &fingerprint[..fingerprint.len().min(40)];
    let exists: Option<String> = conn
        .query_row(
            "SELECT id FROM papercuts WHERE fingerprint LIKE ?1 AND status = 'open' LIMIT 1",
            params![format!("{}%", probe)],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Ok(None);
    }

    let pc = Papercut {
        id: Uuid::new_v4().to_string(),
        created_at: Utc::now(),
        model: model.to_string(),
        author: author.to_string(),
        message: message.to_string(),
        category: category.to_string(),
        status: Status::Open,
        fingerprint: fingerprint.to_string(),
    };
    conn.execute(
        "INSERT INTO papercuts (id, created_at, model, author, message, category, status, fingerprint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            pc.id,
            pc.created_at.to_rfc3339(),
            pc.model,
            pc.author,
            pc.message,
            pc.category,
            pc.status.as_str(),
            pc.fingerprint
        ],
    )?;
    Ok(Some(pc))
}

pub fn row_to_papercut(row: &rusqlite::Row) -> rusqlite::Result<Papercut> {
    let created: String = row.get(1)?;
    let status: String = row.get(6)?;
    Ok(Papercut {
        id: row.get(0)?,
        created_at: DateTime::parse_from_rfc3339(&created)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now()),
        model: row.get(2)?,
        author: row.get(3)?,
        message: row.get(4)?,
        category: row.get(5)?,
        status: if status == "done" { Status::Done } else { Status::Open },
        fingerprint: row.get(7)?,
    })
}

pub struct ListFilter {
    pub status: Option<Status>,
    pub model: Option<String>,
    pub category: Option<String>,
    pub limit: Option<u32>,
}

pub fn list(conn: &Connection, f: &ListFilter) -> Result<Vec<Papercut>> {
    let mut sql = String::from(
        "SELECT id, created_at, model, author, message, category, status, fingerprint
         FROM papercuts WHERE 1=1",
    );
    let mut args: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(s) = f.status {
        sql.push_str(" AND status = ?");
        args.push(Box::new(s.as_str()));
    }
    if let Some(m) = &f.model {
        sql.push_str(" AND model = ?");
        args.push(Box::new(m.clone()));
    }
    if let Some(c) = &f.category {
        sql.push_str(" AND category = ?");
        args.push(Box::new(c.clone()));
    }
    sql.push_str(" ORDER BY created_at DESC");
    if let Some(l) = f.limit {
        sql.push_str(&format!(" LIMIT {}", l));
    }

    let mut stmt = conn.prepare(&sql)?;
    let mut out = Vec::new();
    let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| row_to_papercut(r))?;
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn mark_done(conn: &Connection, id: &str) -> Result<bool> {
    // Accept full UUID or any unambiguous prefix.
    let n = conn.execute(
        "UPDATE papercuts SET status = 'done' WHERE id LIKE ?1 AND status = 'open'",
        params![format!("{}%", id)],
    )?;
    Ok(n > 0)
}

/// Aggregate counts for `status` output.
pub fn summary(conn: &Connection) -> Result<Vec<(String, String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT category, status, COUNT(*) FROM papercuts GROUP BY category, status ORDER BY category",
    )?;
    let mut out = Vec::new();
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// The most-repeated normalized messages (dedup signal).
pub fn top_dupes(conn: &Connection, n: usize) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT substr(fingerprint,1,40), COUNT(*) c FROM papercuts
         WHERE status='open' GROUP BY substr(fingerprint,1,40) HAVING c > 1
         ORDER BY c DESC LIMIT ?1",
    )?;
    let mut out = Vec::new();
    for r in stmt.query_map(params![n as i64], |r| Ok((r.get(0)?, r.get(1)?)))? {
        out.push(r?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        conn
    }

    #[test]
    fn insert_and_dedup() {
        let conn = tmp_db();
        let fp = fingerprint_of("The vitest cwd is apps/web so root-relative paths miss");
        let a = insert(&conn, "The vitest cwd is apps/web so root-relative paths miss", "gpt-5.6-luna", "marcus", "tooling", &fp).unwrap();
        assert!(a.is_some());
        // Near-duplicate with slightly different wording -> same prefix fingerprint -> deduped
        let fp2 = fingerprint_of("the vitest CWD is apps/web so root relative paths miss!");
        let b = insert(&conn, "the vitest CWD is apps/web so root relative paths miss!", "gpt-5.6-luna", "marcus", "tooling", &fp2).unwrap();
        assert!(b.is_none(), "near-duplicate should be deduped");
    }

    #[test]
    fn mark_done_works() {
        let conn = tmp_db();
        let fp = fingerprint_of("some friction");
        let pc = insert(&conn, "some friction", "m", "a", "misc", &fp).unwrap().unwrap();
        assert!(mark_done(&conn, &pc.id).unwrap());
        assert!(!mark_done(&conn, &pc.id).unwrap(), "already done");
    }
}
