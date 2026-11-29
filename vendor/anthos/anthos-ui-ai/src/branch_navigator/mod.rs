//! Conversation tree fork switcher and branch lineage strip (`shadcn/ui` v4 AI kit).
//!
//! Upstream class spec:
//! - Compact bar: `inline-flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground`
//! - Stepper pill: `inline-flex h-6 items-center rounded-md border border-border bg-card px-1 shadow-xs`
//! - Full card: `w-full rounded-lg border border-border bg-card text-card-foreground shadow-sm`
//! - Lineage chip: `inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs transition-colors`

mod full_card;
mod model;
mod render;
#[cfg(test)]
mod tests;

pub use model::*;
