use std::rc::Rc;

use anthos_core::{
    is_focus_visible, refine_style, ActiveTheme, ControlSize, Disableable, Sizable,
    StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, CursorStyle, ElementId, FocusHandle,
    IntoElement, ParentElement, RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

type LinkClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Inline hyperlink element with accessible role, focus ring, optional URL opening, and trailing external icon.
#[derive(IntoElement)]
pub struct Link {
    id: ElementId,
    style: StyleRefinement,
    href: Option<SharedString>,
    external: bool,
    disabled: bool,
    size: ControlSize,
    aria_label: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    on_click: Option<LinkClickHandler>,
    children: Vec<AnyElement>,
}

impl Link {
    /// Creates a new link anchored to the given element ID.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            href: None,
            external: false,
            disabled: false,
            size: ControlSize::Md,
            aria_label: None,
            focus_handle: None,
            on_click: None,
            children: Vec::new(),
        }
    }

    /// Sets the target URL opened via `cx.open_url` if no custom `on_click` handler overrides it.
    pub fn href(mut self, href: impl Into<SharedString>) -> Self {
        self.href = Some(href.into());
        self
    }

    /// Shows a trailing external-link icon after the link content.
    pub fn external(mut self, external: bool) -> Self {
        self.external = external;
        self
    }

    /// Disables interaction and renders the link in muted text.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Sets the accessible label announced for the link.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    /// Provides an explicit focus handle for the link.
    pub fn focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus_handle = Some(focus);
        self
    }

    /// Registers a click handler invoked when an enabled link is activated.
    pub fn on_click<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl Styled for Link {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Link {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Link {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl ParentElement for Link {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Link {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let focus_visible = !self.disabled && is_focus_visible(&focus, window);

        let fg = if self.disabled {
            theme.muted_foreground
        } else {
            theme.link()
        };

        let icon_px = match self.size {
            ControlSize::Xs => px(10.0),
            ControlSize::Sm => px(11.0),
            ControlSize::Md => px(12.0),
            ControlSize::Lg => px(14.0),
        };

        let href = self.href;
        let on_click = self.on_click;
        let aria_label = self
            .aria_label
            .or_else(|| href.clone());

        let mut root = div()
            .id(self.id)
            .role(Role::Link)
            .when_some(aria_label, |d, label| d.aria_label(label))
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(self.size.font_px()))
            .line_height(px(self.size.font_px() * 1.35))
            .text_color(fg)
            .rounded(theme.radius_xs())
            .focus_ring(&theme, focus_visible)
            .when(!self.disabled, |d| {
                d.track_focus(&focus)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.underline().opacity(0.85))
                    .active(|s| s.opacity(0.70))
                    .on_click(move |ev, window, cx| {
                        if let Some(cb) = &on_click {
                            cb(ev, window, cx);
                        } else if let Some(url) = &href {
                            cx.open_url(url);
                        }
                    })
            })
            .when(self.disabled, |d| {
                d.cursor(CursorStyle::OperationNotAllowed).opacity(0.6)
            })
            .children(self.children);

        if self.external {
            root = root.child(
                Icon::new(Lucide::ExternalLink)
                    .size(icon_px)
                    .color(fg),
            );
        }

        refine_style(root, &self.style)
    }
}
