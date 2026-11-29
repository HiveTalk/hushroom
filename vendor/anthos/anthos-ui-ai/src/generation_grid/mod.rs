//! Generative media & artifact variation matrix [`GenerationGrid`] (`shadcn/ui` v4).
//!
//! Renders an $N$-column grid of exact [`AspectRatio`] generation candidates with procedural
//! GPU vector composition previews seeded deterministically from `seed`, live diffusion step
//! progress bars, selected candidate rings, and `Select` / `Upscale 2x` / `Variations` actions.

mod model;
mod render;

#[cfg(test)]
mod tests;

pub use model::*;
