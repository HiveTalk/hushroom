//! Multiplayer human & autonomous agent cursor presence overlay (`shadcn/ui` v4 aesthetic).
//!
//! Renders normalized peer selection highlight regions, crisp GPU vector pointer arrows
//! (`PathBuilder::fill` in `gpui::canvas`), and floating name / model / status pills inside
//! a `relative().overflow_hidden()` collaborative stage, with smooth `220ms` `Instant`-driven
//! cubic-out coordinate interpolation whenever peer target positions update.

mod cursor;
mod model;
mod stage;
#[cfg(test)]
mod tests;

pub use cursor::RemoteCursor;
pub use model::*;
