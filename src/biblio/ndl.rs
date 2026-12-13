//! 国立国会図書館サーチ (OpenSearch RSS) の応答から書誌を読み取る。

use crate::biblio::{
    extract_year, is_japanese_isbn, join_authors, strip_lifespan, surname_comma_or_first, Found,
};
use crate::error::Error;

const DC_NS: &str = "http://purl.org/dc/elements/1.1/";

pub fn url(isbn: &str) -> String {
    format!("https://ndlsearch.ndl.go.jp/api/opensearch?isbn={isbn}")
}

pub fn parse(body: &str, isbn: &str) -> Result<Option<Found>, Error> {
    let doc = roxmltree::Document::parse(body)
        .map_err(|e| Error::Permanent(format!("NDL の応答を読めません: {e}")))?;
    let Some(item) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "item")
    else {
        return Ok(None);
    };

    let title = item
        .children()
        .find(|n| {
            n.is_element()
                && n.tag_name().name() == "title"
                && n.tag_name().namespace() == Some(DC_NS)
        })
        .or_else(|| {
            item.children()
                .find(|n| n.is_element() && n.tag_name().name() == "title")
        })
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(title) = title else {
        return Ok(None);
    };

    let creators: Vec<String> = item
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "creator")
        .filter_map(|n| n.text().map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .collect();

    let display_authors: Vec<String> = creators.iter().map(|c| strip_lifespan(c)).collect();

    let transcription = item
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "creatorTranscription")
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let surname = if is_japanese_isbn(isbn) {
        transcription
            .and_then(surname_comma_or_first)
            .or_else(|| creators.first().and_then(|c| surname_comma_or_first(c)))
    } else {
        creators.first().and_then(|c| surname_comma_or_first(c))
    };

    let year = item
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "issued")
        .and_then(|n| n.text())
        .and_then(extract_year)
        .or_else(|| {
            item.children()
                .find(|n| n.is_element() && n.tag_name().name() == "date")
                .and_then(|n| n.text())
                .and_then(extract_year)
        });

    Ok(Some(Found {
        from: "NDL",
        title: title.to_string(),
        author: join_authors(&display_authors),
        surname,
        year,
        kind: "book",
        url: None,
        site: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::{parse, url};

    #[test]
    fn ndl_url_builds_opensearch_query() {
        assert_eq!(
            url("9784774142043"),
            "https://ndlsearch.ndl.go.jp/api/opensearch?isbn=9784774142043"
        );
    }

    #[test]
    fn ndl_japanese_book_uses_transcription_for_surname() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/ndl_9784774142043.xml"),
            "9784774142043",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.title, "Webを支える技術 : HTTP、URI、HTML、そしてREST");
        assert_eq!(f.surname.as_deref(), Some("ヤマモト"));
        assert_eq!(f.year, Some(2010)); // "2010.5"
        assert_eq!(f.author.as_deref(), Some("山本, 陽平")); // 生年 ", 1975-" を落とす
        assert_eq!(f.kind, "book");
        assert_eq!(f.from, "NDL");
        assert_eq!(f.url, None);
    }

    #[test]
    fn ndl_western_uses_creator_not_transcription() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/ndl_9780393354324.xml"),
            "9780393354324",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.surname.as_deref(), Some("Diamond")); // "Diamond Jared" (読点なし) の最初の語
        assert_eq!(f.year, Some(2017));
    }

    #[test]
    fn ndl_reads_c_prefixed_year_and_comma_names() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/ndl_9780135957059.xml"),
            "9780135957059",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.surname.as_deref(), Some("Thomas"));
        assert_eq!(f.author.as_deref(), Some("Thomas, David; Hunt, Andrew"));
        assert_eq!(f.year, Some(2020)); // "c2020"
    }

    #[test]
    fn ndl_without_items_is_none() {
        assert_eq!(
            parse(
                include_str!("../../tests/fixtures/biblio/ndl_missing.xml"),
                "9781718501850"
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn ndl_invalid_xml_is_permanent_error() {
        assert!(matches!(
            parse("<rss>", "9784774142043"),
            Err(crate::error::Error::Permanent(_))
        ));
    }
}
