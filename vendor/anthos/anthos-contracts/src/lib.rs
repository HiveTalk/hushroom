//! # anthos-contracts
//!
//! GPU-free contracts shared by every Anthos layer. This crate exists so lower layers never have to
//! depend upward on the agent runtime (`anthos-state` previously depended on `anthos-agent` just for
//! [`Capability`] / [`SandboxProfile`] / [`DomainFact`], which made it impossible for the agent to
//! use the typed surface schema without a dependency cycle).
//!
//! - [`scope`]: capability bitmasks, monotone swarm attenuation, [`TrustPosture`], [`TrajectoryLease`].
//! - [`json_patch`]: RFC 6901 pointers + RFC 6902 patches.
//! - [`reconcile`]: Kubernetes-style, sans-I/O desired-vs-observed controllers with `status.conditions`.
//! - [`ledger`]: per-workspace, append-only event log with per-aggregate streams, projections and
//!   snapshot strategies (event-sourcing patterns absorbed from `evento` / `ave-actors`, std-only).

pub mod app;
pub mod checkout_isolation;
pub mod command_bus;
pub mod fs;
pub mod glob;
pub mod json_patch;
pub mod ledger;
pub mod project;
pub mod reconcile;
pub mod scope;
pub mod sweep;

pub use app::{verify_domain_specs, DomainSpec, RouteSpec};
pub use checkout_isolation::{
    default_base_state_dir, normalize_checkout_path, resolve_state_dir_for, CheckoutEnv,
    ENV_DEV_ISOLATE, ENV_INSTANCE_ID, ENV_STATE_DIR, IPC_BUS_PORT_BASE, MERCURY_PORT_BASE,
    REMOTE_WORKSPACE_PORT_BASE,
};
pub use command_bus::{
    CommandAck, CommandBus, CommandEnvelope, WindowCommand, COMMAND_BUS_FILE, COMMAND_REPLIES_DIR,
};
pub use sweep::{
    CooperativeSweeper, LifecycleOwner, SweepFailureBackoff, SweepFailureRecord, SweepItem,
    SweepSliceReport, DEFAULT_ARCHIVE_UNDO_GRACE_MS, DEFAULT_DETACH_TIMEOUT_MS,
    DEFAULT_SWEEP_SLICE_BUDGET_MS,
};
pub use fs::{
    looks_binary_bytes, FsDirEntry, FsEvent, FsEventKind, FsMTime, FsMetadata, FsWatcherHandle,
    MemoryFs, RealFs, WorkspaceFs,
};
pub use glob::{glob_matches, glob_specificity, normalize_rel_path};
pub use project::{Project, ProjectKind, ProjectRegistry, ScopeId};

pub use json_patch::{
    apply_json_patch, decode_pointer_tokens, resolve_json_pointer, set_data_model_pointer,
    JsonPatchOp,
};
pub use ledger::{
    EventDraft, Ledger, LedgerEvent, LedgerError, Projection, ProjectionCursor, SnapshotStrategy,
    StreamId, LEDGER_FILE,
};
pub use reconcile::{
    reconcile_until_converged, Condition, ConditionStatus, Controller, ReconcileOutcome,
    ResourceStatus,
};
pub use scope::{
    check_command_against_patterns, extract_command_patterns, is_protected_git_rel_path,
    split_shell_pipeline, AgentScopeMask, Capability, CommandPatternError, DomainFact,
    LeaseViolation, SandboxProfile, TrajectoryLease, TrustPosture,
};
