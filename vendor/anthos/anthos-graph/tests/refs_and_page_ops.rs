//! Integration tests for `#62e3e73` graph extensions: grouped backlinks, unlinked references,
//! favorites, tag removal, recent pages, and class schema inheritance.

use anthos_graph::{builtin, Graph, PropSchema, PropType};

#[test]
fn grouped_backlinks_orders_journals_newest_first_and_collects_filter_facets() {
    let mut g = Graph::new();
    let target = g.page("Anthos Graph").unwrap();
    let area = g.page("Architecture").unwrap();
    let urgent = g.page("Urgent").unwrap();

    let j1 = g.journal(20261110);
    let j2 = g.journal(20261112);
    let notes = g.page("Alpha Notes").unwrap();

    let b_j1 = g.append_block(j1, "Reviewed [[Anthos Graph]] under [[Architecture]]").unwrap();
    let b_j2 = g.append_block(j2, "Benchmarking [[Anthos Graph]]").unwrap();
    assert!(g.add_tag_eid(b_j2, urgent));
    let b_n = g.append_block(notes, "TODO Design [[Anthos Graph]] indexing").unwrap();

    let groups = g.grouped_backlinks(target);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].page_eid, j2, "newer journal sorts first");
    assert!(groups[0].is_journal && groups[0].filter_tag_eids.contains(&urgent));
    assert_eq!(groups[1].page_eid, j1);
    assert!(groups[1].block_eids.contains(&b_j1));
    assert!(groups[1].filter_tag_eids.contains(&area));
    assert_eq!(groups[2].page_eid, notes);
    assert!(groups[2].block_eids.contains(&b_n));
}

#[test]
fn unlinked_references_respects_word_boundaries_excludes_links_and_converts() {
    let mut g = Graph::new();
    let target = g.page("Rust").unwrap();
    let alias = g.page("RustLang").unwrap();
    g.add_page_alias_eid(target, alias).unwrap();

    let src = g.page("Systems").unwrap();
    let _linked = g.append_block(src, "Already linked [[Rust]] compiler").unwrap();
    let _substring = g.append_block(src, "Rusty tools and mistrustful checks stay unlinked").unwrap();
    let _on_target = g.append_block(target, "Self mention Rust is excluded").unwrap();
    let hit_blk = g.append_block(src, "Pure Rust and rustlang memory safety").unwrap();

    let hits = g.unlinked_references(target, 20);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].block_eid, hit_blk);
    assert_eq!(hits[0].byte_spans.len(), 2);

    assert!(g.link_unlinked_reference(hit_blk, target));
    assert_eq!(g.display_title(hit_blk), "Pure [[Rust]] and [[Rust]] memory safety");
    assert!(g.backlinks(target).contains(&hit_blk));
    assert!(g.unlinked_references(target, 20).is_empty());
}

#[test]
fn favorites_tag_removal_and_schema_inheritance_work_end_to_end() {
    let mut g = Graph::new();
    let base_cls = g.define_class("WorkItem").unwrap();
    let bug_cls = g.define_class("BugReport").unwrap();
    g.add_class_extends(bug_cls, base_cls).unwrap();

    let sev = g.define_property("severity", PropSchema { prop_type: PropType::Default, ..Default::default() }).unwrap();
    let owner = g.define_property("owner", PropSchema { prop_type: PropType::Node, ..Default::default() }).unwrap();
    g.add_class_property(base_cls, owner).unwrap();
    g.add_class_property(bug_cls, sev).unwrap();

    let page = g.page("Crash Triage").unwrap();
    g.add_tag_eid(page, bug_cls);
    let inherited = g.schema_properties_for_entity(page);
    assert!(inherited.contains(&owner));
    assert!(inherited.contains(&sev));

    assert!(g.toggle_favorite(page));
    assert!(g.is_favorite(page));
    assert_eq!(g.favorites(), vec![page]);
    assert!(!g.toggle_favorite(page));
    assert!(g.favorites().is_empty());

    assert!(g.remove_tag_eid(page, bug_cls));
    assert!(!g.node(page).unwrap().tags.contains(&bug_cls));
    assert!(g.schema_properties_for_entity(page).is_empty());
    let _ = builtin::PROP_FAVORITE;
}
