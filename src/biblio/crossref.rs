//! Crossref API の応答から書誌を読み取る。

use serde_json::Value;

use crate::biblio::{join_authors, Found};
use crate::error::Error;
use crate::source_ref::percent_encode_path;

pub fn url(doi: &str) -> String {
    format!("https://api.crossref.org/works/{}", percent_encode_path(doi))
}

pub fn parse(body: &str) -> Result<Option<Found>, Error> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| Error::Permanent(format!("Crossref の応答を読めません: {e}")))?;
    let Some(msg) = root.get("message").and_then(Value::as_object) else {
        return Ok(None);
    };
    let Some(title) = msg
        .get("title")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find_map(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };

    let authors_val = msg.get("author").and_then(Value::as_array);
    let author_names: Vec<String> = authors_val
        .map(|arr| arr.iter().filter_map(format_author).collect())
        .unwrap_or_default();
    let surname = authors_val.and_then(|arr| first_author_surname(arr));

    let year = date_parts_year(msg.get("issued"))
        .or_else(|| date_parts_year(msg.get("published")));

    let kind = map_kind(msg.get("type").and_then(Value::as_str));

    Ok(Some(Found {
        from: "Crossref",
        title: title.to_string(),
        author: join_authors(&author_names),
        surname,
        year,
        kind,
        url: None,
        site: None,
    }))
}

fn format_author(a: &Value) -> Option<String> {
    let given = a.get("given").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let family = a.get("family").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    match (given, family) {
        (Some(g), Some(f)) => Some(format!("{g} {f}")),
        (None, Some(f)) => Some(f.to_string()),
        (Some(g), None) => Some(g.to_string()),
        (None, None) => a
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    }
}

fn first_author_surname(authors: &[Value]) -> Option<String> {
    let first = authors
        .iter()
        .find(|a| a.get("sequence").and_then(Value::as_str) == Some("first"))
        .or_else(|| authors.first())?;
    first
        .get("family")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn date_parts_year(date: Option<&Value>) -> Option<i32> {
    let year = date?
        .get("date-parts")?
        .get(0)?
        .get(0)?
        .as_i64()?;
    i32::try_from(year).ok()
}

fn map_kind(work_type: Option<&str>) -> &'static str {
    match work_type {
        Some(
            "journal-article"
            | "proceedings-article"
            | "posted-content"
            | "report"
            | "dissertation",
        ) => "paper",
        Some("book" | "monograph" | "edited-book" | "reference-book" | "book-chapter") => "book",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, url};

    #[test]
    fn crossref_url_encodes_doi() {
        assert_eq!(
            url("10.1145/3290605.3300233"),
            "https://api.crossref.org/works/10.1145/3290605.3300233"
        );
        assert_eq!(
            url("10.1002/a#b<c>"),
            "https://api.crossref.org/works/10.1002/a%23b%3Cc%3E"
        );
    }

    #[test]
    fn crossref_reads_first_author_family_and_issued_year() {
        let f = parse(include_str!("../../tests/fixtures/biblio/crossref_work.json"))
            .unwrap()
            .unwrap();
        assert_eq!(f.title, "Guidelines for Human-AI Interaction");
        assert_eq!(f.surname.as_deref(), Some("Amershi"));
        assert_eq!(f.year, Some(2019));
        assert_eq!(f.kind, "paper"); // proceedings-article
        assert_eq!(f.from, "Crossref");
        assert_eq!(f.url, None);
    }

    #[test]
    fn crossref_maps_types_and_falls_back_to_published() {
        let json = r#"{"message":{"type":"monograph","title":["Example Book"],"author":[{"given":"Jane","family":"Doe"}],"published":{"date-parts":[[2022]]}}}"#;
        let f = parse(json).unwrap().unwrap();
        assert_eq!(f.kind, "book");
        assert_eq!(f.year, Some(2022));
        assert_eq!(f.author.as_deref(), Some("Jane Doe"));
        assert_eq!(f.surname.as_deref(), Some("Doe"));
    }

    #[test]
    fn crossref_invalid_json_is_permanent_error() {
        assert!(matches!(parse("not json"), Err(crate::error::Error::Permanent(_))));
    }
}
