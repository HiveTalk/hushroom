//! Data-driven application domains (`anthos-contracts::app`).
//!
//! Previously every Anthos domain was a hard-coded `&'static str` (`DomainId::SHELL`, ...), so an
//! agent could not scaffold a new app. A [`DomainSpec`] declares a domain as data: sandbox,
//! memory budget, capabilities and outbound IPC routes. `anthos-state` turns verified specs into
//! live `DomainManifest`s; [`verify_domain_specs`] performs the same static checks GPU-free so
//! agents get conditions *before* anything is installed.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::reconcile::{Condition, ResourceStatus};
use crate::scope::{Capability, SandboxProfile};

fn default_budget() -> u32 {
    256
}

fn default_sandbox() -> SandboxProfile {
    SandboxProfile::ReadOnlySurface
}

/// Outbound, typed IPC channel from one domain to another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSpec {
    pub to: String,
    pub channel: String,
    #[serde(default)]
    pub schema: String,
}

/// A data-defined application domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainSpec {
    /// Namespaced id, e.g. `app.invoices.ledger`.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    /// Least privilege by default (`ReadOnlySurface`).
    #[serde(default = "default_sandbox")]
    pub sandbox: SandboxProfile,
    #[serde(default = "default_budget")]
    pub memory_budget_mb: u32,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub routes: Vec<RouteSpec>,
}

/// Statically verifies dynamic domain specs against each other and the built-in domain ids.
/// Mirrors `anthos-state::VerifiedTopology::verify` rules: unique ids, no self-loops, routes
/// only to known domains, plus namespace and capability hygiene.
pub fn verify_domain_specs(specs: &[DomainSpec], builtin_ids: &[&str], generation: u64) -> ResourceStatus {
    let mut status = ResourceStatus::new(generation);
    let mut known: BTreeSet<&str> = builtin_ids.iter().copied().collect();
    for (i, d) in specs.iter().enumerate() {
        let path = format!("domains[{i}]");
        let id_ok = !d.id.is_empty()
            && d.id.split('.').count() >= 2
            && d.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' || c == '_');
        if !id_ok {
            status.set(Condition::falsy("Valid", "InvalidDomainId", format!("`{}` must be a lowercase dotted id like `app.invoices.ledger`.", d.id)).at(format!("{path}.id")));
        }
        if d.id.starts_with("anthos.") {
            status.set(Condition::falsy("Valid", "ReservedNamespace", "`anthos.*` ids are reserved for built-in domains; use `app.<name>.<domain>`.").at(format!("{path}.id")));
        }
        if !known.insert(d.id.as_str()) {
            status.set(Condition::falsy("Valid", "DuplicateDomain", format!("Domain `{}` is declared twice (or collides with a built-in).", d.id)).at(format!("{path}.id")));
        }
        if d.sandbox == SandboxProfile::ReadOnlySurface && d.capabilities.contains(&Capability::WorkspaceFsWrite) {
            status.set(Condition::falsy("Valid", "SandboxCapabilityConflict", "`ReadOnlySurface` sandbox cannot hold `WorkspaceFsWrite`.").at(format!("{path}.capabilities")));
        }
    }
    for (i, d) in specs.iter().enumerate() {
        for (r, route) in d.routes.iter().enumerate() {
            let path = format!("domains[{i}].routes[{r}]");
            if route.to == d.id {
                status.set(Condition::falsy("Valid", "SelfLoopRoute", format!("Route `{}` on `{}` targets itself.", route.channel, d.id)).at(path));
            } else if !known.contains(route.to.as_str()) {
                status.set(Condition::falsy("Valid", "UnknownRouteTarget", format!("Route `{}` targets unknown domain `{}`.", route.channel, route.to)).at(path));
            }
        }
    }
    if status.has_blocking() {
        status.set(Condition::falsy("Ready", "ContractViolation", "Fix every `Valid=False` domain condition."));
    } else {
        status.set(Condition::truthy("Ready", "Verified", format!("{} domain(s) verified", specs.len())));
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(id: &str, routes: &[(&str, &str)]) -> DomainSpec {
        DomainSpec {
            id: id.into(),
            title: id.into(),
            subtitle: String::new(),
            sandbox: SandboxProfile::ReadOnlySurface,
            memory_budget_mb: 128,
            capabilities: vec![],
            routes: routes.iter().map(|(to, ch)| RouteSpec { to: (*to).into(), channel: (*ch).into(), schema: String::new() }).collect(),
        }
    }

    #[test]
    fn verifies_routes_namespaces_and_duplicates() {
        let ok = verify_domain_specs(&[d("app.inv.ui", &[("app.inv.ledger", "post")]), d("app.inv.ledger", &[("anthos.brain", "facts")])], &["anthos.brain"], 1);
        assert!(ok.is_ready(), "{}", ok.summary_for_agent());
        let bad = verify_domain_specs(&[d("anthos.evil", &[]), d("app.x.y", &[("app.x.y", "loop"), ("app.nope.z", "c")]), d("app.x.y", &[])], &[], 1);
        let s = bad.summary_for_agent();
        for code in ["ReservedNamespace", "SelfLoopRoute", "UnknownRouteTarget", "DuplicateDomain"] {
            assert!(s.contains(code), "missing {code}: {s}");
        }
    }
}
