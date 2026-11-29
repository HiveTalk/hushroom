use std::rc::Rc;

use anthos_core::{
    refine_style, ActiveTheme, ControlSize, Disableable, Sizable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla,
    IntoElement, ParentElement, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

/// Visual tone variants for [`Tag`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TagVariant {
    Primary,
    #[default]
    Secondary,
    Destructive,
    Success,
    Warning,
    Info,
    Custom {
        background: Hsla,
        foreground: Hsla,
        border: Hsla,
    },
}

impl TagVariant {
    /// Alias for [`TagVariant::Destructive`].
    pub const DANGER: Self = Self::Destructive;

    fn colors(self, outline: bool, cx: &App) -> (Hsla, Hsla, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Primary => {
                if outline {
                    (theme.primary.opacity(0.08), theme.primary, theme.primary.opacity(0.45))
                } else {
                    (theme.primary, theme.primary_foreground, theme.primary)
                }
            }
            Self::Secondary => {
                if outline {
                    (theme.card, theme.muted_foreground, theme.border)
                } else {
                    (theme.secondary, theme.secondary_foreground, theme.border)
                }
            }
            Self::Destructive => {
                if outline {
                    (
                        theme.destructive_surface(),
                        theme.destructive,
                        theme.destructive.opacity(0.45),
                    )
                } else {
                    (theme.destructive, theme.destructive_foreground, theme.destructive)
                }
            }
            Self::Success => {
                let s = theme.status_success();
                (theme.status_success_surface(), s, s.opacity(0.42))
            }
            Self::Warning => {
                let w = theme.status_warning();
                (theme.status_warning_surface(), w, w.opacity(0.42))
            }
            Self::Info => {
                let a = theme.status_active();
                (theme.status_active_surface(), a, a.opacity(0.42))
            }
            Self::Custom {
                background,
                foreground,
                border,
            } => (background, foreground, border),
        }
    }
}

type CloseHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Compact metadata label with semantic tone, outline, pill, icon, and optional close button.
#[derive(IntoElement)]
pub struct Tag {
    id: Option<ElementId>,
    style: StyleRefinement,
    label: Option<SharedString>,
    variant: TagVariant,
    outline: bool,
    pill: bool,
    size: ControlSize,
    icon: Option<Lucide>,
    closable: bool,
    disabled: bool,
    on_close: Option<CloseHandler>,
    children: Vec<AnyElement>,
}

impl Tag {
    /// Creates a secondary tag with optional text label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self::empty().label(label)
    }

    /// Creates an empty container tag for custom child elements.
    pub fn empty() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            label: None,
            variant: TagVariant::Secondary,
            outline: false,
            pill: false,
            size: ControlSize::Sm,
            icon: None,
            closable: false,
            disabled: false,
            on_close: None,
            children: Vec::new(),
        }
    }

    /// Creates a primary-toned tag.
    pub fn primary(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Primary)
    }

    /// Creates a secondary-toned tag.
    pub fn secondary(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Secondary)
    }

    /// Creates a destructive/danger-toned tag.
    pub fn destructive(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Destructive)
    }

    /// Alias for [`Tag::destructive`].
    pub fn danger(label: impl Into<SharedString>) -> Self {
        Self::destructive(label)
    }

    /// Creates a success-toned tag.
    pub fn success(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Success)
    }

    /// Creates a warning-toned tag.
    pub fn warning(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Warning)
    }

    /// Creates an informational tag.
    pub fn info(label: impl Into<SharedString>) -> Self {
        Self::new(label).variant(TagVariant::Info)
    }

    /// Creates a tag with custom background, foreground, and border colors.
    pub fn custom(
        label: impl Into<SharedString>,
        background: Hsla,
        foreground: Hsla,
        border: Hsla,
    ) -> Self {
        Self::new(label).variant(TagVariant::Custom {
            background,
            foreground,
            border,
        })
    }

    /// Sets an explicit element ID (recommended when `closable` is enabled).
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Replaces or sets the tag text label.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the semantic variant.
    pub fn variant(mut self, variant: TagVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Uses an outlined treatment rather than a solid fill.
    pub fn outline(mut self, outline: bool) -> Self {
        self.outline = outline;
        self
    }

    /// Uses pill rounding (`theme.radius_full()`) instead of `theme.radius_sm()`.
    pub fn pill(mut self, pill: bool) -> Self {
        self.pill = pill;
        self
    }

    /// Prepends a Lucide icon to the tag content.
    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shows a dismiss button on the trailing edge.
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Disables the close action and dims the tag.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers a handler invoked when the close button is clicked.
    pub fn on_close<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.closable = true;
        self.on_close = Some(Rc::new(f));
        self
    }
}

impl Styled for Tag {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Tag {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Tag {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl ParentElement for Tag {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Tag {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (bg, fg, border) = self.variant.colors(self.outline, cx);

        let (height, px_pad, font_px, icon_px) = match self.size {
            ControlSize::Xs => (px(20.0), px(6.0), px(11.0), px(10.0)),
            ControlSize::Sm => (px(22.0), px(8.0), px(11.5), px(11.0)),
            ControlSize::Md => (px(26.0), px(10.0), px(12.5), px(12.5)),
            ControlSize::Lg => (px(30.0), px(12.0), px(13.5), px(14.0)),
        };

        let radius = if self.pill {
            theme.radius_full()
        } else {
            theme.radius_sm()
        };

        let resolved_id = self.id.unwrap_or_else(|| {
            ElementId::Name(
                self.label
                    .clone()
                    .unwrap_or_else(|| SharedString::from("tag")),
            )
        });

        let close_id = slot_id(&resolved_id, "close");
        let on_close = self.on_close;
        let disabled = self.disabled;

        let caller_sized = self.style.size.width.is_some() || self.style.flex_grow.is_some();
        let mut root = div()
            .id(resolved_id)
            .flex()
            .flex_shrink_0()
            .max_w_full()
            .overflow_hidden()
            .items_center()
            .h(height)
            .px(px_pad)
            .gap_1p5()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .text_size(font_px)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .disabled_style(disabled)
            .when_some(self.icon, |d, ic| {
                d.child(div().flex_shrink_0().child(Icon::new(ic).size(icon_px).color(fg)))
            })
            .when_some(self.label, |d, lbl| d.child(div().min_w_0().truncate().child(lbl)))
            .children(self.children);

        if self.closable {
            root = root.child(
                div()
                    .id(close_id)
                    .size(icon_px + px(4.0))
                    .flex_shrink_0()
                    .rounded(theme.radius_full())
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!disabled, |d| {
                        d.hover(|s| s.bg(fg.opacity(0.14)))
                            .active(|s| s.bg(fg.opacity(0.24)))
                            .when_some(on_close, |d, cb| {
                                d.on_click(move |ev, window, cx| {
                                    cx.stop_propagation();
                                    cb(ev, window, cx);
                                })
                            })
                    })
                    .child(Icon::new(Lucide::X).size(icon_px).color(fg.opacity(0.85))),
            );
        }

        let styled = refine_style(root, &self.style);
        if caller_sized {
            styled.into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .max_w_full()
                .child(styled)
                .into_any_element()
        }
    }
}
