use anyhow::Result;
use chrono::Utc;
use rusqlite::Connection;

use crate::storage::{list, mark_done, Papercut, Status, ListFilter};

/// Render the current papercuts to a `PAPERCUTS.md` file. This is the human/agent-readable
/// view of the SQLite store — generated on demand so the DB stays the source of truth.
pub fn render(
    conn: &Connection,
    path: &std::path::Path,
    model: Option<&str>,
    category: Option<&str>,
) -> Result<()> {
    let filter = ListFilter {
        status: Some(Status::Open),
        model: model.map(String::from),
        category: category.map(String::from),
        limit: None,
    };
    let items = list(conn, &filter)?;

    let mut md = String::new();
    md.push_str("# Papercuts\n\n");
    md.push_str("> Small frictions logged during work. Fix them in one pass when the list is long.\n\n");

    if items.is_empty() {
        md.push_str("_No open papercuts. Nice and smooth._ ✨\n");
    } else {
        let mut last_cat: Option<String> = None;
        for pc in &items {
            if last_cat.as_deref() != Some(pc.category.as_str()) {
                md.push_str(&format!("\n## {}\n\n", capitalize(&pc.category)));
                last_cat = Some(pc.category.clone());
            }
            md.push_str(&format!(
                "- **`{}`** `{}` — {}\n  <sub>{} · {}</sub>\n",
                short_id(&pc.id),
                pc.model,
                pc.message,
                pc.author,
                pc.created_at.format("%Y-%m-%d %H:%M UTC")
            ));
        }
    }

    md.push_str(&format!(
        "\n---\n_Generated {} by `papercut`. DB: `{}`_\n",
        Utc::now().format("%Y-%m-%d %H:%M:%S UTC"),
        conn.path().unwrap_or(":memory:").to_string()
    ));

    let parent = path.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(parent)?;
    std::fs::write(path, md)?;
    Ok(())
}

/// Mark an entry done by id, returning the updated list of that entry.
pub fn complete(conn: &Connection, id: &str) -> Result<Option<Papercut>> {
    if !mark_done(conn, id)? {
        return Ok(None);
    }
    let items = list(
        conn,
        &ListFilter {
            status: None,
            model: None,
            category: None,
            limit: None,
        },
    )?;
    Ok(items.into_iter().find(|p| p.id.starts_with(id)))
}
fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
