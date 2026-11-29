use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme};
use anthos_primitives::child_id;
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

#[derive(Clone, Debug)]
pub struct BubbleReaction {
    pub emoji: SharedString,
    pub count: usize,
    pub active: bool,
}

impl BubbleReaction {
    pub fn new(emoji: impl Into<SharedString>, count: usize, active: bool) -> Self {
        Self {
            emoji: emoji.into(),
            count,
            active,
        }
    }
}

#[derive(IntoElement)]
pub struct BubbleReactions {
    id: ElementId,
    reactions: Vec<BubbleReaction>,
    style: StyleRefinement,
    on_toggle: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl BubbleReactions {
    pub fn new(id: impl Into<ElementId>, reactions: Vec<BubbleReaction>) -> Self {
        Self {
            id: id.into(),
            reactions,
            style: StyleRefinement::default(),
            on_toggle: None,
        }
    }

    pub fn on_toggle(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }
}

impl Styled for BubbleReactions {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for BubbleReactions {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let cb = self.on_toggle;

        let root = div()
            .id(self.id.clone())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(
                self.reactions
                    .into_iter()
                    .enumerate()
                    .filter(|(_, r)| r.count > 0)
                    .map(|(idx, r)| {
                        let chip_id = child_id(&self.id, "rxn", idx);
                        let toggle = cb.clone();
                        let mut pill = div()
                            .id(chip_id)
                            .px_2()
                            .py_0p5()
                            .rounded(theme.radius_full())
                            .border_1()
                            .border_color(if r.active {
                                theme.primary.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .bg(if r.active {
                                theme.primary.opacity(0.14)
                            } else {
                                theme.card
                            })
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs();

                        if let Some(handler) = toggle {
                            pill = pill
                                .hover(|s| s.bg(theme.accent))
                                .on_click(move |_, win, app| handler(idx, win, app));
                        }

                        pill.child(r.emoji).child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if r.active {
                                    theme.primary
                                } else {
                                    theme.muted_foreground
                                })
                                .child(SharedString::from(r.count.to_string())),
                        )
                    }),
            );

        refine_style(root, &self.style)
    }
}

/// Consecutive bubbles from a single speaker (`gap-1`).
#[derive(IntoElement, Default)]
pub struct BubbleGroup {
    align_end: bool,
    bubbles: Vec<AnyElement>,
    style: StyleRefinement,
}

impl BubbleGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn align_end(mut self, end: bool) -> Self {
        self.align_end = end;
        self
    }

    pub fn bubble(mut self, bubble: impl IntoElement) -> Self {
        self.bubbles.push(bubble.into_any_element());
        self
    }
}

impl ParentElement for BubbleGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.bubbles.extend(elements);
    }
}

impl Styled for BubbleGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for BubbleGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let root = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .when(self.align_end, |d| d.items_end())
            .when(!self.align_end, |d| d.items_start())
            .children(self.bubbles);

        refine_style(root, &self.style)
    }
}
