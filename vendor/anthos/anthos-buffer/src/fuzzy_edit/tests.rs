//! Deterministic unit tests for KMP exact ambiguity rejection, DP fuzzy alignment, and `Reindenter`.

use crate::code_buffer::{CodeBuffer, EditMatchError};

#[test]
fn exact_match_rejects_ambiguity_unless_line_hint_disambiguates() {
    let src = "\
fn alpha() -> u32 {
    let value = 10;
    value
}

fn beta() -> u32 {
    let value = 10;
    value
}
";
    let mut buf = CodeBuffer::new(src);
    let err = buf
        .replace_unique_fuzzy("    let value = 10;", "    let value = 99;", None)
        .expect_err("duplicate exact match without line_hint must fail");
    assert!(matches!(
        err,
        EditMatchError::Ambiguous {
            match_count_at_least: 2
        }
    ));
    assert_eq!(buf.snapshot().text(), src, "ambiguous edit must never mutate buffer");

    // Providing a 1-based line_hint near `beta()` (line 7) disambiguates cleanly!
    let outcome = buf
        .replace_unique_fuzzy("    let value = 10;", "    let value = 99;", Some(7))
        .expect("line_hint should disambiguate");
    assert!(!outcome.used_fuzzy);
    assert_eq!(
        buf.snapshot().text(),
        "\
fn alpha() -> u32 {
    let value = 10;
    value
}

fn beta() -> u32 {
    let value = 99;
    value
}
"
    );
}

#[test]
fn fuzzy_matcher_and_reindenter_resolve_two_space_drift_into_four_space_rust_block() {
    let src = "\
impl Router {
    pub fn dispatch(&self, req: Request) -> Response {
        if req.is_healthcheck() {
            return Response::ok();
        }
        Response::not_found()
    }
}
";
    let mut buf = CodeBuffer::new(src);

    // LLM emits 0-base + 2-space indentation instead of 8-base + 4-space indentation!
    let llm_old = "\
if req.is_healthcheck() {
  return Response::ok();
}
Response::not_found()";
    let llm_new = "\
if req.is_healthcheck() {
  metrics::inc_health();
  return Response::ok();
}
if req.is_metrics() {
  return Response::metrics();
}
Response::not_found()";

    let out = buf
        .replace_unique_fuzzy(llm_old, llm_new, None)
        .expect("2-space drifted snippet should fuzzy-match and reindent");
    assert!(out.used_fuzzy);
    assert!(out.reindented);
    assert_eq!(
        buf.snapshot().text(),
        "\
impl Router {
    pub fn dispatch(&self, req: Request) -> Response {
        if req.is_healthcheck() {
            metrics::inc_health();
            return Response::ok();
        }
        if req.is_metrics() {
            return Response::metrics();
        }
        Response::not_found()
    }
}
"
    );
}

#[test]
fn fuzzy_reindenter_converts_space_indented_llm_edit_into_tab_indented_file() {
    let src = "func Serve() {\n\tif ready {\n\t\tlisten()\n\t}\n}\n";
    let mut buf = CodeBuffer::new(src);

    let llm_old = "if ready {\n    listen()\n}";
    let llm_new = "if ready {\n    logStart()\n    listen()\n}";

    let out = buf
        .replace_unique_fuzzy(llm_old, llm_new, None)
        .expect("space-to-tab fuzzy edit should succeed");
    assert!(out.used_fuzzy);
    assert!(out.reindented);
    assert_eq!(
        buf.snapshot().text(),
        "func Serve() {\n\tif ready {\n\t\tlogStart()\n\t\tlisten()\n\t}\n}\n"
    );
}

#[test]
fn ambiguous_fuzzy_matches_are_strictly_rejected_without_mutating_buffer() {
    let src = "\
mod a {
    fn helper() {
        step_one();
        step_two();
    }
}

mod b {
    fn helper() {
        step_one();
        step_two();
    }
}
";
    let mut buf = CodeBuffer::new(src);
    let drifted_old = "fn helper() {\n  step_one();\n  step_two();\n}";
    let drifted_new = "fn helper() {\n  step_one();\n  step_three();\n}";

    let err = buf
        .replace_unique_fuzzy(drifted_old, drifted_new, None)
        .expect_err("duplicate fuzzy candidates must be rejected");
    assert!(matches!(
        err,
        EditMatchError::Ambiguous {
            match_count_at_least: 2
        }
    ));
    assert_eq!(buf.snapshot().text(), src);
}

#[test]
fn unrelated_single_or_multi_line_snippet_returns_not_found() {
    let src = "pub fn compute(x: i32) -> i32 {\n    x + 1\n}\n";
    let mut buf = CodeBuffer::new(src);
    assert_eq!(
        buf.replace_unique_fuzzy("    y * 999", "    0", None),
        Err(EditMatchError::NotFound)
    );
    assert_eq!(buf.snapshot().text(), src);
}
