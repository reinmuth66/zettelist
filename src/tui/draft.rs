/// 昇格用の `$EDITOR` の初期内容を返す。前の保存に失敗して残した本文がなければ空。
pub fn build(initial_body: Option<&str>) -> String {
    initial_body.unwrap_or("").to_string()
}

/// エディタで編集された中身から本文を取り出す。空白のみなら `None`。
pub fn parse(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_returns_empty_without_initial_body() {
        assert_eq!(build(None), "");
    }

    #[test]
    fn build_returns_initial_body_only() {
        assert_eq!(build(Some("残した本文")), "残した本文");
    }

    #[test]
    fn parse_keeps_hash_and_marker_lines() {
        let text = "# 見出し\n本文\n\n# ---- everything below this line is removed on save ----\n# x";
        assert_eq!(parse(text).as_deref(), Some(text));
    }

    #[test]
    fn parse_trims_and_cancels_when_blank() {
        assert_eq!(parse("  本文のみ\n2行目  ").as_deref(), Some("本文のみ\n2行目"));
        assert_eq!(parse("   \n\t  "), None);
        assert_eq!(parse(""), None);
    }
}
