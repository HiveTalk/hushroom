//! Interactive GPU brush-mask & region inpainting canvas [`InpaintCanvas`] (`shadcn/ui` v4).
//!
//! Supports live mouse-drag painting in normalized `(0.0..=1.0, 0.0..=1.0)` coordinates,
//! `Brush` vs `Eraser` modes, brush radius presets, mask visibility toggle, stroke `Undo`
//! and `Clear`, grid-sampled mask coverage telemetry, and an inline inpaint prompt bar.

mod chrome;
mod model;
mod view;

#[cfg(test)]
mod tests;

pub use model::*;
pub use view::*;
