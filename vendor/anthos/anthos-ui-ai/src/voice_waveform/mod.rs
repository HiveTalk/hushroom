//! GPU-accelerated realtime AI voice session waveform & HUD (`shadcn/ui` v4 aesthetic).
//!
//! Renders crisp vertical capsule audio bars via `gpui::canvas` + `paint_quad` with
//! clamped capsule corner radii, zero-allocation frame phase synthesis when active,
//! zero wakeups when [`VoiceState::Idle`] or muted, and an optional full-duplex voice
//! HUD chrome (`Listening`, `Thinking`, `Speaking`, mute toggle, elapsed timer, end call).

mod dsp;
mod hud;
mod view;

#[cfg(test)]
mod tests;

pub use dsp::*;
pub use view::*;
