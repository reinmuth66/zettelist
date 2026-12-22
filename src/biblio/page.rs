//! Web ページの HTML メタデータから書誌を読み取る。

use scraper::{Html, Selector};
use serde_json::Value;

use crate::biblio::{collapse_whitespace, extract_year, join_authors, surname_comma_or_last, Found};
use crate::error::Error;

pub fn url(page_url: &str) -> String {
    page_url.to_string()
}

pub fn kind_for_host(host: &str) -> &'static str {
    let h = host.to_ascii_lowercase();
    if h == "youtube.com" || h.ends_with(".youtube.com") || h == "youtu.be" {
        "video"
    } else if h == "speakerdeck.com" || h.ends_with(".speakerdeck.com") {
        "talk"
    } else {
        "article"
    }
}

pub fn parse(body: &str, page_url: &str) -> Result<Option<Found>, Error> {
    let doc = Html::parse_document(body);

    let title = first_meta_content(&doc, r#"meta[name="citation_title"]"#)
        .or_else(|| first_meta_content(&doc, r#"meta[property="og:title"]"#))
        .or_else(|| title_element(&doc));
    let Some(title) = title else {
        return Ok(None);
    };

    let (ld_authors, ld_date) = extract_json_ld(&doc);

    let authors = {
        let citation = all_meta_contents(&doc, r#"meta[name="citation_author"]"#);
        if !citation.is_empty() {
            citation
        } else if !ld_authors.is_empty() {
            ld_authors
        } else {
            let meta = all_meta_contents(&doc, r#"meta[name="author"]"#);
            if !meta.is_empty() {
                meta
            } else {
                all_microdata_names(&doc, r#"[itemprop="author"] [itemprop="name"]"#)
            }
        }
    };

    let host = host_from_url(page_url);
    let site = first_meta_content(&doc, r#"meta[property="og:site_name"]"#).or_else(|| host.clone());
    let kind = host.as_deref().map(kind_for_host).unwrap_or("article");

    let surname = if kind == "video" {
        authors.first().cloned()
    } else {
        authors.first().and_then(|a| surname_comma_or_last(a))
    };

    let year = first_meta_content(&doc, r#"meta[name="citation_date"]"#)
        .and_then(|s| extract_year(&s))
        .or_else(|| {
            first_meta_content(&doc, r#"meta[name="citation_publication_date"]"#)
                .and_then(|s| extract_year(&s))
        })
        .or_else(|| ld_date.as_deref().and_then(extract_year))
        .or_else(|| {
            first_meta_content(&doc, r#"meta[property="article:published_time"]"#)
                .and_then(|s| extract_year(&s))
        })
        .or_else(|| first_time_datetime(&doc).and_then(|s| extract_year(&s)))
        .or_else(|| {
            first_meta_content(&doc, r#"meta[itemprop="datePublished"]"#)
                .and_then(|s| extract_year(&s))
        })
        .or_else(|| {
            first_meta_content(&doc, r#"meta[itemprop="uploadDate"]"#)
                .and_then(|s| extract_year(&s))
        });

    Ok(Some(Found {
        from: "page",
        title,
        author: join_authors(&authors),
        surname,
        year,
        kind,
        url: Some(page_url.to_string()),
        site,
    }))
}

fn first_meta_content(doc: &Html, selector: &str) -> Option<String> {
    let sel = Selector::parse(selector).unwrap();
    doc.select(&sel)
        .filter_map(|el| el.value().attr("content"))
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_string)
}

fn all_meta_contents(doc: &Html, selector: &str) -> Vec<String> {
    let sel = Selector::parse(selector).unwrap();
    doc.select(&sel)
        .filter_map(|el| el.value().attr("content"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn all_microdata_names(doc: &Html, selector: &str) -> Vec<String> {
    let sel = Selector::parse(selector).unwrap();
    doc.select(&sel)
        .filter_map(|el| {
            let tag = el.value().name();
            if tag == "link" || tag == "meta" {
                el.value().attr("content").map(str::trim).map(str::to_string)
            } else {
                Some(collapse_whitespace(&el.text().collect::<String>()))
            }
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn title_element(doc: &Html) -> Option<String> {
    let sel = Selector::parse("title").unwrap();
    doc.select(&sel)
        .map(|el| collapse_whitespace(&el.text().collect::<String>()))
        .find(|s| !s.is_empty())
}

fn first_time_datetime(doc: &Html) -> Option<String> {
    let sel = Selector::parse("time[datetime]").unwrap();
    doc.select(&sel)
        .filter_map(|el| el.value().attr("datetime"))
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_json_ld(doc: &Html) -> (Vec<String>, Option<String>) {
    let sel = Selector::parse(r#"script[type="application/ld+json"]"#).unwrap();
    let mut authors = Vec::new();
    let mut date = None;
    for el in doc.select(&sel) {
        let raw: String = el.text().collect();
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        collect_json_ld(&val, &mut authors, &mut date);
        if !authors.is_empty() && date.is_some() {
            break;
        }
    }
    (authors, date)
}

fn collect_json_ld(val: &Value, authors: &mut Vec<String>, date: &mut Option<String>) {
    match val {
        Value::Array(items) => {
            for item in items {
                collect_json_ld(item, authors, date);
            }
        }
        Value::Object(map) => {
            if authors.is_empty() {
                if let Some(a) = map.get("author") {
                    extract_ld_authors(a, authors);
                }
            }
            if date.is_none() {
                if let Some(d) = map
                    .get("datePublished")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    *date = Some(d.to_string());
                }
            }
            if let Some(graph) = map.get("@graph") {
                collect_json_ld(graph, authors, date);
            }
        }
        _ => {}
    }
}

fn extract_ld_authors(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        Value::Object(map) => {
            if let Some(name) = map
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                out.push(name.to_string());
            }
        }
        Value::Array(arr) => {
            for item in arr {
                extract_ld_authors(item, out);
            }
        }
        _ => {}
    }
}

fn host_from_url(page_url: &str) -> Option<String> {
    let s = page_url.trim();
    let s = s.split('#').next().unwrap_or(s);
    let (_, rest) = s.split_once("://")?;
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map(|end| &host_port[..=end])
            .unwrap_or(host_port)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

#[cfg(test)]
mod tests {
    use super::{kind_for_host, parse, url};

    #[test]
    fn page_url_returns_as_is() {
        assert_eq!(url("https://example.com/a"), "https://example.com/a");
    }

    #[test]
    fn page_prefers_citation_tags() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_citation.html"),
            "https://arxiv.org/abs/1706.03762",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.title, "Attention Is All You Need");
        assert_eq!(f.author.as_deref(), Some("Vaswani, Ashish; Shazeer, Noam"));
        assert_eq!(f.surname.as_deref(), Some("Vaswani")); // "Vaswani, Ashish" の読点より前
        assert_eq!(f.year, Some(2017));
        assert_eq!(f.from, "page");
        assert_eq!(f.url.as_deref(), Some("https://arxiv.org/abs/1706.03762"));
    }

    #[test]
    fn page_reads_json_ld_author_and_date() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_jsonld.html"),
            "https://speakerdeck.com/x/y",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.surname.as_deref(), Some("Maganuma"));
        assert_eq!(f.year, Some(2026));
        assert_eq!(f.kind, "talk");
        assert_eq!(f.site.as_deref(), Some("Speaker Deck"));
    }

    #[test]
    fn page_with_only_og_title_has_no_author_or_year() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_og_only.html"),
            "https://blog.rust-lang.org/2026/11/27/Rust-1.100.1/",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.title, "Announcing Rust 1.100.1 | Rust Blog");
        assert_eq!((f.surname, f.year), (None, None));
        assert_eq!(f.site.as_deref(), Some("blog.rust-lang.org"));
        assert_eq!(f.kind, "article");
    }

    #[test]
    fn page_japanese_author_keeps_kanji() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_japanese_author.html"),
            "https://zenn.dev/a/b",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.surname.as_deref(), Some("山田太郎"));
        assert_eq!(f.year, Some(2025));
    }

    #[test]
    fn page_without_title_is_none() {
        assert_eq!(
            parse(
                include_str!("../../tests/fixtures/biblio/page_none.html"),
                "https://example.com/"
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn youtube_is_video() {
        assert_eq!(kind_for_host("www.youtube.com"), "video");
        assert_eq!(kind_for_host("youtu.be"), "video");
        assert_eq!(kind_for_host("speakerdeck.com"), "talk");
        assert_eq!(kind_for_host("example.com"), "article");
    }

    #[test]
    fn page_reads_json_ld_author_array_and_time_fallback() {
        let html = r#"<!DOCTYPE html><html><head>
<title>Fallback Title</title>
<script type="application/ld+json">{"@type":"Article","author":[{"@type":"Person","name":"Alice Smith"},{"@type":"Person","name":"Bob Jones"}]}</script>
</head><body><time datetime="2024-08-15">Aug 15</time></body></html>"#;
        let f = parse(html, "https://example.com/post").unwrap().unwrap();
        assert_eq!(f.title, "Fallback Title");
        assert_eq!(f.author.as_deref(), Some("Alice Smith; Bob Jones"));
        assert_eq!(f.surname.as_deref(), Some("Smith"));
        assert_eq!(f.year, Some(2024));
    }

    #[test]
    fn page_reads_youtube_microdata_and_keeps_full_channel_name() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_youtube.html"),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.author.as_deref(), Some("Rick Astley"));
        assert_eq!(f.surname.as_deref(), Some("Rick Astley"));
        assert_eq!(f.year, Some(2009));
        assert_eq!(f.kind, "video");
        assert_eq!(f.site.as_deref(), Some("YouTube"));
    }

    #[test]
    fn page_reads_youtube_japanese_microdata() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/page_youtube_japanese.html"),
            "https://www.youtube.com/watch?v=example",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.author.as_deref(), Some("ここなのAI大学"));
        assert_eq!(f.year, Some(2026));
        assert_eq!(f.kind, "video");
        assert_eq!(f.site.as_deref(), Some("YouTube"));
    }
}
