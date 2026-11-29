use anthos_graph::{
    builtin, builtin_page_uuid, builtin_value_uuid, format_uuid, journal_uuid, Graph, TaskStatus, Value,
};

#[test]
fn idref_rename_preserves_stored_bytes_and_updates_display_and_undo() {
    let mut g = Graph::new();
    let p = g.page("Alpha").unwrap();
    let p_uuid = format_uuid(g.node(p).unwrap().uuid);
    let home = g.page("Home").unwrap();
    let b = g.append_block(home, "See [[Alpha]] and #[[Alpha]] and `[[Alpha]]`").unwrap();

    let stored = g.node(b).unwrap().title.clone();
    assert_eq!(stored, format!("See [[{p_uuid}]] and #[[{p_uuid}]] and `[[Alpha]]`"));
    assert_eq!(g.display_title(b), "See [[Alpha]] and #Alpha and `[[Alpha]]`");

    assert!(g.rename_page(p, "Beta Project"));
    // Stored bytes unchanged; read-time display reflects new title.
    assert_eq!(g.node(b).unwrap().title, stored);
    assert_eq!(g.display_title(b), "See [[Beta Project]] and #[[Beta Project]] and `[[Alpha]]`");
    // Full-text query matches resolved display text.
    assert_eq!(g.run_query("(text \"Beta Project\")").unwrap(), vec![b]);

    // Undo / redo restores page title and display output cleanly.
    assert!(g.undo());
    assert_eq!(g.display_title(b), "See [[Alpha]] and #Alpha and `[[Alpha]]`");
    assert!(g.redo());
    assert_eq!(g.display_title(b), "See [[Beta Project]] and #[[Beta Project]] and `[[Alpha]]`");
}

#[test]
fn rebuild_refs_excludes_self_and_aliases_and_resolves_dates() {
    let mut g = Graph::new();
    let home = g.page("Home").unwrap();
    let target = g.page("Target").unwrap();
    let alias_target = g.page("AliasTarget").unwrap();
    let ref_target = g.page("PropTarget").unwrap();

    let b = g.append_block(home, "link [[Target]]").unwrap();
    let b_uuid = format_uuid(g.node(b).unwrap().uuid);
    assert!(g.save_block(b, &format!("link [[Target]] self (({b_uuid}))")));
    assert!(!g.node(b).unwrap().refs.contains(&b), "self-ref must be excluded");

    assert!(g.set_property(b, "aliases", Some(Value::Ref(alias_target))));
    assert!(!g.node(b).unwrap().refs.contains(&alias_target), "alias target must not create ref");

    assert!(g.set_property(b, "owner", Some(Value::Ref(ref_target))));
    let owner_prop = g.page_by_name("owner").unwrap();
    assert!(g.node(b).unwrap().refs.contains(&owner_prop), "user prop key creates ref");
    assert!(g.node(b).unwrap().refs.contains(&ref_target), "ref prop value creates ref");
    assert!(g.node(b).unwrap().refs.contains(&target));

    assert!(g.set_property(b, "scheduled", Some(Value::Date(20261105))));
    let j = g.journal(20261105);
    assert!(g.node(b).unwrap().refs.contains(&j), "Date prop resolves to journal page once present");
}

#[test]
fn path_refs_has_ref_backlinks_and_query_inherit_parent_refs() {
    let mut g = Graph::new();
    let home = g.page("Home").unwrap();
    let x = g.page("Topic X").unwrap();
    let parent = g.append_block(home, "Working on [[Topic X]]").unwrap();
    let child = g.insert_block(parent, false, "Nested subtask detail").unwrap();
    let grand = g.insert_block(child, false, "Deep leaf").unwrap();

    assert!(g.has_ref(parent, x));
    assert!(g.has_ref(child, x));
    assert!(g.has_ref(grand, x));
    assert!(g.path_refs(child).contains(&x));
    assert!(g.path_refs(child).contains(&home));

    let q_res = g.run_query("(ref \"Topic X\")").unwrap();
    assert!(q_res.contains(&parent) && q_res.contains(&child) && q_res.contains(&grand));

    let bl = g.backlinks(x);
    assert_eq!(bl, vec![parent, child, grand]);
}

#[test]
fn deterministic_uuids_for_journals_and_builtins() {
    assert_eq!(format_uuid(journal_uuid(20261105)), "00000001-2026-1105-0000-000000000000");

    let g1 = Graph::new();
    let g2 = Graph::new();
    let j1 = {
        let mut g = Graph::new();
        g.journal(20261105)
    };
    assert_eq!(format_uuid(g1.node(builtin::CLASS_PAGE).unwrap().uuid), format_uuid(builtin_page_uuid(builtin::CLASS_PAGE)));
    assert_eq!(g1.node(builtin::CLASS_PAGE).unwrap().uuid, g2.node(builtin::CLASS_PAGE).unwrap().uuid);
    assert_eq!(
        g1.node(TaskStatus::Todo.eid()).unwrap().uuid,
        builtin_value_uuid(TaskStatus::Todo.eid())
    );
    assert_eq!(g1.node(TaskStatus::Todo.eid()).unwrap().uuid, g2.node(TaskStatus::Todo.eid()).unwrap().uuid);

    let mut g3 = Graph::new();
    let j = g3.journal(20261105);
    assert_eq!(format_uuid(g3.node(j).unwrap().uuid), "00000001-2026-1105-0000-000000000000");
    let _ = j1;
}
