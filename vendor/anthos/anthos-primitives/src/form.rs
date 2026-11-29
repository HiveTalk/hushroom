//! Pure-Rust composable form state & schema validation (`react-hook-form` + `zod` equivalent).
//!
//! Provides zero-dependency [`Rule`] validators and a keyed [`FormState`] model that tracks
//! field values, touched states, submission attempts, and per-field error messages cleanly.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gpui::{App, ElementId, Entity, SharedString, Window};

use crate::id::slot_id;

/// Single validation rule over a string field value.
#[derive(Clone)]
pub struct Rule {
    check: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    message: SharedString,
}

impl Rule {
    pub fn required(message: impl Into<SharedString>) -> Self {
        Self {
            check: Arc::new(|val: &str| !val.trim().is_empty()),
            message: message.into(),
        }
    }

    pub fn min_len(min: usize, message: impl Into<SharedString>) -> Self {
        Self {
            check: Arc::new(move |val: &str| val.chars().count() >= min),
            message: message.into(),
        }
    }

    pub fn max_len(max: usize, message: impl Into<SharedString>) -> Self {
        Self {
            check: Arc::new(move |val: &str| val.chars().count() <= max),
            message: message.into(),
        }
    }

    pub fn email(message: impl Into<SharedString>) -> Self {
        Self {
            check: Arc::new(|val: &str| {
                let trimmed = val.trim();
                let Some((local, domain)) = trimmed.split_once('@') else {
                    return false;
                };
                !local.is_empty()
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
            }),
            message: message.into(),
        }
    }

    pub fn custom(
        predicate: impl Fn(&str) -> bool + Send + Sync + 'static,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            check: Arc::new(predicate),
            message: message.into(),
        }
    }

    pub fn validate(&self, value: &str) -> Result<(), SharedString> {
        if (self.check)(value) {
            Ok(())
        } else {
            Err(self.message.clone())
        }
    }
}

/// Declarative multi-field schema validator.
#[derive(Clone, Default)]
pub struct FormSchema {
    fields: BTreeMap<SharedString, Vec<Rule>>,
}

impl FormSchema {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(
        mut self,
        name: impl Into<SharedString>,
        rules: impl IntoIterator<Item = Rule>,
    ) -> Self {
        self.fields
            .insert(name.into(), rules.into_iter().collect());
        self
    }

    pub fn validate_field(&self, name: &str, value: &str) -> Option<SharedString> {
        let rules = self.fields.get(name)?;
        for rule in rules {
            if let Err(msg) = rule.validate(value) {
                return Some(msg);
            }
        }
        None
    }

    pub fn validate_all(
        &self,
        values: &BTreeMap<SharedString, String>,
    ) -> BTreeMap<SharedString, SharedString> {
        let mut errors = BTreeMap::new();
        for (field, rules) in &self.fields {
            let val = values.get(field).map(String::as_str).unwrap_or("");
            for rule in rules {
                if let Err(msg) = rule.validate(val) {
                    errors.insert(field.clone(), msg);
                    break;
                }
            }
        }
        errors
    }
}

/// Interactive form controller stored via `window.use_keyed_state`.
#[derive(Clone, Default)]
pub struct FormState {
    pub values: BTreeMap<SharedString, String>,
    pub touched: BTreeSet<SharedString>,
    pub submitted: bool,
}

impl FormState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_initial(
        pairs: impl IntoIterator<Item = (impl Into<SharedString>, impl Into<String>)>,
    ) -> Self {
        let mut values = BTreeMap::new();
        for (k, v) in pairs {
            values.insert(k.into(), v.into());
        }
        Self {
            values,
            touched: BTreeSet::new(),
            submitted: false,
        }
    }

    pub fn value(&self, field: &str) -> &str {
        self.values.get(field).map(String::as_str).unwrap_or("")
    }

    pub fn set_value(&mut self, field: impl Into<SharedString>, val: impl Into<String>) {
        let key = field.into();
        self.touched.insert(key.clone());
        self.values.insert(key, val.into());
    }

    /// Returns a visible validation error for `field` once touched or submitted.
    pub fn visible_error(&self, schema: &FormSchema, field: &str) -> Option<SharedString> {
        if !self.submitted && !self.touched.contains(field) {
            return None;
        }
        schema.validate_field(field, self.value(field))
    }

    /// Mark the form as submitted and return `true` if every schema rule passes.
    pub fn submit(&mut self, schema: &FormSchema) -> bool {
        self.submitted = true;
        schema.validate_all(&self.values).is_empty()
    }
}

/// Acquire a persistent [`Entity<FormState>`] scoped to `id`.
pub fn use_form(
    id: impl Into<ElementId>,
    window: &mut Window,
    cx: &mut App,
    init: impl FnOnce() -> FormState,
) -> Entity<FormState> {
    let base_id: ElementId = id.into();
    window.use_keyed_state(slot_id(&base_id, "form_state"), cx, |_, _| init())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_email_and_min_len_rules() {
        let schema = FormSchema::new()
            .field(
                "email",
                [
                    Rule::required("Email is required"),
                    Rule::email("Invalid email format"),
                ],
            )
            .field("password", [Rule::min_len(8, "Minimum 8 characters")]);

        let mut form = FormState::new();
        assert_eq!(form.visible_error(&schema, "email"), None);

        form.set_value("email", "not-an-email");
        assert_eq!(
            form.visible_error(&schema, "email").as_deref(),
            Some("Invalid email format")
        );

        assert!(!form.submit(&schema));
        assert_eq!(
            form.visible_error(&schema, "password").as_deref(),
            Some("Minimum 8 characters")
        );

        form.set_value("email", "ada@anthos.rs");
        form.set_value("password", "rustacean2026");
        assert!(form.submit(&schema));
        assert_eq!(form.visible_error(&schema, "email"), None);
    }
}
