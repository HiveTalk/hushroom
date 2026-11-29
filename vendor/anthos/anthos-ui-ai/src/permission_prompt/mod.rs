//! Human-in-the-loop tool execution security approval gate (`shadcn/ui` v4 aesthetic).
//!
//! Displays the requesting agent/caller, tool identifier (`bash.exec`, `fs.delete`,
//! `mcp.postgres.query`), semantic [`PermissionRisk`] badge, target scope chip, syntax
//! or unified-diff command preview, rationale prose, keyboard-accessible approval actions
//! (`Deny`, `Allow for Session`, `Allow Once`), and resolved audit banner.

mod chrome;
mod prompt;
mod render;
#[cfg(test)]
mod tests;
mod types;

pub use prompt::*;
pub use types::*;
