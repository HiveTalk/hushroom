//! Agentic human-in-the-loop questionnaire prompt matching `shadcn/ui` v4 (`registry/bases/radix/ui/questionnaire.tsx`).
//!
//! Upstream class spec:
//! - Card container: `flex flex-col overflow-hidden rounded-xl border border-border bg-card shadow-xs`
//! - Option row: `group/choice flex items-start justify-between gap-3 rounded-lg border border-border px-3.5 py-2.5 cursor-pointer data-[selected=true]:border-primary data-[selected=true]:bg-primary/8`
//! - Footer: `flex items-center justify-between border-t border-border bg-muted/30 px-4 py-2.5`

mod render;

use std::sync::Arc;

use anthos_core::Disableable;
use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

#[derive(Clone, Debug)]
pub struct QuestionnaireOption {
    pub value: SharedString,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub recommended: bool,
}

impl QuestionnaireOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            recommended: false,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn recommended(mut self, rec: bool) -> Self {
        self.recommended = rec;
        self
    }
}

#[derive(IntoElement)]
pub struct Questionnaire {
    pub(super) id: ElementId,
    pub(super) step_label: Option<SharedString>,
    pub(super) question: SharedString,
    pub(super) subtitle: Option<SharedString>,
    pub(super) options: Vec<QuestionnaireOption>,
    pub(super) multi_select: bool,
    pub(super) selected: Option<Vec<usize>>,
    pub(super) default_selected: Vec<usize>,
    pub(super) submitted: bool,
    pub(super) disabled: bool,
    pub(super) submit_label: SharedString,
    pub(super) style: StyleRefinement,
    pub(super) on_selection_change: Option<Arc<dyn Fn(Vec<usize>, &mut Window, &mut App) + 'static>>,
    pub(super) on_submit: Option<Arc<dyn Fn(Vec<usize>, &mut Window, &mut App) + 'static>>,
    pub(super) on_skip: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl Questionnaire {
    pub fn new(id: impl Into<ElementId>, question: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            step_label: None,
            question: question.into(),
            subtitle: None,
            options: Vec::new(),
            multi_select: false,
            selected: None,
            default_selected: vec![0],
            submitted: false,
            disabled: false,
            submit_label: "Confirm".into(),
            style: StyleRefinement::default(),
            on_selection_change: None,
            on_submit: None,
            on_skip: None,
        }
    }

    pub fn step_label(mut self, label: impl Into<SharedString>) -> Self {
        self.step_label = Some(label.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn option(mut self, opt: QuestionnaireOption) -> Self {
        self.options.push(opt);
        self
    }

    pub fn options(mut self, opts: impl IntoIterator<Item = QuestionnaireOption>) -> Self {
        self.options.extend(opts);
        self
    }

    pub fn multi_select(mut self, multi: bool) -> Self {
        self.multi_select = multi;
        self
    }

    pub fn selected(mut self, indices: Vec<usize>) -> Self {
        self.selected = Some(indices);
        self
    }

    pub fn default_selected(mut self, indices: Vec<usize>) -> Self {
        self.default_selected = indices;
        self
    }

    pub fn submitted(mut self, submitted: bool) -> Self {
        self.submitted = submitted;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn submit_label(mut self, label: impl Into<SharedString>) -> Self {
        self.submit_label = label.into();
        self
    }

    pub fn on_selection_change(
        mut self,
        handler: impl Fn(Vec<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Arc::new(handler));
        self
    }

    pub fn on_submit(
        mut self,
        handler: impl Fn(Vec<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submit = Some(Arc::new(handler));
        self
    }

    pub fn on_skip(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_skip = Some(Arc::new(handler));
        self
    }
}

impl Disableable for Questionnaire {
    fn with_disabled(self, disabled: bool) -> Self {
        Questionnaire::disabled(self, disabled)
    }
}

impl Styled for Questionnaire {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
