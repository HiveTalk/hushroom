//! Model Context Protocol (`MCP`) server registry & health cards (`shadcn/ui` v4 aesthetic).
//!
//! Renders server cards with semantic health dots/badges, transport pills (`stdio`, `SSE`,
//! `Streamable HTTP`), tabular latency readouts, tool count badges, enable [`Switch`] controls,
//! reconnect actions, and expandable per-server tool catalogs distinguishing `read-only` and
//! `write` capabilities.

mod card;
mod chrome;
mod model;
mod render;
#[cfg(test)]
mod tests;

pub use model::*;
pub use render::*;
