//! Google Books API の応答から書誌を読み取る。

use serde_json::Value;

use crate::biblio::{extract_year, join_authors, surname_comma_or_last, Found};
use crate::error::Error;

pub fn url(isbn: &str) -> String {
    format!("https://www.googleapis.com/books/v1/volumes?q=isbn:{isbn}")
}

pub fn parse(body: &str) -> Result<Option<Found>, Error> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| Error::Permanent(format!("Google Books の応答を読めません: {e}")))?;
    if !root.is_object() {
        return Err(Error::Permanent(
            "Google Books の応答がオブジェクトではありません".into(),
        ));
    }

    let Some(info) = root
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("volumeInfo"))
    else {
        return Ok(None);
    };

    let Some(title) = info
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };

    let authors: Vec<String> = info
        .get("authors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let surname = authors.first().and_then(|a| surname_comma_or_last(a));
    let year = info
        .get("publishedDate")
        .and_then(Value::as_str)
        .and_then(extract_year);

    Ok(Some(Found {
        from: "Google Books",
        title: title.to_string(),
        author: join_authors(&authors),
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
    fn gbooks_url_builds_volumes_query() {
        assert_eq!(
            url("9781718501850"),
            "https://www.googleapis.com/books/v1/volumes?q=isbn:9781718501850"
        );
    }

    #[test]
    fn gbooks_reads_last_word_of_first_author() {
        let f = parse(include_str!("../../tests/fixtures/biblio/gbooks_9781718501850.json"))
            .unwrap()
            .unwrap();
        assert_eq!(f.title, "Rust for Rustaceans");
        assert_eq!(f.author.as_deref(), Some("Jon Gjengset"));
        assert_eq!(f.surname.as_deref(), Some("Gjengset"));
        assert_eq!(f.year, Some(2021));
        assert_eq!(f.kind, "book");
        assert_eq!(f.from, "Google Books");
        assert_eq!(f.url, None);
    }

    #[test]
    fn gbooks_without_items_is_none() {
        assert_eq!(
            parse(include_str!("../../tests/fixtures/biblio/gbooks_missing.json")).unwrap(),
            None
        );
    }

    #[test]
    fn gbooks_invalid_json_is_permanent_error() {
        assert!(matches!(parse("{"), Err(crate::error::Error::Permanent(_))));
    }
}
