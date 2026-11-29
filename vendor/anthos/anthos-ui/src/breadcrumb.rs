use std::rc::Rc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::child_id;
use gpui::{
    div, prelude::*, px, App, ClickEvent, ElementId, FontWeight, IntoElement,
    RenderOnce, Role, SharedString, StyleRefinement, Styled, Window,
};

type BreadcrumbClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Single entry within a [`Breadcrumb`] trail.
#[derive(Clone)]
pub struct BreadcrumbItem {
    pub label: SharedString,
    pub is_active: bool,
    pub icon: Option<Lucide>,
    pub disabled: bool,
    pub on_click: Option<BreadcrumbClick>,
}

impl BreadcrumbItem {
    /// Creates a new breadcrumb segment.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            is_active: false,
            icon: None,
            disabled: false,
            on_click: None,
        }
    }

    /// Marks this segment as the active current page.
    pub fn active(mut self, is_active: bool) -> Self {
        self.is_active = is_active;
        self
    }

    /// Prepends a Lucide icon to this breadcrumb segment.
    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Disables interaction for this breadcrumb segment.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers an activation click handler (only clickable items display pointing cursor/hover).
    pub fn on_click<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_click = Some(Rc::new(f));
        self
    }
}

/// Hierarchical navigation breadcrumb trail with chevron separators and optional ellipsis collapsing.
#[derive(IntoElement)]
pub struct Breadcrumb {
    id: ElementId,
    style: StyleRefinement,
    size: ControlSize,
    separator: Option<Lucide>,
    max_items: Option<usize>,
    items: Vec<BreadcrumbItem>,
}

impl Breadcrumb {
    pub fn new() -> Self {
        Self {
            id: ElementId::Name(SharedString::from("breadcrumb")),
            style: StyleRefinement::default(),
            size: ControlSize::Md,
            separator: Some(Lucide::ChevronRight),
            max_items: None,
            items: Vec::new(),
        }
    }

    /// Attaches an explicit element ID.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Overrides the separator Lucide icon (pass `None` to use text `/`).
    pub fn separator(mut self, icon: Option<Lucide>) -> Self {
        self.separator = icon;
        self
    }

    /// Collapses middle entries with an ellipsis when count exceeds `max` (minimum `3`).
    pub fn max_items(mut self, max: usize) -> Self {
        self.max_items = Some(max.max(3));
        self
    }

    pub fn item(mut self, label: impl Into<SharedString>, is_active: bool) -> Self {
        self.items
            .push(BreadcrumbItem::new(label).active(is_active));
        self
    }

    /// Appends a configured [`BreadcrumbItem`].
    pub fn entry(mut self, item: BreadcrumbItem) -> Self {
        self.items.push(item);
        self
    }
}

impl Default for Breadcrumb {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Breadcrumb {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Sizable for Breadcrumb {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for BreadcrumbItem {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

enum RenderCrumb {
    Item(BreadcrumbItem),
    Ellipsis,
}

impl RenderOnce for Breadcrumb {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let font_px = match self.size {
            ControlSize::Xs => px(11.5),
            ControlSize::Sm => px(12.5),
            ControlSize::Md => px(13.5),
            ControlSize::Lg => px(14.5),
        };
        let icon_px = match self.size {
            ControlSize::Xs | ControlSize::Sm => px(12.0),
            ControlSize::Md => px(13.5),
            ControlSize::Lg => px(15.0),
        };

        let items = self.items;
        let visible: Vec<RenderCrumb> = match self.max_items {
            Some(max) if items.len() > max => {
                let tail_keep = max - 2;
                let tail_start = items.len().saturating_sub(tail_keep);
                let mut out = Vec::with_capacity(max);
                let mut iter = items.into_iter().enumerate();
                while let Some((idx, it)) = iter.next() {
                    if idx == 0 {
                        out.push(RenderCrumb::Item(it));
                        if tail_start > 1 {
                            out.push(RenderCrumb::Ellipsis);
                        }
                    } else if idx >= tail_start {
                        out.push(RenderCrumb::Item(it));
                    }
                }
                out
            }
            _ => items.into_iter().map(RenderCrumb::Item).collect(),
        };

        let total = visible.len();
        let parent_id = self.id.clone();

        let root = div()
            .id(self.id)
            .role(Role::Group)
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .text_size(font_px)
            .children(visible.into_iter().enumerate().map(|(idx, crumb)| {
                let is_last = idx + 1 == total;
                let sep = (!is_last).then(|| match self.separator {
                    Some(ic) => Icon::new(ic)
                        .size(icon_px)
                        .color(theme.muted_foreground)
                        .into_any_element(),
                    None => div()
                        .text_color(theme.muted_foreground)
                        .child("/")
                        .into_any_element(),
                });

                let seg = match crumb {
                    RenderCrumb::Ellipsis => div()
                        .px_1()
                        .text_color(theme.muted_foreground)
                        .child("…")
                        .into_any_element(),
                    RenderCrumb::Item(item) => {
                        let clickable = item.on_click.is_some() && !item.disabled && !item.is_active;
                        let fg = if item.is_active {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        };
                        let hover_fg = theme.foreground;
                        div()
                            .id(child_id(&parent_id, "crumb", idx))
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded(theme.radius_xs())
                            .text_color(fg)
                            .when(item.is_active, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(item.disabled, |d| d.opacity(0.45))
                            .when(clickable, |d| {
                                d.hover(move |s| s.text_color(hover_fg).underline())
                                    .when_some(item.on_click, |el, cb| {
                                        el.on_click(move |ev, win, app| cb(ev, win, app))
                                    })
                            })
                            .when_some(item.icon, |d, ic| {
                                d.child(div().flex_shrink_0().child(Icon::new(ic).size(icon_px).color(fg)))
                            })
                            .child(div().min_w_0().truncate().child(item.label))
                            .into_any_element()
                    }
                };

                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(seg)
                    .children(sep)
            }));

        refine_style(root, &self.style)
    }
}
