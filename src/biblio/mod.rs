//! 外部の書誌 API とページから書誌を読み取る。

pub mod arxiv;
pub mod crossref;
pub mod gbooks;
pub mod ndl;
pub mod openbd;
pub mod page;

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
