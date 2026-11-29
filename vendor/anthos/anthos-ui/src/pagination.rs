//! Pagination matching `shadcn/ui` v4 (`registry/new-york-v4/ui/pagination.tsx`),
//! upgraded with smart constant-slot truncation for 100+ page datasets and optional
//! `First` / `Last` edge controls.

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Disableable, Sizable};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, StyleRefinement, Styled, Window,
};

use crate::button::{Button, ButtonSize, ButtonVariant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaginationElement {
    Page(usize, bool),
    Ellipsis,
}

/// Compute a constant-width truncated pagination sequence (`1 … p-1 p p+1 … total`)
/// so `Previous` and `Next` buttons stay anchored in place while paging across 100+ pages.
pub fn compute_pagination_slots(
    current: usize,
    total: usize,
    sibling_count: usize,
) -> Vec<PaginationElement> {
    if total == 0 {
        return Vec::new();
    }
    let cur = current.clamp(1, total);
    let total_page_numbers = sibling_count * 2 + 5;

    if total <= total_page_numbers {
        return (1..=total)
            .map(|p| PaginationElement::Page(p, p == cur))
            .collect();
    }

    let left_sibling = cur.saturating_sub(sibling_count).max(1);
    let right_sibling = (cur + sibling_count).min(total);

    let show_left_dots = left_sibling > 2;
    let show_right_dots = right_sibling < total.saturating_sub(1);

    let mut out = Vec::with_capacity(total_page_numbers);

    if !show_left_dots && show_right_dots {
        let left_count = 3 + 2 * sibling_count;
        for p in 1..=left_count.min(total) {
            out.push(PaginationElement::Page(p, p == cur));
        }
        out.push(PaginationElement::Ellipsis);
        out.push(PaginationElement::Page(total, cur == total));
    } else if show_left_dots && !show_right_dots {
        let right_count = 3 + 2 * sibling_count;
        let start = total.saturating_sub(right_count) + 1;
        out.push(PaginationElement::Page(1, cur == 1));
        out.push(PaginationElement::Ellipsis);
        for p in start..=total {
            out.push(PaginationElement::Page(p, p == cur));
        }
    } else {
        out.push(PaginationElement::Page(1, cur == 1));
        out.push(PaginationElement::Ellipsis);
        for p in left_sibling..=right_sibling {
            out.push(PaginationElement::Page(p, p == cur));
        }
        out.push(PaginationElement::Ellipsis);
        out.push(PaginationElement::Page(total, cur == total));
    }

    out
}

#[derive(IntoElement)]
pub struct Pagination {
    id: ElementId,
    elements: Vec<PaginationElement>,
    total_pages: Option<usize>,
    current_page: Option<usize>,
    default_page: usize,
    sibling_count: usize,
    has_previous: bool,
    has_next: bool,
    show_edges: bool,
    size: ControlSize,
    disabled: bool,
    style: StyleRefinement,
    on_change: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl Pagination {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            elements: Vec::new(),
            total_pages: None,
            current_page: None,
            default_page: 1,
            sibling_count: 1,
            has_previous: true,
            has_next: true,
            show_edges: false,
            size: ControlSize::default(),
            disabled: false,
            style: StyleRefinement::default(),
            on_change: None,
        }
    }

    /// Configure smart truncated pagination for `1..=total` pages.
    pub fn total_pages(mut self, total: usize) -> Self {
        self.total_pages = Some(total.max(1));
        self
    }

    /// Set the active 1-based page index when using [`Pagination::total_pages`].
    pub fn current_page(mut self, page: usize) -> Self {
        self.current_page = Some(page.max(1));
        self
    }

    /// Set initial 1-based page when uncontrolled.
    pub fn default_page(mut self, page: usize) -> Self {
        self.default_page = page.max(1);
        self
    }

    /// Number of page buttons shown immediately adjacent to the active page (default `1`).
    pub fn sibling_count(mut self, siblings: usize) -> Self {
        self.sibling_count = siblings;
        self
    }

    /// Render `First` (`«`) and `Last` (`»`) jump buttons at the outer edges.
    pub fn show_edges(mut self, show_edges: bool) -> Self {
        self.show_edges = show_edges;
        self
    }

    /// Disable all pagination controls.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn page(mut self, page_num: usize, is_active: bool) -> Self {
        self.elements
            .push(PaginationElement::Page(page_num, is_active));
        self
    }

    pub fn ellipsis(mut self) -> Self {
        self.elements.push(PaginationElement::Ellipsis);
        self
    }

    pub fn previous(mut self, has_prev: bool) -> Self {
        self.has_previous = has_prev;
        self
    }

    pub fn next(mut self, has_next: bool) -> Self {
        self.has_next = has_next;
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Arc::new(handler));
        self
    }
}

impl Sizable for Pagination {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Pagination {
    fn with_disabled(self, disabled: bool) -> Self {
        Pagination::disabled(self, disabled)
    }
}

impl Styled for Pagination {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Pagination {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on_change = self.on_change;
        let btn_size = match self.size {
            ControlSize::Lg => ButtonSize::Default,
            ControlSize::Xs | ControlSize::Sm | ControlSize::Md => ButtonSize::Sm,
        };
        let is_disabled = self.disabled;

        let (resolved_elements, active_page, max_known_page, emit_page): (
            Vec<PaginationElement>,
            usize,
            usize,
            Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>,
        ) = if let Some(total) = self.total_pages {
            let ctrl = Controllable::new(
                slot_id(&self.id, "page"),
                self.current_page.map(|p| p.clamp(1, total)),
                self.default_page.clamp(1, total),
                window,
                cx,
            );
            let cur = ctrl.get().clamp(1, total);
            let emit = ctrl.emitter(on_change);
            (
                compute_pagination_slots(cur, total, self.sibling_count),
                cur,
                total,
                emit,
            )
        } else {
            let resolved_elements = self.elements;
            let active_page = self
                .current_page
                .or_else(|| {
                    resolved_elements.iter().find_map(|el| {
                        if let PaginationElement::Page(num, true) = el {
                            Some(*num)
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or(self.default_page);
            let max_known_page = resolved_elements
                .iter()
                .filter_map(|el| match el {
                    PaginationElement::Page(n, _) => Some(*n),
                    PaginationElement::Ellipsis => None,
                })
                .max()
                .unwrap_or(active_page);
            let emit: Arc<dyn Fn(usize, &mut Window, &mut App) + 'static> =
                Arc::new(move |page, w, app| {
                    if let Some(ref cb) = on_change {
                        cb(page, w, app);
                    }
                });
            (resolved_elements, active_page, max_known_page, emit)
        };

        let at_first = is_disabled || active_page <= 1;
        let at_last = is_disabled || active_page >= max_known_page;

        let pag_id = self.id.clone();
        let first_change = emit_page.clone();
        let prev_change = emit_page.clone();
        let next_change = emit_page.clone();
        let last_change = emit_page.clone();

        let root = div()
            .id(self.id)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_1()
            .w_full()
            .py_2()
            .when(self.show_edges, |this| {
                this.child(
                    Button::new(slot_id(&pag_id, "first"), "")
                        .icon(Lucide::ChevronsLeft)
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Icon)
                        .disabled(at_first)
                        .on_click(move |_ev, w, app| first_change(1, w, app)),
                )
            })
            .when(self.has_previous, |this| {
                let prev_page = active_page.saturating_sub(1).max(1);
                this.child(
                    Button::new(slot_id(&pag_id, "prev"), "Previous")
                        .icon(Lucide::ChevronLeft)
                        .variant(ButtonVariant::Ghost)
                        .size(btn_size)
                        .disabled(at_first)
                        .on_click(move |_ev, w, app| prev_change(prev_page, w, app)),
                )
            })
            .children(
                resolved_elements
                    .into_iter()
                    .enumerate()
                    .map(|(idx, el)| match el {
                        PaginationElement::Page(num, is_active) => {
                            let btn_id = child_id(&pag_id, "page", idx);
                            let variant = if is_active {
                                ButtonVariant::Outline
                            } else {
                                ButtonVariant::Ghost
                            };
                            let cb = emit_page.clone();
                            Button::new(btn_id, format!("{num}"))
                                .variant(variant)
                                .size(btn_size)
                                .disabled(is_disabled)
                                .on_click(move |_ev, w, app| cb(num, w, app))
                                .into_any_element()
                        }
                        PaginationElement::Ellipsis => div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(32.0))
                            .text_color(theme.muted_foreground)
                            .child(
                                Icon::new(Lucide::MoreHorizontal)
                                    .size(px(14.0))
                                    .color(theme.muted_foreground),
                            )
                            .into_any_element(),
                    }),
            )
            .when(self.has_next, |this| {
                let next_page = (active_page + 1).min(max_known_page);
                this.child(
                    Button::new(slot_id(&pag_id, "next"), "Next")
                        .trailing_icon(Lucide::ChevronRight)
                        .variant(ButtonVariant::Ghost)
                        .size(btn_size)
                        .disabled(at_last)
                        .on_click(move |_ev, w, app| next_change(next_page, w, app)),
                )
            })
            .when(self.show_edges, |this| {
                this.child(
                    Button::new(slot_id(&pag_id, "last"), "")
                        .icon(Lucide::ChevronsRight)
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Icon)
                        .disabled(at_last)
                        .on_click(move |_ev, w, app| last_change(max_known_page, w, app)),
                )
            });

        refine_style(root, &self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_100_pages_with_constant_seven_slots() {
        let start = compute_pagination_slots(1, 100, 1);
        assert_eq!(start.len(), 7);
        assert_eq!(start[0], PaginationElement::Page(1, true));
        assert_eq!(start[5], PaginationElement::Ellipsis);
        assert_eq!(start[6], PaginationElement::Page(100, false));

        let mid = compute_pagination_slots(50, 100, 1);
        assert_eq!(mid.len(), 7);
        assert_eq!(mid[0], PaginationElement::Page(1, false));
        assert_eq!(mid[1], PaginationElement::Ellipsis);
        assert_eq!(mid[2], PaginationElement::Page(49, false));
        assert_eq!(mid[3], PaginationElement::Page(50, true));
        assert_eq!(mid[4], PaginationElement::Page(51, false));
        assert_eq!(mid[5], PaginationElement::Ellipsis);
        assert_eq!(mid[6], PaginationElement::Page(100, false));

        let end = compute_pagination_slots(100, 100, 1);
        assert_eq!(end.len(), 7);
        assert_eq!(end[0], PaginationElement::Page(1, false));
        assert_eq!(end[1], PaginationElement::Ellipsis);
        assert_eq!(end[6], PaginationElement::Page(100, true));
    }
}
