use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable};
use gpui::{
    div, prelude::*, px, App, IntoElement, RenderOnce, SharedString, StyleRefinement, Styled,
    Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KbdSize {
    /// Extra-compact `16px` keycap for `24–28px` inline titlebar/command search bars.
    Xs,
    /// Compact `18px` keycap for dense list rows and menu items.
    Sm,
    /// Standard `20px` keycap (`shadcn/ui` default).
    #[default]
    Md,
}

#[derive(IntoElement)]
pub struct Kbd {
    style: StyleRefinement,
    shortcut: SharedString,
    size: KbdSize,
}

impl Kbd {
    pub fn new(shortcut: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            shortcut: shortcut.into(),
            size: KbdSize::Md,
        }
    }

    pub fn sm(shortcut: impl Into<SharedString>) -> Self {
        Self::new(shortcut).size(KbdSize::Sm)
    }

    pub fn xs(shortcut: impl Into<SharedString>) -> Self {
        Self::new(shortcut).size(KbdSize::Xs)
    }

    pub fn size(mut self, size: KbdSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for Kbd {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Kbd {
    fn with_control_size(self, size: ControlSize) -> Self {
        match size {
            ControlSize::Xs => self.size(KbdSize::Xs),
            ControlSize::Sm => self.size(KbdSize::Sm),
            ControlSize::Md | ControlSize::Lg => self.size(KbdSize::Md),
        }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (height, min_w, pad_x, font_px, line_px, radius) = match self.size {
            KbdSize::Xs => (
                px(16.0),
                px(16.0),
                px(4.5),
                px(10.0),
                px(10.0),
                theme.radius_xs(),
            ),
            KbdSize::Sm => (
                px(18.0),
                px(18.0),
                px(5.0),
                px(11.0),
                px(11.0),
                theme.radius_xs(),
            ),
            KbdSize::Md => (
                px(20.0),
                px(20.0),
                px(6.0),
                px(12.0),
                px(12.0),
                theme.radius_sm(),
            ),
        };

        let root = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .flex()
            .items_center()
            .justify_center()
            .h(height)
            .min_w(min_w)
            .px(pad_x)
            .rounded(radius)
            .bg(theme.muted)
            .border_1()
            .border_color(theme.border)
            .text_size(font_px)
            .line_height(line_px)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .child(self.shortcut);

        refine_style(root, &self.style)
    }
}
