use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Sizable,
};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

/// Optional presence status dot rendered on the bottom-right corner of an [`Avatar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarStatus {
    Online,
    Busy,
    Away,
    Offline,
}

/// Circular or squircle identity avatar supporting initials, Lucide icons, and status indicator.
#[derive(IntoElement)]
pub struct Avatar {
    id: Option<ElementId>,
    style: StyleRefinement,
    initials: SharedString,
    icon: Option<Lucide>,
    size: ControlSize,
    status: Option<AvatarStatus>,
    square: bool,
}

impl Avatar {
    pub fn new(initials: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            initials: initials.into(),
            icon: None,
            size: ControlSize::Md,
            status: None,
            square: false,
        }
    }

    /// Attaches an explicit element ID.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Displays a centered Lucide icon instead of text initials.
    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Renders a presence status badge on the bottom-right corner.
    pub fn status(mut self, status: AvatarStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// Switches between circle (`theme.radius_full()`) and rounded square (`theme.radius_md()`).
    pub fn square(mut self, square: bool) -> Self {
        self.square = square;
        self
    }
}

impl Styled for Avatar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Avatar {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (dim, text_px, icon_px, dot_px) = match self.size {
            ControlSize::Xs => (px(24.0), px(10.5), px(12.0), px(6.0)),
            ControlSize::Sm => (px(28.0), px(11.5), px(13.0), px(7.0)),
            ControlSize::Md => (px(36.0), px(13.0), px(16.0), px(8.5)),
            ControlSize::Lg => (px(44.0), px(15.0), px(19.0), px(10.0)),
        };

        let radius = if self.square {
            theme.radius_md()
        } else {
            theme.radius_full()
        };

        let status_color = self.status.map(|st| match st {
            AvatarStatus::Online => theme.status_success(),
            AvatarStatus::Busy => theme.destructive,
            AvatarStatus::Away => theme.status_warning(),
            AvatarStatus::Offline => theme.muted_foreground,
        });

        let mut circle = div()
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .size(dim)
            .rounded(radius)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .text_size(text_px)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .child(if let Some(ic) = self.icon {
                Icon::new(ic)
                    .size(icon_px)
                    .color(theme.foreground)
                    .into_any_element()
            } else {
                div().child(self.initials).into_any_element()
            })
            .when_some(status_color, |d, col| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(dot_px)
                        .rounded(theme.radius_full())
                        .bg(col)
                        .border_1()
                        .border_color(theme.background),
                )
            });

        if let Some(id) = self.id {
            let wrap = div().id(id).flex_shrink_0().child(circle);
            refine_style(wrap, &self.style).into_any_element()
        } else {
            circle = refine_style(circle, &self.style);
            circle.into_any_element()
        }
    }
}

/// Overlapping horizontal stack of [`Avatar`] items with optional `+N` overflow badge.
#[derive(IntoElement)]
pub struct AvatarGroup {
    style: StyleRefinement,
    size: ControlSize,
    max: usize,
    avatars: Vec<Avatar>,
}

impl AvatarGroup {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            max: 4,
            avatars: Vec::new(),
        }
    }

    pub fn max(mut self, max: usize) -> Self {
        self.max = max.max(1);
        self
    }

    pub fn child(mut self, avatar: Avatar) -> Self {
        self.avatars.push(avatar);
        self
    }

    pub fn children(mut self, avatars: impl IntoIterator<Item = Avatar>) -> Self {
        self.avatars.extend(avatars);
        self
    }
}

impl Default for AvatarGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for AvatarGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for AvatarGroup {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for AvatarGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let total = self.avatars.len();
        let shown: Vec<AnyElement> = self
            .avatars
            .into_iter()
            .take(self.max)
            .enumerate()
            .map(|(i, av)| {
                div()
                    .when(i > 0, |d| d.ml(px(-8.0)))
                    .rounded(theme.radius_full())
                    .border_2()
                    .border_color(theme.background)
                    .child(av.with_control_size(self.size))
                    .into_any_element()
            })
            .collect();

        let overflow = total.saturating_sub(self.max);
        let row = div()
            .flex()
            .items_center()
            .children(shown)
            .when(overflow > 0, |d| {
                d.child(
                    div()
                        .ml(px(-8.0))
                        .rounded(theme.radius_full())
                        .border_2()
                        .border_color(theme.background)
                        .child(Avatar::new(format!("+{overflow}")).with_control_size(self.size)),
                )
            });

        refine_style(row, &self.style)
    }
}
