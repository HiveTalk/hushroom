//! `anthos-graph`: Logseq's DB-graph model in pure Rust.
//!
//! Pages, blocks, tags, properties and task statuses are all [`Node`]s in one table, indexed the
//! way Logseq uses DataScript: by uuid, by page name, children by fractional order key, journals
//! by day, and reverse links so backlinks and "all TODO blocks" are index lookups, not scans.
//! Outliner operations follow `logseq/deps/outliner` semantics and are undoable.
//!
//! Reference model: Logseq (AGPL-3.0) was read for behaviour only; this crate is an independent
//! implementation.

mod builtins;
mod classes;
pub mod codec;
mod graph;
mod idref;
pub mod inline;
mod link_alias_ns;
mod model;
mod order;
mod outliner;
mod outliner_batch;
mod outliner_multi;
mod page_ops;
mod parse;
mod persist;
mod persist_wal;
pub mod query;
mod recycle;
mod refs;
mod schema;
mod shared;
mod template;
mod unlinked_refs;
pub mod uuid_det;
mod validate;
pub mod views;
mod whiteboard;

pub use codec::{format_wire_preview, CodecError, WireCodec};
pub use graph::{Graph, GraphDelta};
pub use inline::{
    detect_block_style, lex_inline, lex_inline_spanned, BlockStyle, InlineSpan, LinkTarget,
};
pub use model::{builtin, Eid, Node, Priority, TaskStatus, Value};
pub use order::key_between;
pub use outliner_multi::BlockSpec;
pub use parse::{
    format_uuid, journal_title, parse_uuid, shift_journal_day, today_journal_day,
    today_local_journal_day, ymd_to_epoch_ms,
};
pub use persist::{load_graph, save_graph, GRAPH_FILE};
pub use persist_wal::{
    append_wal_deltas, compact_graph_wal, replay_graph_wal, WAL_COMPACT_BYTES, WAL_FILE,
};
pub use query::{
    affected_keys, parse_query, simplify_query, watch_keys, BuiltinTsProp, DateBound,
    LiveQueries, LiveQueryId, PropFilter, Query, QueryCtx, RefSpec, SortDir, WatchKey,
};
pub use recycle::{RecycledEntry, DEFAULT_RETENTION_MS};
pub use refs::BacklinkGroup;
pub use schema::{Cardinality, PropSchema, PropType};
pub use shared::SharedGraph;
pub use template::TemplateCtx;
pub use unlinked_refs::UnlinkedHit;
pub use uuid_det::{builtin_page_uuid, builtin_value_uuid, journal_uuid};
pub use validate::{parse_journal_title_day, GraphError};
pub use views::{
    BreadcrumbItem, FilterOp, FilterSpec, QueryView, SortSpec, TableData, ViewGroup, ViewKind,
    ViewOutput,
};
pub use whiteboard::{
    FillStyle, ResizeHandle, ShapeKind, ShapeRect, ShapeStyle, Viewport, WhiteboardElement,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(g: &Graph, ids: &[Eid]) -> Vec<String> {
        ids.iter().map(|&e| g.node(e).unwrap().title.clone()).collect()
    }

    /// `(title, depth)` for every block on `page`, in document order.
    fn tree(g: &Graph, page: Eid) -> Vec<(String, u16)> {
        g.outline(page, true).into_iter().skip(1).map(|(e, d)| (g.node(e).unwrap().title.clone(), d)).collect()
    }

    #[test]
    fn outliner_ops_follow_logseq_semantics_and_undo_exactly() {
        let mut g = Graph::new();
        let p = g.page("Inbox").unwrap();
        let a = g.append_block(p, "a").unwrap();
        let b = g.append_block(p, "b").unwrap();
        let c = g.append_block(p, "c").unwrap();
        let d = g.append_block(p, "d").unwrap();
        let snapshot = g.encode();

        // Indent b and c under a; d stays top-level.
        assert!(g.indent(b) && g.indent(c));
        assert!(!g.indent(a), "first block has no left sibling");
        assert_eq!(tree(&g, p), [("a".into(), 1), ("b".into(), 2), ("c".into(), 2), ("d".into(), 1)]);

        // Direct outdent of b: c (its right sibling) becomes b's child.
        assert!(g.outdent(b, false));
        assert_eq!(tree(&g, p), [("a".into(), 1), ("b".into(), 1), ("c".into(), 2), ("d".into(), 1)]);
        assert!(!g.outdent(a, false), "top-level blocks cannot outdent");

        // Move up at the edge hops into the parent's left sibling.
        assert!(g.move_up(c));
        assert_eq!(tree(&g, p), [("a".into(), 1), ("c".into(), 2), ("b".into(), 1), ("d".into(), 1)]);
        assert!(!g.move_down(d) && g.move_up(d));
        assert_eq!(titles(&g, g.children(p)), ["a", "d", "b"]);

        // Deleting a removes its subtree.
        assert!(g.delete_block(a));
        assert!(g.node(c).is_none());

        // Six edits were made since the snapshot (no-op calls record nothing).
        for _ in 0..6 {
            assert!(g.undo());
        }
        assert_eq!(g.encode(), snapshot, "undo restores the exact pre-edit graph");
        assert!(g.redo() && g.redo());
        assert_eq!(tree(&g, p)[1], ("b".into(), 2));
    }

    #[test]
    fn content_drives_refs_tags_tasks_and_backlinks() {
        let mut g = Graph::new();
        let day = g.journal(20261105);
        assert_eq!(g.node(day).unwrap().title, "Nov 5th, 2026");
        let target = g.append_block(day, "a referenced block").unwrap();
        let uuid = format_uuid(g.node(target).unwrap().uuid);
        let t = g.append_block(day, &format!("TODO [#A] read [[Rust Book]] #learning (({uuid}))")).unwrap();

        let book = g.page_by_name("rust book").unwrap();
        let book_uuid = format_uuid(g.node(book).unwrap().uuid);
        let learn = g.page_by_name("learning").unwrap();
        let learn_uuid = format_uuid(g.node(learn).unwrap().uuid);
        assert_eq!(g.node(t).unwrap().title, format!("read [[{book_uuid}]] #[[{learn_uuid}]] (({uuid}))"));
        assert_eq!(g.display_title(t), format!("read [[Rust Book]] #learning (({uuid}))"));
        assert_eq!((g.status(t), g.priority(t)), (Some(TaskStatus::Todo), Some(Priority::High)));
        assert!(g.node(t).unwrap().tags.contains(&builtin::CLASS_TASK));
        assert_eq!(g.backlinks(book), [t]);
        assert_eq!(g.referrers(target), [t]);
        assert_eq!(g.tasks(TaskStatus::Todo), [t]);

        // Re-saving without the tag drops it and garbage-collects the untouched auto-created tag page;
        // status persists (it lives in a property now).
        assert!(g.save_block(t, "read [[Rust Book]]"));
        assert!(g.page_by_name("learning").is_none(), "orphaned auto-created tag page is retracted");
        assert!(g.cycle_status(t) && g.status(t) == Some(TaskStatus::Doing));

        // Rename updates display text on read without mutating stored block bytes; deleting strips ref.
        let stored_before = g.node(t).unwrap().title.clone();
        assert!(g.rename_page(book, "The Book"));
        assert_eq!(g.node(t).unwrap().title, stored_before);
        assert_eq!(g.display_title(t), "read [[The Book]]");
        assert!(g.delete_page(book));
        assert!(g.node(t).unwrap().refs.is_empty());
    }

    #[test]
    fn orphan_auto_created_pages_are_cleaned_up_and_undoable() {
        let mut g = Graph::new();
        let inbox = g.page("Inbox").unwrap();
        let kept = g.page("Kept Page").unwrap();
        g.append_block(kept, "has its own block");

        let b = g.append_block(inbox, "links to [[Ephemeral]] and [[Kept Page]]").unwrap();
        let eph = g.page_by_name("ephemeral").expect("auto-created by link");
        assert_eq!(g.backlinks(eph), [b]);

        // Removing the link to [[Ephemeral]] retracts the untouched orphan page,
        // while [[Kept Page]] survives because it has child blocks.
        assert!(g.save_block(b, "no more links"));
        assert!(g.node(eph).is_none(), "untouched orphan page should be retracted");
        assert!(g.node(kept).is_some(), "page with child blocks must not be retracted");

        // Undo brings back both the link and the auto-created page.
        assert!(g.undo());
        assert_eq!(g.page_by_name("ephemeral"), Some(eph));
        assert_eq!(g.backlinks(eph), [b]);

        // Deleting the block also retracts the orphaned page.
        assert!(g.delete_block(b));
        assert!(g.node(eph).is_none());
    }

    #[test]
    fn today_local_journal_creates_valid_journal_page() {
        let day = today_local_journal_day();
        assert!((20200101..=21001231).contains(&day));
        let mut g = Graph::new();
        let j = g.today_journal();
        assert_eq!(g.node(j).unwrap().journal_day, Some(day));
        assert!(g.node(j).unwrap().tags.contains(&builtin::CLASS_JOURNAL));
    }

    #[test]
    fn whiteboard_shapes_participate_in_backlinks_z_order_hit_testing_and_undo() {
        let mut g = Graph::new();
        let arch_page = g.page("System Architecture").unwrap();
        let note_block = g.append_block(arch_page, "Core consensus invariant").unwrap();

        let wb = g.whiteboard("Anthos Canvas").unwrap();
        assert_eq!(g.whiteboards(), [wb]);
        assert!(g.set_whiteboard_viewport(wb, Viewport { pan_x: 120.0, pan_y: -40.0, zoom: 1.5 }));
        assert_eq!(g.whiteboard_viewport(wb), Viewport { pan_x: 120.0, pan_y: -40.0, zoom: 1.5 });

        let rect = g
            .add_shape(wb, ShapeKind::Rect, ShapeRect::new(10.0, 20.0, 200.0, 100.0), "Gateway #infra")
            .unwrap();
        let card = g.add_embed_card(wb, arch_page, 300.0, 20.0).unwrap();
        let bcard = g.add_embed_card(wb, note_block, 300.0, 220.0).unwrap();
        let arrow = g.add_shape(wb, ShapeKind::Arrow, ShapeRect::new(210.0, 70.0, 90.0, 0.0), "").unwrap();

        // Backlinks and block referrers work automatically through whiteboard shapes!
        assert_eq!(g.backlinks(arch_page), [card]);
        assert_eq!(g.referrers(note_block), [bcard]);
        assert_eq!(g.shape(card).unwrap().linked, Some(arch_page));
        assert_eq!(g.shape(bcard).unwrap().linked, Some(note_block));

        // Z-order and hit testing.
        assert_eq!(g.shapes(wb).iter().map(|s| s.eid).collect::<Vec<_>>(), [rect, card, bcard, arrow]);
        assert_eq!(g.hit_test_whiteboard(wb, 50.0, 50.0, 6.0), Some(rect));
        assert!(g.bring_to_front(rect));
        assert_eq!(g.shapes(wb).last().unwrap().eid, rect);
        assert!(g.send_to_back(rect));
        assert_eq!(g.shapes(wb).first().unwrap().eid, rect);

        // Resize from SE handle and undo.
        let before_resize = g.encode();
        assert!(g.resize_shape_from_handle(
            rect,
            ResizeHandle::SouthEast,
            ShapeRect::new(10.0, 20.0, 200.0, 100.0),
            40.0,
            25.0,
        ));
        let r = g.shape(rect).unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (10.0, 20.0, 240.0, 125.0));
        assert!(g.undo());
        assert_eq!(g.encode(), before_resize);
    }

    #[test]
    fn query_dsl() {
        let mut g = Graph::new();
        let p = g.page("Reading").unwrap();
        let a = g.append_block(p, "TODO finish [[Rust Book]] #learning").unwrap();
        let b = g.append_block(p, "DONE skim [[Rust Book]]").unwrap();
        let c = g.append_block(p, "DOING [#A] notes on fractional indexing").unwrap();
        g.set_property(c, "type", Some(Value::Text("Article".into())));

        assert_eq!(g.run_query("(and (task todo doing) [[Rust Book]])").unwrap(), [a]);
        assert_eq!(g.run_query("(or (task done) (priority a))").unwrap(), [b, c]);
        assert_eq!(g.run_query("(not [[Rust Book]])").unwrap(), [c]);
        assert_eq!(g.run_query("(and (page reading) (tags learning))").unwrap(), [a]);
        assert_eq!(g.run_query("(property type article)").unwrap(), [c]);
        assert_eq!(g.run_query("FRACTIONAL").unwrap(), [c]);
        assert!(g.run_query("(bogus x)").is_err());
        assert!(g.run_query("(and (task todo)").is_err());
    }

    #[test]
    fn snapshot_round_trips_beyond_codec_vec_limit() {
        let mut g = Graph::new();
        let p = g.page("Big").unwrap();
        g.transact(|g| {
            for i in 0..66_000 {
                g.append_block(p, &format!("block {i}"));
            }
        });
        let bytes = g.encode();
        let back = Graph::decode(&bytes).unwrap();
        assert_eq!(back.encode(), bytes);
        assert_eq!(back.children(p).len(), 66_000);
        assert_eq!(back.node(back.children(p)[65_999]).unwrap().title, "block 65999");
    }

    #[test]
    fn turtle_export() {
        let mut g = Graph::new();
        let p = g.page("Anthos").unwrap();
        let b = g.append_block(p, "TODO say \"hi\"").unwrap();
        let ttl = g.to_turtle();
        let block = format!("<urn:uuid:{}> a ag:Block", format_uuid(g.node(b).unwrap().uuid));
        assert!(ttl.contains(&block));
        assert!(ttl.contains(r#"ag:title "say \"hi\"""#));
        assert!(ttl.contains("ag:p_status <urn:uuid:"));
    }
}
