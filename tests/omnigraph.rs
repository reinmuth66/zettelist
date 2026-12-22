mod common;

use common::TestServer;
use serde_json::json;
use zettelist::config::OmnigraphConfig;
use zettelist::error::Error;
use zettelist::omnigraph::{MergeConflict, Omnigraph};
use zettelist::propose::ensure_review;

#[test]
fn load_then_query_returns_rows() {
    let s = TestServer::start();
    let og = s.og();
    og.load(
        "main",
        &[json!({"type":"Fleeting","data":{"slug":"20261120100000","body":"a","created":"2026-11-20T01:00:00.000Z"}})],
    )
    .unwrap();
    let rows = og
        .query("main", "query q() { match { $f: Fleeting } return { $f.slug } }", json!({}))
        .unwrap();
    // 行のキーは return の式の文字列 (`$f.slug` なら `f.slug`)。別名は `as` で付ける。
    assert_eq!(rows[0]["f.slug"], "20261120100000");
}

#[test]
fn card_violation_is_permanent() {
    let s = TestServer::start();
    let e = s
        .og()
        .load(
            "main",
            &[json!({"type":"Literature","data":{"slug":"x","body":"b","created":"2026-11-20T01:00:00.000Z"}})],
        )
        .unwrap_err();
    assert!(!e.is_transient(), "{e}");
}

#[test]
fn stopped_server_is_transient() {
    let cfg = OmnigraphConfig { server: "http://127.0.0.1:1".into(), graph: "zettelkasten".into() };
    let dir = tempfile::tempdir().unwrap();
    let e = Omnigraph::new(&cfg, dir.path())
        .unwrap()
        .with_home(dir.path())
        .query("main", "query q() { match { $f: Fleeting } return { $f.slug } }", json!({}))
        .unwrap_err();
    assert!(e.is_transient(), "{e}");
}

#[test]
fn branch_create_shows_in_branches() {
    let s = TestServer::start();
    let og = s.og();
    og.statement("branch create review from main").unwrap();
    assert!(og.branches().unwrap().contains(&"review".to_string()));
}

#[test]
fn column_types_shape() {
    let s = TestServer::start();
    let og = s.og();
    let vector: Vec<f64> = (0..1024).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();
    og.load(
        "main",
        &[
            json!({"type":"Source","data":{"id":"isbn:1","slug":"","title":"S","kind":"other","input":"x","provenance":"{}","year":2024,"accessed":"2026-11-20"}}),
            json!({"type":"Permanent","data":{"slug":"p1","title":"t","body":"b","created":"2026-11-20T01:02:03.456Z","embedding":vector}}),
        ],
    )
    .unwrap();
    let src = og
        .query("main", "query q() { match { $s: Source } return { $s.year, $s.accessed } }", json!({}))
        .unwrap();
    let perm = og
        .query("main", "query q() { match { $p: Permanent } return { $p.created, $p.embedding } }", json!({}))
        .unwrap();
    eprintln!("I32/Date row: {}", serde_json::Value::Object(src[0].clone()));
    let created = &perm[0]["p.created"];
    let emb = &perm[0]["p.embedding"];
    eprintln!("DateTime: {created}");
    eprintln!("Vector is_array={} len={:?} first={:?}", emb.is_array(), emb.as_array().map(Vec::len), emb.get(0));
    assert!(src[0]["s.year"].is_i64() || src[0]["s.year"].is_u64(), "{:?}", src[0]);
    assert!(created.is_string());
    assert_eq!(emb.as_array().map(Vec::len), Some(1024));
}

#[test]
fn mutate_deletes_and_params_are_passed() {
    let s = TestServer::start();
    let og = s.og();
    og.load(
        "main",
        &[
            json!({"type":"Hub","data":{"slug":"h1","title":"one"}}),
            json!({"type":"Hub","data":{"slug":"h2","title":"two"}}),
        ],
    )
    .unwrap();
    og.mutate("main", "query d($s: String) { delete Hub where slug = $s }", json!({"s":"h1"})).unwrap();
    let rows = og
        .query("main", "query q($s: String) { match { $h: Hub { slug: $s } } return { $h.slug } }", json!({"s":"h2"}))
        .unwrap();
    assert_eq!(rows.len(), 1);
    let none = og
        .query("main", "query q($s: String) { match { $h: Hub { slug: $s } } return { $h.slug } }", json!({"s":"h1"}))
        .unwrap();
    assert!(none.is_empty());
}

#[test]
fn export_and_branch_delete() {
    let s = TestServer::start();
    let og = s.og();
    og.load("main", &[json!({"type":"Hub","data":{"slug":"h1","title":"one"}})]).unwrap();
    og.statement("branch create tmpb from main").unwrap();
    assert!(og.branches().unwrap().contains(&"tmpb".to_string()));
    og.statement("branch delete tmpb").unwrap();
    assert!(!og.branches().unwrap().contains(&"tmpb".to_string()));
    let dump = og.export("main").unwrap();
    assert!(dump.contains("\"h1\""), "{dump}");
}

#[test]
fn bad_query_is_permanent_and_stopped_export_is_transient() {
    let s = TestServer::start();
    let e = s.og().query("main", "query q() { match", json!({})).unwrap_err();
    assert!(!e.is_transient(), "{e}");
    let e = s.og().query("nobranch", "query q() { match { $f: Fleeting } return { $f.slug } }", json!({})).unwrap_err();
    assert!(!e.is_transient(), "{e}");

    let cfg = OmnigraphConfig { server: "http://127.0.0.1:1".into(), graph: "zettelkasten".into() };
    let dir = tempfile::tempdir().unwrap();
    let og = Omnigraph::new(&cfg, dir.path()).unwrap().with_home(dir.path());
    assert!(og.export("main").unwrap_err().is_transient());
    assert!(og.load("main", &[json!({"type":"Hub","data":{"slug":"h","title":"t"}})]).unwrap_err().is_transient());
    assert!(og.statement("branch create x from main").unwrap_err().is_transient());
    assert!(og.branches().unwrap_err().is_transient());
}

fn source_line(id: &str, slug: &str, title: &str) -> serde_json::Value {
    json!({"type":"Source","data":{
        "id": id,
        "slug": slug,
        "title": title,
        "kind": "other",
        "input": id,
        "provenance": "{}",
    }})
}

fn lit_lines(slug: &str, source_id: &str) -> [serde_json::Value; 2] {
    [
        json!({"type":"Literature","data":{"slug":slug,"body":format!("b {slug}"),"created":"2026-12-13T10:00:00.000Z"}}),
        json!({"edge":"Cites","from":slug,"to":source_id,"data":{}}),
    ]
}

#[test]
fn ensure_review_resolves_divergent_source() {
    let s = TestServer::start();
    let og = s.og();
    let mut base = vec![source_line("isbn:4", "", "isbn:4")];
    base.extend(lit_lines("l5", "isbn:4"));
    og.load("main", &base).unwrap();
    ensure_review(&og).unwrap();

    // review と main の両方で同じ Source を書き換える (5a)
    // review 側には任意項目 (author) も入れておき、main にない項目が消えることも確かめる
    og.load(
        "review",
        &[json!({"type":"Source","data":{
            "id": "isbn:4",
            "slug": "review2022",
            "title": "review の題",
            "author": "レビュー著者",
            "kind": "book",
            "input": "isbn:4",
            "provenance": "{}",
        }})],
    )
    .unwrap();
    og.load(
        "main",
        &[json!({"type":"Source","data":{
            "id": "isbn:4",
            "slug": "main2022",
            "title": "main の題",
            "year": 2022,
            "accessed": "2026-12-13",
            "kind": "paper",
            "input": "isbn:4",
            "provenance": "{\"title\":\"manual\"}",
        }})],
    )
    .unwrap();

    ensure_review(&og).unwrap();

    let rows = og
        .query(
            "review",
            "query q($id: String) { match { $s: Source { id: $id } } \
             return { $s.slug as slug, $s.title as title, $s.author as author, $s.year as year, \
                      $s.kind as kind, $s.accessed as accessed, $s.provenance as provenance } }",
            json!({"id": "isbn:4"}),
        )
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["slug"], "main2022");
    assert_eq!(rows[0]["title"], "main の題");
    assert_eq!(rows[0].get("author"), None);
    assert_eq!(rows[0]["year"], 2022);
    assert_eq!(rows[0]["kind"], "paper");
    assert_eq!(rows[0]["accessed"], "2026-12-13");
    assert_eq!(rows[0]["provenance"], "{\"title\":\"manual\"}");
}

#[test]
fn ensure_review_resolves_deleted_source() {
    let s = TestServer::start();
    let og = s.og();
    let mut base = vec![source_line("isbn:6", "", "isbn:6")];
    base.extend(lit_lines("l7", "isbn:6"));
    og.load("main", &base).unwrap();
    ensure_review(&og).unwrap();

    // review で isbn:6 を書き換え、main で l7 と isbn:6 を消す (5d)
    og.load("review", &[source_line("isbn:6", "gone2024", "消える題")]).unwrap();
    og.mutate("main", "query d($s: String) { delete Literature where slug = $s }", json!({"s": "l7"})).unwrap();
    og.mutate("main", "query d($id: String) { delete Source where id = $id }", json!({"id": "isbn:6"})).unwrap();

    ensure_review(&og).unwrap();

    let sources = og
        .query("review", "query q($id: String) { match { $s: Source { id: $id } } return { $s.id as id } }", json!({"id": "isbn:6"}))
        .unwrap();
    assert!(sources.is_empty(), "{sources:?}");
    let lits = og
        .query("review", "query q($s: String) { match { $l: Literature { slug: $s } } return { $l.slug as slug } }", json!({"s": "l7"}))
        .unwrap();
    assert!(lits.is_empty(), "{lits:?}");
}

#[test]
fn ensure_review_rejects_non_source_conflict() {
    let s = TestServer::start();
    let og = s.og();
    og.load("main", &[json!({"type":"Hub","data":{"slug":"h1","title":"元の題"}})]).unwrap();
    ensure_review(&og).unwrap();
    og.load("review", &[json!({"type":"Hub","data":{"slug":"h1","title":"review の題"}})]).unwrap();
    og.load("main", &[json!({"type":"Hub","data":{"slug":"h1","title":"main の題"}})]).unwrap();

    let err = ensure_review(&og).unwrap_err();
    assert!(matches!(err, Error::Permanent(_)), "{err:?}");
    let msg = err.to_string();
    assert!(msg.contains("Hub") && msg.contains("h1") && msg.contains("divergent_update"), "{msg}");
}

#[test]
fn merge_returns_conflicts_as_values() {
    let s = TestServer::start();
    let og = s.og();
    let mut base = vec![source_line("isbn:4", "", "isbn:4")];
    base.extend(lit_lines("l5", "isbn:4"));
    og.load("main", &base).unwrap();
    ensure_review(&og).unwrap();

    og.load("review", &[source_line("isbn:4", "review2022", "review の題")]).unwrap();
    og.load("main", &[source_line("isbn:4", "main2022", "main の題")]).unwrap();

    let conflicts = og.merge("main", "review").unwrap();
    assert_eq!(
        conflicts,
        vec![MergeConflict {
            type_name: "Source".into(),
            entity_id: "isbn:4".into(),
            kind: "divergent_update".into(),
        }]
    );
}
