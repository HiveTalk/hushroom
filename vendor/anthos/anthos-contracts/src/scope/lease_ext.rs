//! Command-pattern, MCP-server, and delta-escalation helpers on [`TrajectoryLease`].

use super::command_patterns::{check_command_against_patterns, split_shell_pipeline};
use super::lease::{is_protected_git_rel_path, LeaseViolation, TrajectoryLease};
use super::AgentScopeMask;

impl TrajectoryLease {
    /// Validates a secondary mutating destination path (such as `to` on `move_path` or `copy_path`)
    /// against `.git` protection and `scoped_path_prefixes`.
    pub fn check_secondary_mutating_path(
        &self,
        tool: &str,
        dest_rel_path: &str,
    ) -> Result<(), LeaseViolation> {
        let trimmed = dest_rel_path.trim();
        if trimmed.is_empty() || trimmed == "." {
            return Ok(());
        }
        if is_protected_git_rel_path(trimmed) {
            return Err(LeaseViolation::ProtectedGitPath {
                rel_path: dest_rel_path.to_string(),
            });
        }
        if !self.covers_path(trimmed) {
            return Err(LeaseViolation::PathDrift {
                tool: tool.to_string(),
                rel_path: dest_rel_path.to_string(),
                allowed_prefixes: self.scoped_path_prefixes.clone(),
            });
        }
        Ok(())
    }
    /// Validates a shell command string against subshell/destructive-flag guards and (when
    /// `allowed_command_patterns` is non-empty) enforces that every pipeline segment matches an
    /// approved command pattern.
    pub fn check_terminal_command(&self, command: &str) -> Result<(), LeaseViolation> {
        if self.allowed_command_patterns.is_empty() {
            // Even when command patterns are unrestricted, block subshell command-substitution
            // smuggling and destructive `git reset --hard` / `rm -rf /` flags under leased turns!
            if let Err(err) = split_shell_pipeline(command) {
                return Err(LeaseViolation::CommandPatternDenied {
                    command: command.to_string(),
                    required_pattern: command.trim().to_string(),
                    reason: err.to_string(),
                });
            }
            if let Err(err) = super::command_patterns::extract_command_patterns(command) {
                if matches!(
                    err,
                    super::command_patterns::CommandPatternError::DestructiveCommand { .. }
                ) {
                    return Err(LeaseViolation::CommandPatternDenied {
                        command: command.to_string(),
                        required_pattern: command.trim().to_string(),
                        reason: err.to_string(),
                    });
                }
            }
            return Ok(());
        }

        check_command_against_patterns(command, &self.allowed_command_patterns).map_err(
            |(req_pat, reason)| LeaseViolation::CommandPatternDenied {
                command: command.to_string(),
                required_pattern: req_pat,
                reason,
            },
        )
    }

    /// Validates an MCP tool invocation (`mcp_list_tools` / `mcp_call` / `mcp:<server>:<tool>`).
    ///
    /// - `mcp_list_tools` requires `FS_READ` and (if `allowed_mcp_servers` is non-empty and a
    ///   specific `server` filter is requested) server membership.
    /// - `mcp_call` requires either `PROC_EXEC` (`allow_proc_exec`) OR explicit membership of
    ///   `server` inside `allowed_mcp_servers`.
    pub fn check_mcp_call(&self, server: Option<&str>, is_call: bool) -> Result<(), LeaseViolation> {
        let eff = self.effective_scope();
        if let Some(srv) = server.map(str::trim).filter(|s| !s.is_empty()) {
            let explicitly_listed = self
                .allowed_mcp_servers
                .iter()
                .any(|a| a.eq_ignore_ascii_case(srv) || a == "*");
            if !self.allowed_mcp_servers.is_empty() && !explicitly_listed {
                return Err(LeaseViolation::McpServerDenied {
                    server: srv.to_string(),
                    allowed_servers: self.allowed_mcp_servers.clone(),
                });
            }
            if is_call && !eff.contains(AgentScopeMask::PROC_EXEC) && !explicitly_listed {
                return Err(LeaseViolation::McpServerDenied {
                    server: srv.to_string(),
                    allowed_servers: self.allowed_mcp_servers.clone(),
                });
            }
        } else if is_call && !eff.contains(AgentScopeMask::PROC_EXEC) {
            return Err(LeaseViolation::ScopeDenied {
                tool: "mcp_call".into(),
                required_tag: "proc:exec".into(),
            });
        }
        Ok(())
    }

    /// Widens this [`TrajectoryLease`] by the minimum capability/path/pattern/server delta needed
    /// to resolve `violation` (used when an operator clicks `Allow Session` in `HitlLedger`).
    pub fn grant_escalation_delta(&mut self, violation: &LeaseViolation) {
        match violation {
            LeaseViolation::UnapprovedLease => {
                self.approved_by_user = true;
            }
            LeaseViolation::ScopeDenied { required_tag, .. } => {
                if required_tag == "proc:exec" {
                    self.allow_proc_exec = true;
                    self.scope = AgentScopeMask(self.scope.0 | AgentScopeMask::PROC_EXEC);
                } else {
                    for &(bit, tag, _) in &AgentScopeMask::ALL_SPECS {
                        if tag == required_tag {
                            self.scope = AgentScopeMask(self.scope.0 | bit);
                        }
                    }
                }
            }
            LeaseViolation::SkillDrift { skill } => {
                if !self
                    .allowed_skills
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(skill))
                {
                    self.allowed_skills.push(skill.clone());
                }
            }
            LeaseViolation::PathDrift { rel_path, .. } => {
                let norm = rel_path.replace('\\', "/");
                let prefix = match norm.rfind('/') {
                    Some(idx) if idx > 0 => format!("{}/**", &norm[..idx]),
                    _ => norm,
                };
                if !self.scoped_path_prefixes.contains(&prefix) {
                    self.scoped_path_prefixes.push(prefix);
                }
            }
            LeaseViolation::CommandPatternDenied {
                required_pattern, ..
            } => {
                self.allow_proc_exec = true;
                self.scope = AgentScopeMask(self.scope.0 | AgentScopeMask::PROC_EXEC);
                if !self.allowed_command_patterns.contains(required_pattern) {
                    self.allowed_command_patterns.push(required_pattern.clone());
                }
            }
            LeaseViolation::McpServerDenied { server, .. } => {
                if !self
                    .allowed_mcp_servers
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(server))
                {
                    self.allowed_mcp_servers.push(server.clone());
                }
            }
            LeaseViolation::BudgetExceeded { .. } => {
                if let Some(ref mut n) = self.max_tool_calls {
                    *n = n.saturating_add(8);
                }
                if let Some(ref mut ms) = self.max_wall_ms {
                    *ms = ms.saturating_add(60_000);
                }
            }
            LeaseViolation::ProtectedGitPath { .. } => {
                // Protected `.git/` writes are never granted even on escalation.
            }
        }
    }
}
