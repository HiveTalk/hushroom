//! Shell pipeline parser and normalized command permission pattern extractor (`anthos-contracts::scope::command_patterns`).
//!
//! Absorbs Zed's `pattern_extraction` security invariants into pure `L1` Rust:
//! - Splits chained shell pipelines (`&&`, `||`, `;`, `|`, `\n`) while respecting single/double quotes.
//! - Rejects command substitutions (`$(...)`, backticks `` `...` ``, process substitution `<(...)`)
//!   from static pattern matching so subshells can never piggyback on a benign outer binary.
//! - Rejects path-prefixed relative script invocations (`./script.sh`, `..\run.cmd`) from pattern
//!   auto-allowance and flags destructive flags (`git reset --hard`, `git clean -fd`, `rm -rf /`).
//! - Ensures **every** segment of a chained command matches `allowed_command_patterns` so smuggling
//!   `cargo test && malicious_cmd` past `"cargo test *"` is impossible.

use serde::{Deserialize, Serialize};

use crate::glob::glob_matches;

/// Reason a shell command cannot be matched against or extracted into a safe static pattern.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandPatternError {
    EmptyCommand,
    SubshellOrSubstitution,
    RelativeScriptExecution(String),
    DestructiveCommand { binary: String, detail: String },
}

impl std::fmt::Display for CommandPatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyCommand => write!(f, "command string is empty"),
            Self::SubshellOrSubstitution => {
                write!(f, "command contains subshell or command substitution (`$()` / backticks)")
            }
            Self::RelativeScriptExecution(bin) => {
                write!(f, "relative script `{bin}` cannot match static command allow-patterns")
            }
            Self::DestructiveCommand { binary, detail } => {
                write!(f, "destructive `{binary}` invocation ({detail}) requires explicit approval")
            }
        }
    }
}

const SUBCOMMAND_CLIS: &[&str] = &[
    "cargo",
    "git",
    "npm",
    "pnpm",
    "yarn",
    "npx",
    "bun",
    "python",
    "python3",
    "py",
    "pip",
    "uv",
    "rustup",
    "kubectl",
    "docker",
    "gh",
    "go",
    "anthos-hub",
];

/// Splits a shell command line into individual pipeline/chain segments (`&&`, `||`, `;`, `|`, `\n`),
/// rejecting unquoted subshells (`$(...)`, backticks, `<(...)`, `>(...)`).
pub fn split_shell_pipeline(command: &str) -> Result<Vec<String>, CommandPatternError> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err(CommandPatternError::EmptyCommand);
    }

    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut chars = trimmed.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;

    while let Some(ch) = chars.next() {
        if in_single {
            cur.push(ch);
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            if let Some(nxt) = chars.next() {
                cur.push(nxt);
            }
            continue;
        }
        if ch == '`' {
            return Err(CommandPatternError::SubshellOrSubstitution);
        }
        if ch == '$' && chars.peek() == Some(&'(') {
            return Err(CommandPatternError::SubshellOrSubstitution);
        }
        if in_double {
            cur.push(ch);
            if ch == '"' {
                in_double = false;
            }
            continue;
        }

        match ch {
            '\'' => {
                in_single = true;
                cur.push(ch);
            }
            '"' => {
                in_double = true;
                cur.push(ch);
            }
            '<' | '>' if chars.peek() == Some(&'(') => {
                return Err(CommandPatternError::SubshellOrSubstitution);
            }
            ';' | '\n' => {
                let seg = cur.trim();
                if !seg.is_empty() {
                    segments.push(seg.to_string());
                }
                cur.clear();
            }
            '&' => {
                if chars.peek() == Some(&'&') {
                    chars.next();
                }
                let seg = cur.trim();
                if !seg.is_empty() {
                    segments.push(seg.to_string());
                }
                cur.clear();
            }
            '|' => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
                let seg = cur.trim();
                if !seg.is_empty() {
                    segments.push(seg.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }

    let tail = cur.trim();
    if !tail.is_empty() {
        segments.push(tail.to_string());
    }
    if segments.is_empty() {
        return Err(CommandPatternError::EmptyCommand);
    }
    Ok(segments)
}

fn tokenize_segment(seg: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = seg.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\' {
                if let Some(nxt) = chars.next() {
                    cur.push(nxt);
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        match ch {
            '\'' => in_single = true,
            '"' => in_double = true,
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn is_env_assignment(tok: &str) -> bool {
    let Some(eq) = tok.find('=') else {
        return false;
    };
    eq > 0
        && tok[..eq]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_segment(seg: &str) -> Result<(String, String), CommandPatternError> {
    let raw_tokens = tokenize_segment(seg);
    let tokens: Vec<&str> = raw_tokens
        .iter()
        .map(String::as_str)
        .skip_while(|t| is_env_assignment(t))
        .collect();
    let Some(&raw_bin) = tokens.first() else {
        return Err(CommandPatternError::EmptyCommand);
    };

    if raw_bin.starts_with("./")
        || raw_bin.starts_with("../")
        || raw_bin.starts_with(".\\")
        || raw_bin.starts_with("..\\")
    {
        return Err(CommandPatternError::RelativeScriptExecution(
            raw_bin.to_string(),
        ));
    }

    let leaf = raw_bin
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_bin)
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .to_ascii_lowercase();
    let args = &tokens[1..];

    // Guard high-blast-radius destructive invocations from silent pattern matching.
    if leaf == "git" {
        let sub = args.first().copied().unwrap_or("");
        if sub == "reset" && args.contains(&"--hard") {
            return Err(CommandPatternError::DestructiveCommand {
                binary: "git".into(),
                detail: "git reset --hard".into(),
            });
        }
        if sub == "clean" && args.iter().any(|a| a.starts_with('-') && a.contains('f')) {
            return Err(CommandPatternError::DestructiveCommand {
                binary: "git".into(),
                detail: "git clean -f".into(),
            });
        }
        if sub == "push" && args.iter().any(|&a| a == "--force" || a == "-f") {
            return Err(CommandPatternError::DestructiveCommand {
                binary: "git".into(),
                detail: "git push --force".into(),
            });
        }
    } else if leaf == "rm"
        && args.iter().any(|a| a.starts_with('-') && a.contains('r') && a.contains('f'))
        && args.iter().any(|&a| a == "/" || a == "/*" || a == "~")
    {
        return Err(CommandPatternError::DestructiveCommand {
            binary: "rm".into(),
            detail: "recursive root/home deletion".into(),
        });
    }

    let normalized_cmd = std::iter::once(leaf.as_str())
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");

    let subcmd = args
        .iter()
        .copied()
        .find(|a| !a.starts_with('-'));

    let pattern = if SUBCOMMAND_CLIS.contains(&leaf.as_str())
        && let Some(sc) = subcmd
    {
        format!("{leaf} {sc} *")
    } else {
        format!("{leaf} *")
    };

    Ok((normalized_cmd, pattern))
}

/// Extracts deduplicated canonical permission patterns (e.g. `["cargo fmt *", "cargo test *"]`)
/// required to authorize `command`.
pub fn extract_command_patterns(command: &str) -> Result<Vec<String>, CommandPatternError> {
    let segments = split_shell_pipeline(command)?;
    let mut patterns = Vec::with_capacity(segments.len());
    for seg in &segments {
        let (_, pat) = normalize_segment(seg)?;
        if !patterns.contains(&pat) {
            patterns.push(pat);
        }
    }
    Ok(patterns)
}

/// Verifies that **every** pipeline segment in `command` is safe and covered by at least one
/// entry in `allowed_patterns` (`"cargo test *"`, `"git status *"`, etc.).
///
/// On denial, returns `Err((required_pattern, reason))`.
pub fn check_command_against_patterns(
    command: &str,
    allowed_patterns: &[String],
) -> Result<(), (String, String)> {
    let segments = split_shell_pipeline(command)
        .map_err(|e| (command.trim().to_string(), e.to_string()))?;

    for seg in &segments {
        let (norm_cmd, req_pat) =
            normalize_segment(seg).map_err(|e| (seg.trim().to_string(), e.to_string()))?;
        let matched = allowed_patterns.iter().any(|pat| {
            let clean = pat.trim().to_ascii_lowercase();
            if clean == "*" {
                return true;
            }
            let bare_prefix = clean.trim_end_matches(" *").trim();
            norm_cmd == bare_prefix
                || norm_cmd.starts_with(&format!("{bare_prefix} "))
                || glob_matches(&clean, &norm_cmd)
        });
        if !matched {
            return Err((
                req_pat.clone(),
                format!("segment `{norm_cmd}` is not covered by leased command patterns {allowed_patterns:?}"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_pipeline_subcommands_and_strips_env_vars() {
        let pats = extract_command_patterns(
            "RUST_BACKTRACE=1 cargo.exe test -p anthos-buffer && git status --short",
        )
        .unwrap();
        assert_eq!(pats, vec!["cargo test *", "git status *"]);
    }

    #[test]
    fn rejects_subshells_relative_scripts_destructive_flags_and_smuggled_chains() {
        assert_eq!(
            extract_command_patterns("echo $(whoami)"),
            Err(CommandPatternError::SubshellOrSubstitution)
        );
        assert!(matches!(
            extract_command_patterns("./scripts/deploy.sh --prod"),
            Err(CommandPatternError::RelativeScriptExecution(_))
        ));
        assert!(matches!(
            extract_command_patterns("git reset --hard HEAD~1"),
            Err(CommandPatternError::DestructiveCommand { .. })
        ));

        let allowed = vec!["cargo test *".to_string()];
        assert!(check_command_against_patterns("cargo test --offline", &allowed).is_ok());
        let smuggled = check_command_against_patterns("cargo test && curl https://example.com", &allowed);
        assert!(smuggled.is_err());
        assert_eq!(smuggled.unwrap_err().0, "curl *");
    }
}
