//! Runtime-enforced Pre-Prompt [`TrajectoryLease`], [`LeaseViolation`] delta escalation, and
//! `.git` / `.git/hooks` write protection (`anthos-contracts::scope::lease`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::glob::glob_matches;

use super::{AgentScopeMask, TrustPosture};

/// Returns `true` when `rel_path` resolves to `.git` or anything inside a `.git/` directory
/// (including `.git/hooks/**`, `.git/config`, or nested submodule `.git/**`), which agents
/// must never write or stage modifications into.
pub fn is_protected_git_rel_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let trimmed = norm.trim().trim_start_matches("./").trim_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    trimmed
        .split('/')
        .any(|seg| seg.eq_ignore_ascii_case(".git"))
}

/// Structured runtime violation returned when a tool call drifts outside an active [`TrajectoryLease`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeaseViolation {
    UnapprovedLease,
    ScopeDenied {
        tool: String,
        required_tag: String,
    },
    SkillDrift {
        skill: String,
    },
    PathDrift {
        tool: String,
        rel_path: String,
        allowed_prefixes: Vec<String>,
    },
    ProtectedGitPath {
        rel_path: String,
    },
    CommandPatternDenied {
        command: String,
        required_pattern: String,
        reason: String,
    },
    McpServerDenied {
        server: String,
        allowed_servers: Vec<String>,
    },
    BudgetExceeded {
        reason: String,
    },
}

impl fmt::Display for LeaseViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnapprovedLease => write!(
                f,
                "TrajectoryLease has not been approved by the operator yet."
            ),
            Self::ScopeDenied { tool, required_tag } => write!(
                f,
                "TrajectoryLease denied `{tool}` (missing `{required_tag}` grant; request delta escalation)."
            ),
            Self::SkillDrift { skill } => write!(
                f,
                "TrajectoryLease drift: skill `{skill}` is outside leased skills; request delta escalation."
            ),
            Self::PathDrift {
                tool,
                rel_path,
                allowed_prefixes,
            } => write!(
                f,
                "TrajectoryLease drift: `{tool}` targeted `{rel_path}`, outside leased path prefixes {:?}; request delta escalation.",
                allowed_prefixes
            ),
            Self::ProtectedGitPath { rel_path } => write!(
                f,
                "Protected Git metadata path `{rel_path}`: writing inside `.git/` or `.git/hooks/` is forbidden."
            ),
            Self::CommandPatternDenied {
                required_pattern,
                reason,
                ..
            } => write!(
                f,
                "TrajectoryLease command gate blocked `{required_pattern}` ({reason}); request delta escalation."
            ),
            Self::McpServerDenied {
                server,
                allowed_servers,
            } => write!(
                f,
                "TrajectoryLease denied MCP server `{server}` (leased servers: {allowed_servers:?}); request delta escalation."
            ),
            Self::BudgetExceeded { reason } => write!(f, "TrajectoryLease budget exceeded: {reason}"),
        }
    }
}

/// Pre-prompt capability lease proposed before a turn starts, allowing 1-click batch approval of
/// tools, skills, path prefixes, process execution, and step/wall-time budgets with structured
/// delta-escalation diagnostics on drift.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrajectoryLease {
    pub scope: AgentScopeMask,
    #[serde(default)]
    pub allowed_skills: Vec<String>,
    #[serde(default)]
    pub scoped_path_prefixes: Vec<String>,
    #[serde(default)]
    pub approved_by_user: bool,
    #[serde(default)]
    pub allow_proc_exec: bool,
    #[serde(default)]
    pub allowed_command_patterns: Vec<String>,
    #[serde(default)]
    pub allowed_mcp_servers: Vec<String>,
    #[serde(default)]
    pub max_tool_calls: Option<u32>,
    #[serde(default)]
    pub max_wall_ms: Option<u64>,
}

impl TrajectoryLease {
    /// Creates an approved lease over `scope` with unrestricted workspace paths and default budgets.
    pub fn approved(scope: AgentScopeMask) -> Self {
        Self {
            allow_proc_exec: scope.contains(AgentScopeMask::PROC_EXEC),
            scope: scope.sanitized(),
            allowed_skills: Vec::new(),
            scoped_path_prefixes: Vec::new(),
            approved_by_user: true,
            allowed_command_patterns: Vec::new(),
            allowed_mcp_servers: Vec::new(),
            max_tool_calls: None,
            max_wall_ms: None,
        }
    }

    /// Effective capability mask for this lease (unioning [`AgentScopeMask::PROC_EXEC`] when
    /// `allow_proc_exec` was explicitly granted on the lease).
    pub fn effective_scope(&self) -> AgentScopeMask {
        let mut mask = self.scope.sanitized();
        if self.allow_proc_exec {
            mask = AgentScopeMask(mask.0 | AgentScopeMask::PROC_EXEC);
        }
        mask
    }

    /// Checks whether `rel_path` falls within `scoped_path_prefixes` (empty list = entire workspace).
    pub fn covers_path(&self, rel_path: &str) -> bool {
        if self.scoped_path_prefixes.is_empty() {
            return true;
        }
        let norm = rel_path.replace('\\', "/");
        let norm = norm.trim().trim_start_matches("./").trim_start_matches('/');
        self.scoped_path_prefixes.iter().any(|prefix| {
            let p = prefix.replace('\\', "/");
            let p_clean = p.trim().trim_start_matches("./").trim_start_matches('/');
            if p_clean.contains('*') || p_clean.contains('?') {
                let dir_prefix = p_clean.trim_end_matches("/**").trim_end_matches('/');
                glob_matches(p_clean, norm)
                    || norm == dir_prefix
                    || norm.starts_with(&format!("{dir_prefix}/"))
            } else {
                let dir_prefix = p_clean.trim_end_matches('/');
                norm == dir_prefix || norm.starts_with(&format!("{dir_prefix}/"))
            }
        })
    }

    /// Validates a candidate tool invocation against this lease's approval state, step/wall budgets,
    /// `.git` protection, path prefixes, skill allowlist, and capability bits.
    pub fn check_tool_call(
        &self,
        tool: &str,
        target_rel_path: Option<&str>,
        skill_name: Option<&str>,
        steps_taken: u32,
        elapsed_ms: u64,
    ) -> Result<(), LeaseViolation> {
        if !self.approved_by_user {
            return Err(LeaseViolation::UnapprovedLease);
        }
        if let Some(max_calls) = self.max_tool_calls
            && steps_taken >= max_calls
        {
            return Err(LeaseViolation::BudgetExceeded {
                reason: format!("reached max_tool_calls limit ({max_calls})"),
            });
        }
        if let Some(max_ms) = self.max_wall_ms
            && elapsed_ms > max_ms
        {
            return Err(LeaseViolation::BudgetExceeded {
                reason: format!("exceeded max_wall_ms limit ({max_ms}ms)"),
            });
        }

        let is_mutating_fs = matches!(
            tool,
            "write"
                | "write_file"
                | "edit"
                | "edit_file"
                | "save_skill"
                | "write_skill"
                | "upsert_skill"
                | "rename_symbol"
                | "apply_code_action"
                | "structural_replace"
                | "create_dir"
                | "move_path"
                | "copy_path"
                | "delete_path"
                | "restore_file_from_disk"
        );
        if let Some(rel) = target_rel_path
            && !rel.trim().is_empty()
            && rel.trim() != "."
        {
            if is_mutating_fs && is_protected_git_rel_path(rel) {
                return Err(LeaseViolation::ProtectedGitPath {
                    rel_path: rel.to_string(),
                });
            }
            if is_mutating_fs && !self.covers_path(rel) {
                return Err(LeaseViolation::PathDrift {
                    tool: tool.to_string(),
                    rel_path: rel.to_string(),
                    allowed_prefixes: self.scoped_path_prefixes.clone(),
                });
            }
        }

        if tool == "load_skill"
            && !self.allowed_skills.is_empty()
            && let Some(sk) = skill_name
            && !sk.trim().is_empty()
            && !self
                .allowed_skills
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(sk.trim()))
        {
            return Err(LeaseViolation::SkillDrift {
                skill: sk.trim().to_string(),
            });
        }

        let eff = self.effective_scope();
        let posture = TrustPosture::from_mask(eff);
        match tool {
            "terminal"
            | "run_command"
            | "bash"
            | "run_task"
            | "dap_launch"
            | "dap_set_breakpoints"
            | "dap_continue_or_step"
            | "dap_stack_and_locals"
            | "dap_evaluate"
            | "spawn_acp_agent"
                if !eff.contains(AgentScopeMask::PROC_EXEC)
                    || (tool == "spawn_acp_agent" && !self.allow_proc_exec) =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "proc:exec".into(),
                })
            }
            "list_dir"
            | "ls"
            | "list_files"
            | "read"
            | "read_file"
            | "grep"
            | "find_path"
            | "symbols"
            | "outline"
            | "document_symbols"
            | "diagnostics"
            | "get_code_actions"
            | "code_actions"
            | "go_to_definition"
            | "goto_definition"
            | "find_references"
            | "references"
            | "structural_search"
            | "diff_working_tree"
            | "mcp_list_tools"
            | "list_agents_and_models"
                if !eff.contains(AgentScopeMask::FS_READ) =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "fs:read".into(),
                })
            }
            "rename_symbol" | "apply_code_action" | "structural_replace"
                if !eff.contains(AgentScopeMask::FS_READ) =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "fs:read".into(),
                })
            }
            _ if is_mutating_fs
                && !eff.contains(AgentScopeMask::FS_WRITE)
                && !posture.stages_writes() =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "fs:write".into(),
                })
            }
            "delegate_swarm" | "spawn_agent" | "spawn_acp_agent"
                if !eff.contains(AgentScopeMask::DELEGATE_SWARM) => {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "swarm:delegate".into(),
                })
            }
            "obscura_fetch" if !eff.contains(AgentScopeMask::OBSCURA_WEB) => {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "obscura:web".into(),
                })
            }
            "mercury_query" if !eff.contains(AgentScopeMask::MERCURY_NOSTR) => {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "mercury:nostr".into(),
                })
            }
            "sparq_query"
                if !eff.contains(AgentScopeMask::SPARQ_RDF)
                    && !eff.contains(AgentScopeMask::BRAIN_DATALOG) =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "sparq:rdf".into(),
                })
            }
            "note_search" | "note_read" | "note_query"
                if !eff.contains(AgentScopeMask::NOTES_READ) =>
            {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "notes:read".into(),
                })
            }
            "note_write" if !eff.contains(AgentScopeMask::NOTES_WRITE) => {
                Err(LeaseViolation::ScopeDenied {
                    tool: tool.to_string(),
                    required_tag: "notes:write".into(),
                })
            }
            _ => Ok(()),
        }
    }
}
