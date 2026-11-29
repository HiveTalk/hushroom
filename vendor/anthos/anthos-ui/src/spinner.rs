//! Spinner matching `shadcn/ui` v4 (`registry/new-york-v4/ui/spinner.tsx`).
//!
//! Defaults to `Lucide::Loader2` rotated smoothly at 60/120fps on the GPU sprite atlas
//! (`<Loader2Icon role="status" aria-label="Loading" className="size-4 animate-spin" />`),
//! while preserving [`SpinnerVariant::Braille`] as an optional terminal-inspired variant.

use std::f32::consts::TAU;
use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme, ControlSize, Sizable};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, App, ElementId, Hsla, IntoElement, Pixels,
    RenderOnce, StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SpinnerSize {
    Xs,
    Sm,
    #[default]
    Default,
    Lg,
    Xl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SpinnerVariant {
    /// Smooth 360° GPU-rotated `Lucide::Loader2` arc (mirrors `shadcn/ui`).
    #[default]
    Default,
    /// Terminal-style 10-frame Unicode Braille glyph spinner (`⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`).
    Braille,
}

#[derive(IntoElement)]
pub struct Spinner {
    id: ElementId,
    size: SpinnerSize,
    custom_px: Option<Pixels>,
    variant: SpinnerVariant,
    color: Option<Hsla>,
    style: StyleRefinement,
}

impl Spinner {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            size: SpinnerSize::Default,
            custom_px: None,
            variant: SpinnerVariant::Default,
            color: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn size(mut self, size: SpinnerSize) -> Self {
        self.size = size;
        self
    }

    pub fn custom_size(mut self, px_size: impl Into<Pixels>) -> Self {
        self.custom_px = Some(px_size.into());
        self
    }

    pub fn variant(mut self, variant: SpinnerVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl Sizable for Spinner {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = match size {
            ControlSize::Xs => SpinnerSize::Xs,
            ControlSize::Sm => SpinnerSize::Sm,
            ControlSize::Md => SpinnerSize::Default,
            ControlSize::Lg => SpinnerSize::Lg,
        };
        self
    }
}

impl Styled for Spinner {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Spinner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let resolved_color = self.color.unwrap_or(theme.foreground);
        let reduced = motion::reduced_motion();

        match self.variant {
            SpinnerVariant::Default => {
                let icon_px = self.custom_px.unwrap_or(match self.size {
                    SpinnerSize::Xs => px(12.0),
                    SpinnerSize::Sm => px(14.0),
                    SpinnerSize::Default => px(16.0),
                    SpinnerSize::Lg => px(24.0),
                    SpinnerSize::Xl => px(32.0),
                });
                let anim_id = slot_id(&self.id, "loader_spin");
                let base = refine_style(
                    div()
                        .id(self.id)
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(icon_px),
                    &self.style,
                );
                if reduced {
                    base.child(
                        Icon::new(Lucide::Loader2)
                            .size(icon_px)
                            .color(resolved_color),
                    )
                    .into_any_element()
                } else {
                    base.with_animation(
                        anim_id,
                        Animation::new(Duration::from_millis(850)).repeat(),
                        move |this, delta| {
                            this.child(
                                Icon::new(Lucide::Loader2)
                                    .size(icon_px)
                                    .color(resolved_color)
                                    .rotation(delta * TAU),
                            )
                        },
                    )
                    .into_any_element()
                }
            }
            SpinnerVariant::Braille => {
                let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
                let base_div = match self.size {
                    SpinnerSize::Xs | SpinnerSize::Sm => div().text_xs(),
                    SpinnerSize::Default => div().text_sm(),
                    SpinnerSize::Lg => div().text_xl(),
                    SpinnerSize::Xl => div().text_2xl(),
                };
                let anim_id = slot_id(&self.id, "braille_spin");
                let base = refine_style(
                    base_div
                        .id(self.id)
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .text_color(resolved_color),
                    &self.style,
                );
                if reduced {
                    base.child(frames[0]).into_any_element()
                } else {
                    base.with_animation(
                        anim_id,
                        Animation::new(Duration::from_millis(800)).repeat(),
                        move |this, delta| {
                            let frame_idx =
                                (delta * frames.len() as f32) as usize % frames.len();
                            this.child(frames[frame_idx])
                        },
                    )
                    .into_any_element()
                }
            }
        }
    }
}
