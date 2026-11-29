use std::sync::Arc;

use gpui::{App, ElementId, IntoElement, SharedString, Window};

/// Lifecycle state of a single generative candidate tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerationStatus {
    Queued,
    Generating { step: u32, total_steps: u32 },
    Ready,
    Failed,
}

impl GenerationStatus {
    /// Progress fraction clamped to `0.0..=1.0`.
    pub fn progress_ratio(self) -> f32 {
        match self {
            Self::Queued => 0.0,
            Self::Generating { step, total_steps } => {
                if total_steps == 0 {
                    0.0
                } else {
                    (step as f32 / total_steps as f32).clamp(0.0, 1.0)
                }
            }
            Self::Ready => 1.0,
            Self::Failed => 0.0,
        }
    }

    pub fn status_label(self) -> String {
        match self {
            Self::Queued => "Queued".to_string(),
            Self::Generating { step, total_steps } => {
                format!("Step {step}/{}", total_steps.max(1))
            }
            Self::Ready => "Ready".to_string(),
            Self::Failed => "Failed".to_string(),
        }
    }
}

/// Deterministic geometric composition parameters derived from a `u64` seed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedComposition {
    pub sun_x: f32,
    pub sun_y: f32,
    pub sun_r: f32,
    pub horizon_y: f32,
    pub peak_a: f32,
    pub peak_b: f32,
    pub orbit_tilt: f32,
}

/// Deterministically map any `seed` into normalized `(0.0..=1.0)` scene coordinates.
pub fn derive_seed_composition(seed: u64) -> SeedComposition {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next_u = || -> f32 {
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        ((x & 0xFFFF) as f32) / 65535.0
    };
    SeedComposition {
        sun_x: 0.22 + next_u() * 0.56,
        sun_y: 0.22 + next_u() * 0.26,
        sun_r: 0.11 + next_u() * 0.09,
        horizon_y: 0.58 + next_u() * 0.16,
        peak_a: 0.34 + next_u() * 0.22,
        peak_b: 0.40 + next_u() * 0.24,
        orbit_tilt: -0.25 + next_u() * 0.50,
    }
}

/// Partition `total` items into `(start, end)` index ranges of width `columns`.
pub fn chunk_grid_ranges(total: usize, columns: usize) -> Vec<(usize, usize)> {
    let cols = columns.max(1);
    let mut out = Vec::new();
    let mut start = 0;
    while start < total {
        let end = (start + cols).min(total);
        out.push((start, end));
        start = end;
    }
    out
}

/// Candidate variation item rendered inside [`GenerationGrid`].
#[derive(Clone, Debug)]
pub struct GenerationCandidate {
    pub id: SharedString,
    pub title: SharedString,
    pub seed: u64,
    pub cfg_scale: f32,
    pub palette_slot: usize,
    pub status: GenerationStatus,
    pub selected: bool,
}

impl GenerationCandidate {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, seed: u64) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            seed,
            cfg_scale: 6.5,
            palette_slot: (seed as usize) % 5,
            status: GenerationStatus::Ready,
            selected: false,
        }
    }

    pub fn cfg_scale(mut self, cfg: f32) -> Self {
        self.cfg_scale = cfg.clamp(1.0, 30.0);
        self
    }

    pub fn palette_slot(mut self, slot: usize) -> Self {
        self.palette_slot = slot;
        self
    }

    pub fn status(mut self, status: GenerationStatus) -> Self {
        self.status = status;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// $N$-column generative candidate matrix with GPU-painted seed compositions and actions.
#[derive(IntoElement)]
pub struct GenerationGrid {
    pub(super) id: ElementId,
    pub(super) candidates: Vec<GenerationCandidate>,
    pub(super) columns: usize,
    pub(super) aspect_ratio: f32,
    pub(super) prompt_caption: Option<SharedString>,
    pub(super) on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_upscale: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
    pub(super) on_variations: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl GenerationGrid {
    pub fn new(
        id: impl Into<ElementId>,
        candidates: impl IntoIterator<Item = GenerationCandidate>,
    ) -> Self {
        Self {
            id: id.into(),
            candidates: candidates.into_iter().collect(),
            columns: 2,
            aspect_ratio: 16.0 / 10.0,
            prompt_caption: None,
            on_select: None,
            on_upscale: None,
            on_variations: None,
        }
    }

    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.clamp(1, 4);
        self
    }

    pub fn aspect_ratio(mut self, ratio: f32) -> Self {
        self.aspect_ratio = if ratio.is_finite() && ratio > 0.1 {
            ratio
        } else {
            1.0
        };
        self
    }

    pub fn prompt_caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.prompt_caption = Some(caption.into());
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }

    pub fn on_upscale(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_upscale = Some(Arc::new(handler));
        self
    }

    pub fn on_variations(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_variations = Some(Arc::new(handler));
        self
    }
}
