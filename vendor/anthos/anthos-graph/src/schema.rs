//! Typed property schema, closed option values, and checked property/task setters
//! (`deps/db/src/logseq/db/frontend/property/type.cljs:19-36`, `property.cljs:68-90`).

use crate::graph::Graph;
use crate::model::{builtin, Eid, Value};
use crate::outliner::{add_unique, set_prop};
use crate::validate::{validate_property_title_str, GraphError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropType {
    Default,
    Number,
    Date,
    DateTime,
    Checkbox,
    Url,
    Node,
    Asset,
}

impl PropType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Number => "number",
            Self::Date => "date",
            Self::DateTime => "datetime",
            Self::Checkbox => "checkbox",
            Self::Url => "url",
            Self::Node => "node",
            Self::Asset => "asset",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "number" => Self::Number,
            "date" => Self::Date,
            "datetime" => Self::DateTime,
            "checkbox" => Self::Checkbox,
            "url" => Self::Url,
            "node" | "page" | "class" | "entity" => Self::Node,
            "asset" => Self::Asset,
            _ => Self::Default,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cardinality {
    One,
    Many,
}

impl Cardinality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::One => "one",
            Self::Many => "many",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("many") {
            Self::Many
        } else {
            Self::One
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropSchema {
    pub prop_type: PropType,
    pub cardinality: Cardinality,
    pub closed: bool,
    pub default_value: Option<Value>,
    pub hide: bool,
    pub public: bool,
}

impl Default for PropSchema {
    fn default() -> Self {
        Self {
            prop_type: PropType::Default,
            cardinality: Cardinality::One,
            closed: false,
            default_value: None,
            hide: false,
            public: true,
        }
    }
}

fn valid_url(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some((scheme, rest)) = s.split_once("://") {
        return !scheme.is_empty()
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            && !rest.is_empty();
    }
    if let Some(rest) = s.strip_prefix("mailto:") {
        return rest.contains('@') && rest.len() > 2;
    }
    if let Some(rest) = s.strip_prefix("urn:") {
        return !rest.is_empty();
    }
    false
}

fn valid_ymd(day: u32) -> bool {
    let m = (day / 100) % 100;
    let d = day % 100;
    day >= 1_000_01_01 && (1..=12).contains(&m) && (1..=31).contains(&d)
}

impl Graph {

    /// Creates or updates a typed user property definition (`property/type.cljs:34-36`).
    /// `Checkbox` and `DateTime` force `Cardinality::One`.
    pub fn define_property(&mut self, key: &str, mut schema: PropSchema) -> Result<Eid, GraphError> {
        let trimmed = key.trim();
        validate_property_title_str(trimmed)?;
        if let Some(existing) = self.page_by_name(trimmed)
            && existing < builtin::FIRST_USER
        {
            return Err(GraphError::BuiltInImmutable);
        }
        if matches!(schema.prop_type, PropType::Checkbox | PropType::DateTime) {
            schema.cardinality = Cardinality::One;
        }
        let prop_eid = self.transact(|g| {
            let pe = g.page_checked(trimmed)?;
            g.edit(pe, |n| add_unique(&mut n.tags, builtin::CLASS_PROPERTY));
            g.edit(pe, |n| {
                set_prop(&mut n.props, builtin::PROP_SCHEMA_TYPE, Some(Value::Text(schema.prop_type.as_str().into())));
                set_prop(&mut n.props, builtin::PROP_CARDINALITY, Some(Value::Text(schema.cardinality.as_str().into())));
                set_prop(&mut n.props, builtin::PROP_DEFAULT_VAL, schema.default_value.clone());
                set_prop(&mut n.props, builtin::PROP_HIDE, schema.hide.then_some(Value::Bool(true)));
                set_prop(&mut n.props, builtin::PROP_PUBLIC, Some(Value::Bool(schema.public)));
            });
            Ok::<Eid, GraphError>(pe)
        })?;
        Ok(prop_eid)
    }

    /// Reads the effective [`PropSchema`] for `prop_eid` (`PROP_STATUS` & `PROP_PRIORITY` are closed
    /// when they have closed-value child nodes).
    pub fn prop_schema(&self, prop_eid: Eid) -> PropSchema {
        let Some(n) = self.node(prop_eid) else {
            return PropSchema::default();
        };
        let prop_type = match n.prop(builtin::PROP_SCHEMA_TYPE) {
            Some(Value::Text(s)) => PropType::from_str_name(s),
            _ => PropType::Default,
        };
        let mut cardinality = match n.prop(builtin::PROP_CARDINALITY) {
            Some(Value::Text(s)) => Cardinality::from_str_name(s),
            _ => Cardinality::One,
        };
        if matches!(prop_type, PropType::Checkbox | PropType::DateTime) {
            cardinality = Cardinality::One;
        }
        let closed = !self.children(prop_eid).is_empty()
            || matches!(prop_eid, builtin::PROP_STATUS | builtin::PROP_PRIORITY);
        let default_value = n.prop(builtin::PROP_DEFAULT_VAL).cloned();
        let hide = matches!(n.prop(builtin::PROP_HIDE), Some(Value::Bool(true)));
        let public = match n.prop(builtin::PROP_PUBLIC) {
            Some(Value::Bool(b)) => *b,
            _ => true,
        };
        PropSchema { prop_type, cardinality, closed, default_value, hide, public }
    }

    /// Appends a closed option node under `prop_eid` (`deps/outliner/src/logseq/outliner/property.cljs:509-514`).
    pub fn add_closed_value(&mut self, prop_eid: Eid, label: &str) -> Result<Eid, GraphError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(GraphError::InvalidPageTitle("closed value cannot be blank".into()));
        }
        let Some(prop_node) = self.node(prop_eid) else {
            return Err(GraphError::InvalidTarget);
        };
        if !prop_node.tags.contains(&builtin::CLASS_PROPERTY) {
            return Err(GraphError::InvalidTarget);
        }
        if let Some(&existing) = self
            .children(prop_eid)
            .iter()
            .find(|&&c| self.node(c).is_some_and(|cn| cn.title.eq_ignore_ascii_case(label)))
        {
            return Ok(existing);
        }
        Ok(self.transact(|g| {
            let prev = g.children(prop_eid).last().copied();
            let order = g.order_after(prop_eid, prev, None);
            let val_eid = g.alloc();
            let mut n = g.blank(label, None, Some(prop_eid), Some(prop_eid), order);
            n.uuid = g.new_uuid();
            g.put(val_eid, Some(n));
            val_eid
        }))
    }

    pub fn closed_values(&self, prop_eid: Eid) -> Vec<Eid> {
        self.children(prop_eid).to_vec()
    }

    /// Validates `val` against `prop_eid`'s type, cardinality, closed values, and DAG constraints.
    pub fn validate_prop_value(&self, eid: Eid, prop_eid: Eid, val: &Value) -> Result<(), GraphError> {
        if eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        if prop_eid == eid {
            return Err(GraphError::SelfPropertyRef);
        }
        let schema = self.prop_schema(prop_eid);
        let prop_name = self.node(prop_eid).map_or_else(|| prop_eid.to_string(), |n| n.title.clone());
        let scalars: &[Value] = match val {
            Value::Many(items) => {
                if schema.cardinality == Cardinality::One {
                    return Err(GraphError::CardinalityMismatch { prop: prop_name });
                }
                if items.iter().any(|x| matches!(x, Value::Many(_))) {
                    return Err(GraphError::CardinalityMismatch { prop: prop_name });
                }
                items.as_slice()
            }
            scalar => std::slice::from_ref(scalar),
        };
        for item in scalars {
            self.validate_scalar(eid, prop_eid, &prop_name, &schema, item)?;
        }
        Ok(())
    }

    fn validate_scalar(
        &self,
        eid: Eid,
        prop_eid: Eid,
        prop_name: &str,
        schema: &PropSchema,
        val: &Value,
    ) -> Result<(), GraphError> {
        if prop_eid == builtin::PROP_EXTENDS {
            let Value::Ref(parent) = val else {
                return Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "node" });
            };
            if *parent == eid || self.class_ancestors(*parent).contains(&eid) {
                return Err(GraphError::ExtendsCycle);
            }
        }
        if prop_eid == builtin::PROP_ALIAS {
            let Value::Ref(alias) = val else {
                return Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "node" });
            };
            self.validate_alias_pair(eid, *alias)?;
        }
        if schema.closed && !matches!(val, Value::Ref(r) if self.closed_values(prop_eid).contains(r)) {
            return Err(GraphError::InvalidClosedValue { prop: prop_name.into() });
        }
        match schema.prop_type {
            PropType::Default => Ok(()),
            PropType::Number => match val {
                Value::Num(x) if x.is_finite() => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "number" }),
            },
            PropType::Date => match val {
                Value::Date(d) if valid_ymd(*d) => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "date" }),
            },
            PropType::DateTime => match val {
                Value::DateTime(_) => Ok(()),
                Value::Date(d) if valid_ymd(*d) => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "datetime" }),
            },
            PropType::Checkbox => match val {
                Value::Bool(_) => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "checkbox" }),
            },
            PropType::Url => match val {
                Value::Url(u) if valid_url(u) => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "url" }),
            },
            PropType::Node => match val {
                Value::Ref(r) if self.node(*r).is_some() => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "node" }),
            },
            PropType::Asset => match val {
                Value::Ref(r) if self.node(*r).is_some_and(|n| n.tags.contains(&builtin::CLASS_ASSET)) => Ok(()),
                _ => Err(GraphError::InvalidPropertyType { prop: prop_name.into(), expected: "asset" }),
            },
        }
    }


    /// Validates and sets (or with `None`, removes) property `key` on `eid`.
    pub fn set_property_checked(
        &mut self,
        eid: Eid,
        key: &str,
        value: Option<Value>,
    ) -> Result<bool, GraphError> {
        if eid < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        if self.node(eid).is_none() {
            return Err(GraphError::InvalidTarget);
        }
        let trimmed = key.trim();
        let existing_key = self.page_by_name(trimmed);
        if existing_key.is_none() {
            validate_property_title_str(trimmed)?;
        }
        if let (Some(pe), Some(v)) = (existing_key, value.as_ref()) {
            self.validate_prop_value(eid, pe, v)?;
        }
        let prop_eid = self.transact(|g| {
            let k = if let Some(pe) = existing_key {
                pe
            } else {
                let pe = g.page_checked(trimmed)?;
                g.edit(pe, |n| add_unique(&mut n.tags, builtin::CLASS_PROPERTY));
                pe
            };
            if let Some(v) = value.as_ref() {
                g.validate_prop_value(eid, k, v)?;
            }
            if k == builtin::PROP_STATUS && value.is_some() {
                g.edit(eid, |n| add_unique(&mut n.tags, builtin::CLASS_TASK));
            }
            let edited = g.edit(eid, |n| set_prop(&mut n.props, k, value));
            if edited {
                g.rebuild_refs(eid);
            }
            Ok::<bool, GraphError>(edited)
        })?;
        Ok(prop_eid)
    }

    /// Sets (or with `None`, removes) a user property. Returns `false` if validation fails.
    pub fn set_property(&mut self, eid: Eid, key: &str, value: Option<Value>) -> bool {
        self.set_property_checked(eid, key, value).unwrap_or(false)
    }
}
