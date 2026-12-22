//! openBD API の応答から書誌を読み取る。

use serde_json::Value;

use crate::biblio::{
    extract_year, is_japanese_isbn, join_authors, strip_lifespan, surname_comma_or_first,
    surname_comma_or_last, Found,
};
use crate::error::Error;

pub fn url(isbn: &str) -> String {
    format!("https://api.openbd.jp/v1/get?isbn={isbn}")
}

pub fn parse(body: &str, isbn: &str) -> Result<Option<Found>, Error> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| Error::Permanent(format!("openBD の応答を読めません: {e}")))?;
    let Some(arr) = root.as_array() else {
        return Err(Error::Permanent("openBD の応答が配列ではありません".into()));
    };
    let Some(rec) = arr.first() else {
        return Ok(None);
    };
    if rec.is_null() {
        return Ok(None);
    }

    let title = rec
        .pointer("/summary/title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            rec.pointer("/onix/DescriptiveDetail/TitleDetail/TitleElement/TitleText/content")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let Some(title) = title else {
        return Ok(None);
    };

    let contributors = rec
        .pointer("/onix/DescriptiveDetail/Contributor")
        .and_then(Value::as_array);

    let mut author_names: Vec<String> = contributors
        .map(|list| {
            list.iter()
                .filter_map(|c| c.pointer("/PersonName/content").and_then(Value::as_str))
                .map(strip_lifespan)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let summary_author = rec
        .pointer("/summary/author")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if author_names.is_empty() {
        if let Some(a) = summary_author {
            let cleaned = strip_lifespan(a);
            if !cleaned.is_empty() {
                author_names.push(cleaned);
            }
        }
    }

    let first_collation = contributors
        .and_then(|list| list.first())
        .and_then(|c| c.pointer("/PersonName/collationkey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let first_content = contributors
        .and_then(|list| list.first())
        .and_then(|c| c.pointer("/PersonName/content"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(summary_author);

    let surname = if is_japanese_isbn(isbn) {
        first_collation
            .and_then(surname_comma_or_first)
            .or_else(|| first_content.and_then(surname_comma_or_first))
    } else {
        first_content.and_then(surname_comma_or_last)
    };

    let year = rec
        .pointer("/summary/pubdate")
        .and_then(Value::as_str)
        .and_then(extract_year)
        .or_else(|| {
            rec.pointer("/onix/PublishingDetail/PublishingDate/0/Date")
                .and_then(Value::as_str)
                .and_then(extract_year)
        });

    Ok(Some(Found {
        from: "openBD",
        title: title.to_string(),
        author: join_authors(&author_names),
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
    fn openbd_url_builds_get_query() {
        assert_eq!(
            url("9784774142043"),
            "https://api.openbd.jp/v1/get?isbn=9784774142043"
        );
    }

    #[test]
    fn openbd_uses_collationkey_reading() {
        let f = parse(
            include_str!("../../tests/fixtures/biblio/openbd_9784774142043.json"),
            "9784774142043",
        )
        .unwrap()
        .unwrap();
        assert_eq!(f.title, "Webを支える技術 : HTTP、URI、HTML、そしてREST");
        assert_eq!(f.surname.as_deref(), Some("ヤマモト"));
        assert_eq!(f.author.as_deref(), Some("山本, 陽平"));
        assert_eq!(f.year, Some(2010)); // summary.pubdate "201005"
        assert_eq!(f.kind, "book");
        assert_eq!(f.from, "openBD");
        assert_eq!(f.url, None);
    }

    #[test]
    fn openbd_null_is_none() {
        assert_eq!(
            parse(
                include_str!("../../tests/fixtures/biblio/openbd_missing.json"),
                "9781718501850"
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn openbd_western_ignores_collationkey() {
        let json = r#"[{"onix":{"DescriptiveDetail":{"Contributor":[{"PersonName":{"content":"Diamond, Jared","collationkey":"ダイアモンド, ジャレド"}}]}},"summary":{"title":"Guns, Germs, and Steel","pubdate":"201701"}}]"#;
        let f = parse(json, "9780393354324").unwrap().unwrap();
        assert_eq!(f.surname.as_deref(), Some("Diamond"));
        assert_eq!(f.year, Some(2017));
    }

    #[test]
    fn openbd_invalid_json_is_permanent_error() {
        assert!(matches!(
            parse("not json", "9784774142043"),
            Err(crate::error::Error::Permanent(_))
        ));
    }
}
