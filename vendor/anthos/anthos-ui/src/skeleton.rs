use std::time::Duration;

use anthos_core::{motion, refine_style, ActiveTheme};
use anthos_primitives::slot_id;
use gpui::{
    div, ease_in_out, prelude::*, Animation, AnimationExt, App, ElementId, IntoElement, Pixels,
    RenderOnce, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct Skeleton {
    id: ElementId,
    width: Option<Pixels>,
    height: Option<Pixels>,
    is_circle: bool,
    style: StyleRefinement,
}

impl Skeleton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            width: None,
            height: None,
            is_circle: false,
            style: StyleRefinement::default(),
        }
    }

    pub fn w(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn h(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.width = Some(size);
        self.height = Some(size);
        self
    }

    pub fn circle(mut self) -> Self {
        self.is_circle = true;
        self
    }
}

impl Styled for Skeleton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let anim_id = slot_id(&self.id, "pulse");

        let el = refine_style(
            div()
                .id(self.id)
                .when(self.is_circle, |d| d.rounded(theme.radius_full()))
                .when(!self.is_circle, |d| d.rounded(theme.radius_md()))
                .bg(theme.muted)
                .when_some(self.width, |d, w| d.w(w))
                .when_some(self.height, |d, h| d.h(h)),
            &self.style,
        );

        if motion::reduced_motion() {
            el.opacity(0.65).into_any_element()
        } else {
            el.with_animation(
                anim_id,
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(ease_in_out),
                |this, delta| {
                    let alpha =
                        0.4 + 0.45 * (1.0 - (delta * std::f32::consts::PI * 2.0).cos()) / 2.0;
                    this.opacity(alpha)
                },
            )
            .into_any_element()
        }
    }
}
