//! Lightweight GPUI global event sink for decoupling UI/Studio stage parameter
//! and action telemetry from heavyweight application state managers (`anthos-state`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::{App, Global};

static NEXT_STAGE_ORIGIN_ID: AtomicU64 = AtomicU64::new(1);

/// Monotonic sender/origin identity shared by surface views and state buses without
/// pulling application-tier persistence dependencies into UI crates.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default, serde::Serialize, serde::Deserialize,
)]
pub struct StageOriginId(pub u64);

impl StageOriginId {
    pub fn next() -> Self {
        Self(NEXT_STAGE_ORIGIN_ID.fetch_add(1, Ordering::Relaxed))
    }
}

/// Callback sink installed optionally by workstation/state runtimes (`anthos-state`)
/// to observe stage parameter updates and two-way component-tree mutations.
#[derive(Clone)]
pub struct StageParamSink(
    pub Arc<dyn Fn(&App, &str, &str, &str, Option<StageOriginId>) + Send + Sync + 'static>,
);

impl Global for StageParamSink {}

/// Installs a global stage parameter sink (`anthos-state::AppStateHub` or app host).
pub fn set_stage_param_sink(
    cx: &mut App,
    sink: impl Fn(&App, &str, &str, &str, Option<StageOriginId>) + Send + Sync + 'static,
) {
    cx.set_global(StageParamSink(Arc::new(sink)));
}

/// Emits a stage parameter update to the registered [`StageParamSink`], if any.
/// UI and Surface crates operate cleanly in standalone mode when no sink is installed.
pub fn publish_stage_param(
    cx: &App,
    surface_id: &str,
    key: &str,
    value: impl AsRef<str>,
    origin: Option<StageOriginId>,
) {
    if let Some(sink) = cx.try_global::<StageParamSink>() {
        (sink.0)(cx, surface_id, key, value.as_ref(), origin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_origin_ids_are_monotonic() {
        let a = StageOriginId::next();
        let b = StageOriginId::next();
        assert!(b.0 > a.0);
    }
}
