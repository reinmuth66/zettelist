use std::collections::HashSet;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;
use wana_kana::ConvertJapanese;

/// 姓の文字列を ASCII 小文字英数字に正規化する。
/// カナ (ひらがな・カタカナ) はローマ字に変換し、Unicode NFD 正規化で結合文字を除いた後、
/// ASCII でない文字 (漢字など) が 1 つでも残れば `None` を返す。
/// 空白や ASCII 記号は除き、小文字の ASCII 英数字だけを残す。結果が空なら `None`。
pub fn surname_ascii(raw: &str) -> Option<String> {
    let romanized = raw.to_romaji();
    let mut out = String::new();
    for c in romanized.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        if !c.is_ascii() {
            return None;
        }
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// 姓と年から出典 slug のベース (`<surname><year>`) を組み立てる。
pub fn base_slug(word: &str, year: Option<i32>) -> Option<String> {
    let surname = surname_ascii(word)?;
    let year = year?;
    Some(format!("{surname}{year}"))
}

/// `taken` と重複しない slug を返す。
/// `base` が空いていればそのまま、なければ `b`..=`z`、それも尽きたら `aa`.. を末尾に付ける。
pub fn unique_slug(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    for ch in 'b'..='z' {
        let candidate = format!("{base}{ch}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    let mut suffix = vec![b'a', b'a'];
    loop {
        let suffix_str = std::str::from_utf8(&suffix).expect("ascii");
        let candidate = format!("{base}{suffix_str}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        let mut i = suffix.len();
        while i > 0 {
            i -= 1;
            if suffix[i] < b'z' {
                suffix[i] += 1;
                break;
            }
            suffix[i] = b'a';
            if i == 0 {
                suffix.insert(0, b'a');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_readings_are_romanized_without_dropping_long_vowels() {
        assert_eq!(surname_ascii("ヤマモト").as_deref(), Some("yamamoto"));
        assert_eq!(surname_ascii("サトウ").as_deref(), Some("satou"));
        assert_eq!(surname_ascii("オオノ").as_deref(), Some("oono"));
        assert_eq!(surname_ascii("シュンイチロウ").as_deref(), Some("shunichirou"));
        assert_eq!(surname_ascii("やまもと").as_deref(), Some("yamamoto"));
    }

    #[test]
    fn latin_names_are_folded_to_ascii() {
        assert_eq!(surname_ascii("Müller").as_deref(), Some("muller"));
        assert_eq!(surname_ascii("Ahrens").as_deref(), Some("ahrens"));
        assert_eq!(surname_ascii("O'Neil").as_deref(), Some("oneil"));
    }

    #[test]
    fn kanji_or_empty_surname_gives_no_slug() {
        assert_eq!(surname_ascii("山本"), None);
        assert_eq!(surname_ascii("ここなのAI大学"), None);
        assert_eq!(surname_ascii(""), None);
        assert_eq!(surname_ascii("---"), None);
        assert_eq!(base_slug("山本", Some(2010)), None);
    }

    #[test]
    fn spaces_in_channel_name_are_dropped() {
        assert_eq!(surname_ascii("Rick Astley").as_deref(), Some("rickastley"));
    }

    #[test]
    fn base_slug_needs_both_name_and_year() {
        assert_eq!(base_slug("Ahrens", Some(2017)).as_deref(), Some("ahrens2017"));
        assert_eq!(base_slug("Ahrens", None), None);
    }

    #[test]
    fn unique_slug_appends_b_then_c_and_rolls_to_aa() {
        let mut taken = HashSet::new();
        assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017");
        taken.insert("ahrens2017".to_string());
        assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017b");
        taken.insert("ahrens2017b".to_string());
        assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017c");

        for ch in 'c'..='z' {
            taken.insert(format!("ahrens2017{ch}"));
        }
        assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017aa");
        taken.insert("ahrens2017aa".to_string());
        assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017ab");
    }
}
