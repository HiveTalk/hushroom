//! Entities. As in Logseq's DB graphs, everything is a node: pages, blocks, tags (classes),
//! properties, and the closed values of built-in properties (task statuses, priorities).

pub type Eid = u32;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Num(f64),
    Bool(bool),
    Ref(Eid),
    /// Calendar day as `yyyymmdd`.
    Date(u32),
    /// UTC timestamp in milliseconds since Unix epoch (`i64`).
    DateTime(i64),
    /// Validated URI string (`protocol://...`, `mailto:...`, etc.).
    Url(String),
    /// Multi-valued property list (`Cardinality::Many`).
    Many(Vec<Value>),
}

impl Value {
    /// Collects all direct entity references contained in this value (including `Many`).
    pub fn ref_targets(&self) -> Vec<Eid> {
        let mut out = Vec::new();
        self.collect_refs(&mut out);
        out
    }

    fn collect_refs(&self, out: &mut Vec<Eid>) {
        match self {
            Self::Ref(e) => out.push(*e),
            Self::Many(items) => {
                for item in items {
                    item.collect_refs(out);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub uuid: u128,
    /// Block content, or a page's display title.
    pub title: String,
    /// Lowercase page name. `Some` marks the node as a page.
    pub name: Option<String>,
    /// Parent block, parent namespace page, or property owner for closed values.
    pub parent: Option<Eid>,
    /// Page the block lives on (`None` for pages).
    pub page: Option<Eid>,
    /// Embedded page or block target (`Logseq` `:block/link`).
    pub link: Option<Eid>,
    /// Fractional-index key among siblings.
    pub order: String,
    pub collapsed: bool,
    /// True when created implicitly by an inline `[[ref]]` or `#tag`; eligible for orphan GC.
    pub auto_created: bool,
    pub journal_day: Option<u32>,
    pub tags: Vec<Eid>,
    /// `[[page]]`, `#tag`, `((block))`, `link`, and ref property targets parsed for the node.
    pub refs: Vec<Eid>,
    /// Property entity → value.
    pub props: Vec<(Eid, Value)>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl Node {
    pub fn is_page(&self) -> bool {
        self.name.is_some()
    }

    pub fn prop(&self, key: Eid) -> Option<&Value> {
        self.props.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Every entity this node points at (refs, tags, embed link, ref-valued properties), deduplicated.
    pub(crate) fn link_targets(&self) -> Vec<Eid> {
        let prop_refs = self.props.iter().flat_map(|(_, v)| v.ref_targets());
        let mut t: Vec<Eid> =
            self.refs.iter().chain(&self.tags).copied().chain(self.link).chain(prop_refs).collect();
        t.sort_unstable();
        t.dedup();
        t
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    Backlog,
    Todo,
    Doing,
    InReview,
    Done,
    Canceled,
}

impl TaskStatus {
    pub const ALL: [Self; 6] = [
        Self::Backlog,
        Self::Todo,
        Self::Doing,
        Self::InReview,
        Self::Done,
        Self::Canceled,
    ];

    pub fn eid(self) -> Eid {
        builtin::STATUS_BACKLOG + self as Eid
    }

    pub fn from_eid(e: Eid) -> Option<Self> {
        Self::ALL.get(e.checked_sub(builtin::STATUS_BACKLOG)? as usize).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Todo => "Todo",
            Self::Doing => "Doing",
            Self::InReview => "In Review",
            Self::Done => "Done",
            Self::Canceled => "Canceled",
        }
    }

    /// Accepts Logseq's file-graph markers too (`LATER`, `NOW`, `WAITING`, ...).
    pub fn from_marker(word: &str) -> Option<Self> {
        Some(match word.to_ascii_uppercase().as_str() {
            "TODO" | "LATER" => Self::Todo,
            "DOING" | "NOW" | "IN-PROGRESS" => Self::Doing,
            "DONE" => Self::Done,
            "CANCELED" | "CANCELLED" => Self::Canceled,
            "BACKLOG" | "WAIT" | "WAITING" => Self::Backlog,
            "IN-REVIEW" => Self::InReview,
            _ => return None,
        })
    }

    pub fn is_closed(self) -> bool {
        matches!(self, Self::Done | Self::Canceled)
    }

    /// Checkbox cycle: Todo → Doing → Done → Todo.
    pub fn next(self) -> Self {
        match self {
            Self::Todo | Self::Backlog | Self::InReview => Self::Doing,
            Self::Doing => Self::Done,
            Self::Done | Self::Canceled => Self::Todo,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Priority {
    Low,
    Medium,
    High,
    Urgent,
}

impl Priority {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Urgent];

    pub fn eid(self) -> Eid {
        builtin::PRIORITY_LOW + self as Eid
    }

    pub fn from_eid(e: Eid) -> Option<Self> {
        Self::ALL.get(e.checked_sub(builtin::PRIORITY_LOW)? as usize).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Urgent => "Urgent",
        }
    }

    /// `A`/`B`/`C` are Logseq's file-graph priorities.
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "c" | "low" => Self::Low,
            "b" | "medium" => Self::Medium,
            "a" | "high" => Self::High,
            "urgent" => Self::Urgent,
            _ => return None,
        })
    }
}

/// Fixed ids for built-in entities, created by every new graph.
pub mod builtin {
    use super::Eid;

    pub const CLASS_ROOT: Eid = 1;
    pub const CLASS_TAG: Eid = 2;
    pub const CLASS_PROPERTY: Eid = 3;
    pub const CLASS_PAGE: Eid = 4;
    pub const CLASS_JOURNAL: Eid = 5;
    pub const CLASS_TASK: Eid = 6;
    pub const CLASS_WHITEBOARD: Eid = 7;
    pub const CLASS_QUERY: Eid = 8;
    pub const CLASS_ASSET: Eid = 9;
    pub const CLASS_TEMPLATE: Eid = 34;

    pub const PAGE_RECYCLE: Eid = 35;

    pub const PROP_STATUS: Eid = 10;
    pub const PROP_PRIORITY: Eid = 11;
    pub const PROP_DEADLINE: Eid = 12;
    pub const PROP_SCHEDULED: Eid = 13;
    pub const PROP_WB_SHAPE: Eid = 14;
    pub const PROP_WB_VIEWPORT: Eid = 15;
    pub const PROP_SCHEMA_TYPE: Eid = 16;
    pub const PROP_CARDINALITY: Eid = 17;
    pub const PROP_DEFAULT_VAL: Eid = 18;
    pub const PROP_HIDE: Eid = 19;
    pub const PROP_PUBLIC: Eid = 26;
    pub const PROP_EXTENDS: Eid = 27;
    pub const PROP_CLASS_PROPS: Eid = 28;
    pub const PROP_ALIAS: Eid = 29;
    pub const PROP_DELETED_AT: Eid = 36;
    pub const PROP_RECYCLE_ORIG_PARENT: Eid = 37;
    pub const PROP_RECYCLE_ORIG_PAGE: Eid = 38;
    pub const PROP_RECYCLE_ORIG_ORDER: Eid = 39;
    pub const PROP_USED_TEMPLATE: Eid = 40;
    pub const PROP_FAVORITE: Eid = 41;
    pub const PROP_QUERY: Eid = 42;

    pub const STATUS_BACKLOG: Eid = 20;
    pub const PRIORITY_LOW: Eid = 30;

    /// First id handed to user content.
    pub const FIRST_USER: Eid = 100;

    /// `(eid, title, class)` for built-in pages.
    pub(crate) const PAGES: [(Eid, &str, Eid); 32] = [
        (CLASS_ROOT, "Root Tag", CLASS_TAG),
        (CLASS_TAG, "Tag", CLASS_TAG),
        (CLASS_PROPERTY, "Property", CLASS_TAG),
        (CLASS_PAGE, "Page", CLASS_TAG),
        (CLASS_JOURNAL, "Journal", CLASS_TAG),
        (CLASS_TASK, "Task", CLASS_TAG),
        (CLASS_WHITEBOARD, "Whiteboard", CLASS_TAG),
        (CLASS_QUERY, "Query", CLASS_TAG),
        (CLASS_ASSET, "Asset", CLASS_TAG),
        (CLASS_TEMPLATE, "Template", CLASS_TAG),
        (PAGE_RECYCLE, "Recycle", CLASS_PAGE),
        (PROP_STATUS, "Status", CLASS_PROPERTY),
        (PROP_PRIORITY, "Priority", CLASS_PROPERTY),
        (PROP_DEADLINE, "Deadline", CLASS_PROPERTY),
        (PROP_SCHEDULED, "Scheduled", CLASS_PROPERTY),
        (PROP_WB_SHAPE, "Whiteboard Shape", CLASS_PROPERTY),
        (PROP_WB_VIEWPORT, "Whiteboard Viewport", CLASS_PROPERTY),
        (PROP_SCHEMA_TYPE, "Schema Type", CLASS_PROPERTY),
        (PROP_CARDINALITY, "Property Cardinality", CLASS_PROPERTY),
        (PROP_DEFAULT_VAL, "Default Value", CLASS_PROPERTY),
        (PROP_HIDE, "Hide Property", CLASS_PROPERTY),
        (PROP_PUBLIC, "Public Property", CLASS_PROPERTY),
        (PROP_EXTENDS, "Extends", CLASS_PROPERTY),
        (PROP_CLASS_PROPS, "Class Properties", CLASS_PROPERTY),
        (PROP_ALIAS, "Alias", CLASS_PROPERTY),
        (PROP_DELETED_AT, "Deleted At", CLASS_PROPERTY),
        (PROP_RECYCLE_ORIG_PARENT, "Recycle Original Parent", CLASS_PROPERTY),
        (PROP_RECYCLE_ORIG_PAGE, "Recycle Original Page", CLASS_PROPERTY),
        (PROP_RECYCLE_ORIG_ORDER, "Recycle Original Order", CLASS_PROPERTY),
        (PROP_USED_TEMPLATE, "Used Template", CLASS_PROPERTY),
        (PROP_FAVORITE, "Favorite", CLASS_PROPERTY),
        (PROP_QUERY, "Block Query", CLASS_PROPERTY),
    ];
}
