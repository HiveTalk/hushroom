//! Integration tests for `#b447f29`: multi-block outliner ops, recycle bin, and templates.

use anthos_graph::{
    builtin, format_uuid, BlockSpec, Graph, GraphError, PropSchema, PropType, TemplateCtx, Value,
    DEFAULT_RETENTION_MS,
};

fn child_titles(g: &Graph, parent: u32) -> Vec<String> {
    g.children(parent).iter().map(|&e| g.display_title(e)).collect()
}

#[test]
fn multi_block_indent_outdent_move_and_non_consecutive_rejection() {
    let mut g = Graph::new();
    let p = g.page("Multi").unwrap();
    let a = g.append_block(p, "a").unwrap();
    let b1 = g.append_block(p, "b1").unwrap();
    let b2 = g.append_block(p, "b2").unwrap();
    let b3 = g.append_block(p, "b3").unwrap();
    let _c = g.append_block(p, "c").unwrap();
    let snap = g.encode();

    // Non-consecutive siblings must be rejected cleanly with zero graph edits.
    assert!(!g.indent_blocks(&[b1, b3]));
    assert!(!g.move_blocks_up(&[b1, b3]));
    assert!(!g.move_blocks_down(&[b1, b3]));
    assert_eq!(g.encode(), snap);

    // Indenting 3 consecutive siblings under collapsed left sibling `a` is ONE undo step.
    assert!(g.set_collapsed(a, true));
    let snap_collapsed = g.encode();
    assert!(g.indent_blocks(&[b1, b2, b3]));
    assert!(!g.node(a).unwrap().collapsed, "indent uncollapses left sibling");
    assert_eq!(child_titles(&g, p), ["a", "c"]);
    assert_eq!(child_titles(&g, a), ["b1", "b2", "b3"]);
    assert!(g.undo());
    assert_eq!(g.encode(), snap_collapsed, "single undo reverts all 3 indented blocks");
    assert!(g.redo());
    assert_eq!(child_titles(&g, a), ["b1", "b2", "b3"]);

    // Direct outdent of [b1, b2] pulls trailing right sibling `b3` under `b2`.
    assert!(g.outdent_blocks(&[b1, b2], false));
    assert_eq!(child_titles(&g, p), ["a", "b1", "b2", "c"]);
    assert_eq!(child_titles(&g, b2), ["b3"]);
    assert!(g.undo());
    assert_eq!(child_titles(&g, a), ["b1", "b2", "b3"]);

    // Move selection [b1, b2, b3] up/down in single undo steps.
    assert!(g.move_blocks_up(&[b2, b3]));
    assert_eq!(child_titles(&g, a), ["b2", "b3", "b1"]);
    assert!(g.undo());
    assert_eq!(child_titles(&g, a), ["b1", "b2", "b3"]);
}

#[test]
fn multi_block_tree_paste_remints_uuids_and_batch_property_is_atomic() {
    let mut g = Graph::new();
    let src = g.page("Source").unwrap();
    let target = g.append_block(src, "original target").unwrap();
    let target_uuid = g.node(target).unwrap().uuid;
    let linker = g.append_block(src, &format!("ref (({}))", format_uuid(target_uuid))).unwrap();
    let specs = g.extract_block_tree(&[target, linker]);

    let dst = g.page("Destination").unwrap();
    let pasted = g.insert_block_tree(dst, false, &specs);
    assert_eq!(pasted.len(), 2);

    // Nested BlockSpec construction inserts children cleanly in one transaction.
    let nested = g.insert_block_tree(
        dst,
        false,
        &[BlockSpec::new("Tree Root").with_children(vec![BlockSpec::new("Tree Leaf")])],
    );
    assert_eq!(nested.len(), 1);
    assert_eq!(child_titles(&g, nested[0]), ["Tree Leaf"]);
    assert!(g.undo());
    assert!(g.node(nested[0]).is_none());
    let (new_target, new_linker) = (pasted[0], pasted[1]);
    let new_target_uuid = g.node(new_target).unwrap().uuid;
    assert_ne!(new_target_uuid, target_uuid);
    assert_eq!(
        g.display_title(new_linker),
        format!("ref (({}))", format_uuid(new_target_uuid))
    );
    assert!(g.node(new_linker).unwrap().refs.contains(&new_target));

    g.define_property("score", PropSchema { prop_type: PropType::Number, ..Default::default() })
        .unwrap();
    // Atomic failure: invalid property type leaves all blocks untouched.
    assert!(matches!(
        g.batch_set_property(&[new_target, new_linker], "score", Some(Value::Text("bad".into()))),
        Err(GraphError::InvalidPropertyType { .. })
    ));
    assert!(g.property(new_target, "score").is_none());

    assert_eq!(
        g.batch_set_property(&[new_target, new_linker], "score", Some(Value::Num(42.0))).unwrap(),
        2
    );
    assert_eq!(g.property(new_target, "score"), Some(&Value::Num(42.0)));
    assert_eq!(g.property(new_linker, "score"), Some(&Value::Num(42.0)));
    assert!(g.undo());
    assert!(g.property(new_target, "score").is_none());
    assert!(g.property(new_linker, "score").is_none());
}

#[test]
fn recycle_bin_soft_delete_preserves_order_on_restore_and_purges_expired() {
    let mut g = Graph::new();
    let book = g.page("Rust Book").unwrap();
    let p = g.page("Notes").unwrap();
    let b0 = g.append_block(p, "first").unwrap();
    let b1 = g.append_block(p, "TODO middle [[Rust Book]]").unwrap();
    let b1_child = g.append_block(b1, "child note").unwrap();
    let b2 = g.append_block(p, "last").unwrap();

    // Soft-delete `b1` (with child `b1_child`).
    assert!(g.recycle_blocks_at(&[b1, b1_child], 1_000_000));
    assert!(g.is_recycled(b1) && g.is_recycled(b1_child));
    assert_eq!(child_titles(&g, p), ["first", "last"]);
    assert!(g.backlinks(book).is_empty(), "recycled block excluded from backlinks");
    assert!(g.run_query("(task todo)").unwrap().is_empty(), "recycled block excluded from queries");

    // Restoring `b1` puts it back in its exact original slot between `first` and `last`.
    assert!(g.restore_recycled(b1));
    assert!(!g.is_recycled(b1) && !g.is_recycled(b1_child));
    assert_eq!(child_titles(&g, p), ["first", "middle [[Rust Book]]", "last"]);
    assert_eq!(g.backlinks(book), [b1, b1_child]);

    // Soft-delete page `p` and restore it cleanly.
    assert!(g.recycle_page_at(p, 2_000_000));
    assert!(g.is_recycled(p) && g.is_recycled(b0));
    assert!(g.page_by_name("Notes").is_none());
    assert!(!g.pages().any(|e| e == p));
    assert!(g.restore_recycled(p));
    assert_eq!(g.page_by_name("Notes"), Some(p));
    assert_eq!(child_titles(&g, p).len(), 3);

    // Expiry purge after 30 days keeps recent items and permanently removes old ones.
    let old = b0;
    let fresh = b2;
    assert!(g.recycle_blocks_at(&[old], 10_000));
    assert!(g.recycle_blocks_at(&[fresh], DEFAULT_RETENTION_MS + 5_000));
    let purged = g.purge_expired_recycled(DEFAULT_RETENTION_MS, DEFAULT_RETENTION_MS + 10_000);
    assert_eq!(purged, 1);
    assert!(g.node(old).is_none());
    assert!(g.is_recycled(fresh));
}

#[test]
fn templates_expand_variables_and_link_current_journal_page() {
    let mut g = Graph::new();
    let tmpl = g.page("Daily Checkin").unwrap();
    assert!(g.define_template(tmpl));
    g.append_block(
        tmpl,
        "Check <% current page %> at <% time %> (prev <% yesterday %>, next <% tomorrow %>, today <% today %>)",
    )
    .unwrap();
    assert_eq!(g.templates(), [tmpl]);

    let day = 20261113;
    let j = g.journal(day);
    let ctx = TemplateCtx::with_fixed(day, "09:45", None);
    let inserted = g.apply_template_with_ctx(tmpl, j, None, ctx);
    assert_eq!(inserted.len(), 1);
    let child = inserted[0];

    assert_eq!(
        g.display_title(child),
        "Check [[Nov 13th, 2026]] at 09:45 (prev [[Nov 12th, 2026]], next [[Nov 14th, 2026]], today [[Nov 13th, 2026]])"
    );
    let node = g.node(child).unwrap();
    assert!(node.refs.contains(&j), "child refs must link to its journal page");
    assert_eq!(node.prop(builtin::PROP_USED_TEMPLATE), Some(&Value::Ref(tmpl)));

    // Single undo reverts template instantiation and any created neighbor journals.
    assert!(g.undo());
    assert!(g.children(j).is_empty());
}
