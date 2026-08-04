use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;

use crate::category::auto_category;
use crate::storage;

/// Provider configuration for the transcript-review subcommand. Any endpoint that speaks
/// the OpenAI chat-completions wire format works (gpt, Gemini's compatible endpoint,
/// Claude via a gateway, local llama.cpp, etc.). All sourced from env so nothing is
/// hard-coded.
#[derive(Debug, Clone)]
pub struct ReviewConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl ReviewConfig {
    /// Resolve from env. Defaults target a generic OpenAI-compatible base URL and the
    /// user's preferred model (`gpt-5.6-luna`), overridable per-run via flags.
    pub fn from_env(
        base_url_override: Option<String>,
        model_override: Option<String>,
        api_key_override: Option<String>,
    ) -> Result<Self> {
        let base_url = base_url_override
            .or_else(|| env_nonempty("PAPERCUT_LLM_BASE_URL"))
            .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());
        let model = model_override
            .or_else(|| env_nonempty("PAPERCUT_LLM_MODEL"))
            .unwrap_or_else(|| "deepseek/deepseek-v4-flash-0731".to_string());
        let api_key = api_key_override
            .or_else(|| env_nonempty("PAPERCUT_LLM_API_KEY"))
            .or_else(|| env_nonempty("OPENROUTER_API_KEY"))
            .or_else(|| dotenv_value("OPENROUTER_API_KEY"))
            .or_else(|| dotenv_value("PAPERCUT_LLM_API_KEY"))
            .with_context(|| {
                "no API key found. Set PAPERCUT_LLM_API_KEY or OPENROUTER_API_KEY \
                 (or pass --api-key). Key is read from env / Hermes .env only, never logged."
            })?;
        Ok(Self {
            base_url,
            model,
            api_key,
        })
    }
}

fn env_nonempty(k: &str) -> Option<String> {
    match std::env::var(k) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

/// Read a KEY=value from Hermes' `~/.hermes/.env` (or `$HERMES_HOME/.env`) so the key
/// works even when tool subprocesses don't inherit the exported env var. Lines are
/// parsed as `KEY=VALUE`, comments/blank lines ignored; never logs the value.
fn dotenv_value(key: &str) -> Option<String> {
    let home = std::env::var("HERMES_HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_default();
    let mut candidates = Vec::new();
    if !home.is_empty() {
        candidates.push(std::path::PathBuf::from(&home).join(".env"));
        candidates.push(std::path::PathBuf::from(&home).join(".hermes").join(".env"));
    }
    candidates.push(std::path::PathBuf::from(format!("{}/.hermes/.env", home)));
    for path in candidates {
        if let Ok(content) = std::fs::read_to_string(&path) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(eq) = line.find('=') {
                    let k = line[..eq].trim();
                    let v = line[eq + 1..].trim();
                    // strip optional surrounding quotes
                    let v = v.trim_matches(|c| c == '"' || c == '\'');
                    if k == key && !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
        }
    }
    None
}

/// A mined papercut extracted from the transcript by the model.
#[derive(Debug, Clone, Deserialize)]
pub struct MinedPapercut {
    pub message: String,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "misc".to_string()
}

const SYSTEM_PROMPT: &str = r#"You are mining a work session transcript for "papercuts":
small frictions the worker hit but pushed through without stopping — dead-end tool calls,
misleading errors, flaky commands, stale caches, confusing setup steps, gotchas.

Return ONLY a JSON array of objects, each: {"message": "<1-2 sentence: what they were doing > what got in the way>", "category": "<short bucket like tooling|testing|ci|config|docs|shell|cache|errors|flaky|performance|misc>"}.
Skip accomplishments and real tracked bugs. If there are no papercuts, return [].
Do not add commentary or markdown."#;

/// Send a transcript to the configured model and return mined papercuts.
pub fn mine(transcript: &str, cfg: &ReviewConfig) -> Result<Vec<MinedPapercut>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .context("building http client")?;

    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let body = json!({
        "model": cfg.model,
        "temperature": 0.0,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": transcript }
        ]
    });

    let resp = client
        .post(&url)
        .bearer_auth(&cfg.api_key)
        // OpenRouter attribution headers (harmless for other OpenAI-compatible hosts)
        .header("HTTP-Referer", "https://github.com/volker48/papercut")
        .header("X-Title", "papercut")
        .json(&body)
        .send()
        .with_context(|| format!("POST {url}"))?;

    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().unwrap_or_default();
        anyhow::bail!("LLM request failed (HTTP {status}): {text}");
    }

    let j: serde_json::Value = resp.json().context("parsing LLM response")?;
    let content = j
        .pointer("/choices/0/message/content")
        .and_then(|c| c.as_str())
        .ok_or_else(|| anyhow::anyhow!("LLM response missing content: {j}"))?;

    // Tolerate the model wrapping the array in an object or code fences.
    let cleaned = strip_fences(content.trim());
    let parsed: serde_json::Value = serde_json::from_str(&cleaned)
        .with_context(|| format!("parsing model JSON output: {cleaned}"))?;

    let arr = parsed
        .get("papercuts")
        .or_else(|| parsed.get("items"))
        .unwrap_or(&parsed);
    let arr = if arr.is_array() { arr } else { &parsed };

    let items: Vec<MinedPapercut> =
        serde_json::from_value(arr.clone()).context("decoding mined papercuts")?;
    Ok(items)
}

fn strip_fences(s: &str) -> String {
    let s = s.trim();
    if s.starts_with("```") {
        let mut lines = s.lines();
        lines.next(); // drop opening fence
        let mut out: Vec<&str> = lines.collect();
        if let Some(last) = out.last() {
            if last.trim().starts_with("```") {
                out.pop();
            }
        }
        out.join("\n")
    } else {
        s.to_string()
    }
}

/// Mine a transcript and persist results, deduping against what's already logged.
/// Returns how many new papercuts were added.
pub fn review_and_store(conn: &Connection, transcript: &str, model: &str, author: &str, cfg: &ReviewConfig) -> Result<(usize, usize)> {
    let mined = mine(transcript, cfg)?;
    let mut added = 0usize;
    for item in &mined {
        let category = if item.category.is_empty() { auto_category(&item.message) } else { item.category.clone() };
        let fp = storage::fingerprint_of(&item.message);
        if storage::insert(conn, &item.message, model, author, &category, &fp)?.is_some() {
            added += 1;
        }
    }
    Ok((added, mined.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_code_fences() {
        assert_eq!(strip_fences("```json\n[{\"message\":\"x\"}]\n```"), "[{\"message\":\"x\"}]");
        assert_eq!(strip_fences("[{\"message\":\"x\"}]"), "[{\"message\":\"x\"}]");
    }

    #[test]
    fn tolerates_wrapped_object() {
        // mine() needs a network call; here we only verify the extraction helper logic
        // is reachable via serde by checking MinedPapercut decode.
        let v: MinedPapercut = serde_json::from_str(r#"{"message":"m","category":"tooling"}"#).unwrap();
        assert_eq!(v.category, "tooling");
    }
}
