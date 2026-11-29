use std::sync::Arc;

use anthos_icons::Lucide;
use anthos_text::InputState;
use gpui::{App, ElementId, Entity, IntoElement, SharedString, Window};

/// Message role target for a [`PromptTemplateEditor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PromptTemplateRole {
    #[default]
    System,
    Developer,
    User,
}

impl PromptTemplateRole {
    pub const ALL: [PromptTemplateRole; 3] = [Self::System, Self::Developer, Self::User];

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Developer => "Developer",
            Self::User => "User",
        }
    }

    pub const fn icon(self) -> Lucide {
        match self {
            Self::System => Lucide::Shield,
            Self::Developer => Lucide::Terminal,
            Self::User => Lucide::User,
        }
    }
}

/// Active view mode of a [`PromptTemplateEditor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PromptPreviewMode {
    /// Highlighted `{{variable_name}}` template source (+ optional live `Textarea` editor).
    #[default]
    Template,
    /// Compiled prompt string with bound variables substituted.
    Rendered,
}

impl PromptPreviewMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Template => "Template",
            Self::Rendered => "Rendered Output",
        }
    }
}

/// Parsed lexical segment of a prompt template string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateSegment {
    Literal(String),
    Variable { raw: String, name: String },
}

/// Variable value binding supplied to [`PromptTemplateEditor`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptVariableBinding {
    pub name: SharedString,
    pub value: SharedString,
}

impl PromptVariableBinding {
    pub fn new(name: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }

    pub fn is_bound(&self) -> bool {
        !self.value.trim().is_empty()
    }
}

/// Interactive `shadcn/ui` v4 prompt composer with role pills, `{{variable}}` highlighting,
/// missing-binding warnings, and `Template | Rendered Output` preview toggle.
#[derive(IntoElement)]
pub struct PromptTemplateEditor {
    pub(super) id: ElementId,
    pub(super) title: Option<SharedString>,
    pub(super) template: SharedString,
    pub(super) template_input: Option<Entity<InputState>>,
    pub(super) role: Option<PromptTemplateRole>,
    pub(super) default_role: PromptTemplateRole,
    pub(super) preview_mode: Option<PromptPreviewMode>,
    pub(super) default_preview_mode: PromptPreviewMode,
    pub(super) bindings: Vec<PromptVariableBinding>,
    pub(super) selected_variable: Option<SharedString>,
    pub(super) disabled: bool,
    pub(super) on_role_change:
        Option<Arc<dyn Fn(PromptTemplateRole, &mut Window, &mut App) + 'static>>,
    pub(super) on_preview_mode_change:
        Option<Arc<dyn Fn(PromptPreviewMode, &mut Window, &mut App) + 'static>>,
    pub(super) on_variable_click: Option<Arc<dyn Fn(String, &mut Window, &mut App) + 'static>>,
}

impl PromptTemplateEditor {
    pub fn new(id: impl Into<ElementId>, template: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: None,
            template: template.into(),
            template_input: None,
            role: None,
            default_role: PromptTemplateRole::System,
            preview_mode: None,
            default_preview_mode: PromptPreviewMode::Template,
            bindings: Vec::new(),
            selected_variable: None,
            disabled: false,
            on_role_change: None,
            on_preview_mode_change: None,
            on_variable_click: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Attach an editable multi-line [`InputState`] so users can author the prompt live.
    /// When set, the live buffer content overrides `template` for variable extraction & preview.
    pub fn template_input(mut self, state: &Entity<InputState>) -> Self {
        self.template_input = Some(state.clone());
        self
    }

    pub fn role(mut self, role: PromptTemplateRole) -> Self {
        self.role = Some(role);
        self
    }

    pub fn default_role(mut self, role: PromptTemplateRole) -> Self {
        self.default_role = role;
        self
    }

    pub fn preview_mode(mut self, mode: PromptPreviewMode) -> Self {
        self.preview_mode = Some(mode);
        self
    }

    pub fn default_preview_mode(mut self, mode: PromptPreviewMode) -> Self {
        self.default_preview_mode = mode;
        self
    }

    pub fn bindings(mut self, bindings: Vec<PromptVariableBinding>) -> Self {
        self.bindings = bindings;
        self
    }

    pub fn binding(
        mut self,
        name: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        self.bindings.push(PromptVariableBinding::new(name, value));
        self
    }

    pub fn selected_variable(mut self, var_name: impl Into<SharedString>) -> Self {
        self.selected_variable = Some(var_name.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_role_change(
        mut self,
        handler: impl Fn(PromptTemplateRole, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_role_change = Some(Arc::new(handler));
        self
    }

    pub fn on_preview_mode_change(
        mut self,
        handler: impl Fn(PromptPreviewMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_preview_mode_change = Some(Arc::new(handler));
        self
    }

    pub fn on_variable_click(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_variable_click = Some(Arc::new(handler));
        self
    }
}
