//! Stacked multi-segment token & USD cost telemetry card (`shadcn/ui` v4 aesthetic).
//!
//! Visualizes prompt input, prompt-cache hits, chain-of-thought reasoning, and completion
//! output tokens across a proportional `chart[0..4]` horizontal bar, 4-row tabular cost
//! breakdown, context window utilization pill, and compact throughput footer (`TTFT`,
//! `tok/s`, `Cache Hit %`).

mod model;
mod sections;
mod view;

#[cfg(test)]
mod tests;

pub use model::*;
pub use view::*;
