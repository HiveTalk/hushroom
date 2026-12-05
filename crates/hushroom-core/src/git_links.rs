//! NIP-34 & GitWorkshop (`gitworkshop.dev`) plus Git Forge (GitHub/GitLab/Codeberg/Gitea/Relay)
//! link, commit, issue, PR/patch, and unified diff utilities for Staircase & Hushroom.

use hushroom_cordn::nostr::{
    bech32,
    nip19::{decode_note, strip_nostr_prefix, EventRef, Naddr},
};

/// NIP-34 event kinds (matching Staircase `GitCard` & `GitStatus`).
pub const KIND_PR: u32 = 1617;
pub const KIND_PR_LEGACY: u32 = 1618;
pub const KIND_PR_UPDATE: u32 = 1619;
pub const KIND_ISSUE: u32 = 1621;
pub const KIND_STATUS_OPEN: u32 = 1630;
pub const KIND_STATUS_RESOLVED: u32 = 1631;
pub const KIND_STATUS_CLOSED: u32 = 1632;
pub const KIND_STATUS_DRAFT: u32 = 1633;
pub const KIND_REPO: u32 = 30617;

/// Past this many Git links a message consolidates them into one compact list card (`GitWorkshopList`).
pub const GIT_CARDS_FULL: usize = 3;
/// Maximum number of Git links rendered in a consolidated list card.
pub const GIT_LIST_MAX: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitStatus {
    Open,
    Resolved,
    Closed,
    Draft,
}

impl GitStatus {
    pub fn from_kind(kind: u32) -> Option<Self> {
        match kind {
            KIND_STATUS_OPEN => Some(Self::Open),
            KIND_STATUS_RESOLVED => Some(Self::Resolved),
            KIND_STATUS_CLOSED => Some(Self::Closed),
            KIND_STATUS_DRAFT => Some(Self::Draft),
            _ => None,
        }
    }

    pub fn label(self, is_pr: bool) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Resolved => {
                if is_pr {
                    "Merged"
                } else {
                    "Resolved"
                }
            }
            Self::Closed => "Closed",
            Self::Draft => "Draft",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitLinkKind {
    Repository,
    Issue { number_or_id: String },
    PullRequest { number_or_id: String },
    Commit { sha: String },
    Compare { spec: String },
}

/// A parsed reference to a NIP-34 `gitworkshop.dev` item/repo, a Nostr `naddr1`/`nevent1` Git entity,
/// or a Git forge (`github.com`, `gitlab.com`, `codeberg.org`, `code.relay.tools`, etc.) URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRef {
    pub url: String,
    pub host: String,
    pub owner: Option<String>,
    pub repo: String,
    pub kind: GitLinkKind,
    pub event_id: Option<String>,
    pub relays: Vec<String>,
    pub status: Option<GitStatus>,
    pub is_nostr: bool,
}

impl GitRef {
    pub fn is_repo(&self) -> bool {
        matches!(self.kind, GitLinkKind::Repository)
    }

    pub fn is_pr(&self) -> bool {
        matches!(self.kind, GitLinkKind::PullRequest { .. })
    }

    pub fn is_issue(&self) -> bool {
        matches!(self.kind, GitLinkKind::Issue { .. })
    }

    pub fn is_commit(&self) -> bool {
        matches!(self.kind, GitLinkKind::Commit { .. })
    }

    pub fn kind_word(&self) -> &'static str {
        match &self.kind {
            GitLinkKind::Repository => "Repository",
            GitLinkKind::Issue { .. } => "Issue",
            GitLinkKind::PullRequest { .. } => "Pull Request",
            GitLinkKind::Commit { .. } => "Commit",
            GitLinkKind::Compare { .. } => "Compare",
        }
    }

    pub fn short_ref(&self) -> Option<String> {
        match &self.kind {
            GitLinkKind::Repository => None,
            GitLinkKind::Issue { number_or_id } | GitLinkKind::PullRequest { number_or_id } => {
                if number_or_id.chars().all(|c| c.is_ascii_digit()) {
                    Some(format!("#{number_or_id}"))
                } else {
                    Some(short_hex(number_or_id))
                }
            }
            GitLinkKind::Commit { sha } => Some(short_hex(sha)),
            GitLinkKind::Compare { spec } => Some(spec.clone()),
        }
    }

    pub fn repo_display(&self) -> String {
        match &self.owner {
            Some(owner) if !owner.is_empty() => {
                if is_hex64(owner) {
                    if let Some(npub) = bech32::encode_npub(owner) {
                        format!(
                            "{}…{}/{}",
                            &npub[..10],
                            &npub[npub.len() - 4..],
                            self.repo
                        )
                    } else {
                        format!("{}/{}", &owner[..8], self.repo)
                    }
                } else if owner.starts_with("npub1") && owner.len() > 16 {
                    format!(
                        "{}…{}/{}",
                        &owner[..10],
                        &owner[owner.len() - 4..],
                        self.repo
                    )
                } else {
                    format!("{owner}/{}", self.repo)
                }
            }
            _ => self.repo.clone(),
        }
    }
}

fn short_hex(s: &str) -> String {
    if s.len() > 8 {
        s[..8].to_string()
    } else {
        s.to_string()
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_git_sha(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn looks_like_owner(segment: &str) -> bool {
    let who = strip_nostr_prefix(segment);
    let lower = who.to_ascii_lowercase();
    lower.starts_with("npub1")
        || lower.starts_with("naddr1")
        || is_hex64(&lower)
        || who.contains('@')
}

struct ParsedRoute {
    owner: Option<String>,
    repo: String,
    relays: Vec<String>,
}

fn parse_gitworkshop_route(parts: &[&str]) -> Option<ParsedRoute> {
    if parts.len() == 1 && parts[0].to_ascii_lowercase().starts_with("naddr1") {
        let naddr = Naddr::decode(parts[0])?;
        if naddr.identifier.is_empty() {
            return None;
        }
        return Some(ParsedRoute {
            owner: Some(naddr.pubkey_hex),
            repo: naddr.identifier,
            relays: clean_relays(naddr.relays),
        });
    }
    if parts.len() >= 2 && !parts[0].is_empty() && !parts[parts.len() - 1].is_empty() {
        let who = strip_nostr_prefix(parts[0]);
        let owner = if who.to_ascii_lowercase().starts_with("npub1") {
            bech32::normalize_pubkey(who)
        } else if is_hex64(&who.to_ascii_lowercase()) {
            Some(who.to_ascii_lowercase())
        } else {
            Some(who.to_string())
        };
        let middle = &parts[1..parts.len() - 1];
        let relays = middle
            .iter()
            .filter(|s| s.contains('.') && !s.contains(':'))
            .map(|h| format!("wss://{h}"))
            .collect();
        return Some(ParsedRoute {
            owner,
            repo: parts[parts.len() - 1].to_string(),
            relays: clean_relays(relays),
        });
    }
    None
}

fn clean_relays(relays: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for r in relays {
        let trimmed = r.trim().trim_end_matches('/').to_string();
        if !trimmed.is_empty() && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    out
}

/// Trims sentence punctuation and unbalanced closing brackets from a token.
pub fn trim_token(raw: &str) -> &str {
    let mut s = raw
        .trim()
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | '`'));
    while let Some(first) = s.chars().next() {
        if matches!(first, '(' | '[' | '{') {
            s = &s[first.len_utf8()..];
        } else {
            break;
        }
    }
    while let Some(last) = s.chars().next_back() {
        let drop_it = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~' | '`' => true,
            ')' => s.chars().filter(|&c| c == '(').count() < s.chars().filter(|&c| c == ')').count(),
            ']' => s.chars().filter(|&c| c == '[').count() < s.chars().filter(|&c| c == ']').count(),
            '}' => s.chars().filter(|&c| c == '{').count() < s.chars().filter(|&c| c == '}').count(),
            _ => false,
        };
        if drop_it {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

/// Parses a `gitworkshop.dev` URL, a NIP-34 `naddr1...` / `nevent1...` token, or a standard Git forge URL.
pub fn parse_git_link(raw_token: &str) -> Option<GitRef> {
    let token = trim_token(raw_token);
    if token.is_empty() {
        return None;
    }

    // 1. Check Nostr NIP-34 `naddr1...` or `nevent1...`
    let bare = strip_nostr_prefix(token);
    if bare.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("naddr1")) {
        let naddr = Naddr::decode(bare)?;
        if naddr.kind != KIND_REPO || naddr.identifier.is_empty() {
            return None;
        }
        return Some(GitRef {
            url: format!("https://njump.me/{}", bare.to_ascii_lowercase()),
            host: "gitworkshop.dev".into(),
            owner: Some(naddr.pubkey_hex),
            repo: naddr.identifier,
            kind: GitLinkKind::Repository,
            event_id: None,
            relays: clean_relays(naddr.relays),
            status: None,
            is_nostr: true,
        });
    }
    if bare.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("nevent1")) {
        let ev = EventRef::decode(bare)?;
        let kind = match ev.kind? {
            KIND_ISSUE => GitLinkKind::Issue {
                number_or_id: ev.id_hex.clone(),
            },
            KIND_PR | KIND_PR_LEGACY => GitLinkKind::PullRequest {
                number_or_id: ev.id_hex.clone(),
            },
            _ => return None,
        };
        return Some(GitRef {
            url: format!("https://njump.me/{}", bare.to_ascii_lowercase()),
            host: "nostr".into(),
            owner: ev.author_hex,
            repo: "NIP-34".into(),
            kind,
            event_id: Some(ev.id_hex),
            relays: clean_relays(ev.relays),
            status: Some(GitStatus::Open),
            is_nostr: true,
        });
    }

    // 2. Check HTTP(S) URLs (case-insensitive scheme)
    let normalized = if token.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        format!("https://{}", &token[8..])
    } else if token.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        format!("http://{}", &token[7..])
    } else {
        return None;
    };

    let parsed = url::Url::parse(&normalized).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let clean_host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let segments: Vec<&str> = parsed
        .path()
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    // 2a. gitworkshop.dev routes (matching Staircase `GitWorkshopLinks.parse`)
    if clean_host == "gitworkshop.dev" {
        if segments.is_empty() {
            return None;
        }
        // Check for `/<route>/(issues|prs|proposals)/<ref>`
        if segments.len() >= 3 {
            let section = segments[segments.len() - 2].to_ascii_lowercase();
            if matches!(section.as_str(), "issues" | "prs" | "proposals") {
                let route_parts = &segments[..segments.len() - 2];
                let ref_text = strip_nostr_prefix(segments[segments.len() - 1]).to_ascii_lowercase();
                let mut hint_relays = Vec::new();
                let event_id = if is_hex64(&ref_text) {
                    ref_text
                } else if ref_text.starts_with("note1") {
                    decode_note(&ref_text)?
                } else if ref_text.starts_with("nevent1") {
                    let ev = EventRef::decode(&ref_text)?;
                    hint_relays.extend(ev.relays);
                    ev.id_hex
                } else {
                    return None;
                };
                let r = parse_gitworkshop_route(route_parts)?;
                hint_relays.extend(r.relays);
                let is_pr = section != "issues";
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: r.owner,
                    repo: r.repo,
                    kind: if is_pr {
                        GitLinkKind::PullRequest {
                            number_or_id: event_id.clone(),
                        }
                    } else {
                        GitLinkKind::Issue {
                            number_or_id: event_id.clone(),
                        }
                    },
                    event_id: Some(event_id),
                    relays: clean_relays(hint_relays),
                    status: Some(GitStatus::Open),
                    is_nostr: true,
                });
            }
        }
        // Repo route: must not contain issues/prs/proposals and first segment must look like an owner if >1 segment
        if segments
            .iter()
            .any(|s| matches!(s.to_ascii_lowercase().as_str(), "issues" | "prs" | "proposals"))
        {
            return None;
        }
        if segments.len() > 1 && !looks_like_owner(segments[0]) {
            return None;
        }
        let r = parse_gitworkshop_route(&segments)?;
        return Some(GitRef {
            url: normalized,
            host: clean_host,
            owner: r.owner,
            repo: r.repo,
            kind: GitLinkKind::Repository,
            event_id: None,
            relays: r.relays,
            status: None,
            is_nostr: true,
        });
    }

    // 2b. Standard Git forges (`github.com`, `gitlab.com`, `codeberg.org`, `code.relay.tools`, `sr.ht`, etc.)
    let is_known_git_host = matches!(
        clean_host.as_str(),
        "github.com"
            | "gitlab.com"
            | "codeberg.org"
            | "code.relay.tools"
            | "gitea.com"
            | "git.sr.ht"
    ) || clean_host.starts_with("git.")
        || clean_host.starts_with("code.");

    if segments.len() >= 2 {
        let owner = segments[0].to_string();
        let repo = segments[1].trim_end_matches(".git").to_string();
        let rest = &segments[2..];
        let tail = if rest.first() == Some(&"-") {
            &rest[1..]
        } else {
            rest
        };

        match tail {
            [] if is_known_git_host && !owner.starts_with('#') => {
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: Some(owner),
                    repo,
                    kind: GitLinkKind::Repository,
                    event_id: None,
                    relays: Vec::new(),
                    status: None,
                    is_nostr: false,
                });
            }
            ["issues", num, ..] if num.chars().all(|c| c.is_ascii_digit()) => {
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: Some(owner),
                    repo,
                    kind: GitLinkKind::Issue {
                        number_or_id: (*num).to_string(),
                    },
                    event_id: None,
                    relays: Vec::new(),
                    status: Some(GitStatus::Open),
                    is_nostr: false,
                });
            }
            ["pull" | "pulls" | "merge_requests", num, ..]
                if num.chars().all(|c| c.is_ascii_digit()) =>
            {
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: Some(owner),
                    repo,
                    kind: GitLinkKind::PullRequest {
                        number_or_id: (*num).to_string(),
                    },
                    event_id: None,
                    relays: Vec::new(),
                    status: Some(GitStatus::Open),
                    is_nostr: false,
                });
            }
            ["commit" | "commits", sha, ..] if is_git_sha(sha) => {
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: Some(owner),
                    repo,
                    kind: GitLinkKind::Commit {
                        sha: (*sha).to_string(),
                    },
                    event_id: None,
                    relays: Vec::new(),
                    status: None,
                    is_nostr: false,
                });
            }
            ["compare", spec, ..] if !spec.is_empty() => {
                return Some(GitRef {
                    url: normalized,
                    host: clean_host,
                    owner: Some(owner),
                    repo,
                    kind: GitLinkKind::Compare {
                        spec: (*spec).to_string(),
                    },
                    event_id: None,
                    relays: Vec::new(),
                    status: None,
                    is_nostr: false,
                });
            }
            _ => {}
        }
    }

    None
}

/// Extracts all Git / NIP-34 links from a message body in order, deduplicated, up to `GIT_LIST_MAX`.
pub fn extract_git_links(content: &str) -> Vec<(String, GitRef)> {
    let mut out: Vec<(String, GitRef)> = Vec::new();
    for raw in content.split_whitespace() {
        let clean = trim_token(raw);
        if clean.is_empty() {
            continue;
        }
        if let Some(git_ref) = parse_git_link(clean) {
            // Matching Staircase `gitWorkshopLinks`: a Nostr issue/PR without relay hints has nowhere to fetch from unless it's a web URL
            if !out.iter().any(|(t, r)| t == clean || r.url == git_ref.url) {
                out.push((clean.to_string(), git_ref));
                if out.len() >= GIT_LIST_MAX {
                    break;
                }
            }
        }
    }
    out
}

/// Returns true if a code block or raw text looks like a unified Git diff / patch.
pub fn is_unified_diff(lang_tag: &str, source: &str) -> bool {
    let tag = lang_tag.trim().to_ascii_lowercase();
    if tag == "diff" || tag == "patch" || tag == "git" || tag.ends_with(":diff") {
        return true;
    }
    if !tag.is_empty() {
        return false;
    }
    let has_diff_header = source.lines().any(|l| {
        l.starts_with("diff --git ")
            || l.starts_with("@@ -")
            || (l.starts_with("--- a/") && source.contains("+++ b/"))
    });
    if has_diff_header {
        return true;
    }
    let mut plus = 0usize;
    let mut minus = 0usize;
    for l in source.lines() {
        if l.starts_with("+ ") || (l.starts_with('+') && !l.starts_with("+++") && l.len() > 1) {
            plus += 1;
        } else if l.starts_with("- ")
            || (l.starts_with('-') && !l.starts_with("---") && !l.starts_with("- [") && l.len() > 1)
        {
            minus += 1;
        }
    }
    plus >= 1 && minus >= 1 && (plus + minus) >= 2
}

/// Normalizes a unified diff so `anthos_ui::CodeBlock::unified_diff(true)` highlights every `+` and `-`
/// line in green/red (including `+foo` without a space after `+`) while keeping `---`/`+++`/`@@` headers as context.
/// Also returns `(detected_filename, added_lines, removed_lines)`.
pub fn normalize_unified_diff(source: &str) -> (String, Option<String>, usize, usize) {
    let mut out_lines = Vec::new();
    let mut detected_file: Option<String> = None;
    let mut added = 0usize;
    let mut removed = 0usize;

    for raw in source.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(after_git) = line.strip_prefix("diff --git ") {
            if detected_file.is_none() {
                if let Some(b_part) = after_git.split_whitespace().nth(1) {
                    detected_file = Some(b_part.strip_prefix("b/").unwrap_or(b_part).to_string());
                }
            }
            out_lines.push(format!("  {line}"));
        } else if let Some(b_file) = line.strip_prefix("+++ b/") {
            if detected_file.is_none() {
                detected_file = Some(b_file.trim().to_string());
            }
            out_lines.push(format!("  {line}"));
        } else if line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("@@ ")
            || line.starts_with("index ")
        {
            out_lines.push(format!("  {line}"));
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
            let rest = line
                .strip_prefix("+ ")
                .filter(|r| !r.starts_with(' '))
                .unwrap_or(&line[1..]);
            out_lines.push(format!("+ {rest}"));
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
            let rest = line
                .strip_prefix("- ")
                .filter(|r| !r.starts_with(' '))
                .unwrap_or(&line[1..]);
            out_lines.push(format!("- {rest}"));
        } else if let Some(rest) = line.strip_prefix(' ') {
            out_lines.push(format!("  {rest}"));
        } else {
            out_lines.push(format!("  {line}"));
        }
    }

    (out_lines.join("\n"), detected_file, added, removed)
}

/// Parsed metadata from a raw `commit <sha>` (`git show` / `git log`) header in a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommitHeader {
    pub sha: String,
    pub author: Option<String>,
    pub date: Option<String>,
    pub subject: Option<String>,
}

/// Detects a `commit <7..64-hex-sha>` header block at the top of a message or code snippet.
pub fn parse_commit_header(text: &str) -> Option<ParsedCommitHeader> {
    let mut lines = text.lines().map(str::trim);
    let first = lines.next()?;
    let sha_part = first.strip_prefix("commit ")?.trim();
    let sha = sha_part.split_whitespace().next()?;
    if !is_git_sha(sha) {
        return None;
    }
    let mut author = None;
    let mut date = None;
    let mut subject = None;
    for l in lines.take(8) {
        if let Some(a) = l.strip_prefix("Author:") {
            author = Some(a.trim().to_string());
        } else if let Some(d) = l.strip_prefix("Date:") {
            date = Some(d.trim().to_string());
        } else if !l.is_empty()
            && !l.starts_with("Merge:")
            && !l.starts_with("diff --git")
            && subject.is_none()
        {
            subject = Some(l.to_string());
        }
    }
    Some(ParsedCommitHeader {
        sha: sha.to_string(),
        author,
        date,
        subject,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSON: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";

    #[test]
    fn parses_gitworkshop_repo_issue_and_pr_links() {
        let npub = bech32::encode_npub(PERSON).unwrap();
        let repo_url = format!("https://gitworkshop.dev/{npub}/cordn.feeds.relay.tools/staircase");
        let parsed_repo = parse_git_link(&repo_url).unwrap();
        assert!(parsed_repo.is_repo());
        assert_eq!(parsed_repo.owner.as_deref(), Some(PERSON));
        assert_eq!(parsed_repo.repo, "staircase");
        assert_eq!(parsed_repo.relays, vec!["wss://cordn.feeds.relay.tools"]);

        let ev_id = "ab".repeat(32);
        let nevent = EventRef {
            id_hex: ev_id.clone(),
            relays: vec!["wss://relay.contextvm.org".into()],
            author_hex: Some(PERSON.into()),
            kind: Some(KIND_ISSUE),
        }
        .encode()
        .unwrap();
        let issue_url = format!("{repo_url}/issues/{nevent}");
        let parsed_issue = parse_git_link(&issue_url).unwrap();
        assert!(parsed_issue.is_issue());
        assert_eq!(parsed_issue.event_id.as_deref(), Some(ev_id.as_str()));
        assert_eq!(parsed_issue.short_ref().as_deref(), Some("abababab"));

        let pr_url = format!("{repo_url}/prs/{nevent}");
        let parsed_pr = parse_git_link(&pr_url).unwrap();
        assert!(parsed_pr.is_pr());
    }

    #[test]
    fn parses_forge_links_and_backtick_wrapped_links() {
        let gh_issue = parse_git_link("`https://github.com/opensauce/staircase/issues/42`.").unwrap();
        assert!(gh_issue.is_issue());
        assert_eq!(gh_issue.repo_display(), "opensauce/staircase");
        assert_eq!(gh_issue.short_ref().as_deref(), Some("#42"));

        let relay_pr =
            parse_git_link("Https://code.relay.tools/opensauce/staircase/pulls/108").unwrap();
        assert!(relay_pr.is_pr());
        assert_eq!(relay_pr.short_ref().as_deref(), Some("#108"));

        let commit =
            parse_git_link("https://code.relay.tools/opensauce/staircase/commit/b91590143adce5")
                .unwrap();
        assert!(commit.is_commit());
        assert_eq!(commit.short_ref().as_deref(), Some("b9159014"));
    }

    #[test]
    fn normalizes_unified_diffs_and_counts_stats() {
        let raw = "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    println!(\"old\");\n+    println!(\"new\");\n }";
        assert!(is_unified_diff("", raw));
        let (norm, file, added, removed) = normalize_unified_diff(raw);
        assert_eq!(file.as_deref(), Some("src/main.rs"));
        assert_eq!(added, 1);
        assert_eq!(removed, 1);
        assert!(norm.contains("\n-     println!(\"old\");\n+     println!(\"new\");\n"));
    }
}
