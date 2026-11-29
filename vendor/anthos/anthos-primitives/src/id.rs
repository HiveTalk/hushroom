//! Scoped `ElementId` construction so multiple instances of a component never
//! collide on child hitboxes, hover state, or keyed state.

use std::sync::Arc;

use gpui::{ElementId, SharedString};

/// Construct a deterministic child `ElementId` for a named sub-slot of `parent`
/// (e.g. trigger, surface, backdrop, close button).
pub fn slot_id(parent: &ElementId, slot: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(parent.clone()), SharedString::new_static(slot))
}

/// Construct a deterministic child `ElementId` for an indexed item inside `parent`
/// (e.g. menu item, table row, calendar day, combobox option).
pub fn child_id(parent: &ElementId, role: &str, index: usize) -> ElementId {
    ElementId::NamedChild(Arc::new(parent.clone()), format!("{role}:{index}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_ids_never_collide_across_parents() {
        let a: ElementId = "combo_a".into();
        let b: ElementId = "combo_b".into();

        assert_ne!(slot_id(&a, "trigger"), slot_id(&b, "trigger"));
        assert_ne!(child_id(&a, "item", 0), child_id(&b, "item", 0));
        assert_ne!(child_id(&a, "item", 0), child_id(&a, "item", 1));
        assert_eq!(child_id(&a, "item", 3), child_id(&a, "item", 3));
    }
}
