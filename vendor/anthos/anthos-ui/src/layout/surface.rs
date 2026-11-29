//! Token-locked [`Surface`] container with automatic nested [`concentric_radius`]
//! computation and automatic `Card`-inside-`Card` flattening into hairline [`SurfaceTone::Inset`].

use std::cell::Cell;

use anthos_core::{refine_style, shadow_xs, ActiveTheme, Space, Theme};
use gpui::{
    div, prelude::*, px, AnyElement, App, Bounds, Element, ElementId, FontWeight, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceTone {
    Canvas,
    #[default]
    Card,
    Muted,
    Inset,
    Accent,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceParentCtx {
    pub outer_radius: Pixels,
    pub outer_pad: Pixels,
    pub inside_card: bool,
}

thread_local! {
    static SURFACE_CTX: Cell<Option<SurfaceParentCtx>> = const { Cell::new(None) };
}

/// Returns the enclosing [`Surface`] / [`Card`](crate::Card) geometry during child layout/render.
#[inline]
pub fn current_surface_context() -> Option<SurfaceParentCtx> {
    SURFACE_CTX.with(Cell::get)
}

struct SurfaceCtxGuard {
    prev: Option<SurfaceParentCtx>,
}

impl SurfaceCtxGuard {
    #[inline]
    fn enter(ctx: SurfaceParentCtx) -> Self {
        let prev = SURFACE_CTX.with(|c| {
            let old = c.get();
            c.set(Some(ctx));
            old
        });
        Self { prev }
    }
}

impl Drop for SurfaceCtxGuard {
    #[inline]
    fn drop(&mut self) {
        SURFACE_CTX.with(|c| c.set(self.prev));
    }
}

/// Element scope propagating parent corner geometry and card nesting state into child layout/prepaint.
pub struct SurfaceScope {
    ctx: SurfaceParentCtx,
    child: AnyElement,
}

impl SurfaceScope {
    pub fn new(ctx: SurfaceParentCtx, child: impl IntoElement) -> Self {
        Self {
            ctx,
            child: child.into_any_element(),
        }
    }
}

impl Element for SurfaceScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let _guard = SurfaceCtxGuard::enter(self.ctx);
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _req: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let _guard = SurfaceCtxGuard::enter(self.ctx);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _req: &mut Self::RequestLayoutState,
        _pre: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Resolves effective tone and corner radius, automatically flattening nested `Card` inside `Card`
/// and computing concentric radii from the parent container's inset.
pub fn resolve_surface_geometry(
    tone: SurfaceTone,
    parent: Option<SurfaceParentCtx>,
    theme: &Theme,
) -> (SurfaceTone, Pixels) {
    let effective_tone = match (tone, parent) {
        (SurfaceTone::Card, Some(p)) if p.inside_card => SurfaceTone::Inset,
        _ => tone,
    };
    let radius = match parent {
        Some(p) => theme.concentric_radius(p.outer_radius, p.outer_pad),
        None => match effective_tone {
            SurfaceTone::Card => theme.control_radius(theme.radius_xl()),
            SurfaceTone::Inset => theme.control_radius(theme.radius_md()),
            _ => theme.control_radius(theme.radius_lg()),
        },
    };
    (effective_tone, radius)
}

/// Token-locked container surface with optional header, automatic card-nesting prevention, and concentric radii.
#[derive(IntoElement)]
pub struct Surface {
    style: StyleRefinement,
    tone: SurfaceTone,
    padding: Space,
    gap: Space,
    title: Option<SharedString>,
    description: Option<SharedString>,
    header_action: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl Default for Surface {
    fn default() -> Self {
        Self::new()
    }
}

impl Surface {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            tone: SurfaceTone::Card,
            padding: Space::Lg,
            gap: Space::Md,
            title: None,
            description: None,
            header_action: None,
            children: Vec::new(),
        }
    }

    pub fn card() -> Self {
        Self::new().tone(SurfaceTone::Card)
    }

    pub fn muted() -> Self {
        Self::new().tone(SurfaceTone::Muted)
    }

    pub fn inset() -> Self {
        Self::new().tone(SurfaceTone::Inset)
    }

    pub fn canvas() -> Self {
        Self::new().tone(SurfaceTone::Canvas)
    }

    pub fn tone(mut self, tone: SurfaceTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn padding(mut self, padding: Space) -> Self {
        self.padding = padding;
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn header_action(mut self, action: impl IntoElement) -> Self {
        self.header_action = Some(action.into_any_element());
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

impl Styled for Surface {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Surface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Surface {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let pad_px = theme.space(self.padding);
        let gap_px = theme.space(self.gap);
        let parent = current_surface_context();
        let (tone, radius) = resolve_surface_geometry(self.tone, parent, &theme);

        let mut root = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(pad_px)
            .gap(gap_px)
            .rounded(radius);

        let eff_border = theme.effective_border();
        root = match tone {
            SurfaceTone::Canvas => root.bg(theme.background),
            SurfaceTone::Card => root
                .bg(theme.card_surface_bg())
                .border_1()
                .border_color(eff_border)
                .when(theme.profile.shadow_strength() > 0.0, |d| {
                    d.shadow(shadow_xs())
                }),
            SurfaceTone::Muted => root
                .bg(theme.muted.opacity(0.45))
                .border_1()
                .border_color(eff_border),
            SurfaceTone::Inset => root
                .bg(theme.background)
                .border_1()
                .border_color(eff_border.opacity((eff_border.a * 0.75).clamp(0.0, 1.0))),
            SurfaceTone::Accent => root
                .bg(theme.accent.opacity(0.55))
                .border_1()
                .border_color(eff_border),
            SurfaceTone::Danger => root
                .bg(theme.destructive.opacity(0.10))
                .border_1()
                .border_color(theme.destructive.opacity(0.45)),
        };

        let has_hdr =
            self.title.is_some() || self.description.is_some() || self.header_action.is_some();
        if has_hdr {
            let mut text_col = div().flex_1().min_w_0().flex().flex_col().gap(px(2.0));
            if let Some(t) = self.title {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(t),
                );
            }
            if let Some(d) = self.description {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(d),
                );
            }
            let mut hdr_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .justify_between()
                .gap(theme.space(Space::Sm))
                .child(text_col);
            if let Some(act) = self.header_action {
                hdr_row = hdr_row.child(div().flex_shrink_0().child(act));
            }
            root = root.child(hdr_row);
        }

        let child_ctx = SurfaceParentCtx {
            outer_radius: radius,
            outer_pad: pad_px,
            inside_card: parent.is_some_and(|p| p.inside_card)
                || matches!(tone, SurfaceTone::Card),
        };
        let scoped_body = SurfaceScope::new(
            child_ctx,
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(gap_px)
                .children(self.children),
        );

        refine_style(root.child(scoped_body), &self.style)
    }
}
