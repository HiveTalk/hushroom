//! System, developer, and user prompt template composer with live `{{variable}}` extraction,
//! syntax-highlighted variable spans, binding status chips, and compiled preview (`shadcn/ui` v4).
//!
//! Upstream class spec:
//! - Card shell: `w-full rounded-xl border border-border bg-card text-card-foreground shadow-sm`
//! - Header / footer chrome: `flex flex-wrap items-center justify-between gap-2 bg-muted/35 px-4 py-2.5`
//! - Variable token span: `rounded bg-primary/15 px-1 font-mono text-primary`
//! - Unbound variable span: `rounded bg-warning/18 px-1 font-mono text-warning`

mod chrome;
mod model;
mod parser;
mod render;
#[cfg(test)]
mod tests;

pub use model::*;
pub use parser::*;
