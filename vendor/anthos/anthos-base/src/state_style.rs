//! Flex layout shorthands (`h_flex`, `v_flex`) and deterministic interactive [`StateStyle`] cascade.

use anthos_core::{InteractionState, WidgetStatus};
use gpui::{div, Div, StyleRefinement, Styled};
use refineable::Refineable as _;

/// Standard horizontal flex row centered along the cross axis (`flex items-center`).
pub fn h_flex() -> Div {
    div().flex().flex_row().items_center()
}

/// Standard vertical flex column (`flex flex-col`).
pub fn v_flex() -> Div {
    div().flex().flex_col()
}

/// Composable state-dependent styling layers merged with deterministic precedence:
/// `base -> selected -> open -> disabled`.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct StateStyle {
    pub base: StyleRefinement,
    pub hover: StyleRefinement,
    pub active: StyleRefinement,
    pub focus: StyleRefinement,
    pub selected: StyleRefinement,
    pub open: StyleRefinement,
    pub disabled: StyleRefinement,
}

impl StateStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn base(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.base = f(self.base);
        self
    }

    pub fn hover(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.hover = f(self.hover);
        self
    }

    pub fn active(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.active = f(self.active);
        self
    }

    pub fn focus(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.focus = f(self.focus);
        self
    }

    pub fn selected(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.selected = f(self.selected);
        self
    }

    pub fn open(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.open = f(self.open);
        self
    }

    pub fn disabled(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.disabled = f(self.disabled);
        self
    }

    /// Merges state refinements cleanly in priority order: `base -> selected -> open -> disabled`.
    pub fn resolve_style(&self, selected: bool, open: bool, disabled: bool) -> StyleRefinement {
        let mut out = self.base.clone();
        if selected {
            out.refine(&self.selected);
        }
        if open {
            out.refine(&self.open);
        }
        if disabled {
            out.refine(&self.disabled);
        }
        out
    }

    /// Applies the resolved state refinement directly onto any [`Styled`] element.
    pub fn apply<E: Styled>(&self, mut el: E, selected: bool, open: bool, disabled: bool) -> E {
        let resolved = self.resolve_style(selected, open, disabled);
        el.style().refine(&resolved);
        el
    }

    /// Merges state refinements using a unified [`WidgetStatus`] descriptor in priority order:
    /// `base -> hover -> active -> focus -> selected -> open -> disabled`.
    pub fn resolve_status(&self, status: WidgetStatus) -> StyleRefinement {
        let mut out = self.base.clone();
        if status.interaction == InteractionState::Hovered {
            out.refine(&self.hover);
        }
        if status.interaction == InteractionState::Pressed {
            out.refine(&self.active);
        }
        if status.focused {
            out.refine(&self.focus);
        }
        if status.selected {
            out.refine(&self.selected);
        }
        if status.open {
            out.refine(&self.open);
        }
        if status.is_disabled() {
            out.refine(&self.disabled);
        }
        out
    }

    /// Applies [`Self::resolve_status`] onto any [`Styled`] element.
    pub fn apply_status<E: Styled>(&self, mut el: E, status: WidgetStatus) -> E {
        let resolved = self.resolve_status(status);
        el.style().refine(&resolved);
        el
    }
}

/// Applies a [`StyleRefinement`] suffix onto any [`Styled`] element after component defaults.
pub fn refine_element_style<E: Styled>(mut el: E, extra: &StyleRefinement) -> E {
    el.style().refine(extra);
    el
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{black, blue, px, red, white};

    #[test]
    fn state_style_precedence_is_deterministic() {
        let style = StateStyle::new()
            .base(|s| s.bg(black()).opacity(1.0).rounded(px(4.0)))
            .selected(|s| s.bg(blue()).opacity(0.9))
            .open(|s| s.bg(red()).opacity(0.8))
            .disabled(|s| s.bg(white()).opacity(0.5));

        let base_only = style.resolve_style(false, false, false);
        assert_eq!(base_only.opacity, Some(1.0));
        assert_eq!(base_only.background, Some(black().into()));

        let selected = style.resolve_style(true, false, false);
        assert_eq!(selected.opacity, Some(0.9));
        assert_eq!(selected.background, Some(blue().into()));

        let open_beats_selected = style.resolve_style(true, true, false);
        assert_eq!(open_beats_selected.opacity, Some(0.8));
        assert_eq!(open_beats_selected.background, Some(red().into()));

        let disabled_wins = style.resolve_style(true, true, true);
        assert_eq!(disabled_wins.opacity, Some(0.5));
        assert_eq!(disabled_wins.background, Some(white().into()));

        let hovered = style.resolve_status(WidgetStatus {
            interaction: InteractionState::Hovered,
            ..WidgetStatus::idle()
        });
        assert_eq!(hovered.opacity, Some(1.0));
    }
}
