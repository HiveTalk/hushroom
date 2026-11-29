//! Constrained flex and responsive grid primitives (`VStack`, `HStack`, `ResponsiveGrid`, `SplitView`)
//! guaranteeing `.min_w_0()` + explicit width sizing and semantic [`Space`] tokens.

use std::cell::RefCell;

use anthos_core::{refine_style, ActiveTheme, Space};
use anthos_primitives::{slot_id, ContainerQuery, ContainerTier};
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, IntoElement, ParentElement, Pixels, RenderOnce,
    StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StackAlign {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StackJustify {
    #[default]
    Start,
    Center,
    End,
    Between,
}

/// Vertical stack that always enforces `.w_full().min_w_0()` and semantic [`Space`] gaps.
#[derive(IntoElement)]
pub struct VStack {
    style: StyleRefinement,
    gap: Space,
    padding: Option<Space>,
    align: StackAlign,
    justify: StackJustify,
    children: Vec<AnyElement>,
}

impl Default for VStack {
    fn default() -> Self {
        Self::new()
    }
}

impl VStack {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            gap: Space::Md,
            padding: None,
            align: StackAlign::Stretch,
            justify: StackJustify::Start,
            children: Vec::new(),
        }
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn padding(mut self, padding: Space) -> Self {
        self.padding = Some(padding);
        self
    }

    pub fn align(mut self, align: StackAlign) -> Self {
        self.align = align;
        self
    }

    pub fn justify(mut self, justify: StackJustify) -> Self {
        self.justify = justify;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
        self
    }
}

pub fn vstack() -> VStack {
    VStack::new()
}

impl Styled for VStack {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for VStack {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for VStack {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let gap_px = theme.space(self.gap);
        let pad_px = self.padding.map(|p| theme.space(p));

        let mut d = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(gap_px);
        if let Some(p) = pad_px {
            d = d.p(p);
        }
        d = match self.align {
            StackAlign::Start => d.items_start(),
            StackAlign::Center => d.items_center(),
            StackAlign::End => d.items_end(),
            StackAlign::Stretch => d,
        };
        d = match self.justify {
            StackJustify::Start => d.justify_start(),
            StackJustify::Center => d.justify_center(),
            StackJustify::End => d.justify_end(),
            StackJustify::Between => d.justify_between(),
        };
        refine_style(d.children(self.children), &self.style)
    }
}

/// Horizontal stack with optional wrapping and semantic [`Space`] gaps.
#[derive(IntoElement)]
pub struct HStack {
    style: StyleRefinement,
    gap: Space,
    padding: Option<Space>,
    align: StackAlign,
    justify: StackJustify,
    wrap: bool,
    fill_width: bool,
    children: Vec<AnyElement>,
}

impl Default for HStack {
    fn default() -> Self {
        Self::new()
    }
}

impl HStack {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            gap: Space::Sm,
            padding: None,
            align: StackAlign::Center,
            justify: StackJustify::Start,
            wrap: false,
            fill_width: false,
            children: Vec::new(),
        }
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn padding(mut self, padding: Space) -> Self {
        self.padding = Some(padding);
        self
    }

    pub fn align(mut self, align: StackAlign) -> Self {
        self.align = align;
        self
    }

    pub fn justify(mut self, justify: StackJustify) -> Self {
        self.justify = justify;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn fill_width(mut self, fill_width: bool) -> Self {
        self.fill_width = fill_width;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
        self
    }
}

pub fn hstack() -> HStack {
    HStack::new()
}

impl Styled for HStack {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for HStack {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for HStack {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let gap_px = theme.space(self.gap);
        let pad_px = self.padding.map(|p| theme.space(p));

        let mut d = div()
            .min_w_0()
            .flex()
            .flex_row()
            .gap(gap_px);
        if self.fill_width {
            d = d.w_full();
        }
        if self.wrap {
            d = d.flex_wrap();
        }
        if let Some(p) = pad_px {
            d = d.p(p);
        }
        d = match self.align {
            StackAlign::Start => d.items_start(),
            StackAlign::Center => d.items_center(),
            StackAlign::End => d.items_end(),
            StackAlign::Stretch => d.items_stretch(),
        };
        d = match self.justify {
            StackJustify::Start => d.justify_start(),
            StackJustify::Center => d.justify_center(),
            StackJustify::End => d.justify_end(),
            StackJustify::Between => d.justify_between(),
        };
        refine_style(d.children(self.children), &self.style)
    }
}

/// Container-query-driven grid adapting columns cleanly across Compact / Medium / Expanded widths.
#[derive(IntoElement)]
pub struct ResponsiveGrid {
    id: ElementId,
    style: StyleRefinement,
    cols: (usize, usize, usize),
    gap: Space,
    children: Vec<AnyElement>,
}

impl ResponsiveGrid {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            cols: (1, 2, 3),
            gap: Space::Md,
            children: Vec::new(),
        }
    }

    /// Sets column counts for `(Compact < 520px, Medium 520..920px, Expanded >= 920px)`.
    pub fn cols(mut self, compact: usize, medium: usize, expanded: usize) -> Self {
        self.cols = (compact.max(1), medium.max(1), expanded.max(1));
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(|c| c.into_any_element()));
        self
    }
}

pub fn responsive_grid(id: impl Into<ElementId>) -> ResponsiveGrid {
    ResponsiveGrid::new(id)
}

impl Styled for ResponsiveGrid {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ResponsiveGrid {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ResponsiveGrid {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let gap_px = cx.theme().space(self.gap);
        let (c_cols, m_cols, e_cols) = self.cols;
        let items_cell = RefCell::new(self.children);

        let cq = ContainerQuery::new(self.id, move |metrics, _win, _cx| {
            let cols = match metrics.tier {
                ContainerTier::Compact => c_cols,
                ContainerTier::Medium => m_cols,
                ContainerTier::Expanded | ContainerTier::Ultrawide => e_cols,
            };
            let items = std::mem::take(&mut *items_cell.borrow_mut());
            let mut rows = div().w_full().min_w_0().flex().flex_col().gap(gap_px);
            let mut iter = items.into_iter();
            loop {
                let mut row = div().w_full().min_w_0().flex().gap(gap_px);
                let mut count = 0usize;
                for _ in 0..cols {
                    if let Some(el) = iter.next() {
                        row = row.child(div().flex_1().min_w_0().child(el));
                        count += 1;
                    } else {
                        break;
                    }
                }
                if count == 0 {
                    break;
                }
                for _ in count..cols {
                    row = row.child(div().flex_1().min_w_0());
                }
                rows = rows.child(row);
            }
            rows.into_any_element()
        })
        .tier_only(true);

        refine_style(div().w_full().min_w_0().child(cq), &self.style)
    }
}

/// Master-detail / inspector split that collapses cleanly into vertical flow on narrow widths.
#[derive(IntoElement)]
pub struct SplitView {
    id: ElementId,
    style: StyleRefinement,
    primary: AnyElement,
    secondary: AnyElement,
    breakpoint: f32,
    primary_width: Option<Pixels>,
    gap: Space,
}

impl SplitView {
    pub fn new(
        id: impl Into<ElementId>,
        primary: impl IntoElement,
        secondary: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            primary: primary.into_any_element(),
            secondary: secondary.into_any_element(),
            breakpoint: 720.0,
            primary_width: None,
            gap: Space::Lg,
        }
    }

    pub fn breakpoint(mut self, width_px: f32) -> Self {
        self.breakpoint = width_px.max(320.0);
        self
    }

    pub fn primary_width(mut self, width: Pixels) -> Self {
        self.primary_width = Some(width);
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }
}

pub fn split_view(
    id: impl Into<ElementId>,
    primary: impl IntoElement,
    secondary: impl IntoElement,
) -> SplitView {
    SplitView::new(id, primary, secondary)
}

impl Styled for SplitView {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SplitView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let gap_px = cx.theme().space(self.gap);
        let bp = self.breakpoint;
        let p_width = self.primary_width;
        let pair_cell = RefCell::new(Some((self.primary, self.secondary)));
        let gid_outer = self.id.clone();
        let gid = self.id.clone();

        let cq = ContainerQuery::new(self.id, move |metrics, _win, _cx| {
            let Some((first, second)) = pair_cell.borrow_mut().take() else {
                return div().into_any_element();
            };
            if metrics.width_px < bp {
                div()
                    .id(slot_id(&gid, "stacked"))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(gap_px)
                    .child(div().w_full().min_w_0().child(first))
                    .child(div().w_full().min_w_0().child(second))
                    .into_any_element()
            } else {
                let first_slot = match p_width {
                    Some(w) => div().w(w).flex_shrink_0().min_w_0().child(first),
                    None => div().flex_1().min_w_0().child(first),
                };
                div()
                    .id(slot_id(&gid, "side_by_side"))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(gap_px)
                    .child(first_slot)
                    .child(div().flex_1().min_w_0().child(second))
                    .into_any_element()
            }
        })
        .tier_only(true);

        refine_style(
            div().id(slot_id(&gid_outer, "wrap")).w_full().min_w_0().child(cq),
            &self.style,
        )
    }
}
