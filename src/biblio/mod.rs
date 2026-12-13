//! 外部の書誌 API とページから書誌を読み取る。

pub mod arxiv;
pub mod crossref;
pub mod gbooks;
pub mod ndl;
pub mod openbd;
pub mod page;

use crate::error::Error;
use crate::http::Fetch;

pub const GOOGLE_BOOKS_KEY_ENV: &str = "ZETTELIST_GOOGLE_BOOKS_KEY";

/// 環境変数から Google Books の API キーを読む。空なら `None`。
pub fn google_books_key() -> Option<String> {
    std::env::var(GOOGLE_BOOKS_KEY_ENV)
        .ok()
        .filter(|s| !s.is_empty())
}

/// Source の ID (`doi:` `arxiv:` `isbn:` `url:`) に応じた取得元を順に引き、最初に読めた書誌を返す。
pub fn lookup(fetch: &dyn Fetch, id: &str, google_key: Option<&str>) -> Result<Found, Error> {
    let key = google_key.filter(|k| !k.is_empty());
    let mut sources: Vec<Source<'_>> = Vec::new();
    if let Some(doi) = id.strip_prefix("doi:") {
        sources.push(Source::Crossref(doi));
    } else if let Some(arxiv_id) = id.strip_prefix("arxiv:") {
        sources.push(Source::Arxiv(arxiv_id));
    } else if let Some(page_url) = id.strip_prefix("url:") {
        sources.push(Source::Page(page_url));
    } else if let Some(isbn) = id.strip_prefix("isbn:") {
        if is_japanese_isbn(isbn) {
            sources.push(Source::Ndl(isbn));
            sources.push(Source::OpenBd(isbn));
            if let Some(key) = key {
                sources.push(Source::GoogleBooks { isbn, key });
            }
        } else {
            if let Some(key) = key {
                sources.push(Source::GoogleBooks { isbn, key });
            }
            sources.push(Source::Ndl(isbn));
        }
    } else {
        return Err(Error::Invalid(format!("unknown source id: {id}")));
    }

    let mut transient_err: Option<Error> = None;
    for source in sources {
        match source.query(fetch) {
            Ok(Some(found)) => return Ok(found),
            Ok(None) | Err(Error::Permanent(_)) | Err(Error::Invalid(_)) => {}
            Err(e @ Error::Transient(_)) => {
                if transient_err.is_none() {
                    transient_err = Some(e);
                }
            }
        }
    }

    Err(transient_err
        .unwrap_or_else(|| Error::Permanent(format!("no bibliographic record for {id}"))))
}

enum Source<'a> {
    Crossref(&'a str),
    Arxiv(&'a str),
    Page(&'a str),
    Ndl(&'a str),
    OpenBd(&'a str),
    GoogleBooks { isbn: &'a str, key: &'a str },
}

impl Source<'_> {
    fn query(&self, fetch: &dyn Fetch) -> Result<Option<Found>, Error> {
        match *self {
            Source::Crossref(doi) => fetch_and_parse(fetch, &crossref::url(doi), &[], crossref::parse),
            Source::Arxiv(id) => fetch_and_parse(fetch, &arxiv::url(id), &[], arxiv::parse),
            Source::Page(u) => fetch_and_parse(fetch, &page::url(u), &[], |b| page::parse(b, u)),
            Source::Ndl(isbn) => fetch_and_parse(fetch, &ndl::url(isbn), &[], |b| ndl::parse(b, isbn)),
            Source::OpenBd(isbn) => {
                fetch_and_parse(fetch, &openbd::url(isbn), &[], |b| openbd::parse(b, isbn))
            }
            Source::GoogleBooks { isbn, key } => fetch_and_parse(
                fetch,
                &gbooks::url(isbn),
                &[("X-Goog-Api-Key", key)],
                gbooks::parse,
            ),
        }
    }
}

fn fetch_and_parse(
    fetch: &dyn Fetch,
    url: &str,
    headers: &[(&str, &str)],
    parse: impl FnOnce(&str) -> Result<Option<Found>, Error>,
) -> Result<Option<Found>, Error> {
    match fetch.get(url, headers)? {
        Some(body) => parse(&body),
        None => Ok(None),
    }
}

/// 1 つの取得元から読めた書誌。値のない項目は None。
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub from: &'static str,
    pub title: String,
    pub author: Option<String>,
    pub surname: Option<String>,
    pub year: Option<i32>,
    pub kind: &'static str,
    pub url: Option<String>,
    pub site: Option<String>,
}

/// 和書かどうかの判定 (ISBN が `9784` で始まるか)。
pub(crate) fn is_japanese_isbn(isbn: &str) -> bool {
    isbn.starts_with("9784")
}

/// 文字列から最初の連続した 4 桁の数字の並びを年として取り出す。
pub(crate) fn extract_year(s: &str) -> Option<i32> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i..i + 4].iter().all(|b| b.is_ascii_digit()) {
            return s[i..i + 4].parse().ok();
        }
    }
    None
}

/// 著者名の末尾に付く生没年 (例: `山本, 陽平, 1975-`) を落とす。
pub(crate) fn strip_lifespan(name: &str) -> String {
    let trimmed = name.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(',') {
        let tail = tail.trim();
        if tail.bytes().next().is_some_and(|b| b.is_ascii_digit()) && tail.contains('-') {
            return head.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// `姓, 名` や `姓 名` 形式 (NDL や openBD の読みなど) から姓を取り出す。
pub(crate) fn surname_comma_or_first(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((before, _)) = trimmed.split_once(',') {
        let s = before.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    trimmed.split_whitespace().next().map(str::to_string)
}

/// `姓, 名` なら読点より前、そうでなければ最後の語を姓にする。
/// ASCII の英字を含まない名前 (漢字など) はそのまま姓にする。
pub(crate) fn surname_comma_or_last(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((before, _)) = trimmed.split_once(',') {
        let s = before.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if !trimmed.chars().any(|c| c.is_ascii_alphabetic()) {
        return Some(trimmed.to_string());
    }
    trimmed.split_whitespace().last().map(str::to_string)
}

/// 著者リストを `"; "` でつなぐ。空なら `None`。
pub(crate) fn join_authors(authors: &[String]) -> Option<String> {
    let non_empty: Vec<&str> = authors
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if non_empty.is_empty() {
        None
    } else {
        Some(non_empty.join("; "))
    }
}

/// 連続する空白・改行を単一スペースにまとめる。
pub(crate) fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type Responder = Box<dyn Fn() -> Result<Option<String>, Error> + Send + Sync>;
    type CallLog = Mutex<Vec<(String, Vec<(String, String)>)>>;

    struct FakeFetch {
        routes: Vec<(String, Responder)>,
        calls: CallLog,
    }

    impl FakeFetch {
        fn new() -> Self {
            Self {
                routes: Vec::new(),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn route<F>(mut self, substr: &str, f: F) -> Self
        where
            F: Fn() -> Result<Option<String>, Error> + Send + Sync + 'static,
        {
            self.routes.push((substr.to_string(), Box::new(f)));
            self
        }

        fn called_urls(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .map(|(u, _)| u.clone())
                .collect()
        }

        fn calls(&self) -> Vec<(String, Vec<(String, String)>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Fetch for FakeFetch {
        fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
            let hdrs = headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect();
            self.calls.lock().unwrap().push((url.to_string(), hdrs));
            for (substr, responder) in &self.routes {
                if url.contains(substr.as_str()) {
                    return responder();
                }
            }
            Ok(None)
        }
    }

    fn ndl_hit(title: &str) -> String {
        format!(
            r#"<rss xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><item><dc:title>{title}</dc:title></item></channel></rss>"#
        )
    }

    fn openbd_hit(title: &str) -> String {
        format!(r#"[{{"summary":{{"title":"{title}"}}}}]"#)
    }

    fn gbooks_hit(title: &str) -> String {
        format!(r#"{{"items":[{{"volumeInfo":{{"title":"{title}"}}}}]}}"#)
    }

    #[test]
    fn japanese_isbn_tries_ndl_then_openbd_then_google() {
        let fetch = FakeFetch::new()
            .route("ndlsearch.ndl.go.jp", || Ok(Some("<rss><channel/></rss>".into())))
            .route("api.openbd.jp", || Ok(Some(openbd_hit("和書のタイトル"))))
            .route("googleapis.com", || Ok(Some(gbooks_hit("Googleの本"))));

        let found = lookup(&fetch, "isbn:9784123456789", Some("secret")).unwrap();
        assert_eq!(found.from, "openBD");
        assert_eq!(found.title, "和書のタイトル");

        let urls = fetch.called_urls();
        assert_eq!(urls.len(), 2);
        assert!(urls[0].contains("ndlsearch.ndl.go.jp"));
        assert!(urls[1].contains("api.openbd.jp"));
        assert!(!urls.iter().any(|u| u.contains("googleapis.com")));
    }

    #[test]
    fn western_isbn_tries_google_then_ndl() {
        let fetch = FakeFetch::new()
            .route("googleapis.com", || Ok(Some(gbooks_hit("Western Book"))))
            .route("ndlsearch.ndl.go.jp", || Ok(Some(ndl_hit("NDL Book"))));

        let found = lookup(&fetch, "isbn:9780134685991", Some("secret")).unwrap();
        assert_eq!(found.from, "Google Books");
        assert_eq!(found.title, "Western Book");

        let urls = fetch.called_urls();
        assert_eq!(urls.len(), 1);
        assert!(urls[0].contains("googleapis.com"));
        assert!(!urls.iter().any(|u| u.contains("ndlsearch.ndl.go.jp")));
    }

    #[test]
    fn without_key_google_books_is_skipped() {
        let fetch = FakeFetch::new()
            .route("googleapis.com", || Ok(Some(gbooks_hit("Google Book"))))
            .route("ndlsearch.ndl.go.jp", || Ok(Some(ndl_hit("NDL Western"))));

        let found = lookup(&fetch, "isbn:9780134685991", None).unwrap();
        assert_eq!(found.from, "NDL");

        let urls = fetch.called_urls();
        assert_eq!(urls.len(), 1);
        assert!(urls[0].contains("ndlsearch.ndl.go.jp"));
        assert!(!urls.iter().any(|u| u.contains("googleapis.com")));
    }

    #[test]
    fn google_key_is_sent_as_header_not_in_url() {
        let fetch = FakeFetch::new()
            .route("googleapis.com", || Ok(Some(gbooks_hit("Google Book"))));

        let key = "my-secret-api-key";
        let found = lookup(&fetch, "isbn:9780134685991", Some(key)).unwrap();
        assert_eq!(found.from, "Google Books");

        let calls = fetch.calls();
        assert_eq!(calls.len(), 1);
        let (url, headers) = &calls[0];
        assert!(!url.contains(key));
        assert!(headers.iter().any(|(k, v)| k == "X-Goog-Api-Key" && v == key));
    }

    #[test]
    fn ndl_429_falls_through_to_next_source() {
        let fetch = FakeFetch::new()
            .route("ndlsearch.ndl.go.jp", || {
                Err(Error::Transient("HTTP 429".into()))
            })
            .route("api.openbd.jp", || Ok(Some(openbd_hit("Fallback Book"))));

        let found = lookup(&fetch, "isbn:9784123456789", None).unwrap();
        assert_eq!(found.from, "openBD");
        assert_eq!(found.title, "Fallback Book");
    }

    #[test]
    fn only_transient_failures_make_the_job_transient() {
        // 和書: NDL が Transient、openBD は None、Google は None -> Err(Transient)
        let fetch_transient = FakeFetch::new()
            .route("ndlsearch.ndl.go.jp", || {
                Err(Error::Transient("HTTP 503".into()))
            })
            .route("api.openbd.jp", || Ok(None))
            .route("googleapis.com", || Ok(None));

        let err = lookup(&fetch_transient, "isbn:9784123456789", Some("k")).unwrap_err();
        assert!(err.is_transient());

        // 和書: NDL も openBD も Google も None -> Err(Permanent)
        let fetch_none = FakeFetch::new()
            .route("ndlsearch.ndl.go.jp", || Ok(None))
            .route("api.openbd.jp", || Ok(None))
            .route("googleapis.com", || Ok(None));

        let err = lookup(&fetch_none, "isbn:9784123456789", Some("k")).unwrap_err();
        assert!(matches!(err, Error::Permanent(ref m) if m == "no bibliographic record for isbn:9784123456789"));

        // Permanent 失敗のみでも "no bibliographic record" の Permanent になる
        let fetch_perm = FakeFetch::new()
            .route("ndlsearch.ndl.go.jp", || Err(Error::Permanent("HTTP 400".into())))
            .route("api.openbd.jp", || Ok(Some("not json".into())))
            .route("googleapis.com", || Ok(None));

        let err = lookup(&fetch_perm, "isbn:9784123456789", Some("k")).unwrap_err();
        assert!(matches!(err, Error::Permanent(ref m) if m == "no bibliographic record for isbn:9784123456789"));
    }

    #[test]
    fn doi_arxiv_and_url_use_their_own_source() {
        let fetch = FakeFetch::new()
            .route("api.crossref.org/works/", || {
                Ok(Some(r#"{"message":{"title":["Crossref Paper"]}}"#.into()))
            })
            .route("export.arxiv.org/api/query", || {
                Ok(Some("<feed><entry><title>arXiv Paper</title></entry></feed>".into()))
            })
            .route("https://example.com/post", || {
                Ok(Some("<html><head><title>Example Post</title></head></html>".into()))
            });

        let doi = lookup(&fetch, "doi:10.1234/abc", None).unwrap();
        assert_eq!(doi.from, "Crossref");
        assert_eq!(doi.title, "Crossref Paper");

        let arxiv = lookup(&fetch, "arxiv:2301.00001", None).unwrap();
        assert_eq!(arxiv.from, "arXiv");
        assert_eq!(arxiv.title, "arXiv Paper");

        let page = lookup(&fetch, "url:https://example.com/post", None).unwrap();
        assert_eq!(page.from, "page");
        assert_eq!(page.title, "Example Post");

        let urls = fetch.called_urls();
        assert_eq!(urls.len(), 3);
        assert!(urls[0].starts_with("https://api.crossref.org/works/"));
        assert!(urls[1].starts_with("https://export.arxiv.org/api/query"));
        assert_eq!(urls[2], "https://example.com/post");
    }

    #[test]
    fn single_source_transient_error_is_propagated() {
        let fetch = FakeFetch::new().route("api.crossref.org", || {
            Err(Error::Transient("timeout".into()))
        });
        let err = lookup(&fetch, "doi:10.1234/abc", None).unwrap_err();
        assert!(err.is_transient());
    }

    #[test]
    fn google_books_key_reads_non_empty_env() {
        let prev = std::env::var_os(GOOGLE_BOOKS_KEY_ENV);
        std::env::remove_var(GOOGLE_BOOKS_KEY_ENV);
        assert_eq!(google_books_key(), None);

        std::env::set_var(GOOGLE_BOOKS_KEY_ENV, "");
        assert_eq!(google_books_key(), None);

        std::env::set_var(GOOGLE_BOOKS_KEY_ENV, "abc123");
        assert_eq!(google_books_key().as_deref(), Some("abc123"));

        match prev {
            Some(v) => std::env::set_var(GOOGLE_BOOKS_KEY_ENV, v),
            None => std::env::remove_var(GOOGLE_BOOKS_KEY_ENV),
        }
    }
}
