/// Rule-based category auto-tagging. Keyword matches pick a bucket; falls back to `misc`.
/// This keeps `log` fast (no model call needed) while still letting the fix pass batch
/// related papercuts. Overridable with an explicit `--category` on the CLI.
pub fn auto_category(message: &str) -> String {
    let m = message.to_lowercase();
    let rules: &[(&str, &str)] = &[
        // Most-specific categories first so they win over generic "tooling" keywords.
        ("shell", "shell"),
        ("zsh", "shell"),
        ("bash", "shell"),
        ("dotfiles", "shell"),
        ("flake", "flaky"),
        ("flaky", "flaky"),
        ("intermittent", "flaky"),
        ("nondeterministic", "flaky"),
        ("retry", "flaky"),
        ("deadlock", "errors"),
        ("panic", "errors"),
        ("crash", "errors"),
        ("misleading error", "errors"),
        ("error message", "errors"),
        ("traceback", "errors"),
        // cache (before generic perf words like "slow")
        ("cache", "cache"),
        ("stale", "cache"),
        ("timeout", "performance"),
        ("slow", "performance"),
        ("latency", "performance"),
        // build / tooling
        ("build", "tooling"),
        ("compile", "tooling"),
        ("lints", "tooling"),
        ("linter", "tooling"),
        ("fmt", "tooling"),
        ("yarn", "tooling"),
        ("npm", "tooling"),
        ("cargo", "tooling"),
        ("dependency", "tooling"),
        ("version", "tooling"),
        ("cwd", "tooling"),
        ("working directory", "tooling"),
        ("glob", "tooling"),
        // testing
        ("test", "testing"),
        ("vitest", "testing"),
        ("jest", "testing"),
        ("pytest", "testing"),
        // ci
        ("ci", "ci"),
        ("pipeline", "ci"),
        ("deploy", "ci"),
        // config
        ("config", "config"),
        ("yaml", "config"),
        ("env var", "config"),
        ("environment variable", "config"),
        ("secret", "config"),
        ("api key", "config"),
        // docs
        ("link", "docs"),
        ("documentation", "docs"),
        ("docstring", "docs"),
    ];
    for (kw, cat) in rules {
        if m.contains(kw) {
            return cat.to_string();
        }
    }
    "misc".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_known_categories() {
        assert_eq!(auto_category("vitest found no files because cwd is apps/web"), "tooling");
        assert_eq!(auto_category("the pipeline failed in CI"), "ci");
        assert_eq!(auto_category("unquoted zsh globs broke rg"), "shell");
        assert_eq!(auto_category("stale cache made the build slow"), "cache");
    }

    #[test]
    fn falls_back_to_misc() {
        assert_eq!(auto_category("the button is in a weird place"), "misc");
    }
}
