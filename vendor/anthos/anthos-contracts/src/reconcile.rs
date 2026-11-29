//! Kubernetes-style, sans-I/O reconcile controllers (`anthos-contracts::reconcile`).
//!
//! Agents author **desired state** (a spec document); controllers compare it against **observed
//! state** and return idempotent actions plus a [`ResourceStatus`] with typed [`Condition`]s that
//! agents can read back (`status.conditions`), instead of the runtime silently "repairing" input.
//!
//! Rules every [`Controller`] must follow (checked by [`reconcile_until_converged`] in tests):
//! 1. **Level-triggered**: decisions depend only on `(spec, observed)`, never on event history.
//! 2. **Idempotent**: once the actions have been applied, reconciling again yields zero actions.
//! 3. **Sans-I/O**: controllers return actions; the host executes them (GPUI entity updates, file
//!    writes, workflow dispatch) so the 240Hz render loop never blocks.

use serde::{Deserialize, Serialize};

/// Tri-state condition value (mirrors Kubernetes `metav1.ConditionStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConditionStatus {
    True,
    False,
    #[default]
    Unknown,
}

/// One observation about a resource (`Ready`, `Valid`, `Repaired`, `Converged`, `Degraded`, ...).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    /// Condition type, e.g. `"Ready"`, `"Valid"`, `"Repaired"`.
    pub kind: String,
    pub status: ConditionStatus,
    /// Machine-readable CamelCase reason, e.g. `"UndeclaredParamBinding"`.
    pub reason: String,
    /// Human/agent-readable explanation with a concrete fix.
    #[serde(default)]
    pub message: String,
    /// Optional JSON instance path the condition refers to (`panes[0].blocks[1]`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default)]
    pub observed_generation: u64,
}

impl Condition {
    pub fn new(
        kind: impl Into<String>,
        status: ConditionStatus,
        reason: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            status,
            reason: reason.into(),
            message: message.into(),
            path: String::new(),
            observed_generation: 0,
        }
    }

    pub fn truthy(kind: impl Into<String>, reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(kind, ConditionStatus::True, reason, message)
    }

    pub fn falsy(kind: impl Into<String>, reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(kind, ConditionStatus::False, reason, message)
    }

    pub fn at(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    pub fn is_true(&self) -> bool {
        self.status == ConditionStatus::True
    }
}

/// Observed status of a reconciled resource.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceStatus {
    pub observed_generation: u64,
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

impl ResourceStatus {
    pub fn new(observed_generation: u64) -> Self {
        Self {
            observed_generation,
            conditions: Vec::new(),
        }
    }

    /// Upserts a condition keyed by `(kind, path)`, stamping the current generation.
    pub fn set(&mut self, mut c: Condition) {
        c.observed_generation = self.observed_generation;
        if let Some(existing) = self
            .conditions
            .iter_mut()
            .find(|e| e.kind == c.kind && e.path == c.path)
        {
            *existing = c;
        } else {
            self.conditions.push(c);
        }
    }

    pub fn get(&self, kind: &str) -> Option<&Condition> {
        self.conditions.iter().find(|c| c.kind == kind && c.path.is_empty())
    }

    pub fn all(&self, kind: &str) -> impl Iterator<Item = &Condition> {
        self.conditions.iter().filter(move |c| c.kind == kind)
    }

    /// `true` when a root `Ready` condition exists and is `True`.
    pub fn is_ready(&self) -> bool {
        self.get("Ready").is_some_and(Condition::is_true)
    }

    /// `true` when any `Valid` condition is `False` (a blocking contract violation).
    pub fn has_blocking(&self) -> bool {
        self.all("Valid").any(|c| c.status == ConditionStatus::False)
    }

    /// Compact, deterministic summary suitable for a tool observation fed back to the agent.
    pub fn summary_for_agent(&self) -> String {
        if self.conditions.is_empty() {
            return format!("generation {}: no conditions", self.observed_generation);
        }
        let mut out = format!("generation {}:", self.observed_generation);
        for c in &self.conditions {
            let st = match c.status {
                ConditionStatus::True => "True",
                ConditionStatus::False => "False",
                ConditionStatus::Unknown => "Unknown",
            };
            out.push_str(&format!("\n- {}={} ({})", c.kind, st, c.reason));
            if !c.path.is_empty() {
                out.push_str(&format!(" at `{}`", c.path));
            }
            if !c.message.is_empty() {
                out.push_str(&format!(": {}", c.message));
            }
        }
        out
    }
}

/// Result of one reconcile pass.
#[derive(Clone, Debug, PartialEq)]
pub struct ReconcileOutcome<A> {
    pub actions: Vec<A>,
    pub status: ResourceStatus,
    /// Ask the host to reconcile again after applying `actions` (e.g. staged rollouts).
    pub requeue: bool,
}

impl<A> ReconcileOutcome<A> {
    pub fn converged(status: ResourceStatus) -> Self {
        Self {
            actions: Vec::new(),
            status,
            requeue: false,
        }
    }
}

/// A level-triggered, idempotent, sans-I/O controller.
pub trait Controller {
    type Spec;
    type Observed;
    type Action;

    fn reconcile(
        &self,
        generation: u64,
        spec: &Self::Spec,
        observed: &Self::Observed,
    ) -> ReconcileOutcome<Self::Action>;
}

/// Runs `reconcile` → `apply` until no actions remain (or `max_passes` is hit). Returns the final
/// outcome and the number of passes. Used by hosts for synchronous convergence and by tests to
/// prove idempotency.
pub fn reconcile_until_converged<C: Controller>(
    controller: &C,
    generation: u64,
    spec: &C::Spec,
    observed: &mut C::Observed,
    mut apply: impl FnMut(&mut C::Observed, &C::Action),
    max_passes: usize,
) -> (ReconcileOutcome<C::Action>, usize) {
    let mut passes = 0;
    loop {
        passes += 1;
        let outcome = controller.reconcile(generation, spec, observed);
        if (outcome.actions.is_empty() && !outcome.requeue) || passes >= max_passes {
            return (outcome, passes);
        }
        for a in &outcome.actions {
            apply(observed, a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    struct SetController;

    #[derive(Debug, PartialEq)]
    enum SetAction {
        Add(String),
        Remove(String),
    }

    impl Controller for SetController {
        type Spec = BTreeSet<String>;
        type Observed = BTreeSet<String>;
        type Action = SetAction;

        fn reconcile(&self, generation: u64, spec: &Self::Spec, observed: &Self::Observed) -> ReconcileOutcome<SetAction> {
            let mut actions: Vec<SetAction> = spec.difference(observed).cloned().map(SetAction::Add).collect();
            actions.extend(observed.difference(spec).cloned().map(SetAction::Remove));
            let mut status = ResourceStatus::new(generation);
            if actions.is_empty() {
                status.set(Condition::truthy("Ready", "Converged", ""));
            } else {
                status.set(Condition::falsy("Ready", "Progressing", format!("{} pending", actions.len())));
            }
            ReconcileOutcome { actions, status, requeue: false }
        }
    }

    #[test]
    fn converges_and_is_idempotent() {
        let spec: BTreeSet<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
        let mut observed: BTreeSet<String> = ["b", "z"].iter().map(|s| s.to_string()).collect();
        let (out, passes) = reconcile_until_converged(
            &SetController,
            3,
            &spec,
            &mut observed,
            |obs, a| match a {
                SetAction::Add(k) => {
                    obs.insert(k.clone());
                }
                SetAction::Remove(k) => {
                    obs.remove(k);
                }
            },
            8,
        );
        assert_eq!(passes, 2);
        assert_eq!(observed, spec);
        assert!(out.status.is_ready());
        assert_eq!(out.status.observed_generation, 3);
        // Idempotent: a further pass produces nothing.
        assert!(SetController.reconcile(3, &spec, &observed).actions.is_empty());
    }

    #[test]
    fn status_upserts_by_kind_and_path_and_summarizes() {
        let mut st = ResourceStatus::new(1);
        st.set(Condition::falsy("Valid", "MissingKind", "add `kind`").at("blocks[0]"));
        st.set(Condition::falsy("Valid", "MissingKind", "add `kind`").at("blocks[0]"));
        st.set(Condition::truthy("Ready", "Mounted", ""));
        assert_eq!(st.conditions.len(), 2);
        assert!(st.has_blocking());
        assert!(st.is_ready());
        let s = st.summary_for_agent();
        assert!(s.contains("Valid=False (MissingKind) at `blocks[0]`"));
    }
}
