//! Multi-project scope registry (`anthos-contracts::project`).
//!
//! Maps internal Anthos sub-apps (which share `anthos/.git` via `path_globs`) and external
//! sibling `.git` repositories (`repo_path`) onto canonical [`ScopeId`] boundaries shared by
//! project memory (`anthos-memory`) and git-native issue tracking (`anthos-issues`).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::glob::{glob_matches, glob_specificity, normalize_rel_path};

/// Canonical recall and issue-ownership scope identifier (e.g. `"anthos"`, `"finance"`, `"rebuzz"`).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ScopeId(pub String);

impl ScopeId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ScopeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ScopeId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for ScopeId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// Distinguishes sub-apps inside the primary workspace repo from standalone `.git` repositories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectKind {
    /// Shares the host repository (`repo_path == "."`) and partitions files via `path_globs`.
    #[default]
    Internal,
    /// Standalone `.git` repository at `repo_path` (e.g. `"../reBuzz"`, `"../Strata"`).
    ExternalRepo,
}

/// Registered application or sibling repository managed by Anthos.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ScopeId,
    pub name: String,
    pub kind: ProjectKind,
    pub repo_path: String,
    pub path_globs: Vec<String>,
    pub issue_prefix: String,
    pub summary: String,
}

impl Project {
    /// Resolves this project's Git repository root relative to `anthos_root`.
    pub fn resolve_repo_root(&self, anthos_root: &Path) -> PathBuf {
        let p = Path::new(&self.repo_path);
        if p.is_absolute() {
            p.to_path_buf()
        } else if self.repo_path == "." || self.repo_path.is_empty() {
            anthos_root.to_path_buf()
        } else {
            anthos_root.join(p)
        }
    }

    /// True if this project scopes to a subset of its repository rather than the whole tree.
    pub fn has_scoped_paths(&self) -> bool {
        !self.path_globs.is_empty() && !self.path_globs.iter().any(|g| g == "**" || g == "*")
    }

    /// Returns the highest-specificity match score across `path_globs` for `rel_path`, if any.
    pub fn match_score(&self, rel_path: &str) -> Option<usize> {
        let norm = normalize_rel_path(rel_path);
        self.path_globs
            .iter()
            .filter(|glob| glob_matches(glob, &norm))
            .map(|glob| glob_specificity(glob))
            .max()
    }

    pub fn matches_path(&self, rel_path: &str) -> bool {
        if !self.has_scoped_paths() {
            return true;
        }
        self.match_score(rel_path).is_some()
    }
}

/// Workspace-wide registry of internal Anthos apps and external `.git` projects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRegistry {
    pub projects: Vec<Project>,
}

impl ProjectRegistry {
    /// Canonical internal scopes for Anthos and its sub-apps (§7 of the project-memory design).
    pub fn anthos_default() -> Self {
        Self {
            projects: vec![
                Project {
                    id: ScopeId::new("anthos"),
                    name: "Anthos Core".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["crates/**".into(), "apps/harness/src/workspace/**".into(), "apps/harness/src/workbench/**".into(), "apps/harness/src/domains/forge/**".into(), "apps/harness/src/domains/studio*".into(), "apps/harness/src/main.rs".into(), "Cargo.toml".into()],
                    issue_prefix: "ANT".into(),
                    summary: "Pure-Rust GPUI engine, workstation shell, memory, and developer tools.".into(),
                },
                Project {
                    id: ScopeId::new("notes"),
                    name: "Anthos Notes (Logseq)".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["crates/anthos-graph/**".into(), "crates/anthos-graph-*/**".into(), "apps/harness/src/domains/brain/**".into(), "apps/harness/src/workspace/notes_section.rs".into()],
                    issue_prefix: "NTE".into(),
                    summary: "Logseq DB-model knowledge graph, outliner, queries, and whiteboards.".into(),
                },
                Project {
                    id: ScopeId::new("handbook"),
                    name: "Component Handbook".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["apps/handbook/**".into()],
                    issue_prefix: "HBK".into(),
                    summary: "Interactive component theater and design-system gallery.".into(),
                },
                Project {
                    id: ScopeId::new("rebuzz"),
                    name: "reBuzz Comms".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["apps/harness/src/domains/relay/**".into(), "apps/harness/src/domains/mesh/**".into(), "apps/harness/src/bin/rebuzz.rs".into()],
                    issue_prefix: "RBZ".into(),
                    summary: "Multiplayer Nostr relay rooms, RFC channels, and cross-app delegation.".into(),
                },
                Project {
                    id: ScopeId::new("agent-studio"),
                    name: "Agent Studio".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["apps/harness/src/agent_studio/**".into(), "apps/harness/src/domains/workflows/**".into(), "apps/harness/src/bin/agent_studio.rs".into()],
                    issue_prefix: "AST".into(),
                    summary: "Workflow DAG playbooks, SKILL.md playground, traces, and evals.".into(),
                },
                Project {
                    id: ScopeId::new("finance"),
                    name: "Anthos Finance".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec!["apps/harness/src/finance/**".into(), "apps/harness/src/bin/finance.rs".into(), "crates/anthos-ui-verticals/src/finance*".into()],
                    issue_prefix: "FIN".into(),
                    summary: "High-frequency candlestick charts, technical indicators, and order-book terminal.".into(),
                },
                Project {
                    id: ScopeId::new("ecosystem"),
                    name: "Ecosystem & Infra".into(),
                    kind: ProjectKind::Internal,
                    repo_path: ".".into(),
                    path_globs: vec![".github/**".into(), "scripts/**".into(), "docs/**".into()],
                    issue_prefix: "ECO".into(),
                    summary: "Cross-cutting releases, packaging, and workspace infrastructure.".into(),
                },
            ],
        }
    }

    /// Builds [`Self::anthos_default`] and appends known ecosystem repositories present on disk
    /// (`hyphae`, `griffin-rs`, `umbra`, `staircase`, `anthos-android`, `citadel-signer`,
    /// `ecosystem-hub`, `pipewire-mixer`, `chess`, plus `mycelium-android`).
    pub fn ecosystem_default(anthos_root: &Path) -> Self {
        let mut reg = Self::anthos_default();
        let known = [
            ("hyphae", "Hyphae PKB", "../hyphae", "HYP", "Standalone Logseq DB-graph outliner & Excalidraw whiteboard app."),
            ("griffin-rs", "Griffin-rs", "../griffin-rs", "GRF", "Phoenix-in-Rust web server, Nostr relay (griffin-mercury), DeltaDB & OpenMLS."),
            ("umbra", "Umbra", "../umbra", "UMB", "Desktop Cordn MLS + ContextVM + LiveKit E2EE chat/voice client."),
            ("umbra-android", "Umbra Android", "../umbra-android", "UMBA", "Android-native pure-Rust Cordn MLS + NIP-17 messaging client on Anthos Skia DisplayList."),
            ("staircase", "Staircase (Ref)", "../staircase", "STR", "Kotlin Multiplatform Cordn MLS client reference."),
            ("anthos-android", "Anthos Mobile", "../anthos-android", "AND", "Pure-Rust Skia DisplayList UI showcase & Jetpack Compose M3 host."),
            ("citadel-signer", "Citadel Signer", "../citadel-signer", "CTD", "Offline Android NIP-55 Nostr & Taproot hardware signer on anthos-mobile Skia primitives."),
            ("ecosystem-hub", "Ecosystem Hub", "../ecosystem-hub", "ECOH", "Cross-repo Feature Matrix, rolling Board, Lineage & Legacy Issues viewer."),
            ("pipewire-mixer", "MixForge (Audio Infra)", "../pipewire-mixer", "PWM", "Experimental virtual audio console, PipeWire/WASAPI/VBAN DSP & reusable mixer UI components."),
            ("chess", "Anthos Chess", "../chess", "CHS", "Playable MIT chess engine, GPUI Staunton board & drop-in Umbra Chess Activity."),
        ];
        for (id, name, rel_path, prefix, summary) in known {
            let candidate = anthos_root.join(rel_path);
            if candidate.exists() && reg.get_str(id).is_none() {
                reg.projects.push(Project {
                    id: ScopeId::new(id),
                    name: name.into(),
                    kind: ProjectKind::ExternalRepo,
                    repo_path: rel_path.into(),
                    path_globs: vec!["**".into()],
                    issue_prefix: prefix.into(),
                    summary: summary.into(),
                });
            }
        }
        // Honor live in-place Mycelium Android workspace when not yet migrated into repos/.
        let myce_candidates = [
            ("../mycelium-android", anthos_root.join("../mycelium-android")),
            ("../../AI 2026 Master/mycelium-android", anthos_root.join("../../AI 2026 Master/mycelium-android")),
            ("../../../AI 2026 Master/mycelium-android", anthos_root.join("../../../AI 2026 Master/mycelium-android")),
            ("X:/AI 2026 Master/mycelium-android", PathBuf::from("X:/AI 2026 Master/mycelium-android")),
        ];
        if let Some((repo_str, _)) = myce_candidates.into_iter().find(|(_, p)| p.exists()) {
            reg.projects.push(Project {
                id: ScopeId::new("mycelium-android"),
                name: "Mycelium Android".into(),
                kind: ProjectKind::ExternalRepo,
                repo_path: repo_str.into(),
                path_globs: vec!["**".into()],
                issue_prefix: "MYC".into(),
                summary: "Native Android Nostr client (cybin + Kotlin M3) + pure-Rust mycelium-* core.".into(),
            });
        }
        reg
    }

    /// Builds [`Self::anthos_default`] and appends only sibling `.git` repositories explicitly opted
    /// into via `ANTHOS_EXTERNAL_REPOS` (comma/semicolon-separated folder names).
    pub fn discover_with_siblings(anthos_root: &Path) -> Self {
        let opted_raw = std::env::var("ANTHOS_EXTERNAL_REPOS").unwrap_or_default();
        if opted_raw.trim().is_empty() {
            return Self::ecosystem_default(anthos_root);
        }
        let opted: Vec<&str> = opted_raw
            .split([',', ';'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        Self::with_opted_in_siblings(anthos_root, &opted)
    }

    /// Builds [`Self::anthos_default`] and appends explicitly opted-in sibling `.git` repositories.
    pub fn with_opted_in_siblings(anthos_root: &Path, opted_in: &[&str]) -> Self {
        let mut reg = Self::anthos_default();
        if opted_in.is_empty() {
            return reg;
        }
        let Some(parent) = anthos_root.parent() else {
            return reg;
        };
        let self_dir_name = anthos_root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("anthos");

        let Ok(entries) = fs::read_dir(parent) else {
            return reg;
        };
        let mut siblings: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if !path.is_dir()
                    || name.starts_with('.')
                    || name.eq_ignore_ascii_case(self_dir_name)
                    || !opted_in.iter().any(|opt| opt.eq_ignore_ascii_case(&name))
                    || !path.join(".git").exists()
                {
                    return None;
                }
                Some((name, path))
            })
            .collect();
        siblings.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

        for (dir_name, _) in siblings {
            let mut slug = slugify_scope(&dir_name);
            if reg.get_str(&slug).is_some() {
                slug = format!("{slug}-repo");
            }
            let prefix = derive_issue_prefix(&dir_name);
            reg.projects.push(Project {
                id: ScopeId::new(slug),
                name: dir_name.clone(),
                kind: ProjectKind::ExternalRepo,
                repo_path: format!("../{dir_name}"),
                path_globs: vec!["**".into()],
                issue_prefix: prefix,
                summary: format!("External Git repository (`../{dir_name}`)."),
            });
        }
        reg
    }

    pub fn get(&self, id: &ScopeId) -> Option<&Project> {
        self.projects.iter().find(|p| &p.id == id)
    }

    pub fn get_str(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id.as_str() == id)
    }

    pub fn internal_projects(&self) -> impl Iterator<Item = &Project> {
        self.projects
            .iter()
            .filter(|p| p.kind == ProjectKind::Internal)
    }

    pub fn external_projects(&self) -> impl Iterator<Item = &Project> {
        self.projects
            .iter()
            .filter(|p| p.kind == ProjectKind::ExternalRepo)
    }

    /// Resolves any workspace-relative or sibling path to its owning [`ScopeId`].
    pub fn resolve_scope(&self, raw_path: &str) -> ScopeId {
        let norm = raw_path.replace('\\', "/");
        let trimmed = norm.trim().trim_start_matches("./").trim_start_matches('/');

        // 1. Check external sibling repositories (`../RepoName/...` or `RepoName/...`).
        for ext in self.external_projects() {
            let repo_clean = ext
                .repo_path
                .replace('\\', "/")
                .trim_start_matches("../")
                .trim_start_matches("./")
                .trim_matches('/')
                .to_string();
            if !repo_clean.is_empty() {
                let with_parent = format!("../{repo_clean}");
                if trimmed == with_parent
                    || trimmed.starts_with(&format!("{with_parent}/"))
                    || trimmed == repo_clean
                    || trimmed.starts_with(&format!("{repo_clean}/"))
                {
                    return ext.id.clone();
                }
            }
        }

        // 2. Match internal scopes by highest glob specificity.
        let clean = normalize_rel_path(trimmed);
        let mut best: Option<(usize, &ScopeId)> = None;
        for proj in self.internal_projects() {
            if let Some(score) = proj.match_score(&clean)
                && best.is_none_or(|(prev, _)| score > prev)
            {
                best = Some((score, &proj.id));
            }
        }
        if let Some((_, id)) = best {
            return id.clone();
        }

        ScopeId::new("anthos")
    }
}

fn slugify_scope(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn derive_issue_prefix(name: &str) -> String {
    let alpha: String = name
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(3)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if alpha.len() == 3 {
        alpha
    } else {
        format!("{alpha:X<3}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_internal_subproject_scopes_by_specificity() {
        let reg = ProjectRegistry::anthos_default();
        assert_eq!(reg.resolve_scope("crates/anthos-ui-verticals/src/finance_chart.rs"), ScopeId::new("finance"));
        assert_eq!(reg.resolve_scope("apps/harness/src/finance/views.rs"), ScopeId::new("finance"));
        assert_eq!(reg.resolve_scope("crates/anthos-ui/src/button.rs"), ScopeId::new("anthos"));
        assert_eq!(reg.resolve_scope("apps/harness/src/domains/relay/room_stream.rs"), ScopeId::new("rebuzz"));
        assert_eq!(reg.resolve_scope("apps/harness/src/agent_studio/playground_view.rs"), ScopeId::new("agent-studio"));
        assert_eq!(reg.resolve_scope("apps/handbook/src/pages/button.rs"), ScopeId::new("handbook"));
        assert_eq!(reg.resolve_scope("crates/anthos-graph/src/graph.rs"), ScopeId::new("notes"));
        assert_eq!(reg.resolve_scope("apps/harness/src/domains/brain/outliner/mod.rs"), ScopeId::new("notes"));
        assert_eq!(reg.resolve_scope("apps/harness/src/workspace/notes_section.rs"), ScopeId::new("notes"));
    }

    #[test]
    fn resolves_external_sibling_repositories() {
        let mut reg = ProjectRegistry::anthos_default();
        reg.projects.push(Project {
            id: ScopeId::new("strata"),
            name: "Strata".into(),
            kind: ProjectKind::ExternalRepo,
            repo_path: "../Strata".into(),
            path_globs: vec!["**".into()],
            issue_prefix: "STR".into(),
            summary: "Strata MoE runtime".into(),
        });
        assert_eq!(reg.resolve_scope("../Strata/crates/scheduler/src/lib.rs"), ScopeId::new("strata"));
        assert_eq!(reg.resolve_scope("Strata/Cargo.toml"), ScopeId::new("strata"));
    }
}
