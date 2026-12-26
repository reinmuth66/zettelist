mod common;

use common::{unit, TestServer};
use serde_json::{json, Map, Value};
use zettelist::error::Error;
use zettelist::notes::{get_embedding, NoteKind};
use zettelist::omnigraph::Omnigraph;
use zettelist::ops;
use zettelist::paths::Paths;
use zettelist::propose::ensure_review;
use zettelist::queue::{Job, Queue};
use zettelist::relink::{relink, Relinked};
use zettelist::review::{decide, list_proposals, Decision, Proposal, ReviewState};
use zettelist::sources::{self, Field};

const OLD: &str = "isbn:9784000000001";
const NEW: &str = "isbn:9784774142043";

fn source(id: &str, slug: &str) -> Value {
    json!({"type":"Source","data":{
        "id": id, "slug": slug, "title": id, "kind": "other", "input": id, "provenance": "{}",
    }})
}

/// 間違った出典 `OLD` を引用する l1 (locator、埋め込みあり、p1 に昇格済み) と l2 を main に書く。
fn seed(og: &Omnigraph) {
    og.load(
        "main",
        &[
            source(OLD, ""),
            json!({"type":"Literature","data":{"slug":"l1","body":"一つ目\nのメモ","created":"2026-12-13T10:00:00.123Z"}}),
            json!({"type":"Literature","data":{"slug":"l2","body":"二つ目","created":"2026-12-13T11:00:00.000Z"}}),
            json!({"edge":"Cites","from":"l1","to":OLD,"data":{"locator":"p.10"}}),
            json!({"edge":"Cites","from":"l2","to":OLD,"data":{}}),
            json!({"type":"Permanent","data":{"slug":"p1","title":"題","body":"本文","created":"2026-12-13T12:00:00.000Z"}}),
            json!({"edge":"DerivedFromLit","from":"p1","to":"l1"}),
        ],
    )
    .unwrap();
    zettelist::notes::set_embedding(og, NoteKind::Literature, "l1", &unit(&[(3, 1.0)])).unwrap();
}

/// main の Literature を slug の順に (slug, body, created, 出典の ID, locator)。
fn literature(og: &Omnigraph) -> Vec<(String, String, String, String, Option<String>)> {
    let text = |r: &Map<String, Value>, k: &str| r.get(k).and_then(Value::as_str).map(String::from);
    let mut rows: Vec<_> = og
        .query(
            "main",
            "query q() { match { $l: Literature $l $c:cites $s } return { $l.slug as slug, $l.body as body, \
             $l.created as created, $s.id as id, $c.locator as locator } }",
            json!({}),
        )
        .unwrap()
        .iter()
        .map(|r| {
            (
                text(r, "slug").unwrap(),
                text(r, "body").unwrap(),
                text(r, "created").unwrap(),
                text(r, "id").unwrap(),
                text(r, "locator"),
            )
        })
        .collect();
    rows.sort();
    rows
}

fn derived(og: &Omnigraph) -> Vec<Map<String, Value>> {
    og.query(
        "main",
        "query q() { match { $p: Permanent $p derivedFromLit $l } return { $p.slug as p, $l.slug as l } }",
        json!({}),
    )
    .unwrap()
}

fn run(s: &TestServer, og: &Omnigraph, input: &str) -> Result<Relinked, Error> {
    relink(og, &s.state_dir().join("review.json"), &s.state_dir().join("review.lock"), OLD, input)
}

#[test]
fn relink_moves_all_notes_to_a_new_source() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    let mut want = literature(&og);
    for r in &mut want {
        r.3 = NEW.to_string();
    }
    let links = derived(&og);
    assert_eq!(links.len(), 1);

    let done = run(&s, &og, " 978-4-7741-4204-3 ").unwrap();
    assert_eq!(done, Relinked { id: NEW.to_string(), notes: 2, created: true });

    assert_eq!(literature(&og), want);
    assert_eq!(derived(&og), links);
    let v = get_embedding(&og, NoteKind::Literature, "l1").unwrap().expect("埋め込みが残る");
    assert!((v[3] - 1.0).abs() < 1e-6);
    assert_eq!(get_embedding(&og, NoteKind::Literature, "l2").unwrap(), None);
    assert!(sources::read(&og, "main", OLD).unwrap().is_none());
    let new = sources::read(&og, "main", NEW).unwrap().unwrap();
    assert_eq!((new.slug.as_str(), new.input.as_str()), ("", "978-4-7741-4204-3"));
    assert!(!og.branches().unwrap().iter().any(|b| b == "relink"));
    ensure_review(&og).unwrap();
}

#[test]
fn relink_to_a_registered_source_creates_nothing() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    og.load("main", &[source(NEW, "yamamoto2010")]).unwrap();
    let before = sources::read(&og, "main", NEW).unwrap();

    let done = run(&s, &og, "yamamoto2010").unwrap();
    assert_eq!(done, Relinked { id: NEW.to_string(), notes: 2, created: false });
    assert_eq!(sources::read(&og, "main", NEW).unwrap(), before);
    assert!(literature(&og).iter().all(|r| r.3 == NEW));
}

#[test]
fn relink_rejects_unknown_and_same_source() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    let before = literature(&og);
    for bad in ["nosuchslug", "", "  ", "978-4-00-000000-1"] {
        assert!(matches!(run(&s, &og, bad), Err(Error::Invalid(_))), "{bad:?}");
    }
    assert_eq!(literature(&og), before);
    assert!(sources::read(&og, "main", OLD).unwrap().is_some());
}

#[test]
fn relink_after_review_edit_keeps_review_mergeable() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    let (state, lock) = (s.state_dir().join("review.json"), s.state_dir().join("review.lock"));
    sources::edit(&og, &lock, OLD, Field::Title, "別の本").unwrap();
    sources::edit(&og, &lock, OLD, Field::Slug, "wrong2020").unwrap();
    let key = format!("source:{OLD}");
    decide(&og, &state, &lock, &key, Some(Decision::Adopt { reason: None })).unwrap();

    run(&s, &og, "978-4-7741-4204-3").unwrap();

    ensure_review(&og).unwrap();
    assert!(!ReviewState::load(&state).unwrap().decisions.contains_key(&key));
    let ids: Vec<String> = list_proposals(&og)
        .unwrap()
        .into_iter()
        .filter_map(|p| match p {
            Proposal::Source { row, .. } => Some(row.id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec![NEW.to_string()]);
}

#[test]
fn relink_replaces_a_leftover_branch() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    og.statement("branch create relink from main").unwrap();
    assert_eq!(run(&s, &og, "978-4-7741-4204-3").unwrap().notes, 2);
    assert!(!og.branches().unwrap().iter().any(|b| b == "relink"));
}

#[test]
fn change_source_input_queues_registration_and_discards_old_failure() {
    std::env::set_var("ZETTELIST_NO_SPAWN", "1");
    let s = TestServer::start();
    let ctx = zettelist::Ctx {
        config: s.config(),
        paths: Paths { config: s.state_dir().join("config.toml"), state: s.state_dir().to_path_buf() },
        og: s.og(),
        embedder: Box::new(common::FixedEmbedder(Default::default())),
        queue: Queue::open(s.state_dir()).unwrap(),
        fetch: Box::new(zettelist::http::HttpFetch::new()),
    };
    seed(&ctx.og);
    ctx.og.load("main", &[source("isbn:9784000000002", "suzuki2019")]).unwrap();
    ctx.queue.push(Job::RegisterSource { id: OLD.to_string() }).unwrap();
    let entry = ctx.queue.pending().unwrap().remove(0);
    ctx.queue.fail(entry, "no bibliographic record").unwrap();

    let done = ops::change_source_input(&ctx, OLD, "978-4-7741-4204-3").unwrap();
    assert_eq!(done.value.id, NEW);
    assert!(done.queue_warning.is_none());
    assert!(ctx.queue.failed().unwrap().is_empty());
    let jobs: Vec<Job> = ctx.queue.pending().unwrap().into_iter().map(|e| e.job).collect();
    assert_eq!(jobs, vec![Job::RegisterSource { id: NEW.to_string() }]);

    // 登録済みの出典へ直したときは、取り直しを積まない
    let done = ops::change_source_input(&ctx, NEW, "suzuki2019").unwrap();
    assert!(!done.value.created);
    assert_eq!(ctx.queue.pending().unwrap().len(), 1);
}

/// 付け替えの間、Studio のように write.lock を取らずに古い出典へのメモを足し続けて、マージを毎回衝突させる。
#[test]
fn failed_relink_keeps_review_work() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    let (state, lock) = (s.state_dir().join("review.json"), s.state_dir().join("review.lock"));
    sources::edit(&og, &lock, OLD, Field::Slug, "mine2020").unwrap();
    let key = format!("source:{OLD}");
    decide(&og, &state, &lock, &key, Some(Decision::Adopt { reason: None })).unwrap();
    let before = sources::read(&og, "review", OLD).unwrap();
    let main_before = literature(&og);

    let (writer, stop) = (s.og(), AtomicBool::new(false));
    let result = std::thread::scope(|t| {
        t.spawn(|| {
            let mut i = 0;
            while !stop.load(Ordering::SeqCst) {
                i += 1;
                // 書き込みどうしの競合で失敗してもよい
                let slug = format!("x{i}");
                let _ = writer.load(
                    "main",
                    &[
                        json!({"type":"Literature","data":{"slug":slug,"body":"b","created":"2026-12-13T13:00:00.000Z"}}),
                        json!({"edge":"Cites","from":slug,"to":OLD,"data":{}}),
                    ],
                );
                // 増えたメモも毎回作り直すので、足しすぎるとテストが遅くなる
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        let r = run(&s, &og, "978-4-7741-4204-3");
        stop.store(true, Ordering::SeqCst);
        r
    });

    assert!(matches!(result, Err(Error::Transient(_))), "{result:?}");
    let mut main_after = literature(&og);
    main_after.retain(|r| !r.0.starts_with('x'));
    assert_eq!(main_after, main_before);
    assert_eq!(sources::read(&og, "review", OLD).unwrap(), before);
    assert!(ReviewState::load(&state).unwrap().decisions.contains_key(&key));
    assert!(!og.branches().unwrap().iter().any(|b| b == "relink"));
}

#[test]
fn write_note_waiting_for_the_lock_sees_the_source_removed() {
    let s = TestServer::start();
    let og = s.og();
    seed(&og);
    let lock = zettelist::paths::lock_file(&og.write_lock()).unwrap();
    let other = s.og();
    let written = std::thread::scope(|t| {
        let h = t.spawn(|| {
            let note = zettelist::notes::NewNote {
                body: "待っていたメモ".to_string(),
                source: Some("978-4-00-000000-1".to_string()),
                locator: None,
                created: chrono::Local::now(),
            };
            zettelist::notes::write_note(&other, &note)
        });
        // 書き込みがロックを待つまで置いてから、付け替えと同じく出典を消す
        std::thread::sleep(std::time::Duration::from_secs(1));
        for slug in ["l1", "l2"] {
            og.mutate("main", "query d($s: String) { delete Literature where slug = $s }", json!({ "s": slug })).unwrap();
        }
        og.mutate("main", "query d($id: String) { delete Source where id = $id }", json!({ "id": OLD })).unwrap();
        drop(lock);
        h.join().unwrap()
    })
    .unwrap();
    assert_eq!(written.new_source.as_deref(), Some(OLD));
}
