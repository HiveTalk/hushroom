//! Anthos Agent Capability Bitmasks, Monotone Swarm Attenuation, [`TrustPosture`],
//! and Pre-Prompt [`TrajectoryLease`] Envelopes (`anthos-contracts::scope`, re-exported as `anthos-agent::scope`).

pub mod command_patterns;
mod facts;
mod lease;
mod lease_ext;

use anthos_graph::{CodecError, WireCodec};
use serde::{Deserialize, Serialize};

pub use command_patterns::{
    check_command_against_patterns, extract_command_patterns, split_shell_pipeline,
    CommandPatternError,
};
pub use facts::DomainFact;
pub use lease::{is_protected_git_rel_path, LeaseViolation, TrajectoryLease};

/// Runtime isolation profile assigned to an application surface or agent runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxProfile {
    RingComputeOnly,
    SeccompLandlock,
    BrokeredNetCompartment,
    ReadOnlySurface,
}

impl SandboxProfile {
    pub fn label(self) -> &'static str {
        match self {
            Self::RingComputeOnly => "compute-isolated",
            Self::SeccompLandlock => "workspace-scoped",
            Self::BrokeredNetCompartment => "brokered-network",
            Self::ReadOnlySurface => "read-only-surface",
        }
    }
}

/// Explicit capability grant (zero ambient authority).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Capability {
    LocalLlmLoopback(u16),
    McpStdio,
    ObscuraHeadless,
    MercuryEventStore,
    SparqKnowledgeGraph,
    SwarmDelegation,
    WorkspaceFsRead,
    WorkspaceFsWrite,
    WorkspaceProcExec,
    RelayWebSocket,
    NostrSchnorrSign,
    IrohQuicMesh,
    GpuComputePool,
}

impl Capability {
    pub fn badge_label(self) -> String {
        match self {
            Self::LocalLlmLoopback(port) => format!("loopback:{port}"),
            Self::McpStdio => "mcp:stdio".into(),
            Self::ObscuraHeadless => "obscura:web".into(),
            Self::MercuryEventStore => "mercury:nip01".into(),
            Self::SparqKnowledgeGraph => "sparq:sparql12".into(),
            Self::SwarmDelegation => "swarm:attenuated".into(),
            Self::WorkspaceFsRead => "fs:read".into(),
            Self::WorkspaceFsWrite => "fs:write".into(),
            Self::WorkspaceProcExec => "proc:exec".into(),
            Self::RelayWebSocket => "ws:relay".into(),
            Self::NostrSchnorrSign => "nostr:schnorr".into(),
            Self::IrohQuicMesh => "iroh:quic".into(),
            Self::GpuComputePool => "gpu:mesh".into(),
        }
    }
}

/// Fine-grained 11-bit per-agent capability bitmask enforced across tools & child swarms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AgentScopeMask(pub u16);

impl AgentScopeMask {
    pub const FS_READ: u16 = 1 << 0;
    pub const FS_WRITE: u16 = 1 << 1;
    pub const OBSCURA_WEB: u16 = 1 << 2;
    pub const MERCURY_NOSTR: u16 = 1 << 3;
    pub const BRAIN_DATALOG: u16 = 1 << 4;
    pub const SPARQ_RDF: u16 = 1 << 5;
    pub const WORKFLOW_DAG: u16 = 1 << 6;
    pub const DELEGATE_SWARM: u16 = 1 << 7;
    pub const GLOBAL_HONCHO_READ: u16 = 1 << 8;
    pub const GLOBAL_HONCHO_WRITE: u16 = 1 << 9;
    pub const PROC_EXEC: u16 = 1 << 10;
    pub const NOTES_READ: u16 = 1 << 11;
    pub const NOTES_WRITE: u16 = 1 << 12;

    pub const VALID_MASK: u16 = 0x1FFF;

    pub const ALL_SCOPED: Self = Self(Self::VALID_MASK);

    pub const DEFAULT_AGENT: Self = Self(
        Self::FS_READ
            | Self::FS_WRITE
            | Self::OBSCURA_WEB
            | Self::MERCURY_NOSTR
            | Self::BRAIN_DATALOG
            | Self::SPARQ_RDF
            | Self::WORKFLOW_DAG
            | Self::DELEGATE_SWARM
            | Self::GLOBAL_HONCHO_READ
            | Self::NOTES_READ
            | Self::NOTES_WRITE,
    );

    pub const READ_ONLY_SWARM: Self = Self(
        Self::FS_READ
            | Self::BRAIN_DATALOG
            | Self::SPARQ_RDF
            | Self::GLOBAL_HONCHO_READ
            | Self::NOTES_READ,
    );

    pub const ALL_SPECS: [(u16, &'static str, &'static str); 13] = [
        (Self::FS_READ, "fs:read", "Read workspace files"),
        (Self::FS_WRITE, "fs:write", "Write/edit workspace files"),
        (Self::OBSCURA_WEB, "obscura:web", "Headless web fetch"),
        (Self::MERCURY_NOSTR, "mercury:nostr", "Local Nostr event store"),
        (Self::BRAIN_DATALOG, "brain:datalog", "Logseq Graph & Whiteboard"),
        (Self::SPARQ_RDF, "sparq:rdf", "SPARQL 1.2 / OWL-RL / SHACL"),
        (Self::WORKFLOW_DAG, "workflow:dag", "Multi-model DAG pipelines"),
        (Self::DELEGATE_SWARM, "swarm:delegate", "Spawn attenuated child swarms"),
        (Self::GLOBAL_HONCHO_READ, "honcho:global-r", "Read Global Working Memory"),
        (Self::GLOBAL_HONCHO_WRITE, "honcho:global-w", "Write Global Working Memory"),
        (Self::PROC_EXEC, "proc:exec", "Execute bounded workspace commands"),
        (Self::NOTES_READ, "notes:read", "Search, read & query Notes graph"),
        (Self::NOTES_WRITE, "notes:write", "Create & update Notes blocks/properties"),
    ];

    pub const fn sanitized(self) -> Self {
        Self(self.0 & Self::VALID_MASK)
    }

    pub const fn contains(self, bit: u16) -> bool {
        (self.0 & bit) == bit
    }

    pub const fn with_toggled(self, bit: u16) -> Self {
        Self((self.0 ^ bit) & Self::VALID_MASK)
    }

    pub const MAX_DELEGATION_DEPTH: u8 = 2;

    /// Monotone capability attenuation (`child = parent & requested`), fail-closed.
    /// Child swarms never inherit `GLOBAL_HONCHO_WRITE` or `PROC_EXEC`.
    pub fn attenuate_for_child(self, requested: Self, parent_depth: u8) -> Result<Self, String> {
        let parent = self.sanitized();
        if !parent.contains(Self::DELEGATE_SWARM) {
            return Err("Parent agent lacks `swarm:delegate` permission in active scope.".into());
        }
        if parent_depth >= Self::MAX_DELEGATION_DEPTH {
            return Err(format!(
                "Swarm depth limit reached ({}).",
                Self::MAX_DELEGATION_DEPTH
            ));
        }
        let mut child =
            parent.0 & requested.sanitized().0 & !(Self::GLOBAL_HONCHO_WRITE | Self::PROC_EXEC);
        if parent_depth + 1 >= Self::MAX_DELEGATION_DEPTH {
            child &= !Self::DELEGATE_SWARM;
        }
        Ok(Self(child))
    }

    pub fn short_labels(self) -> Vec<&'static str> {
        Self::ALL_SPECS
            .iter()
            .filter_map(|(bit, tag, _)| self.contains(*bit).then_some(*tag))
            .collect()
    }
}

impl Default for AgentScopeMask {
    fn default() -> Self {
        Self::DEFAULT_AGENT
    }
}

impl WireCodec for AgentScopeMask {
    fn encode_to(&self, out: &mut Vec<u8>) {
        self.sanitized().0.encode_to(out);
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        Ok(Self(u16::decode_from(cursor)?).sanitized())
    }
}

/// Plain-English user-facing trust posture backed by [`AgentScopeMask`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustPosture {
    Observer,
    #[default]
    CoBuilder,
    Autonomous,
}

impl TrustPosture {
    pub const ALL: [Self; 3] = [Self::Observer, Self::CoBuilder, Self::Autonomous];

    pub fn label(self) -> &'static str {
        match self {
            Self::Observer => "Observer",
            Self::CoBuilder => "Co-Builder",
            Self::Autonomous => "Autonomous",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Observer => "Reads files, notes, and charts only — never modifies files or runs commands.",
            Self::CoBuilder => "Works uninterrupted and stages file edits as clean Apply / Undo diffs (no popups).",
            Self::Autonomous => "Applies edits and runs verification loops directly inside this workspace folder.",
        }
    }

    pub fn stages_writes(self) -> bool {
        matches!(self, Self::CoBuilder)
    }

    pub fn to_mask(self) -> AgentScopeMask {
        match self {
            Self::Observer => AgentScopeMask::READ_ONLY_SWARM,
            Self::CoBuilder => AgentScopeMask::DEFAULT_AGENT,
            Self::Autonomous => AgentScopeMask::ALL_SCOPED,
        }
    }

    pub fn from_mask(mask: AgentScopeMask) -> Self {
        let m = mask.sanitized();
        if !m.contains(AgentScopeMask::FS_WRITE) {
            Self::Observer
        } else if m.contains(AgentScopeMask::GLOBAL_HONCHO_WRITE)
            || m.contains(AgentScopeMask::PROC_EXEC)
        {
            Self::Autonomous
        } else {
            Self::CoBuilder
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attenuates_swarm_permissions_and_checks_trajectory_lease() {
        let parent = AgentScopeMask(
            AgentScopeMask::FS_READ
                | AgentScopeMask::BRAIN_DATALOG
                | AgentScopeMask::DELEGATE_SWARM
                | AgentScopeMask::GLOBAL_HONCHO_WRITE
                | AgentScopeMask::PROC_EXEC,
        );
        let child = parent
            .attenuate_for_child(AgentScopeMask::ALL_SCOPED, 0)
            .unwrap();
        assert!(child.contains(AgentScopeMask::FS_READ));
        assert!(!child.contains(AgentScopeMask::FS_WRITE));
        assert!(!child.contains(AgentScopeMask::GLOBAL_HONCHO_WRITE));
        assert!(!child.contains(AgentScopeMask::PROC_EXEC));

        let lease = TrajectoryLease {
            scope: AgentScopeMask::DEFAULT_AGENT,
            allowed_skills: vec!["anthos-3d-architect".into()],
            scoped_path_prefixes: vec!["crates/anthos-3d/**".into()],
            approved_by_user: true,
            allow_proc_exec: false,
            allowed_command_patterns: Vec::new(),
            allowed_mcp_servers: Vec::new(),
            max_tool_calls: Some(4),
            max_wall_ms: Some(10_000),
        };
        assert!(lease.covers_path("crates/anthos-3d/src/viewport.rs"));
        assert!(!lease.covers_path("crates/anthos-state/src/lib.rs"));

        assert!(lease
            .check_tool_call("edit", Some("crates/anthos-3d/src/viewport.rs"), None, 0, 50)
            .is_ok());
        assert!(matches!(
            lease.check_tool_call("edit", Some("crates/anthos-state/src/lib.rs"), None, 0, 50),
            Err(LeaseViolation::PathDrift { .. })
        ));
        assert!(matches!(
            lease.check_tool_call("write", Some(".git/hooks/pre-commit"), None, 0, 50),
            Err(LeaseViolation::ProtectedGitPath { .. })
        ));
        assert!(matches!(
            lease.check_tool_call("terminal", None, None, 0, 50),
            Err(LeaseViolation::ScopeDenied { .. })
        ));
        assert!(matches!(
            lease.check_tool_call("read", Some("crates/anthos-3d/src/viewport.rs"), None, 4, 50),
            Err(LeaseViolation::BudgetExceeded { .. })
        ));
    }
}
