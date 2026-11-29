//! Integration tests for `#e93a456e`: Logseq query DSL parity, index-planned evaluation,
//! watch-key live query invalidation, and List/Table query views.

use anthos_graph::{
    builtin, format_uuid, parse_query, ymd_to_epoch_ms, FilterOp, FilterSpec, Graph, LiveQueries,
    Priority, PropSchema, PropType, QueryCtx, QueryView, SortDir, SortSpec, TaskStatus, Value,
    ViewKind, WatchKey,
};

#[test]
fn query_dsl_boolean_variadic_vector_and_task_gating() {
    let mut g = Graph::new();
    let p = g.page("Sprint").unwrap();

    // Non-Task class with PROP_STATUS must NOT match `(task ...)`.
    let checklist = g.define_class("Checklist").unwrap();
    g.add_class_property(checklist, builtin::PROP_STATUS).unwrap();
    let chk_blk = g.append_block(p, "Packing item #Checklist").unwrap();

    // Subclass extending CLASS_TASK inherits Todo status default and matches `(task todo)`.
    let bug_cls = g.define_class("Bug").unwrap();
    g.add_class_extends(bug_cls, builtin::CLASS_TASK).unwrap();
    let bug_blk = g.append_block(p, "Crash on launch #Bug").unwrap();

    let t_todo = g.append_block(p, "TODO Fix [[Parser]]").unwrap();
    let t_doing = g.append_block(p, "DOING [#A] Tune index").unwrap();
    let t_rev = g.append_block(p, "IN-REVIEW Review PR").unwrap();
    let qa_opt = g.add_closed_value(builtin::PROP_STATUS, "QA Ready").unwrap();
    let t_qa = g.append_block(p, "TODO Custom status").unwrap();
    assert!(g.set_property_checked(t_qa, "status", Some(Value::Ref(qa_opt))).unwrap());
    let pri_only = g.append_block(p, "[#A] Non-task urgent note").unwrap();

    let all_tasks = g.run_query("(task)").unwrap();
    assert!(!all_tasks.contains(&chk_blk), "non-Task class must not match (task)");
    assert!(all_tasks.contains(&bug_blk) && all_tasks.contains(&t_todo));

    let vec_hits = g.run_query("(task [todo doing])").unwrap();
    assert_eq!(vec_hits, vec![bug_blk, t_todo, t_doing]);

    assert_eq!(g.run_query("(task \"In Review\")").unwrap(), vec![t_rev]);
    assert_eq!(g.run_query("(task \"QA Ready\")").unwrap(), vec![t_qa]);

    // `(not ...)` placed before positive clause is reordered by simplify_query.
    assert_eq!(
        g.run_query("(and (not [[Parser]]) (task todo doing))").unwrap(),
        vec![bug_blk, t_doing]
    );
    assert_eq!(g.run_query("(priority A)").unwrap(), vec![t_doing, pri_only]);
}

#[test]
fn query_dsl_tags_extends_embeds_aliases_and_dynamic_vars() {
    let mut g = Graph::new();
    let p = g.page("FieldNotes").unwrap();
    let animal = g.define_class("Animal").unwrap();
    let dog = g.define_class("Dog").unwrap();
    g.add_class_extends(dog, animal).unwrap();

    let rex = g.append_block(p, "Rex #Dog").unwrap();
    let embed = g.append_block(p, "Quoted #Dog wrapper").unwrap();
    g.set_block_link(embed, Some(animal)).unwrap();

    assert_eq!(g.run_query("#Animal").unwrap(), vec![rex]);
    assert_eq!(g.run_query("(tags [Animal Cat])").unwrap(), vec![rex]);

    let k8s = g.page("Kubernetes").unwrap();
    let _k8s_alias = g.add_page_alias(k8s, "k8s").unwrap();
    let deploy = g.append_block(p, "Deploy on [[k8s]]").unwrap();
    let child = g.insert_block(deploy, false, "Wait for rollout").unwrap();
    assert_eq!(g.run_query("[[Kubernetes]]").unwrap(), vec![deploy, child]);

    let j = g.journal(20261113);
    let today_blk = g.append_block(j, "Standup").unwrap();
    let cur_only = g.append_block(p, "On FieldNotes").unwrap();
    let ctx = QueryCtx { today: Some(20261113), now_ms: None, current_page: Some(p) };
    assert_eq!(g.query_with_ctx(&parse_query("(page <% today %>)").unwrap(), ctx), vec![today_blk]);
    let page_hits = g.query_with_ctx(&parse_query("(page <% current page %>)").unwrap(), ctx);
    assert!(page_hits.contains(&cur_only) && page_hits.contains(&rex));

    let tag_cls = g.define_class("ReadingList").unwrap();
    let book_page = g.page("DDIA").unwrap();
    g.set_property_checked(book_page, "rating", Some(Value::Num(5.0))).unwrap();
    let _ = tag_cls;
    let tagged_page = g.page("Rustonomicon").unwrap();
    assert!(g.set_property_checked(tagged_page, "rating", Some(Value::Num(5.0))).unwrap());
    let _all_tags = g.run_query("(all-page-tags)").unwrap();
    assert!(g.run_query("(all-page-tags)").unwrap().contains(&tag_cls));
    assert!(g.run_query("(property rating 5)").unwrap().contains(&book_page));
}

#[test]
fn query_dsl_properties_visibility_defaults_case_and_quoted_uuids() {
    let mut g = Graph::new();
    let host = g.page("Catalog").unwrap();
    let target = g.page("RefTarget").unwrap();
    let target_uuid = format_uuid(g.node(target).unwrap().uuid);

    let animal = g.define_class("Creature").unwrap();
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

    g.define_property(
        "secret",
        PropSchema { prop_type: PropType::Default, public: false, ..PropSchema::default() },
    )
    .unwrap();
    g.define_property("Stage", PropSchema::default()).unwrap();
    g.define_property("foo", PropSchema { prop_type: PropType::Default, ..PropSchema::default() })
        .unwrap();
    g.define_property("linkref", PropSchema { prop_type: PropType::Node, ..PropSchema::default() })
        .unwrap();

    let beast = g.append_block(host, "Hydra #Creature").unwrap();
    let priv_blk = g.append_block(host, "Private entry").unwrap();
    g.set_property_checked(priv_blk, "secret", Some(Value::Text("top".into()))).unwrap();

    let case_blk = g.append_block(host, "Upper prop").unwrap();
    g.set_property_checked(case_blk, "Stage", Some(Value::Text("Alpha".into()))).unwrap();

    let lit_blk = g.append_block(host, "Literal uuid text").unwrap();
    g.set_property_checked(lit_blk, "foo", Some(Value::Text(format!("[[{target_uuid}]]"))))
        .unwrap();
    let ref_blk = g.append_block(host, "Entity ref prop").unwrap();
    g.set_property_checked(ref_blk, "linkref", Some(Value::Ref(target))).unwrap();

    assert_eq!(g.run_query("(property legs 4)").unwrap(), vec![beast]);
    assert!(g.run_query("(property secret top)").unwrap().is_empty());
    assert_eq!(g.run_query("(private-property secret top)").unwrap(), vec![priv_blk]);
    assert_eq!(g.run_query("(has-property Stage)").unwrap(), vec![case_blk]);
    assert_eq!(
        g.run_query(&format!("(property foo \"[[{target_uuid}]]\")")).unwrap(),
        vec![lit_blk]
    );
    assert_eq!(
        g.run_query(&format!("(property linkref [[{target_uuid}]])")).unwrap(),
        vec![ref_blk]
    );
}

#[test]
fn query_dsl_between_dates_sample_and_sort_by() {
    let mut g = Graph::new();
    let j_old = g.journal(20261020);
    let j_week = g.journal(20261106);
    let j_today = g.journal(20261113);
    let b_old = g.append_block(j_old, "Old entry").unwrap();
    let b_week = g.append_block(j_week, "TODO [#A] Weekly sync").unwrap();
    let b_today = g.append_block(j_today, "DOING [#C] Today note").unwrap();
    g.set_property_checked(b_week, "scheduled", Some(Value::Date(20261109))).unwrap();

    let ctx = QueryCtx {
        today: Some(20261113),
        now_ms: Some(ymd_to_epoch_ms(20261113) + 3_600_000),
        current_page: None,
    };
    let hits = g.query_with_ctx(&parse_query("(between -7d today)").unwrap(), ctx);
    assert_eq!(hits, vec![b_week, b_today]);
    assert!(!hits.contains(&b_old));

    let sched = g.query_with_ctx(&parse_query("(between scheduled 20261108 20261112)").unwrap(), ctx);
    assert_eq!(sched, vec![b_week]);

    let created_ctx = QueryCtx {
        today: Some(anthos_graph::today_journal_day(0)),
        now_ms: None,
        current_page: None,
    };
    let created = g.query_with_ctx(&parse_query("(between created-at -1d now)").unwrap(), created_ctx);
    assert_eq!(created.len(), 3);

    let sampled = g
        .query_with_ctx(&parse_query("(and (task todo doing) (sort-by priority desc) (sample 1))").unwrap(), ctx);
    assert_eq!(sampled, vec![b_week]);
}

#[test]
fn live_queries_watch_keys_skip_unrelated_edits_and_resolve_future_names() {
    let mut g = Graph::new();
    let p = g.page("Board").unwrap();
    let proj = g.define_class("Project").unwrap();
    let _ = proj;
    let b_plain = g.append_block(p, "Just prose").unwrap();
    let b_todo = g.append_block(p, "TODO Initial task").unwrap();
    let b_proj = g.append_block(p, "Spec #Project").unwrap();

    let lq = LiveQueries::default();
    let ctx = QueryCtx::default();
    let q_tasks = lq.register(&g, "(task todo)", ctx).unwrap();
    let q_proj = lq.register(&g, "(tags Project)", ctx).unwrap();
    let q_future = lq.register(&g, "(tags FutureTag)", ctx).unwrap();
    assert!(lq.watches(q_future).contains(&WatchKey::UnresolvedName("futuretag".into())));

    // Editing plain prose does not touch Tasks, Tag(Project), or FutureTag.
    let (_, d1) = g.observe_delta(|g| {
        assert!(g.save_block(b_plain, "Edited prose without refs"));
    });
    assert!(lq.poll(&g, &d1).is_empty());
    assert_eq!((lq.recompute_count(q_tasks), lq.recompute_count(q_proj)), (1, 1));

    // Changing task status recomputes only `q_tasks`.
    let (_, d2) = g.observe_delta(|g| {
        assert!(g.set_status(b_todo, Some(TaskStatus::Done)));
    });
    let recomputed2 = lq.poll(&g, &d2);
    assert_eq!(recomputed2, vec![q_tasks]);
    assert_eq!((lq.recompute_count(q_tasks), lq.recompute_count(q_proj)), (2, 1));
    assert!(lq.results(q_tasks).unwrap().is_empty());

    // Creating/tagging `#FutureTag` resolves UnresolvedName and recomputes `q_future`.
    let (_, d3) = g.observe_delta(|g| {
        g.save_block(b_proj, "Spec #Project #FutureTag");
    });
    let recomputed3 = lq.poll(&g, &d3);
    assert!(recomputed3.contains(&q_future));
    assert_eq!(lq.results(q_future).unwrap(), vec![b_proj]);
}

#[test]
fn query_view_closed_order_sorting_filters_breadcrumbs_and_table() {
    let mut g = Graph::new();
    let p = g.page("Roadmap").unwrap();
    let parent = g.append_block(p, "Q4 Milestones").unwrap();
    let done = g.insert_block(parent, false, "DONE Shipped").unwrap();
    let todo = g.insert_block(parent, false, "TODO Queued").unwrap();
    let doing = g.insert_block(parent, false, "DOING Active").unwrap();
    let no_status = g.insert_block(parent, false, "Unmarked note").unwrap();
    g.set_priority(doing, Some(Priority::Urgent));
    g.set_priority(todo, Some(Priority::Low));

    let view_asc = QueryView {
        kind: ViewKind::Table,
        sort: vec![SortSpec { prop: "status".into(), dir: SortDir::Asc }],
        ..Default::default()
    };
    let out_asc = g.evaluate_view(&[done, no_status, doing, todo], &view_asc);
    assert_eq!(out_asc.ids, vec![todo, doing, done, no_status]);

    // Missing values still sort LAST on `Desc`.
    let view_desc = QueryView {
        kind: ViewKind::List,
        sort: vec![SortSpec { prop: "status".into(), dir: SortDir::Desc }],
        group_by: Some("Status".into()),
        ..Default::default()
    };
    let out_desc = g.evaluate_view(&[done, no_status, doing, todo], &view_desc);
    assert_eq!(out_desc.ids, vec![done, doing, todo, no_status]);
    assert_eq!(out_desc.list[0].path, vec!["Roadmap".to_string(), "Q4 Milestones".to_string()]);
    assert!(!out_desc.groups.is_empty());

    let filtered = g.evaluate_view(
        &[done, no_status, doing, todo],
        &QueryView {
            filters: vec![FilterSpec { prop: "Priority".into(), op: FilterOp::Exists }],
            ..Default::default()
        },
    );
    assert_eq!(filtered.ids, vec![doing, todo]);
    assert_eq!(filtered.table.columns[..4], ["Page", "Block", "Status", "Priority"]);
}
