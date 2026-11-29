//! `brain.anthosdb` snapshots (`WireCodec` binary, atomic replace on save) and a Turtle export
//! so sparq can run SPARQL 1.2 / SHACL / OWL-RL over the graph.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use crate::codec::{CodecError, WireCodec};
use crate::graph::Graph;
use crate::model::{Eid, Node, Value};
use crate::parse::format_uuid;

pub const GRAPH_FILE: &str = "brain.anthosdb";
const LEGACY_GRAPH_FILE: &str = "brain.bin";
const MAGIC: &[u8; 4] = b"ANTB";
const LEGACY_MAGIC: &[u8; 4] = b"MOXB";
const VERSION: u8 = 3;
/// Current graph snapshot / WAL node wire format version.
pub(crate) const NODE_WIRE_VERSION: u8 = VERSION;
/// Hard cap on stored nodes when decoding (guards against corrupt counts).
const MAX_NODES: u32 = 16_000_000;
const MAX_VALUE_DEPTH: u8 = 2;

fn put_opt<T: WireCodec>(v: &Option<T>, out: &mut Vec<u8>) {
    v.is_some().encode_to(out);
    if let Some(v) = v {
        v.encode_to(out);
    }
}

fn get_opt<T: WireCodec>(cur: &mut &[u8]) -> Result<Option<T>, CodecError> {
    Ok(if bool::decode_from(cur)? { Some(T::decode_from(cur)?) } else { None })
}

impl WireCodec for Value {
    fn encode_to(&self, out: &mut Vec<u8>) {
        match self {
            Value::Text(s) => {
                0u8.encode_to(out);
                s.encode_to(out);
            }
            Value::Num(x) => {
                1u8.encode_to(out);
                x.to_bits().encode_to(out);
            }
            Value::Bool(b) => {
                2u8.encode_to(out);
                b.encode_to(out);
            }
            Value::Ref(e) => {
                3u8.encode_to(out);
                e.encode_to(out);
            }
            Value::Date(d) => {
                4u8.encode_to(out);
                d.encode_to(out);
            }
            Value::DateTime(ms) => {
                5u8.encode_to(out);
                ms.encode_to(out);
            }
            Value::Url(u) => {
                6u8.encode_to(out);
                u.encode_to(out);
            }
            Value::Many(items) => {
                7u8.encode_to(out);
                items.encode_to(out);
            }
        }
    }

    fn decode_from(cur: &mut &[u8]) -> Result<Self, CodecError> {
        decode_value_depth(cur, 0)
    }
}

fn decode_value_depth(cur: &mut &[u8], depth: u8) -> Result<Value, CodecError> {
    Ok(match u8::decode_from(cur)? {
        0 => Value::Text(String::decode_from(cur)?),
        1 => Value::Num(f64::from_bits(u64::decode_from(cur)?)),
        2 => Value::Bool(bool::decode_from(cur)?),
        3 => Value::Ref(u32::decode_from(cur)?),
        4 => Value::Date(u32::decode_from(cur)?),
        5 => Value::DateTime(i64::decode_from(cur)?),
        6 => Value::Url(String::decode_from(cur)?),
        7 => {
            if depth >= MAX_VALUE_DEPTH {
                return Err(CodecError::InvalidTag(7));
            }
            let count = u32::decode_from(cur)? as usize;
            if count > 65_536 {
                return Err(CodecError::UnexpectedEof);
            }
            let mut items = Vec::with_capacity(count.min(64));
            for _ in 0..count {
                items.push(decode_value_depth(cur, depth + 1)?);
            }
            Value::Many(items)
        }
        t => return Err(CodecError::InvalidTag(t)),
    })
}

impl WireCodec for Node {
    fn encode_to(&self, out: &mut Vec<u8>) {
        ((self.uuid >> 64) as u64).encode_to(out);
        (self.uuid as u64).encode_to(out);
        self.title.encode_to(out);
        put_opt(&self.name, out);
        put_opt(&self.parent, out);
        put_opt(&self.page, out);
        self.order.encode_to(out);
        self.collapsed.encode_to(out);
        put_opt(&self.journal_day, out);
        self.tags.encode_to(out);
        self.refs.encode_to(out);
        (self.props.len() as u32).encode_to(out);
        for (k, v) in &self.props {
            k.encode_to(out);
            v.encode_to(out);
        }
        self.created_at.encode_to(out);
        self.updated_at.encode_to(out);
        self.auto_created.encode_to(out);
        put_opt(&self.link, out);
    }

    fn decode_from(cur: &mut &[u8]) -> Result<Self, CodecError> {
        decode_node_v(cur, VERSION)
    }
}

pub(crate) fn decode_node_v(cur: &mut &[u8], ver: u8) -> Result<Node, CodecError> {
    let uuid = (u128::from(u64::decode_from(cur)?) << 64) | u128::from(u64::decode_from(cur)?);
    let title = String::decode_from(cur)?;
    let name = get_opt(cur)?;
    let parent = get_opt(cur)?;
    let page = get_opt(cur)?;
    let order = String::decode_from(cur)?;
    let collapsed = bool::decode_from(cur)?;
    let journal_day = get_opt(cur)?;
    let tags = Vec::<Eid>::decode_from(cur)?;
    let refs = Vec::<Eid>::decode_from(cur)?;
    let n_props = u32::decode_from(cur)?;
    let mut props = Vec::with_capacity(n_props.min(64) as usize);
    for _ in 0..n_props {
        props.push((u32::decode_from(cur)?, Value::decode_from(cur)?));
    }
    let created_at = u64::decode_from(cur)?;
    let updated_at = u64::decode_from(cur)?;
    let auto_created = if ver >= 2 { bool::decode_from(cur)? } else { false };
    let link = if ver >= 3 { get_opt(cur)? } else { None };
    Ok(Node {
        uuid,
        title,
        name,
        parent,
        page,
        link,
        order,
        collapsed,
        auto_created,
        journal_day,
        tags,
        refs,
        props,
        created_at,
        updated_at,
    })
}

impl Graph {
    /// Snapshot of every live node (undo history is not persisted).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 * self.nodes.len());
        out.extend_from_slice(MAGIC);
        VERSION.encode_to(&mut out);
        let live: Vec<(Eid, &Node)> =
            self.nodes.iter().enumerate().filter_map(|(i, n)| n.as_ref().map(|n| (i as Eid, n))).collect();
        (live.len() as u32).encode_to(&mut out);
        for (eid, n) in live {
            eid.encode_to(&mut out);
            n.encode_to(&mut out);
        }
        out
    }

    pub fn decode(mut bytes: &[u8]) -> Result<Self, CodecError> {
        let cur = &mut bytes;
        if cur.len() < 5 || (&cur[..4] != MAGIC && &cur[..4] != LEGACY_MAGIC) {
            return Err(CodecError::UnexpectedEof);
        }
        *cur = &cur[4..];
        let ver = u8::decode_from(cur)?;
        if !(1..=VERSION).contains(&ver) {
            return Err(CodecError::InvalidTag(ver));
        }
        let count = u32::decode_from(cur)?;
        if count > MAX_NODES {
            return Err(CodecError::UnexpectedEof);
        }
        let mut g = Graph::empty();
        for _ in 0..count {
            let eid = u32::decode_from(cur)?;
            let node = decode_node_v(cur, ver)?;
            g.put(eid, Some(node));
        }
        g.ensure_builtins();
        Ok(g)
    }

    /// RDF Turtle: pages and blocks as `<urn:uuid:…>` subjects under the `ag:` vocabulary.
    pub fn to_turtle(&self) -> String {
        let mut out = String::from(
            "@prefix ag: <urn:anthos:graph#> .\n@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n",
        );
        let iri = |e: Eid| self.node(e).map(|n| format!("<urn:uuid:{}>", format_uuid(n.uuid)));
        for (idx, slot) in self.nodes.iter().enumerate() {
            let Some(n) = slot.as_ref() else { continue };
            let class = if n.is_page() { "ag:Page" } else { "ag:Block" };
            let title_out = if n.is_page() {
                n.title.clone()
            } else {
                self.display_title(idx as Eid)
            };
            let _ = write!(out, "\n<urn:uuid:{}> a {class} ;\n  ag:title {}", format_uuid(n.uuid), literal(&title_out));
            if let Some(d) = n.journal_day {
                let _ = write!(out, " ;\n  ag:journalDay {}", date(d));
            }
            for (pred, target) in [("ag:parent", n.parent), ("ag:page", n.page), ("ag:link", n.link)] {
                if let Some(o) = target.and_then(iri) {
                    let _ = write!(out, " ;\n  {pred} {o}");
                }
            }
            if !n.order.is_empty() {
                let _ = write!(out, " ;\n  ag:order {}", literal(&n.order));
            }
            for (pred, list) in [("ag:ref", &n.refs), ("ag:tag", &n.tags)] {
                for o in list.iter().filter_map(|&e| iri(e)) {
                    let _ = write!(out, " ;\n  {pred} {o}");
                }
            }
            for (k, v) in &n.props {
                let key: String = self.node(*k).map_or_else(String::new, |p| {
                    p.title.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
                });
                let obj = turtle_obj(v, &iri);
                let _ = write!(out, " ;\n  ag:p_{key} {obj}");
            }
            out.push_str(" .\n");
        }
        out
    }

    /// Updates `eid`'s external UUID cleanly inside an undoable transaction, updating
    /// `by_uuid` and rewriting any `[[old-uuid]]` / `#[[old-uuid]]` inline references.
    pub fn rebind_uuid(&mut self, eid: Eid, new_uuid: u128) -> bool {
        if eid < crate::model::builtin::FIRST_USER {
            return false;
        }
        let Some(old_uuid) = self.node(eid).map(|n| n.uuid) else {
            return false;
        };
        if old_uuid == new_uuid {
            return true;
        }
        if self.by_uuid(new_uuid).is_some_and(|other| other != eid) {
            return false;
        }
        let old_str = crate::parse::format_uuid(old_uuid);
        let new_str = crate::parse::format_uuid(new_uuid);
        let referrers = self.referrers(eid).to_vec();
        self.transact(|g| {
            g.edit(eid, |n| n.uuid = new_uuid);
            for r in referrers {
                g.edit(r, |n| {
                    if n.title.contains(&old_str) {
                        n.title = n.title.replace(&old_str, &new_str);
                    }
                });
            }
        });
        true
    }
}

fn turtle_obj(v: &Value, iri: &impl Fn(Eid) -> Option<String>) -> String {
    match v {
        Value::Text(s) | Value::Url(s) => literal(s),
        Value::Num(x) => format!("\"{x}\"^^xsd:double"),
        Value::Bool(b) => b.to_string(),
        Value::Ref(e) => iri(*e).unwrap_or_else(|| "\"\"".into()),
        Value::Date(d) => date(*d),
        Value::DateTime(ms) => format!("\"{ms}\"^^xsd:integer"),
        Value::Many(vs) if vs.is_empty() => "\"\"".into(),
        Value::Many(vs) => vs.iter().map(|x| turtle_obj(x, iri)).collect::<Vec<_>>().join(" , "),
    }
}

fn literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn date(d: u32) -> String {
    format!("\"{:04}-{:02}-{:02}\"^^xsd:date", d / 10_000, (d / 100) % 100, d % 100)
}

/// Loads `dir/brain.anthosdb` (replaying any `brain.anthoswal` frames on top), or a fresh graph.
pub fn load_graph(dir: &Path) -> io::Result<Graph> {
    let mut g = match fs::read(dir.join(GRAPH_FILE)).or_else(|_| fs::read(dir.join(LEGACY_GRAPH_FILE))) {
        Ok(bytes) => Graph::decode(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Graph::new(),
        Err(e) => return Err(e),
    };
    let _ = crate::persist_wal::replay_graph_wal(dir, &mut g)?;
    Ok(g)
}

/// Writes snapshot atomically and removes any superseded WAL file.
pub fn save_graph(dir: &Path, graph: &Graph) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{GRAPH_FILE}.tmp"));
    fs::write(&tmp, graph.encode())?;
    fs::rename(tmp, dir.join(GRAPH_FILE))?;
    crate::persist_wal::remove_wal(dir)
}
