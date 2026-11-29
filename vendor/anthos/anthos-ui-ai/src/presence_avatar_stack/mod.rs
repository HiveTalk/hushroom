//! Multiplayer human peer & autonomous subagent [`PresenceAvatarStack`] (`shadcn/ui` v4).
//!
//! Renders an overlapping circular avatar stack with semantic activity indicator dots
//! (`Online`, `Typing`, `ExecutingTool`, `Reviewing`, `Away`), `+N` overflow badge,
//! and an interactive [`Popover`] roster detailing every human collaborator and active AI agent.

mod model;
mod render;

#[cfg(test)]
mod tests;

pub use model::*;
