//! Integration tests for `#bb6e3147`: typed property schemas, closed values, `Node.link`,
//! symmetric aliases, `a/b/c` namespaces, `Extends` class hierarchy, and validation rules.

use std::fs;

use anthos_graph::codec::WireCodec;
use anthos_graph::{
    append_wal_deltas, builtin, load_graph, builtin_page_uuid, Cardinality, Graph, GraphError,
    PropSchema, PropType, TaskStatus, Value, WAL_FILE,
};

fn encode_v1_single_page(eid: u32, title: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"ANTB");
    1u8.encode_to(&mut out);
    1u32.encode_to(&mut out); // 1 node
    eid.encode_to(&mut out);
    let uuid = builtin_page_uuid(999);
    ((uuid >> 64) as u64).encode_to(&mut out);
    (uuid as u64).encode_to(&mut out);
    title.to_string().encode_to(&mut out);
    true.encode_to(&mut out);
    title.to_lowercase().encode_to(&mut out); // name = Some(...)
    false.encode_to(&mut out); // parent = None
    false.encode_to(&mut out); // page = None
    String::new().encode_to(&mut out); // order
    false.encode_to(&mut out); // collapsed
    false.encode_to(&mut out); // journal_day = None
    vec![builtin::CLASS_PAGE].encode_to(&mut out); // tags
    Vec::<u32>::new().encode_to(&mut out); // refs
    0u32.encode_to(&mut out); // props count
    12345u64.encode_to(&mut out); // created_at
    12345u64.encode_to(&mut out); // updated_at
    // v1 stops before auto_created & link
    out
}

#[test]
fn decodes_v1_snapshot_and_roundtrips_v3_values_and_wal() {
    let v1_bytes = encode_v1_single_page(100, "Legacy Page");
    let g_v1 = Graph::decode(&v1_bytes).expect("v1 brain.anthosdb must decode cleanly");
    assert_eq!(g_v1.node(100).unwrap().title, "Legacy Page");
    assert!(!g_v1.node(100).unwrap().auto_created);
    assert_eq!(g_v1.node(100).unwrap().link, None);
    assert!(g_v1.node(builtin::PROP_ALIAS).is_some(), "ensure_builtins fills v3 built-ins");

    let mut g = Graph::new();
    let p = g.page("Typed Host").unwrap();
    let b = g.append_block(p, "Block with v3 fields").unwrap();
    let target = g.page("Embedded Doc").unwrap();
    g.define_property(
        "when",
        PropSchema { prop_type: PropType::DateTime, ..PropSchema::default() },
    )
    .unwrap();
    g.define_property(
        "docs",
        PropSchema { prop_type: PropType::Url, cardinality: Cardinality::Many, ..PropSchema::default() },
    )
    .unwrap();
    assert!(g.set_property_checked(b, "when", Some(Value::DateTime(1_762_300_800_000))).unwrap());
    assert!(g
        .set_property_checked(
            b,
            "docs",
            Some(Value::Many(vec![
                Value::Url("https://anthos.dev".into()),
                Value::Url("mailto:team@anthos.dev".into()),
            ])),
        )
        .unwrap());
    assert!(g.set_block_link(b, Some(target)).unwrap());

    let encoded = g.encode();
    assert_eq!(&encoded[..5], b"ANTB\x03");
    let decoded = Graph::decode(&encoded).unwrap();
    assert_eq!(decoded.node(b).unwrap().link, Some(target));
    assert_eq!(
        decoded.property(b, "when"),
        Some(&Value::DateTime(1_762_300_800_000))
    );

    let tmp_dir = std::env::temp_dir().join("anthos_graph_v3_wal_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    let mut g2 = Graph::new();
    let p2 = g2.page("WAL Page").unwrap();
    let (blk_res, delta) = g2.transact_with_delta(|g| {
        let blk = g.append_block(p2, "Embedded item").unwrap();
        g.set_block_link(blk, Some(p2)).unwrap();
        blk
    });
    let _ = append_wal_deltas(&tmp_dir, &[delta]).unwrap();
    assert!(tmp_dir.join(WAL_FILE).exists());
    let replayed = load_graph(&tmp_dir).unwrap();
    assert_eq!(replayed.block_link(blk_res), Some(p2));
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn typed_property_schema_cardinality_and_closed_values() {
    let mut g = Graph::new();
    let p = g.page("Metrics").unwrap();
    let b = g.append_block(p, "Entry").unwrap();

    let score = g
        .define_property(
            "score",
            PropSchema { prop_type: PropType::Number, ..PropSchema::default() },
        )
        .unwrap();
    let err = g.set_property_checked(b, "score", Some(Value::Text("ten".into()))).unwrap_err();
    assert!(matches!(err, GraphError::InvalidPropertyType { expected: "number", .. }));
    assert!(g.set_property_checked(b, "score", Some(Value::Num(42.5))).unwrap());
    assert_eq!(g.node(b).unwrap().prop(score), Some(&Value::Num(42.5)));

    // Checkbox & DateTime always coerce Cardinality::One even if Many requested.
    let done_prop = g
        .define_property(
            "verified",
            PropSchema {
                prop_type: PropType::Checkbox,
                cardinality: Cardinality::Many,
                ..PropSchema::default()
            },
        )
        .unwrap();
    assert_eq!(g.prop_schema(done_prop).cardinality, Cardinality::One);
    let card_err = g
        .set_property_checked(b, "verified", Some(Value::Many(vec![Value::Bool(true)])))
        .unwrap_err();
    assert!(matches!(card_err, GraphError::CardinalityMismatch { .. }));
    assert!(g.set_property_checked(b, "verified", Some(Value::Bool(true))).unwrap());

    // Url validation.
    g.define_property("homepage", PropSchema { prop_type: PropType::Url, ..PropSchema::default() })
        .unwrap();
    assert!(g.set_property_checked(b, "homepage", Some(Value::Url("not a url".into()))).is_err());
    assert!(g.set_property_checked(b, "homepage", Some(Value::Url("https://example.com".into()))).unwrap());

    // Closed property values.
    let stage = g
        .define_property(
            "stage",
            PropSchema { prop_type: PropType::Node, closed: true, ..PropSchema::default() },
        )
        .unwrap();
    let alpha = g.add_closed_value(stage, "Alpha").unwrap();
    let beta = g.add_closed_value(stage, "Beta").unwrap();
    assert_eq!(g.closed_values(stage), vec![alpha, beta]);
    let rogue = g.page("Unlisted").unwrap();
    assert!(matches!(
        g.set_property_checked(b, "stage", Some(Value::Ref(rogue))),
        Err(GraphError::InvalidClosedValue { .. })
    ));
    assert!(g.set_property_checked(b, "stage", Some(Value::Ref(beta))).unwrap());

    // DateTime prop resolves UTC epoch ms to journal ref when that journal exists.
    let _j = g.journal(20261105);
    assert!(g
        .set_property_checked(b, "scheduled", Some(Value::DateTime(1_793_836_800_000)))
        .unwrap());
    assert!(g.node(b).unwrap().refs.contains(&g.journal_by_day(20261105).unwrap()));
}

#[test]
fn block_link_embed_creates_referrer_and_excludes_from_tags_query() {
    let mut g = Graph::new();
    let host = g.page("Host").unwrap();
    let target = g.page("Target Concept").unwrap();
    let _topic = g.define_class("Topic").unwrap();
    let normal = g.append_block(host, "Real #Topic item").unwrap();
    let embed = g.append_block(host, "Embed #Topic wrapper").unwrap();
    assert!(g.set_block_link(embed, Some(target)).unwrap());

    assert!(g.referrers(target).contains(&embed));
    assert!(g.backlinks(target).contains(&embed));
    let hits = g.run_query("(tags Topic)").unwrap();
    assert!(hits.contains(&normal));
    assert!(!hits.contains(&embed), "embed block with Node.link must be excluded from (tags ...)");
}

#[test]
fn classes_extends_inheritance_defaults_and_cycle_rejection() {
    let mut g = Graph::new();
    let animal = g.define_class("Animal").unwrap();
    let dog = g.define_class("Dog").unwrap();
    assert!(g.add_class_extends(dog, animal).unwrap());

    let legs = g
        .define_property(
            "legs",
            PropSchema {
                prop_type: PropType::Number,
                default_value: Some(Value::Num(4.0)),
                ..PropSchema::default()
            },
        )
        .unwrap();
    g.add_class_property(animal, legs).unwrap();

    let p = g.page("Zoo").unwrap();
    let rex = g.append_block(p, "Rex #Dog").unwrap();
    let rock = g.append_block(p, "Just a rock").unwrap();

    assert!(g.is_instance_of(rex, animal));
    assert!(g.is_instance_of(rex, dog));
    assert!(!g.is_instance_of(rock, animal));
    assert_eq!(g.effective_property(rex, legs), Some(Value::Num(4.0)));
    assert_eq!(g.effective_property(rock, legs), None);

    let hits = g.run_query("(tags Animal)").unwrap();
    assert_eq!(hits, vec![rex], "(tags Animal) matches subclass #Dog");

    assert_eq!(g.add_class_extends(animal, dog), Err(GraphError::ExtendsCycle));
    assert_eq!(g.add_class_extends(dog, dog), Err(GraphError::ExtendsCycle));
    assert_eq!(g.add_class_extends(builtin::CLASS_TASK, animal), Err(GraphError::BuiltInImmutable));
}

#[test]
fn symmetric_aliases_namespaces_and_validation_guards() {
    let mut g = Graph::new();
    let k8s = g.page("Kubernetes").unwrap();
    let k8s_alias = g.add_page_alias(k8s, "k8s").unwrap();
    let third = g.page("OtherPage").unwrap();
    let sub_alias = g.page("Containerd").unwrap();

    assert_eq!(g.aliases_of(k8s), vec![k8s_alias]);
    assert_eq!(g.aliases_of(k8s_alias), vec![k8s]);
    // Alias ownership rules:
    assert!(matches!(g.add_page_alias_eid(k8s, k8s), Err(GraphError::AliasConflict(_))));
    assert!(matches!(g.add_page_alias_eid(third, k8s_alias), Err(GraphError::AliasConflict(_))));
    assert!(matches!(g.add_page_alias_eid(k8s_alias, sub_alias), Err(GraphError::AliasConflict(_))));
    assert!(matches!(g.add_page_alias_eid(third, k8s), Err(GraphError::AliasConflict(_))));

    let log = g.page("Work Log").unwrap();
    let mention = g.append_block(log, "Deployed [[k8s]] cluster").unwrap();
    assert!(g.has_ref(mention, k8s), "has_ref resolves through symmetric alias");
    assert!(g.backlinks(k8s).contains(&mention), "backlinks resolves through symmetric alias");
    assert_eq!(
        g.backlinks(k8s_alias),
        vec![mention],
        "backlinks on alias target excludes canonical owner page and other alias peers"
    );

    // Namespaces: a/b/c page hierarchy and #c1/c2 tag inheritance.
    let c = g.page("eng/rust/async").unwrap();
    let b = g.page_by_name("eng/rust").expect("intermediate namespace page");
    let a = g.page_by_name("eng").expect("root namespace page");
    assert_eq!(g.node(c).unwrap().parent, Some(b));
    assert_eq!(g.node(b).unwrap().parent, Some(a));
    assert_eq!(g.namespace_descendants(a), vec![b, c]);
    let eng_blk = g.append_block(a, "Engineering overview").unwrap();
    assert_eq!(
        g.children(a),
        &[eng_blk],
        "namespace subpages live in ns_children, not mixed into page block children"
    );

    let tag_blk = g.append_block(log, "Study #topic/systems").unwrap();
    let sys_cls = g.page_by_name("topic/systems").unwrap();
    let topic_cls = g.page_by_name("topic").unwrap();
    assert!(g.is_instance_of(sys_cls, topic_cls) || g.class_parents(sys_cls).contains(&topic_cls));
    assert!(g.is_instance_of(tag_blk, topic_cls));

    // Title, journal & built-in guards.
    assert!(matches!(g.page_checked("bad #hash"), Err(GraphError::InvalidPageTitle(_))));
    assert!(matches!(g.page_checked("   "), Err(GraphError::InvalidPageTitle(_))));
    assert!(matches!(g.page_checked("Nov 5th, 2026"), Err(GraphError::JournalNameReserved(_))));
    let j = g.journal(20261105);
    assert!(matches!(g.rename_page_checked(j, "Custom Title"), Err(GraphError::JournalImmutable)));
    assert!(matches!(
        g.rename_page_checked(k8s, "Nov 5th, 2026"),
        Err(GraphError::JournalNameReserved(_))
    ));
    assert!(matches!(
        g.rename_page_checked(builtin::CLASS_PAGE, "Hacked"),
        Err(GraphError::BuiltInImmutable)
    ));
    assert!(!g.delete_page(builtin::CLASS_PAGE));
    assert!(!g.set_status(builtin::CLASS_PAGE, Some(TaskStatus::Done)));
    let custom_prop = g.define_property("self_ref_test", PropSchema::default()).unwrap();
    assert_eq!(
        g.set_property_checked(custom_prop, "self_ref_test", Some(Value::Num(1.0))),
        Err(GraphError::SelfPropertyRef)
    );
}
