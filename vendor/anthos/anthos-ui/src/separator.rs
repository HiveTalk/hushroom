use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, App, IntoElement, Pixels, RenderOnce, StyleRefinement, Styled, Window,
};

pub enum SeparatorOrientation {
    Horizontal,
    Vertical,
}

#[derive(IntoElement)]
pub struct Separator {
    style: StyleRefinement,
    orientation: SeparatorOrientation,
    my: Option<Pixels>,
    mx: Option<Pixels>,
    h: Option<Pixels>,
    w: Option<Pixels>,
}

impl Separator {
    pub fn new() -> Self {
        Self::horizontal()
    }

    pub fn horizontal() -> Self {
        Self {
            style: StyleRefinement::default(),
            orientation: SeparatorOrientation::Horizontal,
            my: None,
            mx: None,
            h: None,
            w: None,
        }
    }

    pub fn vertical() -> Self {
        Self {
            style: StyleRefinement::default(),
            orientation: SeparatorOrientation::Vertical,
            my: None,
            mx: None,
            h: None,
            w: None,
        }
    }

    pub fn my(mut self, my: Pixels) -> Self {
        self.my = Some(my);
        self
    }

    pub fn mx(mut self, mx: Pixels) -> Self {
        self.mx = Some(mx);
        self
    }

    pub fn h(mut self, h: Pixels) -> Self {
        self.h = Some(h);
        self
    }

    pub fn w(mut self, w: Pixels) -> Self {
        self.w = Some(w);
        self
    }
}

impl Default for Separator {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Separator {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Separator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let root = match self.orientation {
            SeparatorOrientation::Horizontal => div()
                .w_full()
                .h_px()
                .bg(theme.border)
                .when_some(self.my, |this, my| this.my(my))
                .when_some(self.mx, |this, mx| this.mx(mx)),
            SeparatorOrientation::Vertical => div()
                .h_full()
                .w_px()
                .bg(theme.border)
                .when_some(self.h, |this, h| this.h(h))
                .when_some(self.w, |this, w| this.w(w))
                .when_some(self.my, |this, my| this.my(my))
                .when_some(self.mx, |this, mx| this.mx(mx)),
        };

        refine_style(root, &self.style)
    }
}
