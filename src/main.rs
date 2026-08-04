mod category;
mod render;
mod review;
mod storage;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "papercut",
    version,
    about = "A tiny CLI for agents (and humans) to log small frictions during work.\n\nWrites to a local SQLite DB; renders a human/agent-readable PAPERCUTS.md on demand."
)]
struct Cli {
    /// Path to the SQLite DB (default: ./papercuts.sqlite, or $PAPERCUT_DB)
    #[arg(long, global = true, env = "PAPERCUT_DB")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Append a papercut to the log.
    Log {
        /// One or two sentences: what you were doing > what got in the way.
        message: String,
        /// Model that hit the friction (default: $PAPERCUT_MODEL or "unknown").
        #[arg(short, long, env = "PAPERCUT_MODEL")]
        model: Option<String>,
        /// Author/user (default: $USER or "unknown").
        #[arg(short, long)]
        author: Option<String>,
        /// Force a category (default: auto-detected from the message).
        #[arg(short, long)]
        category: Option<String>,
        /// Also write the rendered PAPERCUTS.md after logging.
        #[arg(long, default_value_t = true)]
        render: bool,
    },
    /// List papercuts (filterable).
    List {
        /// Filter by status: open | done | all
        #[arg(long, default_value = "open")]
        status: String,
        /// Filter by model.
        #[arg(long)]
        model: Option<String>,
        /// Filter by category.
        #[arg(long)]
        category: Option<String>,
        /// Limit number of rows.
        #[arg(short, long)]
        limit: Option<u32>,
        /// Render to Markdown instead of the terminal table.
        #[arg(long)]
        md: bool,
    },
    /// Show a summary of open papercuts by category + dedup hotspots.
    Status,
    /// Mark a papercut done by (short) id.
    Done {
        /// The papercut id (full or first 8 chars).
        id: String,
    },
    /// Render the current log to PAPERCUTS.md (default path).
    Render {
        /// Output markdown path (default: ./PAPERCUTS.md).
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        category: Option<String>,
    },
    /// Mine a session transcript for papercuts using a configurable LLM.
    Review {
        /// Path to a transcript file (or '-' for stdin).
        transcript: PathBuf,
        /// OpenAI-compatible base URL (default: $PAPERCUT_LLM_BASE_URL).
        #[arg(long)]
        base_url: Option<String>,
        /// Model (default: $PAPERCUT_LLM_MODEL or "gpt-5.6-luna").
        #[arg(long)]
        model: Option<String>,
        /// API key (default: $PAPERCUT_LLM_API_KEY). Read from env, never logged.
        #[arg(long)]
        api_key: Option<String>,
        /// Author for mined papercuts (default: $USER).
        #[arg(short, long)]
        author: Option<String>,
        /// Render PAPERCUTS.md after mining.
        #[arg(long, default_value_t = true)]
        render: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    run(cli)
}

fn run(cli: Cli) -> Result<()> {
    let db = storage::db_path(cli.db.as_deref())?;
    let conn = storage::open(&db)?;

    match cli.command {
        Commands::Log { message, model, author, category, render } => {
            let model = model.unwrap_or_else(|| env_or("PAPERCUT_MODEL", "unknown"));
            let author = author.unwrap_or_else(|| env_or("USER", "unknown"));
            let category = category
                .unwrap_or_else(|| category::auto_category(&message));
            let fp = storage::fingerprint_of(&message);

            match storage::insert(&conn, &message, &model, &author, &category, &fp)? {
                Some(pc) => {
                    println!("✓ logged papercut `{}` [{}]", short(&pc.id), pc.category);
                    println!("  {}", pc.message);
                    if render {
                        render::render(&conn, &default_md(), None, None)?;
                    }
                }
                None => println!("↷ skipped: near-duplicate already logged (open)"),
            }
        }

        Commands::List { status, model, category, limit, md } => {
            let status = match status.as_str() {
                "all" => None,
                "done" => Some(storage::Status::Done),
                _ => Some(storage::Status::Open),
            };
            let items = storage::list(
                &conn,
                &storage::ListFilter { status, model, category, limit },
            )?;
            if md {
                // Just point the user at the rendered file for the Markdown view.
                render::render(&conn, &default_md(), None, None)?;
                println!("Wrote {}", default_md().display());
                return Ok(());
            }
            if items.is_empty() {
                println!("(no papercuts)");
                return Ok(());
            }
            for pc in &items {
                println!(
                    "  [{}] {:<8} {:<10} {:<14} {}",
                    if pc.status == storage::Status::Done { "✓" } else { "·" },
                    short(&pc.id),
                    pc.category,
                    pc.model,
                    pc.message
                );
            }
        }

        Commands::Status => {
            let rows = storage::summary(&conn)?;
            let mut open = 0;
            let mut done = 0;
            println!("Papercuts by category (open / done):");
            for (cat, st, n) in &rows {
                println!("  {:<14} {:>3}  ({})", cat, n, st);
                if st == "open" { open += n; } else { done += n; }
            }
            println!("  {:<14} {:>3}", "TOTAL open", open);
            println!("  {:<14} {:>3}", "TOTAL done", done);
            let dupes = storage::top_dupes(&conn, 5)?;
            if !dupes.is_empty() {
                println!("\nDedup hotspots (repeated phrases among open items):");
                for (phrase, c) in dupes {
                    println!("  x{}  {}", c, phrase);
                }
            }
        }

        Commands::Done { id } => match render::complete(&conn, &id)? {
            Some(pc) => {
                println!("✓ marked done: `{}` {}", short(&pc.id), pc.message);
                render::render(&conn, &default_md(), None, None)?;
            }
            None => println!("✗ no open papercut with id `{}`", id),
        },

        Commands::Render { out, model, category } => {
            let path = out.unwrap_or_else(default_md);
            render::render(&conn, &path, model.as_deref(), category.as_deref())?;
            println!("Wrote {}", path.display());
        }

        Commands::Review { transcript, base_url, model, api_key, author, render } => {
            let cfg = review::ReviewConfig::from_env(base_url, model, api_key)?;
            let text = read_transcript(&transcript)?;
            let model_name = cfg.model.clone();
            let author = author.unwrap_or_else(|| env_or("USER", "unknown"));
            let (added, total) = review::review_and_store(&conn, &text, &model_name, &author, &cfg)?;
            println!("Mined {} papercut(s) from transcript; {} new (deduped against existing).", total, added);
            if render && added > 0 {
                render::render(&conn, &default_md(), None, None)?;
            }
        }
    }
    Ok(())
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

fn env_or(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

fn default_md() -> PathBuf {
    match std::env::var("PAPERCUT_MD") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from("PAPERCUTS.md"),
    }
}

fn read_transcript(path: &std::path::Path) -> Result<String> {
    if path == std::path::Path::new("-") {
        use std::io::Read;
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        Ok(buf)
    } else {
        Ok(std::fs::read_to_string(path)?)
    }
}
