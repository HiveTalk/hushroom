//! Outliner & schema validation rules (`deps/outliner/src/logseq/outliner/validate.cljs:16-243`).

use std::collections::HashSet;
use std::fmt;

use crate::graph::Graph;
use crate::model::{builtin, Eid};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    BuiltInImmutable,
    InvalidPageTitle(String),
    JournalNameReserved(String),
    JournalImmutable,
    DuplicateSiblingName(String),
    ExtendsCycle,
    InvalidPropertyType { prop: String, expected: &'static str },
    CardinalityMismatch { prop: String },
    InvalidClosedValue { prop: String },
    SelfPropertyRef,
    AliasConflict(String),
    InvalidTarget,
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltInImmutable => write!(f, "built-in schema entity cannot be modified or deleted"),
            Self::InvalidPageTitle(msg) => write!(f, "invalid page title: {msg}"),
            Self::JournalNameReserved(t) => write!(f, "`{t}` matches the reserved journal date format"),
            Self::JournalImmutable => write!(f, "journal page titles cannot be renamed"),
            Self::DuplicateSiblingName(name) => write!(f, "duplicate sibling page `{name}`"),
            Self::ExtendsCycle => write!(f, "class inheritance cycle in `Extends`"),
            Self::InvalidPropertyType { prop, expected } => {
                write!(f, "property `{prop}` expects a `{expected}` value")
            }
            Self::CardinalityMismatch { prop } => {
                write!(f, "property `{prop}` has single cardinality and rejects multiple values")
            }
            Self::InvalidClosedValue { prop } => {
                write!(f, "property `{prop}` only accepts values from its closed option list")
            }
            Self::SelfPropertyRef => write!(f, "a property entity cannot reference itself as a property key"),
            Self::AliasConflict(msg) => write!(f, "alias ownership conflict: {msg}"),
            Self::InvalidTarget => write!(f, "target node does not exist or has an incompatible kind"),
        }
    }
}

impl std::error::Error for GraphError {}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Recognizes Logseq's default journal title format (`Nov 5th, 2026` → `20261105`).
pub fn parse_journal_title_day(title: &str) -> Option<u32> {
    let trimmed = title.trim();
    let (month_part, rest) = trimmed.split_once(' ')?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(month_part))? as u32 + 1;
    let (day_ord, year_str) = rest.split_once(',')?;
    let year: u32 = year_str.trim().parse().ok()?;
    if !(1900..=2199).contains(&year) {
        return None;
    }
    let day_ord = day_ord.trim();
    let suffix_len = if day_ord.ends_with("st") || day_ord.ends_with("nd") || day_ord.ends_with("rd") || day_ord.ends_with("th") {
        2
    } else {
        0
    };
    if suffix_len == 0 || day_ord.len() <= 2 {
        return None;
    }
    let (num_str, suffix) = day_ord.split_at(day_ord.len() - 2);
    let day: u32 = num_str.parse().ok()?;
    if !(1..=31).contains(&day) {
        return None;
    }
    let expected_suffix = match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    if !suffix.eq_ignore_ascii_case(expected_suffix) {
        return None;
    }
    Some(year * 10_000 + month * 100 + day)
}

/// Validates basic title characters (`validate.cljs:16-48`).
pub(crate) fn validate_page_title_str(title: &str) -> Result<(), GraphError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(GraphError::InvalidPageTitle("title cannot be blank".into()));
    }
    if trimmed.contains('#') {
        return Err(GraphError::InvalidPageTitle("page title cannot contain `#`".into()));
    }
    if trimmed.chars().any(|c| matches!(c, '\n' | '\r' | '\0')) {
        return Err(GraphError::InvalidPageTitle("page title contains control characters".into()));
    }
    Ok(())
}

/// Validates a user property title (`validate.cljs:173-183`).
pub(crate) fn validate_property_title_str(title: &str) -> Result<(), GraphError> {
    validate_page_title_str(title)?;
    if title.trim().starts_with("[[") || title.trim().contains('/') {
        return Err(GraphError::InvalidPageTitle("property title cannot start with `[[` or contain `/`".into()));
    }
    Ok(())
}

impl Graph {
    /// Checks page title validity and guards against non-journals using journal date titles
    /// (`validate.cljs:156-165`).
    pub fn validate_new_page_title(&self, title: &str, allow_journal: bool) -> Result<(), GraphError> {
        validate_page_title_str(title)?;
        if !allow_journal && parse_journal_title_day(title).is_some() {
            return Err(GraphError::JournalNameReserved(title.trim().into()));
        }
        Ok(())
    }

    /// Rejects duplicate names among siblings sharing `(parent, overlapping class tags)`
    /// (`validate.cljs:88-155`).
    pub fn validate_unique_sibling_name(
        &self,
        parent: Option<Eid>,
        title: &str,
        tags: &[Eid],
        exclude: Option<Eid>,
    ) -> Result<(), GraphError> {
        let want_name = title.trim().to_lowercase();
        let this_tags: HashSet<Eid> = tags.iter().copied().collect();
        for (idx, slot) in self.nodes.iter().enumerate() {
            let eid = idx as Eid;
            if Some(eid) == exclude {
                continue;
            }
            let Some(other) = slot.as_ref() else { continue };
            if !other.is_page() || other.parent != parent || self.is_recycled(eid) {
                continue;
            }
            if other.name.as_deref() != Some(want_name.as_str()) {
                continue;
            }
            let other_tags: HashSet<Eid> = other.tags.iter().copied().collect();
            let common: Vec<Eid> = this_tags.intersection(&other_tags).copied().collect();
            let exempt_disjoint = common.len() == 1
                && common[0] == builtin::CLASS_PAGE
                && this_tags.len() > 1
                && other_tags.len() > 1;
            if !exempt_disjoint {
                return Err(GraphError::DuplicateSiblingName(title.trim().into()));
            }
        }
        Ok(())
    }

    /// Checked page rename enforcing Logseq's built-in, journal, `#`/blank, and uniqueness rules
    /// (`validate.cljs:16-171`).
    pub fn rename_page_checked(&mut self, page: Eid, new_title: &str) -> Result<bool, GraphError> {
        if page < builtin::FIRST_USER {
            return Err(GraphError::BuiltInImmutable);
        }
        let Some(existing) = self.node(page) else {
            return Err(GraphError::InvalidTarget);
        };
        if !existing.is_page() {
            return Err(GraphError::InvalidTarget);
        }
        if existing.journal_day.is_some() {
            return Err(GraphError::JournalImmutable);
        }
        let trimmed = new_title.trim();
        self.validate_new_page_title(trimmed, false)?;
        let parent = existing.parent;
        let tags = existing.tags.clone();
        if self.page_by_name(trimmed).is_some_and(|other| other != page) {
            return Err(GraphError::DuplicateSiblingName(trimmed.into()));
        }
        self.validate_unique_sibling_name(parent, trimmed, &tags, Some(page))?;

        let is_tag = tags.contains(&builtin::CLASS_TAG);
        let changed = self.transact(|g| {
            let edited = g.edit(page, |n| {
                n.title = trimmed.to_string();
                n.name = Some(trimmed.to_lowercase());
                n.auto_created = false;
            });
            if trimmed.contains('/') {
                g.ensure_namespace_parents(page, trimmed, is_tag);
            }
            edited
        });
        Ok(changed)
    }
}
