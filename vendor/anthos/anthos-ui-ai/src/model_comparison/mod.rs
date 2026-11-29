//! Side-by-side A/B LLM Arena comparison split with prepaint-locked `ScrollSyncGroup`,
//! blind identity masking, TTFT / throughput / cost winner telemetry, and Arena voting (`shadcn/ui` v4).
//!
//! Upstream class spec:
//! - Outer arena shell: `w-full rounded-xl border border-border bg-card text-card-foreground shadow-sm`
//! - Candidate pane: `flex-1 min-w-0 flex flex-col rounded-lg border border-border bg-background/50`
//! - Telemetry strip: `flex flex-wrap items-center gap-3 border-b border-border bg-muted/25 px-3.5 py-1.5 text-xs`
//! - Voting bar: `flex flex-wrap items-center justify-between gap-2 border-t border-border bg-muted/35 px-4 py-3`

mod model;
mod pane;
mod render;
#[cfg(test)]
mod tests;

pub use model::*;
