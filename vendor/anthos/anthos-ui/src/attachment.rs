//! File, image & context chip attachments matching `shadcn/ui` v4 (`registry/new-york-v4/ui/attachment.tsx`).
//!
//! Upstream class spec:
//! - Group: `flex flex-wrap gap-2 data-[orientation=vertical]:flex-col`
//! - Item: `group/attachment relative inline-flex items-center gap-2.5 rounded-lg border border-border bg-card px-3 py-2 text-sm transition-colors data-[state=error]:border-destructive/60 data-[state=error]:bg-destructive/10`

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

use crate::spinner::{Spinner, SpinnerSize};

/// Lifecycle state of an [`Attachment`] chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AttachmentState {
    #[default]
    Idle,
    Uploading,
    Processing,
    Done,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AttachmentSize {
    #[default]
    Default,
    Sm,
    Xs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AttachmentOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(IntoElement)]
pub struct Attachment {
    id: ElementId,
    name: SharedString,
    meta: Option<SharedString>,
    icon: Lucide,
    state: AttachmentState,
    size: AttachmentSize,
    style: StyleRefinement,
    on_remove: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_click: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl Attachment {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            meta: None,
            icon: Lucide::File,
            state: AttachmentState::Idle,
            size: AttachmentSize::Default,
            style: StyleRefinement::default(),
            on_remove: None,
            on_click: None,
        }
    }

    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = icon;
        self
    }

    pub fn state(mut self, state: AttachmentState) -> Self {
        self.state = state;
        self
    }

    pub fn size(mut self, size: AttachmentSize) -> Self {
        self.size = size;
        self
    }

    pub fn on_remove(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Arc::new(handler));
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

impl Styled for Attachment {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Attachment {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_err = self.state == AttachmentState::Error;

        let leading: AnyElement = match self.state {
            AttachmentState::Uploading | AttachmentState::Processing => {
                Spinner::new(slot_id(&self.id, "spin"))
                    .size(SpinnerSize::Sm)
                    .into_any_element()
            }
            AttachmentState::Error => Icon::new(Lucide::AlertCircle)
                .size(px(14.0))
                .color(theme.destructive)
                .into_any_element(),
            AttachmentState::Done => Icon::new(Lucide::CheckCircle2)
                .size(px(14.0))
                .color(theme.chart[1])
                .into_any_element(),
            AttachmentState::Idle => Icon::new(self.icon)
                .size(px(14.0))
                .color(theme.muted_foreground)
                .into_any_element(),
        };

        let remove_btn = self.on_remove.map(|cb| {
            let rm_id = slot_id(&self.id, "remove");
            div()
                .id(rm_id)
                .size(px(18.0))
                .rounded(theme.radius_full())
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .hover(|s| s.bg(theme.accent).text_color(theme.foreground))
                .on_click(move |_, win, app| {
                    app.stop_propagation();
                    cb(win, app);
                })
                .child(Icon::new(Lucide::X).size(px(11.0)))
        });

        let mut root = div()
            .id(self.id)
            .rounded(theme.radius_md())
            .border_1()
            .border_color(if is_err {
                theme.destructive.opacity(0.6)
            } else {
                theme.border
            })
            .bg(if is_err {
                theme.destructive.opacity(0.10)
            } else {
                theme.card
            })
            .flex()
            .items_center()
            .gap_2();

        root = match self.size {
            AttachmentSize::Default => root.px_3().py_2(),
            AttachmentSize::Sm => root.px_2p5().py_1p5(),
            AttachmentSize::Xs => root.px_2().py_1(),
        };

        let body = if self.size == AttachmentSize::Xs {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_err {
                            theme.destructive
                        } else {
                            theme.foreground
                        })
                        .child(self.name),
                )
                .children(self.meta.map(|m| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(m)
                }))
        } else {
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_err {
                            theme.destructive
                        } else {
                            theme.foreground
                        })
                        .child(self.name),
                )
                .children(self.meta.map(|m| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(m)
                }))
        };

        root = root
            .child(
                div()
                    .size(px(26.0))
                    .flex_shrink_0()
                    .rounded(theme.radius_sm())
                    .bg(theme.muted.opacity(0.65))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(leading),
            )
            .child(body)
            .children(remove_btn);

        if let Some(cb) = self.on_click {
            root = root
                .hover(|s| s.bg(theme.accent.opacity(0.45)))
                .on_click(move |ev, win, app| cb(ev, win, app));
        }

        refine_style(root, &self.style)
    }
}

#[derive(IntoElement, Default)]
pub struct AttachmentGroup {
    orientation: AttachmentOrientation,
    items: Vec<AnyElement>,
    style: StyleRefinement,
}

impl AttachmentGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn orientation(mut self, orientation: AttachmentOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn attachment(mut self, item: impl IntoElement) -> Self {
        self.items.push(item.into_any_element());
        self
    }

    pub fn attachments(mut self, items: impl IntoIterator<Item = impl IntoElement>) -> Self {
        for item in items {
            self.items.push(item.into_any_element());
        }
        self
    }
}

impl ParentElement for AttachmentGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.items.extend(elements);
    }
}

impl Styled for AttachmentGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for AttachmentGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let base = div().flex().gap_2();
        let root = match self.orientation {
            AttachmentOrientation::Horizontal => base.flex_wrap().items_center().children(self.items),
            AttachmentOrientation::Vertical => base.w_full().min_w_0().flex_col().children(self.items),
        };
        refine_style(root, &self.style)
    }
}
