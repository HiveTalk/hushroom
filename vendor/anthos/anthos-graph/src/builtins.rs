//! Built-in Logseq classes, properties, closed option nodes, and task status/priority setters
//! (`deps/db/src/logseq/db/frontend/class.cljs:1-105`, `property.cljs:55-90`).

use crate::graph::Graph;
use crate::model::{builtin, Eid, Priority, TaskStatus, Value};
use crate::order::key_between;
use crate::outliner::{add_unique, set_prop};
use crate::schema::{Cardinality, PropSchema, PropType};

impl Graph {
    /// Populates built-in classes, properties, schemas, and closed option nodes
    /// (also run after decoding older v1/v2 snapshots).
    pub(crate) fn ensure_builtins(&mut self) {
        for (eid, title, class) in builtin::PAGES {
            if self.node(eid).is_none() {
                let mut n = self.blank(title, Some(title.to_lowercase()), None, None, String::new());
                n.uuid = crate::uuid_det::builtin_page_uuid(eid);
                n.tags = vec![class];
                self.put(eid, Some(n));
            }
        }
        let statuses = TaskStatus::ALL.map(|s| (s.eid(), s.label(), builtin::PROP_STATUS));
        let priorities = Priority::ALL.map(|p| (p.eid(), p.label(), builtin::PROP_PRIORITY));
        let mut prev: Option<String> = None;
        let mut last_parent = 0;
        for (eid, label, parent) in statuses.into_iter().chain(priorities) {
            if parent != last_parent {
                prev = None;
                last_parent = parent;
            }
            let order = key_between(prev.as_deref(), None);
            if self.node(eid).is_none() {
                let mut n = self.blank(label, None, Some(parent), Some(parent), order.clone());
                n.uuid = crate::uuid_det::builtin_value_uuid(eid);
                self.put(eid, Some(n));
            }
            prev = Some(order);
        }

        let builtin_schemas = [
            (builtin::PROP_STATUS, PropType::Node, Cardinality::One, true, false),
            (builtin::PROP_PRIORITY, PropType::Node, Cardinality::One, true, false),
            (builtin::PROP_DEADLINE, PropType::DateTime, Cardinality::One, false, false),
            (builtin::PROP_SCHEDULED, PropType::DateTime, Cardinality::One, false, false),
            (builtin::PROP_EXTENDS, PropType::Node, Cardinality::Many, false, false),
            (builtin::PROP_CLASS_PROPS, PropType::Node, Cardinality::Many, false, false),
            (builtin::PROP_ALIAS, PropType::Node, Cardinality::Many, false, false),
            (builtin::PROP_HIDE, PropType::Checkbox, Cardinality::One, false, false),
            (builtin::PROP_PUBLIC, PropType::Checkbox, Cardinality::One, false, false),
            (builtin::PROP_DELETED_AT, PropType::DateTime, Cardinality::One, false, true),
            (builtin::PROP_RECYCLE_ORIG_PARENT, PropType::Node, Cardinality::One, false, true),
            (builtin::PROP_RECYCLE_ORIG_PAGE, PropType::Node, Cardinality::One, false, true),
            (builtin::PROP_RECYCLE_ORIG_ORDER, PropType::Default, Cardinality::One, false, true),
            (builtin::PROP_USED_TEMPLATE, PropType::Node, Cardinality::One, false, true),
            (builtin::PROP_FAVORITE, PropType::Checkbox, Cardinality::One, false, true),
            (builtin::PROP_QUERY, PropType::Default, Cardinality::One, false, false),
        ];
        for (prop_eid, pt, card, _closed, hide) in builtin_schemas {
            let default_value = (prop_eid == builtin::PROP_STATUS)
                .then(|| Value::Ref(TaskStatus::Todo.eid()));
            self.write_schema_props(
                prop_eid,
                &PropSchema {
                    prop_type: pt,
                    cardinality: card,
                    closed: _closed,
                    hide,
                    default_value,
                    ..PropSchema::default()
                },
            );
        }
        if let Some(mut rp) = self.node(builtin::PAGE_RECYCLE).cloned()
            && rp.prop(builtin::PROP_HIDE).is_none()
        {
            set_prop(&mut rp.props, builtin::PROP_HIDE, Some(Value::Bool(true)));
            self.put(builtin::PAGE_RECYCLE, Some(rp));
        }
        self.write_extends_builtin(builtin::CLASS_JOURNAL, builtin::CLASS_PAGE);
        self.write_extends_builtin(builtin::CLASS_WHITEBOARD, builtin::CLASS_PAGE);
        self.write_task_class_props_builtin();
    }

    fn write_extends_builtin(&mut self, child: Eid, parent: Eid) {
        if let Some(mut n) = self.node(child).cloned()
            && n.prop(builtin::PROP_EXTENDS).is_none()
        {
            set_prop(&mut n.props, builtin::PROP_EXTENDS, Some(Value::Many(vec![Value::Ref(parent)])));
            self.put(child, Some(n));
        }
    }

    fn write_task_class_props_builtin(&mut self) {
        if let Some(mut n) = self.node(builtin::CLASS_TASK).cloned()
            && n.prop(builtin::PROP_CLASS_PROPS).is_none()
        {
            let task_props = Value::Many(vec![
                Value::Ref(builtin::PROP_STATUS),
                Value::Ref(builtin::PROP_PRIORITY),
                Value::Ref(builtin::PROP_DEADLINE),
                Value::Ref(builtin::PROP_SCHEDULED),
            ]);
            set_prop(&mut n.props, builtin::PROP_CLASS_PROPS, Some(task_props));
            self.put(builtin::CLASS_TASK, Some(n));
        }
    }

    pub(crate) fn write_schema_props(&mut self, prop_eid: Eid, schema: &PropSchema) {
        let Some(mut n) = self.node(prop_eid).cloned() else { return };
        let before = n.props.clone();
        set_prop(&mut n.props, builtin::PROP_SCHEMA_TYPE, Some(Value::Text(schema.prop_type.as_str().into())));
        set_prop(&mut n.props, builtin::PROP_CARDINALITY, Some(Value::Text(schema.cardinality.as_str().into())));
        if let Some(def) = &schema.default_value {
            set_prop(&mut n.props, builtin::PROP_DEFAULT_VAL, Some(def.clone()));
        } else {
            set_prop(&mut n.props, builtin::PROP_DEFAULT_VAL, None);
        }
        set_prop(&mut n.props, builtin::PROP_HIDE, schema.hide.then_some(Value::Bool(true)));
        set_prop(&mut n.props, builtin::PROP_PUBLIC, Some(Value::Bool(schema.public)));
        if n.props != before {
            self.put(prop_eid, Some(n));
        }
    }

    pub fn set_status(&mut self, eid: Eid, status: Option<TaskStatus>) -> bool {
        if eid < builtin::FIRST_USER || self.node(eid).is_none() {
            return false;
        }
        self.transact(|g| g.status_inner(eid, status))
    }

    /// Checkbox click: none → Todo → Doing → Done → Todo.
    pub fn cycle_status(&mut self, eid: Eid) -> bool {
        let next = self.status(eid).map_or(TaskStatus::Todo, TaskStatus::next);
        self.set_status(eid, Some(next))
    }

    pub(crate) fn status_inner(&mut self, eid: Eid, status: Option<TaskStatus>) -> bool {
        let edited = self.edit(eid, |n| {
            set_prop(&mut n.props, builtin::PROP_STATUS, status.map(|s| Value::Ref(s.eid())));
            match status {
                Some(_) => add_unique(&mut n.tags, builtin::CLASS_TASK),
                None => n.tags.retain(|&t| t != builtin::CLASS_TASK),
            }
        });
        if edited {
            self.rebuild_refs(eid);
        }
        edited
    }

    pub fn set_priority(&mut self, eid: Eid, priority: Option<Priority>) -> bool {
        if eid < builtin::FIRST_USER || self.node(eid).is_none() {
            return false;
        }
        self.transact(|g| g.priority_inner(eid, priority))
    }

    pub(crate) fn priority_inner(&mut self, eid: Eid, priority: Option<Priority>) -> bool {
        let edited = self.edit(eid, |n| {
            set_prop(&mut n.props, builtin::PROP_PRIORITY, priority.map(|p| Value::Ref(p.eid())))
        });
        if edited {
            self.rebuild_refs(eid);
        }
        edited
    }
}
