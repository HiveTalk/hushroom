use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable};
use gpui::{
    div, prelude::*, px, App, IntoElement, RenderOnce, SharedString, StyleRefinement, Styled,
    Window,
};

#[derive(IntoElement)]
pub struct Label {
    style: StyleRefinement,
    text: SharedString,
    size: ControlSize,
    required: bool,
}

impl Label {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            style: StyleRefinement::default(),
            text: text.into(),
            size: ControlSize::Md,
            required: false,
        }
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }
}

impl Styled for Label {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Label {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Label {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let text_px = match self.size {
            ControlSize::Xs => px(11.5),
            ControlSize::Sm => px(12.5),
            ControlSize::Md => px(14.0),
            ControlSize::Lg => px(15.0),
        };

        let root = div()
            .flex()
            .items_center()
            .gap_1()
            .text_size(text_px)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .child(self.text)
            .when(self.required, |this| {
                this.child(
                    div()
                        .text_color(theme.destructive)
                        .child("*"),
                )
            });

        refine_style(root, &self.style)
    }
}
