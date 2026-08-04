# papercut

A tiny CLI for agents (and humans) to log small frictions during work — dead-end
tool calls, misleading errors, flaky commands, stale caches, confusing setup steps.
Inspired by [Steve Ruiz's papercuts tool](https://x.com/steveruizok/status/2075303919664734295).

Models tend to "push through" minor friction without reporting it. This captures it
*in the moment* into a searchable store, then lets you (or a model) fix everything in
one low-cost pass.

## How it works

- Every papercut is stored in a local **SQLite** DB (source of truth).
- `PAPERCUTS.md` is **rendered on demand** — a human/agent-readable view.
- Entries are **auto-categorized** and **deduped** (near-duplicates are skipped).

## Install

```bash
make install            # -> ~/.local/bin/papercut
```

Or `cargo install --path .`. Requires Rust ≥ 1.93.

## Usage

```bash
# Log a papercut (category auto-detected)
papercut log "Vitest finds no files because the workspace cwd is apps/web"
papercut log "Unquoted zsh globs broke rg before it could run" -m gpt-5.6-luna
papercut log "deploy.yml tab-indent broke YAML parsing" -c config

# View
papercut list                 # open items, newest first
papercut list --status done   # completed
papercut list --model gpt-5.6-luna
papercut status               # counts by category + dedup hotspots

# Lifecycle
papercut done 3b7a4a7a        # mark done (full id or short prefix)

# Render the Markdown view (also auto-run on log/done)
papercut render               # -> ./PAPERCUTS.md

# Mine a whole session transcript for papercuts (provider-agnostic LLM)
papercut review session.log   # reads $PAPERCUT_LLM_API_KEY, model, base URL
```

## Environment

| Variable | Purpose | Default |
|---|---|---|
| `PAPERCUT_DB` | SQLite path | `./papercuts.sqlite` |
| `PAPERCUT_MD` | rendered markdown path | `./PAPERCUTS.md` |
| `PAPERCUT_MODEL` | model stamped on entries | `unknown` |
| `PAPERCUT_LLM_BASE_URL` | OpenAI-compatible endpoint for `review` | `https://openrouter.ai/api/v1` |
| `PAPERCUT_LLM_MODEL` | model used by `review` | `deepseek/deepseek-v4-flash-0731` |
| `PAPERCUT_LLM_API_KEY` | API key for `review` (never logged) | *(required)* |
| `OPENROUTER_API_KEY` | fallback API key (OpenRouter) for `review` | *(optional)* |

### `review` is provider-agnostic

`papercut review` talks to **any endpoint that speaks the OpenAI chat-completions wire
format** — OpenRouter (the default), gpt, Gemini's compatible endpoint, Claude via a
gateway, or a local llama.cpp server — all by changing `PAPERCUT_LLM_BASE_URL` /
`PAPERCUT_LLM_MODEL` / `PAPERCUT_LLM_API_KEY`. Set it per-run with `--base-url` /
`--model` / `--api-key`. Transcript can be a file or `-` for stdin.

Defaults to **OpenRouter** with the session model `deepseek/deepseek-v4-flash-0731`;
set `OPENROUTER_API_KEY` in the environment (or `--api-key` per run).

```
OPENROUTER_API_KEY=sk-or-... \
papercut review session.log
```

## Integrating with agents

Add an `AGENTS.md` block (see `AGENTS.md.template`) so agent models log papercuts
proactively. Then periodically run a fix pass: *"Make all the fixes in PAPERCUTS.md."*

## Development

```bash
cargo build && cargo test
```
