//! arXiv API (Atom XML) の応答から書誌を読み取る。

use crate::biblio::{collapse_whitespace, extract_year, join_authors, surname_comma_or_last, Found};
use crate::error::Error;
use crate::source_ref::percent_encode_path;

pub fn url(id: &str) -> String {
    format!(
        "https://export.arxiv.org/api/query?id_list={}",
        percent_encode_path(id)
    )
}

pub fn parse(body: &str) -> Result<Option<Found>, Error> {
    let doc = roxmltree::Document::parse(body)
        .map_err(|e| Error::Permanent(format!("arXiv の応答を読めません: {e}")))?;
    let Some(entry) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "entry")
    else {
        return Ok(None);
    };

    let title = entry
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "title")
        .and_then(|n| n.text())
        .map(collapse_whitespace)
        .unwrap_or_default();
    if title.is_empty() {
        return Ok(None);
    }

    let authors: Vec<String> = entry
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "author")
        .filter_map(|a| {
            a.children()
                .find(|c| c.is_element() && c.tag_name().name() == "name")
                .and_then(|c| c.text())
                .map(|t| collapse_whitespace(t))
                .filter(|t| !t.is_empty())
        })
        .collect();

    let surname = authors.first().and_then(|a| surname_comma_or_last(a));
    let year = entry
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "published")
        .and_then(|n| n.text())
        .and_then(extract_year);

    Ok(Some(Found {
        from: "arXiv",
        title,
        author: join_authors(&authors),
        surname,
        year,
        kind: "paper",
        url: None,
        site: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::{parse, url};

    #[test]
    fn arxiv_url_builds_query() {
        assert_eq!(
            url("1706.03762"),
            "https://export.arxiv.org/api/query?id_list=1706.03762"
        );
    }

    #[test]
    fn arxiv_reads_entry_title_last_word_of_first_author_and_year() {
        let f = parse(include_str!("../../tests/fixtures/biblio/arxiv_1706.03762.xml"))
            .unwrap()
            .unwrap();
        assert_eq!(f.title, "Attention Is All You Need");
        assert_eq!(f.surname.as_deref(), Some("Vaswani"));
        assert_eq!(f.year, Some(2017));
        assert_eq!(f.kind, "paper");
        assert_eq!(f.from, "arXiv");
        assert_eq!(f.url, None);
    }

    #[test]
    fn arxiv_without_entry_is_none() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom"><title>arXiv Query</title></feed>"#;
        assert_eq!(parse(xml).unwrap(), None);
    }

    #[test]
    fn arxiv_invalid_xml_is_permanent_error() {
        assert!(matches!(parse("<feed>"), Err(crate::error::Error::Permanent(_))));
    }
}
