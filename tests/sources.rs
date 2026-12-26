mod common;

use chrono::{Local, NaiveDate, TimeZone};
use common::TestServer;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use zettelist::error::Error;
use zettelist::http::Fetch;
use zettelist::notes::NewNote;
use zettelist::omnigraph::Omnigraph;
use zettelist::ops;
use zettelist::paths::Paths;
use zettelist::propose::ensure_review;
use zettelist::queue::{Job, Queue};
use zettelist::sources::{self, Provenance};

struct FakeFetch {
    routes: Vec<(String, String)>,
    calls: AtomicUsize,
}

impl FakeFetch {
    fn new() -> Self {
        Self { routes: Vec::new(), calls: AtomicUsize::new(0) }
    }

    fn route(mut self, substr: &str, body: &str) -> Self {
        self.routes.push((substr.to_string(), body.to_string()));
        self
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        for (substr, body) in &self.routes {
            if url.contains(substr.as_str()) {
                return Ok(Some(body.clone()));
            }
        }
        Ok(None)
    }
}

fn provisional_source(og: &Omnigraph, id: &str, input: &str) {
    og.load(
        "main",
        &[json!({
            "type": "Source",
            "data": {
                "id": id,
                "slug": "",
                "title": input,
                "kind": "other",
                "input": input,
                "provenance": "{}",
            }
        })],
    )
    .unwrap();
}

fn prov(pairs: &[(&str, &str)]) -> Provenance {
    pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect::<BTreeMap<_, _>>()
}

#[test]
fn writing_with_a_new_source_queues_registration() {
    std::env::set_var("ZETTELIST_NO_SPAWN", "1");
    let s = TestServer::start();
    let og = s.og();
    let queue = Queue::open(s.state_dir()).unwrap();
    let paths = Paths { config: s.state_dir().join("config.toml"), state: s.state_dir().to_path_buf() };

    let t1 = Local.with_ymd_and_hms(2026, 12, 13, 10, 0, 0).unwrap();
    let note1 = NewNote {
        body: "Web の基本".to_string(),
        source: Some("978-4-7741-4204-3".to_string()),
        locator: Some("p.10".to_string()),
        created: t1,
    };
    ops::write_with(&og, &queue, &paths, note1).unwrap();

    let reg_jobs: Vec<_> = queue
        .pending()
        .unwrap()
        .into_iter()
        .filter(|e| matches!(e.job, Job::RegisterSource { .. }))
        .collect();
    assert_eq!(reg_jobs.len(), 1);
    assert_eq!(reg_jobs[0].job, Job::RegisterSource { id: "isbn:9784774142043".to_string() });

    let t2 = Local.with_ymd_and_hms(2026, 12, 13, 10, 1, 0).unwrap();
    let note2 = NewNote {
        body: "同じ本の別のメモ".to_string(),
        source: Some("9784774142043".to_string()),
        locator: None,
        created: t2,
    };
    ops::write_with(&og, &queue, &paths, note2).unwrap();

    let reg_jobs_after: Vec<_> = queue
        .pending()
        .unwrap()
        .into_iter()
        .filter(|e| matches!(e.job, Job::RegisterSource { .. }))
        .collect();
    assert_eq!(reg_jobs_after.len(), 1);
}

#[test]
fn register_writes_fetched_record_to_review_only() {
    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");

    let fetch = FakeFetch::new().route(
        "ndlsearch.ndl.go.jp",
        include_str!("fixtures/biblio/ndl_9784774142043.xml"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", "isbn:9784774142043").unwrap().unwrap();
    assert_eq!(rev.title, "Webを支える技術 : HTTP、URI、HTML、そしてREST");
    assert_eq!(rev.author.as_deref(), Some("山本, 陽平"));
    assert_eq!(rev.year, Some(2010));
    assert_eq!(rev.slug, "yamamoto2010");
    assert_eq!(rev.kind, "book");
    assert_eq!(rev.url, None);
    assert_eq!(rev.accessed, None);
    assert_eq!(rev.input, "978-4-7741-4204-3");
    assert_eq!(
        rev.provenance(),
        prov(&[
            ("title", "NDL"),
            ("author", "NDL"),
            ("year", "NDL"),
            ("kind", "rule"),
            ("slug", "rule"),
        ])
    );

    let main_row = sources::read(&og, "main", "isbn:9784774142043").unwrap().unwrap();
    assert_eq!(main_row.slug, "");
    assert_eq!(main_row.title, "978-4-7741-4204-3");
}

#[test]
fn register_skips_already_registered() {
    let s = TestServer::start();
    let og = s.og();
    og.load(
        "main",
        &[json!({
            "type": "Source",
            "data": {
                "id": "isbn:9784774142043",
                "slug": "yamamoto2010",
                "title": "Webを支える技術",
                "kind": "book",
                "input": "978-4-7741-4204-3",
                "provenance": "{}",
            }
        })],
    )
    .unwrap();

    let fetch = FakeFetch::new().route(
        "ndlsearch.ndl.go.jp",
        include_str!("fixtures/biblio/ndl_9784774142043.xml"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap();
    assert_eq!(fetch.call_count(), 0);
}

#[test]
fn register_keeps_user_fields() {
    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");
    ensure_review(&og).unwrap();

    let mut rev = sources::read(&og, "review", "isbn:9784774142043").unwrap().unwrap();
    rev.slug = "mine2010".to_string();
    rev.set_provenance(&prov(&[("slug", "user")]));
    og.load("review", &[rev.line()]).unwrap();

    let fetch = FakeFetch::new().route(
        "ndlsearch.ndl.go.jp",
        include_str!("fixtures/biblio/ndl_9784774142043.xml"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap();

    let after = sources::read(&og, "review", "isbn:9784774142043").unwrap().unwrap();
    assert_eq!(after.slug, "mine2010");
    assert_eq!(after.title, "Webを支える技術 : HTTP、URI、HTML、そしてREST");
    assert_eq!(after.author.as_deref(), Some("山本, 陽平"));
    assert_eq!(after.year, Some(2010));
    assert_eq!(after.kind, "book");
    assert_eq!(
        after.provenance(),
        prov(&[
            ("title", "NDL"),
            ("author", "NDL"),
            ("year", "NDL"),
            ("kind", "rule"),
            ("slug", "user"),
        ])
    );
}

#[test]
fn register_avoids_slugs_used_on_main_and_review() {
    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");
    og.load(
        "main",
        &[json!({
            "type": "Source",
            "data": {
                "id": "isbn:9784000000001",
                "slug": "yamamoto2010",
                "title": "別の本 1",
                "kind": "book",
                "input": "9784000000001",
                "provenance": "{}",
            }
        })],
    )
    .unwrap();
    ensure_review(&og).unwrap();
    og.load(
        "review",
        &[json!({
            "type": "Source",
            "data": {
                "id": "isbn:9784000000002",
                "slug": "yamamoto2010b",
                "title": "別の本 2",
                "kind": "book",
                "input": "9784000000002",
                "provenance": "{}",
            }
        })],
    )
    .unwrap();

    let fetch = FakeFetch::new().route(
        "ndlsearch.ndl.go.jp",
        include_str!("fixtures/biblio/ndl_9784774142043.xml"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", "isbn:9784774142043").unwrap().unwrap();
    assert_eq!(rev.slug, "yamamoto2010c");
}

#[test]
fn article_without_author_uses_site_and_accessed_year() {
    let s = TestServer::start();
    let og = s.og();
    let url = "https://blog.rust-lang.org/2026/11/27/Rust-1.100.1/";
    let id = format!("url:{url}");
    provisional_source(&og, &id, url);

    let fetch = FakeFetch::new().route(
        "blog.rust-lang.org",
        include_str!("fixtures/biblio/page_og_only.html"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, &id, today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", &id).unwrap().unwrap();
    assert_eq!(rev.slug, "blogrustlangorg2026");
    assert_eq!(rev.year, Some(2026));
    assert_eq!(rev.accessed.as_deref(), Some("2026-12-13"));
    assert_eq!(rev.url.as_deref(), Some(url));
    assert_eq!(rev.kind, "article");
    assert_eq!(
        rev.provenance(),
        prov(&[
            ("title", "page"),
            ("year", "accessed*"),
            ("kind", "rule"),
            ("url", "rule"),
            ("accessed", "accessed"),
            ("slug", "rule*"),
        ])
    );
}

#[test]
fn kanji_author_leaves_slug_empty_with_mark() {
    let s = TestServer::start();
    let og = s.og();
    let url = "https://zenn.dev/a/b";
    let id = format!("url:{url}");
    provisional_source(&og, &id, url);

    let fetch = FakeFetch::new().route(
        "zenn.dev",
        include_str!("fixtures/biblio/page_japanese_author.html"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, &id, today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", &id).unwrap().unwrap();
    assert_eq!(rev.slug, "");
    assert_eq!(rev.author.as_deref(), Some("山田太郎"));
    assert_eq!(rev.year, Some(2025));
    assert_eq!(rev.provenance().get("slug").map(String::as_str), Some("rule*"));
}

#[test]
fn not_found_is_permanent() {
    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");
    ensure_review(&og).unwrap();
    let before = sources::read(&og, "review", "isbn:9784774142043").unwrap();

    let fetch = FakeFetch::new();
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    let err = sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap_err();
    assert!(matches!(err, Error::Permanent(_)), "{err:?}");

    let after = sources::read(&og, "review", "isbn:9784774142043").unwrap();
    assert_eq!(before, after);
}

#[test]
fn doi_sets_url_and_provisional_ids_lists_empty_slugs() {
    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "doi:10.1145/3290605.3300233", "10.1145/3290605.3300233");
    og.load(
        "main",
        &[json!({
            "type": "Source",
            "data": {
                "id": "isbn:9784000000001",
                "slug": "done2020",
                "title": "登録済み",
                "kind": "book",
                "input": "9784000000001",
                "provenance": "{}",
            }
        })],
    )
    .unwrap();

    assert_eq!(sources::provisional_ids(&og).unwrap(), vec!["doi:10.1145/3290605.3300233"]);
    assert_eq!(sources::read_all(&og, "main").unwrap().len(), 2);

    let fetch = FakeFetch::new().route(
        "api.crossref.org/works/",
        include_str!("fixtures/biblio/crossref_work.json"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "doi:10.1145/3290605.3300233", today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", "doi:10.1145/3290605.3300233").unwrap().unwrap();
    assert_eq!(rev.slug, "amershi2019");
    assert_eq!(rev.kind, "paper");
    assert_eq!(rev.url.as_deref(), Some("https://doi.org/10.1145/3290605.3300233"));
    assert_eq!(rev.accessed, None);
    assert_eq!(rev.provenance().get("url").map(String::as_str), Some("rule"));
    assert_eq!(rev.provenance().get("accessed"), None);
}

#[test]
fn worker_executes_write_note_and_register_source() {
    let s = TestServer::start();
    let fetch = FakeFetch::new().route(
        "export.arxiv.org/api/query",
        include_str!("fixtures/biblio/arxiv_1706.03762.xml"),
    );
    let ctx = zettelist::Ctx {
        config: s.config(),
        paths: Paths { config: s.state_dir().join("config.toml"), state: s.state_dir().to_path_buf() },
        og: s.og(),
        embedder: Box::new(common::FixedEmbedder(std::collections::HashMap::new())),
        queue: Queue::open(s.state_dir()).unwrap(),
        fetch: Box::new(fetch),
    };

    let note = NewNote {
        body: "Attention 論文のメモ".to_string(),
        source: Some("1706.03762".to_string()),
        locator: None,
        created: Local.with_ymd_and_hms(2026, 12, 13, 12, 0, 0).unwrap(),
    };
    zettelist::worker::execute(&ctx, &Job::WriteNote(note)).unwrap();

    let reg_job = ctx
        .queue
        .pending()
        .unwrap()
        .into_iter()
        .find(|e| matches!(e.job, Job::RegisterSource { .. }))
        .expect("RegisterSource should be queued")
        .job;
    assert_eq!(reg_job, Job::RegisterSource { id: "arxiv:1706.03762".to_string() });

    zettelist::worker::execute(&ctx, &reg_job).unwrap();

    let rev = sources::read(&ctx.og, "review", "arxiv:1706.03762").unwrap().unwrap();
    assert_eq!(rev.slug, "vaswani2017");
    assert_eq!(rev.title, "Attention Is All You Need");
    assert_eq!(rev.kind, "paper");
    assert_eq!(rev.url.as_deref(), Some("https://arxiv.org/abs/1706.03762"));
    assert_eq!(rev.provenance().get("url").map(String::as_str), Some("rule"));
}

#[test]
fn register_does_not_hold_review_lock_during_fetch() {
    struct LockCheckingFetch {
        lock_path: std::path::PathBuf,
        body: String,
        checked: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Fetch for LockCheckingFetch {
        fn get(&self, _url: &str, _headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&self.lock_path)
                .unwrap();
            assert!(
                file.try_lock().is_ok(),
                "review.lock must not be held during biblio::lookup HTTP fetch"
            );
            drop(file);
            self.checked.store(true, Ordering::SeqCst);
            Ok(Some(self.body.clone()))
        }
    }

    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");

    let paths = Paths { config: s.state_dir().join("config.toml"), state: s.state_dir().to_path_buf() };
    let lock_path = paths.review_lock();
    let checked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fetch = LockCheckingFetch {
        lock_path: lock_path.clone(),
        body: include_str!("fixtures/biblio/ndl_9784774142043.xml").to_string(),
        checked: checked.clone(),
    };
    let ctx = zettelist::Ctx {
        config: s.config(),
        paths,
        og: s.og(),
        embedder: Box::new(common::FixedEmbedder(std::collections::HashMap::new())),
        queue: Queue::open(s.state_dir()).unwrap(),
        fetch: Box::new(fetch),
    };

    zettelist::worker::execute(&ctx, &Job::RegisterSource { id: "isbn:9784774142043".to_string() }).unwrap();

    assert!(checked.load(Ordering::SeqCst), "fetch should have been called");
    let rev = sources::read(&ctx.og, "review", "isbn:9784774142043").unwrap().unwrap();
    assert_eq!(rev.slug, "yamamoto2010");

    // 完了後は review.lock が解放されていること
    let file = std::fs::OpenOptions::new().write(true).open(&lock_path).unwrap();
    assert!(file.try_lock().is_ok(), "review.lock should be released after register");
}

#[test]
fn youtube_video_uses_full_channel_name_and_year() {
    let s = TestServer::start();
    let og = s.og();
    let url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
    let id = format!("url:{url}");
    provisional_source(&og, &id, url);

    let fetch = FakeFetch::new().route(
        "youtube.com",
        include_str!("fixtures/biblio/page_youtube.html"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, &id, today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", &id).unwrap().unwrap();
    assert_eq!(rev.slug, "rickastley2009");
    assert_eq!(rev.author.as_deref(), Some("Rick Astley"));
    assert_eq!(rev.year, Some(2009));
    assert_eq!(rev.kind, "video");
    assert_eq!(rev.provenance().get("slug").map(String::as_str), Some("rule"));
}

#[test]
fn youtube_japanese_channel_leaves_slug_empty_with_mark() {
    let s = TestServer::start();
    let og = s.og();
    let url = "https://www.youtube.com/watch?v=example";
    let id = format!("url:{url}");
    provisional_source(&og, &id, url);

    let fetch = FakeFetch::new().route(
        "youtube.com",
        include_str!("fixtures/biblio/page_youtube_japanese.html"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, &id, today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", &id).unwrap().unwrap();
    assert_eq!(rev.slug, "");
    assert_eq!(rev.author.as_deref(), Some("ここなのAI大学"));
    assert_eq!(rev.year, Some(2026));
    assert_eq!(rev.provenance().get("slug").map(String::as_str), Some("rule*"));
}

#[test]
fn video_without_author_or_date_uses_site_and_accessed_year() {
    let s = TestServer::start();
    let og = s.og();
    let url = "https://youtube.com/watch?v=no-meta";
    let id = format!("url:{url}");
    provisional_source(&og, &id, url);

    let fetch = FakeFetch::new().route(
        "youtube.com",
        include_str!("fixtures/biblio/page_og_only.html"),
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, &id, today, &s.state_dir().join("review.lock")).unwrap();

    let rev = sources::read(&og, "review", &id).unwrap().unwrap();
    assert_eq!(rev.slug, "youtubecom2026");
    assert_eq!(rev.year, Some(2026));
    assert_eq!(rev.kind, "video");
    assert_eq!(rev.provenance().get("year").map(String::as_str), Some("accessed*"));
}

#[test]
fn register_drops_result_when_source_was_relinked_during_fetch() {
    struct RelinkingFetch {
        og: Omnigraph,
        state: std::path::PathBuf,
    }

    impl Fetch for RelinkingFetch {
        fn get(&self, _url: &str, _headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
            zettelist::relink::relink(
                &self.og,
                &self.state.join("review.json"),
                &self.state.join("review.lock"),
                "isbn:9784774142043",
                "1706.03762",
            )?;
            Ok(Some(include_str!("fixtures/biblio/ndl_9784774142043.xml").to_string()))
        }
    }

    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "isbn:9784774142043", "978-4-7741-4204-3");
    let fetch = RelinkingFetch { og: s.og(), state: s.state_dir().to_path_buf() };
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    sources::register(&og, &fetch, None, "isbn:9784774142043", today, &s.state_dir().join("review.lock")).unwrap();

    assert!(sources::read(&og, "main", "arxiv:1706.03762").unwrap().is_some());
    assert!(sources::read(&og, "review", "isbn:9784774142043").unwrap().is_none());
}

#[test]
fn register_succeeds_when_lookup_fails_for_a_source_that_is_gone() {
    struct DeletingFetch(Omnigraph);

    impl Fetch for DeletingFetch {
        fn get(&self, _url: &str, _headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
            self.0.mutate(
                "main",
                "query d($id: String) { delete Source where id = $id }",
                json!({ "id": "doi:10.1234/typo" }),
            )?;
            Ok(None)
        }
    }

    let s = TestServer::start();
    let og = s.og();
    provisional_source(&og, "doi:10.1234/typo", "10.1234/typo");
    let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
    let lock = s.state_dir().join("review.lock");
    sources::register(&og, &DeletingFetch(s.og()), None, "doi:10.1234/typo", today, &lock).unwrap();
}
