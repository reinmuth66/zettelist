# zettelist 出典の登録 (計画 4a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 未登録の出典つきでメモを書くと、worker が書誌を取って slug を作り、review ブランチに出典の提案として書く。利用者は TUI のレビューで確かめ、直し、採用して `m` で main に入れる。

**Architecture:** 外部への HTTP は `Fetch` trait 1 つにまとめ (本物は `ureq`、テストは偽物)、取得元ごとの読み取り (`src/biblio/`) は文字列から `Found` を返す純粋な関数にする。`src/sources.rs` が Source の行、登録 (`register`)、手直し (`edit`) を受け持ち、取ってきた値は main の仮の Source と同じ ID で review ブランチに書く。提案の種類に `Proposal::Source` を足し、今の `list_proposals` / `decide` / `apply` と TUI のレビューに同じ形で乗せる。

**Tech Stack:** Rust、ureq 3 (`rustls` の機能を足す)、wana_kana 5、roxmltree (XML)、scraper (HTML)、unicode-normalization (アクセント記号を外す)、既存の `zettelist` ライブラリと ratatui

**Spec:** `docs/superpowers/specs/2026-12-13-zettelist-sources-design.md`。方針の元は `docs/superpowers/specs/2026-11-19-zettelist-design.md` の「出典の登録」「レビュー」「キー操作」。確認の記録は `docs/superpowers/notes/2026-12-13-sources-check.md`、API の応答の見本は `tests/fixtures/biblio/`

## Global Constraints

- LLM を使わない。外部の API は Crossref、国立国会図書館サーチ (以下 NDL)、openBD、Google Books、arXiv、ページそのものだけ
- HTTP は 1 回 10 秒で打ち切る。User-Agent は `zettelist/<Cargo の版>`。利用者のメールアドレスなどは送らない
- Google Books のキーは環境変数 `ZETTELIST_GOOGLE_BOOKS_KEY` からだけ読み、`X-Goog-Api-Key` ヘッダーで送る。URL、ログ、エラーの文、`provenance` に出さない。設定ファイルに欄を作らない
- 失敗の分け方: オフライン、タイムアウト、HTTP 5xx と 429 は `Error::Transient`。404 と「書誌がない」は `Error::Permanent`
- 出典の提案に却下はない。`d` と `A` は出典では何もしない
- slug は小文字の ASCII 英数字だけ。カナは `wana_kana` の `to_romaji` のまま (長音を落とさない: `サトウ` は `satou`)。重なれば `b`、`c` … (1 つ目に `a` は付けない)
- `provenance` は項目名から取得元への JSON のオブジェクト (文字列の項目のまま)。取得元の名前は `Crossref` `NDL` `openBD` `Google Books` `arXiv` `page` `rule` `accessed` `user`。推測で埋めたものは名前の後ろに `*`
- TUI の画面にキーの案内を出さない。キーの説明は `?` の一覧だけ。TUI の文言は英語 (今の画面に合わせる)
- 既存の CLI の標準出力、標準エラー、終了コードは、足すもの (`--register-sources` と、`--review` の出典の行) のほかは変えない
- テストは `nix develop -c cargo test`。サーバーの要るテストは `tests/common` の `TestServer`。外部の API への通信はテストで行わない (`tests/fixtures/biblio/` と偽の `Fetch`)
- 文書とメッセージは日本語 (TUI の文言を除く)、絵文字なし。commit に Claude の関与を書かない。`sed -i` と Python は使わない。リポジトリ全体の `cargo fmt` はしない

## Review Focus

1. NDL が 429 を返す (全体の同時アクセスの上限で、よく起きる) → 次の取得元で取れればそれを使い、どこにもなく 429 があったときだけジョブ全体を Transient にする (Task 4 の `ndl_429_falls_through_to_next_source`、`only_transient_failures_make_the_job_transient`)
2. 利用者が `c` で直したあとに、遅れたジョブやり直しのジョブが終わる → `user` の項目は上書きされない (Task 6 の `register_keeps_user_fields`)
3. Studio で main の同じ Source を直すか消す → `branch merge main into review` が 409 になっても、zl が review 側を直して取り込みを通す (Task 5 の `ensure_review_resolves_divergent_source`、`ensure_review_resolves_deleted_source`)
4. 洋書なのに NDL が読み (`ダイアモンド ジャレド`) を返す → 読みを使うのは ISBN が 978-4 のときだけ。洋書は `dc:creator` の読点より前 (読点がなければ最初の語) (Task 3 の `ndl_western_uses_creator_not_transcription`)
5. 漢字の著者しか取れない (Google Books の和書、日本語の Web 記事、Crossref の漢字の `family`) → slug は空、`provenance.slug` は `rule*`、採用は `Invalid` で拒まれ、TUI は理由を出す (Task 2 の `kanji_surname_gives_no_slug`、Task 8 の `adopting_source_without_slug_is_invalid`、Task 9 の `adopt_without_slug_shows_message`)

---

## File Structure

| ファイル | 役割 |
|---|---|
| `Cargo.toml` | ureq に `rustls`、`wana_kana`、`roxmltree`、`scraper`、`unicode-normalization` を足す |
| `src/http.rs` (新規) | `Fetch` trait、本物の `HttpFetch`、HTTP の状態コードから `Error` への対応 |
| `src/source_slug.rs` (新規) | 姓の ASCII 化、`<姓><年>` の組み立て、重なりの回避 |
| `src/biblio/mod.rs` (新規) | `Found`、`lookup` (ID の種類と ISBN の引く順で取得元を選ぶ) |
| `src/biblio/{crossref,arxiv,ndl,openbd,gbooks,page}.rs` (新規) | 取得元ごとの URL と、応答の文字列から `Found` を作る関数 |
| `src/sources.rs` (新規) | `SourceRow`、`Provenance`、`register`、`edit`、`provisional_ids`、`FetchState` |
| `src/omnigraph.rs` | `merge` (409 の衝突を値で返す) |
| `src/propose.rs` | `ensure_review` が Source の衝突を解いてやり直す |
| `src/queue.rs` | `Job::RegisterSource { id }`、`Queue::pending` |
| `src/notes.rs` | `Written::new_source` |
| `src/ops.rs`、`src/worker.rs`、`src/lib.rs` | ジョブを積む、実行する。`Ctx::fetch` |
| `src/cli.rs` | `--register-sources`、`--review` の出典の行 |
| `src/review.rs` | `Proposal::Source`、`list_proposals`、`decide`、`apply`、`Summary::sources` |
| `src/tui/{store,app,view,keys}.rs` | 出典の提案の表示、`a` `c` `o`、`?` の一覧 |
| `skill/` の CLI の説明 | `--register-sources` と `ZETTELIST_GOOGLE_BOOKS_KEY` を足す |

---

### Task 1: HTTP の口

**Files:**
- Modify: `Cargo.toml`
- Create: `src/http.rs`
- Modify: `src/lib.rs` (`pub mod http;`)

**Interfaces:**
- Produces:
  - `pub trait Fetch: Send + Sync { fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<String>, Error>; }`。`Ok(None)` は 404。本文は UTF-8 の文字列
  - `pub struct HttpFetch` と `HttpFetch::new() -> HttpFetch`
  - `pub(crate) fn status_error(status: u16, url_for_message: &str) -> Option<Error>`: 2xx は `None`、404 は呼ぶ側で `Ok(None)` にする (この関数は 404 に `None` を返さない。下のテストのとおり)

- [ ] **Step 1: 依存を足す**

`Cargo.toml` の ureq を `ureq = { version = "3", default-features = false, features = ["json", "rustls"] }` にし、コメントを「Ollama (平文) と外部の API (TLS) 用」に直す。`wana_kana = "5"`、`roxmltree = "0.20"`、`scraper = "0.22"`、`unicode-normalization = "0.1"` を足す (版は `cargo add` が選ぶ最新でよい)。`nix develop -c cargo build` が通ること。

- [ ] **Step 2: 失敗するテストを書く** (`src/http.rs` の `#[cfg(test)]`)

```rust
#[test]
fn statuses_map_to_errors() {
    assert!(status_error(200, "u").is_none());
    assert!(status_error(429, "u").unwrap().is_transient());
    assert!(status_error(503, "u").unwrap().is_transient());
    assert!(status_error(408, "u").unwrap().is_transient());
    assert!(matches!(status_error(404, "u"), Some(Error::Permanent(_))));
    assert!(matches!(status_error(400, "u"), Some(Error::Permanent(_))));
}

#[test]
fn messages_do_not_contain_query_strings() {
    // キーをクエリに入れることはないが、URL のクエリを文に出さない決まりを固定する
    let e = status_error(500, "https://example.com/a?key=secret").unwrap();
    assert!(!e.to_string().contains("secret"));
}
```

- [ ] **Step 3: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --lib http::`
Expected: FAIL (`status_error` がない)

- [ ] **Step 4: `src/http.rs` を書く**

`HttpFetch` は `ureq::Agent` を 1 つ持つ。`http_status_as_error(false)` にして状態コードを自分で見る。全体のタイムアウト 10 秒、`User-Agent: zettelist/{env!("CARGO_PKG_VERSION")}`。接続できない、タイムアウトは `Error::Transient`。404 は `Ok(None)`、ほかは `status_error`。エラーの文に出す URL は `?` より前だけ。

- [ ] **Step 5: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --lib http::`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock src/http.rs src/lib.rs
git commit -m "feat: Add an HTTP client with TLS for bibliographic APIs"
```

---

### Task 2: 出典の slug の規則

**Files:**
- Create: `src/source_slug.rs`
- Modify: `src/lib.rs`

**Interfaces:**
- Produces:
  - `pub fn surname_ascii(raw: &str) -> Option<String>`: カナ (ひらがなも) なら `to_romaji`、NFD にして結合文字を除き、小文字の ASCII 英数字だけを残す。残りが空なら `None`
  - `pub fn base_slug(word: &str, year: Option<i32>) -> Option<String>`: `surname_ascii(word)` と年を連結。どちらかがなければ `None`
  - `pub fn unique_slug(base: &str, taken: &HashSet<String>) -> String`: `base` が空いていればそのまま、なければ `base` + `b`、`c` … `z`、それも尽きたら `base` + `aa` から続ける

- [ ] **Step 1: 失敗するテストを書く** (`src/source_slug.rs` の `#[cfg(test)]`)

```rust
#[test]
fn kana_readings_are_romanized_without_dropping_long_vowels() {
    assert_eq!(surname_ascii("ヤマモト").as_deref(), Some("yamamoto"));
    assert_eq!(surname_ascii("サトウ").as_deref(), Some("satou"));
    assert_eq!(surname_ascii("オオノ").as_deref(), Some("oono"));
    assert_eq!(surname_ascii("シュンイチロウ").as_deref(), Some("shunichirou"));
}

#[test]
fn latin_names_are_folded_to_ascii() {
    assert_eq!(surname_ascii("Müller").as_deref(), Some("muller"));
    assert_eq!(surname_ascii("Ahrens").as_deref(), Some("ahrens"));
    assert_eq!(surname_ascii("O'Neil").as_deref(), Some("oneil"));
}

#[test]
fn kanji_surname_gives_no_slug() {
    assert_eq!(surname_ascii("山本"), None);
    assert_eq!(base_slug("山本", Some(2010)), None);
}

#[test]
fn base_slug_needs_both_name_and_year() {
    assert_eq!(base_slug("Ahrens", Some(2017)).as_deref(), Some("ahrens2017"));
    assert_eq!(base_slug("Ahrens", None), None);
}

#[test]
fn unique_slug_appends_b_then_c() {
    let mut taken = HashSet::new();
    assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017");
    taken.insert("ahrens2017".to_string());
    assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017b");
    taken.insert("ahrens2017b".to_string());
    assert_eq!(unique_slug("ahrens2017", &taken), "ahrens2017c");
}
```

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --lib source_slug::`
Expected: FAIL

- [ ] **Step 3: 関数を書く**

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --lib source_slug::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/source_slug.rs src/lib.rs
git commit -m "feat: Build source slugs from surnames and years"
```

---

### Task 3: 取得元ごとの読み取り

**Files:**
- Create: `src/biblio/mod.rs` (`Found` と下位モジュールの宣言だけ。`lookup` は Task 4)
- Create: `src/biblio/crossref.rs`、`arxiv.rs`、`ndl.rs`、`openbd.rs`、`gbooks.rs`、`page.rs`
- Test: 各ファイルの `#[cfg(test)]` で `include_str!("../../tests/fixtures/biblio/<名前>")`

**Interfaces:**
- Produces:

```rust
/// 1 つの取得元から読めた書誌。値のない項目は None。
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub from: &'static str,          // "Crossref" "NDL" "openBD" "Google Books" "arXiv" "page"
    pub title: String,
    pub author: Option<String>,      // 表示用。著者を "; " でつなぐ
    pub surname: Option<String>,     // slug 用の第一著者の姓 (カナかラテン文字のまま。ASCII 化は source_slug)
    pub year: Option<i32>,
    pub kind: &'static str,          // "book" "paper" "article" "video" "talk" "other"
    pub url: Option<String>,
    pub site: Option<String>,        // Web 記事のサイト名 (og:site_name、なければホスト名)
}
```

- 各モジュール: `pub fn url(..) -> String` (ISBN、DOI、arXiv ID、ページの URL から問い合わせ先を作る) と `pub fn parse(body: &str, ..) -> Result<Option<Found>, Error>` (`Ok(None)` は「その取得元に書誌がない」、読めない応答は `Error::Permanent`)。`ndl::parse` と `openbd::parse` は ISBN を受け取り、978-4 のときだけ読みを姓に使う。`page::parse(body, page_url)`

- [ ] **Step 1: 失敗するテストを書く** (値は `tests/fixtures/biblio/` の中身から)

```rust
// crossref.rs
#[test]
fn crossref_reads_first_author_family_and_issued_year() {
    let f = parse(include_str!("../../tests/fixtures/biblio/crossref_work.json")).unwrap().unwrap();
    assert_eq!(f.title, "Guidelines for Human-AI Interaction");
    assert_eq!(f.surname.as_deref(), Some("Amershi"));
    assert_eq!(f.year, Some(2019));
    assert_eq!(f.kind, "paper"); // proceedings-article
    assert_eq!(f.from, "Crossref");
}
// arxiv.rs
#[test]
fn arxiv_reads_entry_title_last_word_of_first_author_and_year() {
    let f = parse(include_str!("../../tests/fixtures/biblio/arxiv_1706.03762.xml")).unwrap().unwrap();
    assert_eq!(f.title, "Attention Is All You Need");
    assert_eq!(f.surname.as_deref(), Some("Vaswani"));
    assert_eq!(f.year, Some(2017));
    assert_eq!(f.kind, "paper");
}
// ndl.rs
#[test]
fn ndl_japanese_book_uses_transcription_for_surname() {
    let f = parse(include_str!("../../tests/fixtures/biblio/ndl_9784774142043.xml"), "9784774142043").unwrap().unwrap();
    assert_eq!(f.title, "Webを支える技術 : HTTP、URI、HTML、そしてREST");
    assert_eq!(f.surname.as_deref(), Some("ヤマモト"));
    assert_eq!(f.year, Some(2010)); // "2010.5"
    assert_eq!(f.author.as_deref(), Some("山本, 陽平")); // 生年 ", 1975-" を落とす
}
#[test]
fn ndl_western_uses_creator_not_transcription() {
    let f = parse(include_str!("../../tests/fixtures/biblio/ndl_9780393354324.xml"), "9780393354324").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("Diamond")); // "Diamond Jared" (読点なし) の最初の語
    assert_eq!(f.year, Some(2017));
}
#[test]
fn ndl_reads_c_prefixed_year_and_comma_names() {
    let f = parse(include_str!("../../tests/fixtures/biblio/ndl_9780135957059.xml"), "9780135957059").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("Thomas"));
    assert_eq!(f.year, Some(2020)); // "c2020"
}
#[test]
fn ndl_without_items_is_none() {
    assert_eq!(parse(include_str!("../../tests/fixtures/biblio/ndl_missing.xml"), "9781718501850").unwrap(), None);
}
// openbd.rs
#[test]
fn openbd_uses_collationkey_reading() {
    let f = parse(include_str!("../../tests/fixtures/biblio/openbd_9784774142043.json"), "9784774142043").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("ヤマモト"));
    assert_eq!(f.year, Some(2010)); // summary.pubdate "201005"
    assert_eq!(f.kind, "book");
}
#[test]
fn openbd_null_is_none() {
    assert_eq!(parse(include_str!("../../tests/fixtures/biblio/openbd_missing.json"), "9781718501850").unwrap(), None);
}
// gbooks.rs
#[test]
fn gbooks_reads_last_word_of_first_author() {
    let f = parse(include_str!("../../tests/fixtures/biblio/gbooks_9781718501850.json")).unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("Gjengset"));
    assert_eq!(f.year, Some(2021));
    assert_eq!(f.kind, "book");
}
#[test]
fn gbooks_without_items_is_none() {
    assert_eq!(parse(include_str!("../../tests/fixtures/biblio/gbooks_missing.json")).unwrap(), None);
}
// page.rs
#[test]
fn page_prefers_citation_tags() {
    let f = parse(include_str!("../../tests/fixtures/biblio/page_citation.html"), "https://arxiv.org/abs/1706.03762").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("Vaswani")); // "Vaswani, Ashish" の読点より前
    assert_eq!(f.year, Some(2017));
}
#[test]
fn page_reads_json_ld_author_and_date() {
    let f = parse(include_str!("../../tests/fixtures/biblio/page_jsonld.html"), "https://speakerdeck.com/x/y").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("Maganuma"));
    assert_eq!(f.year, Some(2026));
    assert_eq!(f.kind, "talk");
    assert_eq!(f.site.as_deref(), Some("Speaker Deck"));
}
#[test]
fn page_with_only_og_title_has_no_author_or_year() {
    let f = parse(include_str!("../../tests/fixtures/biblio/page_og_only.html"), "https://blog.rust-lang.org/2026/11/27/Rust-1.100.1/").unwrap().unwrap();
    assert_eq!(f.title, "Announcing Rust 1.100.1 | Rust Blog");
    assert_eq!((f.surname, f.year), (None, None));
    assert_eq!(f.site.as_deref(), Some("blog.rust-lang.org"));
    assert_eq!(f.kind, "article");
}
#[test]
fn page_japanese_author_keeps_kanji() {
    let f = parse(include_str!("../../tests/fixtures/biblio/page_japanese_author.html"), "https://zenn.dev/a/b").unwrap().unwrap();
    assert_eq!(f.surname.as_deref(), Some("山田太郎"));
    assert_eq!(f.year, Some(2025));
}
#[test]
fn page_without_title_is_none() {
    assert_eq!(parse(include_str!("../../tests/fixtures/biblio/page_none.html"), "https://example.com/").unwrap(), None);
}
#[test]
fn youtube_is_video() {
    assert_eq!(kind_for_host("www.youtube.com"), "video");
    assert_eq!(kind_for_host("youtu.be"), "video");
    assert_eq!(kind_for_host("speakerdeck.com"), "talk");
    assert_eq!(kind_for_host("example.com"), "article");
}
```

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --lib biblio::`
Expected: FAIL

- [ ] **Step 3: 読み取りを書く**

- 要素名は接頭辞に頼らず、roxmltree の名前空間つきの名前 (`tag_name().name()`) で読む (NDL の `totalResults` には接頭辞のない形もあるため)。NDL は最初の `item` だけを使う
- Crossref の `type` から `kind`: `journal-article` `proceedings-article` `posted-content` `report` `dissertation` は `paper`、`book` `monograph` `edited-book` `reference-book` `book-chapter` は `book`、それ以外は `other`。年は `issued.date-parts[0][0]`、なければ `published`
- 年は、文字列の最初の 4 桁の数字の並び (`2010.5`、`c2020`、`201005`、`2021-12-21`、`2017/06/12`)
- ページ: 題は `citation_title`、`og:title`、`<title>` の順。著者は `citation_author`、JSON-LD の `author` (オブジェクトでも配列でも、`name` を読む)、`meta[name=author]` の順。日付は `citation_date` / `citation_publication_date`、JSON-LD の `datePublished`、`article:published_time`、`<time datetime>` の順。著者が `姓, 名` なら読点より前、そうでなければ最後の語を姓にする。ただし ASCII の文字を含まない名前 (漢字) はそのまま姓にする (ASCII 化で `None` になり slug は空になる)。`kind` はホストの表 (YouTube と youtu.be は `video`、speakerdeck.com は `talk`、ほかは `article`)

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --lib biblio::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/biblio src/lib.rs
git commit -m "feat: Read bibliographic records from Crossref, NDL, openBD, Google Books, arXiv, and pages"
```

---

### Task 4: 取得元の選び方 (`lookup`)

**Files:**
- Modify: `src/biblio/mod.rs`

**Interfaces:**
- Consumes: Task 1 の `Fetch`、Task 3 の各 `url` と `parse`
- Produces:
  - `pub const GOOGLE_BOOKS_KEY_ENV: &str = "ZETTELIST_GOOGLE_BOOKS_KEY";`
  - `pub fn google_books_key() -> Option<String>` (環境変数が空でなければ)
  - `pub fn lookup(fetch: &dyn Fetch, id: &str, google_key: Option<&str>) -> Result<Found, Error>`: `id` は `doi:` `arxiv:` `isbn:` `url:` で始まる Source の ID。書誌がなければ `Error::Permanent("no bibliographic record for <id>")`

- [ ] **Step 1: 失敗するテストを書く** (偽の `Fetch` は URL の部分一致で応答を返し、呼ばれた URL とヘッダーを覚える)

```rust
#[test]
fn japanese_isbn_tries_ndl_then_openbd_then_google() { /* NDL 0 件、openBD あり → from == "openBD"。Google は呼ばれない */ }
#[test]
fn western_isbn_tries_google_then_ndl() { /* Google あり → from == "Google Books"、NDL は呼ばれない */ }
#[test]
fn without_key_google_books_is_skipped() { /* key None、洋書 → Google の URL は呼ばれず NDL を引く */ }
#[test]
fn google_key_is_sent_as_header_not_in_url() { /* 呼ばれた URL に key が含まれず、ヘッダー ("X-Goog-Api-Key", key) がある */ }
#[test]
fn ndl_429_falls_through_to_next_source() { /* 和書: NDL が Transient、openBD あり → Ok(from == "openBD") */ }
#[test]
fn only_transient_failures_make_the_job_transient() {
    /* 和書: NDL が Transient、openBD は None、Google は None → Err(Transient)
       和書: NDL も openBD も Google も None → Err(Permanent) */
}
#[test]
fn doi_arxiv_and_url_use_their_own_source() { /* doi: → Crossref の URL、arxiv: → export.arxiv.org、url: → その URL */ }
```

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --lib biblio::tests`
Expected: FAIL

- [ ] **Step 3: `lookup` を書く**

ISBN の引く順 (spec の「ISBN の取得元」): 978-4 は NDL、openBD、Google Books。それ以外は Google Books、NDL。Google Books はキーがあるときだけ。最初に `Some` を返した取得元を使う (項目は混ぜない)。

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --lib biblio::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/biblio/mod.rs
git commit -m "feat: Choose bibliographic sources by identifier and ISBN group"
```

---

### Task 5: main の取り込みで Source の衝突を解く

**Files:**
- Modify: `src/omnigraph.rs`
- Modify: `src/propose.rs:28-36` (`ensure_review`)
- Test: `tests/omnigraph.rs` (または `tests/propose.rs`)

**Interfaces:**
- Produces:
  - `pub struct MergeConflict { pub type_name: String, pub entity_id: String, pub kind: String }`
  - `pub fn merge(&self, from: &str, into: &str) -> Result<Vec<MergeConflict>, Error>`: 通れば `Ok(vec![])`。409 で `code` が `conflict` なら、出力の `merge_conflicts` を `Ok(conflicts)` で返す (何も変わっていない)。ほかの失敗は今の `classify` どおり
  - `ensure_review` の振る舞い: 取り込みの結果に `type_name == "Source"` の衝突があれば、`divergent_update` は main の Source の行を review に `load` し、`delete_vs_update` は review からその Source を指す Literature とその Source を消して、取り込みをもう一度だけ流す。Source 以外の衝突か、2 回目も衝突したら `Error::Permanent` (衝突の中身を文に入れる)

- [ ] **Step 1: 失敗するテストを書く** (`TestServer` で、`docs/superpowers/notes/2026-12-13-sources-check.md` の 5a と 5d を再現する)

```rust
#[test]
fn ensure_review_resolves_divergent_source() {
    // main に仮の Source isbn:4 と Literature を入れ、ensure_review で review を作る
    // review で isbn:4 の slug を "review2022"、main で "main2022" に書き換える
    // ensure_review が Ok で、review の isbn:4 の slug が "main2022"
}

#[test]
fn ensure_review_resolves_deleted_source() {
    // main に isbn:6 と Literature l7、review を作り、review で isbn:6 を書き換え
    // main で l7 と isbn:6 を消す
    // ensure_review が Ok で、review に isbn:6 も l7 もない
}

#[test]
fn merge_returns_conflicts_as_values() {
    // 上の 5a の状態で og.merge("main", "review") が Ok で、
    // 1 件 { type_name: "Source", entity_id: "isbn:4", kind: "divergent_update" }
}
```

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --test omnigraph ensure_review_resolves`
Expected: FAIL (今は `Error::Permanent("merge conflicts: ...")`)

- [ ] **Step 3: `merge` と `ensure_review` を直す**

`run` が失敗の出力を捨てずに返せるよう、内部の関数を分ける (`run_raw` など)。`statement("branch merge ...")` の今の呼び出し元のうち、`apply` の手順 5 (`review into main`) は今のままでよい (main 側の書き換えは手順 1 の `ensure_review` で解いてあるため)。

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --test omnigraph && nix develop -c cargo test --test propose && nix develop -c cargo test --test review`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/omnigraph.rs src/propose.rs tests/omnigraph.rs
git commit -m "feat: Resolve source conflicts when bringing main into review"
```

---

### Task 6: 出典の登録のジョブ

**Files:**
- Create: `src/sources.rs`
- Modify: `src/queue.rs` (`Job::RegisterSource`、`Job::name` は `"register_source"`、`Queue::pending`)
- Modify: `src/notes.rs` (`Written::new_source`)
- Modify: `src/ops.rs:52-74` (`write_with`)、`src/worker.rs:21-44` (`execute`)
- Modify: `src/lib.rs` (`Ctx::fetch: Box<dyn Fetch>`、`from_env` は `HttpFetch::new()`)
- Modify: `src/tui/view.rs:750-765` (失敗の一覧の 1 行の説明に `RegisterSource { id } => id.clone()`)
- Test: `tests/sources.rs` (新規、`TestServer` と偽の `Fetch`)

**Interfaces:**
- Consumes: Task 2 の `base_slug` `unique_slug` `surname_ascii`、Task 4 の `lookup` `google_books_key`、Task 5 の `ensure_review`
- Produces:

```rust
// src/sources.rs
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SourceRow {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub author: Option<String>,
    pub year: Option<i32>,
    pub kind: String,
    pub url: Option<String>,
    pub input: String,
    pub provenance: String,       // JSON の文字列。読み書きは Provenance で
    pub accessed: Option<String>, // "YYYY-MM-DD"
}
pub type Provenance = BTreeMap<String, String>;
impl SourceRow {
    pub fn provenance(&self) -> Provenance;           // 読めなければ空
    pub fn set_provenance(&mut self, p: &Provenance);
    pub fn line(&self) -> serde_json::Value;          // {"type":"Source","data":{...}} (None の項目は出さない)
}
pub fn read(og: &Omnigraph, branch: &str, id: &str) -> Result<Option<SourceRow>, Error>;
pub fn read_all(og: &Omnigraph, branch: &str) -> Result<Vec<SourceRow>, Error>;
/// main の Source を取得した書誌で埋め、review に書く。呼ぶ側が review.lock を持つ。
pub fn register(og: &Omnigraph, fetch: &dyn Fetch, google_key: Option<&str>, id: &str, today: NaiveDate) -> Result<(), Error>;
/// main で slug が空の Source の ID。
pub fn provisional_ids(og: &Omnigraph) -> Result<Vec<String>, Error>;

// src/notes.rs
pub struct Written { pub slug: String, pub kind: NoteKind, pub new_source: Option<String> } // 仮の Source を新しく作ったときだけ Some(id)

// src/queue.rs
Job::RegisterSource { id: String }
pub fn pending(&self) -> Result<Vec<Entry>, Error>;
```

- [ ] **Step 1: 失敗するテストを書く** (`tests/sources.rs`)

```rust
#[test]
fn writing_with_a_new_source_queues_registration() {
    // ops::write_with で isbn の出典つきのメモを書く → 待ち行列に RegisterSource { id: "isbn:9784774142043" }
    // 同じ出典でもう 1 件書く → RegisterSource は増えない (new_source が None)
}

#[test]
fn register_writes_fetched_record_to_review_only() {
    // main に仮の Source isbn:9784774142043 (fixtures の NDL を返す偽の Fetch)
    // register → review の行: title "Webを支える技術 : HTTP、URI、HTML、そしてREST"、slug "yamamoto2010"、kind "book"、
    //   provenance {"title":"NDL","author":"NDL","year":"NDL","kind":"rule","slug":"rule"}
    // main の行は仮のまま (slug "")
}

#[test]
fn register_skips_already_registered() { /* main の slug が空でなければ、Fetch を呼ばずに Ok */ }

#[test]
fn register_keeps_user_fields() {
    // review の行に slug "mine2010"、provenance {"slug":"user"} を書いておく
    // register → slug は "mine2010"、provenance.slug は "user" のまま。ほかの項目は取得した値
}

#[test]
fn register_avoids_slugs_used_on_main_and_review() {
    // main に slug "yamamoto2010" の別の Source、review に "yamamoto2010b" の別の Source
    // register → "yamamoto2010c"
}

#[test]
fn article_without_author_uses_site_and_accessed_year() {
    // url: の Source に page_og_only.html。today = 2026-12-13
    // slug "blogrustlangorg2026"、year 2026、accessed "2026-12-13"、
    // provenance.year "accessed*"、provenance.slug "rule*"
}

#[test]
fn kanji_author_leaves_slug_empty_with_mark() {
    // url: の Source に page_japanese_author.html → slug ""、provenance.slug "rule*"
}

#[test]
fn not_found_is_permanent() { /* どの取得元も None → Err(Permanent)、review は変わらない */ }
```

ほかに `src/queue.rs` の単体テスト `pending_lists_queued_jobs` (2 件積むと 2 件、積んだ順)。

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --test sources`
Expected: FAIL

- [ ] **Step 3: 書く**

- `register` の流れは spec の「worker の `RegisterSource`」の 1〜6。ensure_review の前に `review.lock` を取るのは呼ぶ側 (worker の `execute` で `lock_review(&ctx.paths.review_lock())` を取ってから呼ぶ。`Promote` と同じ)
- slug: `Found.surname` があれば `base_slug(surname, year)`。著者がなく `kind == "article"` なら `base_slug(site, year)`。年がない Web 記事は `today` の年を使い、`provenance.year` を `accessed*` にする。slug が作れなければ空にして `provenance.slug` を `rule*`。年を推測で埋めて作った slug も `rule*`
- `kind` の取得元は Crossref の対応表とホストの表なら `rule`、本と arXiv の固定値も `rule`
- `url:` の Source は `accessed` に `today`、`url` に元の URL を入れる。`doi:` は `https://doi.org/<DOI>`、`arxiv:` は `https://arxiv.org/abs/<ID>` を `url` に入れる
- `user` の項目は review の行の値を残す (spec の手順 5)
- `ops::write_with` と `worker::execute` の `WriteNote` は、`written.new_source` があれば `Job::RegisterSource` を積む (積むのに失敗しても今の Embed と同じく警告か Transient)
- `worker::execute` の `RegisterSource` は、`review.lock` を取ってから `sources::register(&ctx.og, ctx.fetch.as_ref(), google_books_key().as_deref(), id, Local::now().date_naive())`

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test`
Expected: PASS (既存のテストも)

- [ ] **Step 5: Commit**

```bash
git add src/sources.rs src/queue.rs src/notes.rs src/ops.rs src/worker.rs src/lib.rs src/tui/view.rs tests/sources.rs
git commit -m "feat: Register sources in the background and propose them on review"
```

---

### Task 7: `zl --register-sources`

**Files:**
- Modify: `src/ops.rs`、`src/cli.rs`
- Test: `tests/cli_agent.rs`

**Interfaces:**
- Consumes: Task 6 の `provisional_ids`、`Queue::pending`、`Queue::failed`
- Produces: `pub fn register_sources(ctx: &Ctx) -> Result<Done<usize>, Error>` (積んだ件数。worker を起動する)

- [ ] **Step 1: 失敗するテストを書く**

```rust
#[test]
fn register_sources_queues_each_provisional_source_once() {
    // 仮の Source を 2 件作る (出典つきのメモを 2 件。書き込みが積んだ RegisterSource は消しておく)
    // `zl --register-sources --json` → {"queued": 2}、待ち行列に RegisterSource が 2 件
    // もう一度 → {"queued": 0}
    // 1 件を失敗の一覧に移してから → それも積まない
}
```

人向けの出力は `Queued 2 source registrations`。0 件なら `No sources to register`。

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --test cli_agent register_sources`
Expected: FAIL

- [ ] **Step 3: 書く**

clap の `ArgGroup` と `conflicts_with_all` の並びに `register_sources` を足す (`--reembed` と同じ扱い)。

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test --test cli_agent`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/ops.rs src/cli.rs tests/cli_agent.rs
git commit -m "feat: Add --register-sources to queue registration for provisional sources"
```

---

### Task 8: 出典の提案 (一覧、判断、マージ)

**Files:**
- Modify: `src/review.rs`
- Modify: `src/sources.rs` (`edit`、`FetchState`、`fetch_states`)
- Modify: `src/cli.rs:470-520` (`--review` の出典の行)
- Test: `tests/review.rs`

**Interfaces:**
- Consumes: Task 6 の `SourceRow`、`read`、`read_all`、`unique_slug`
- Produces:

```rust
// src/review.rs
Proposal::Source { row: SourceRow, changed: bool } // key は "source:<id>"。changed は review の値が main と違うか
pub struct Summary { pub links: usize, pub hubs: usize, pub sources: usize } // message は "merge: sources 1, links 2" の順

// src/sources.rs
pub enum Field { Title, Author, Year, Slug }
/// review の Source の 1 項目を直し、取得元を user にする。review.lock を自分で取る。
pub fn edit(og: &Omnigraph, lock_path: &Path, id: &str, field: Field, value: &str) -> Result<(), Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchState { Fetching, Failed, NotFetched }
/// 変わっていない (changed == false) 出典の提案ごとの状態。待ち行列にあれば Fetching、失敗の一覧にあれば Failed。
pub fn fetch_states(queue: &Queue) -> Result<HashMap<String, FetchState>, Error>; // 鍵は Source の ID。どちらにもない ID は入らない (= NotFetched)
```

- [ ] **Step 1: 失敗するテストを書く** (`tests/review.rs`)

```rust
#[test]
fn source_proposals_come_first_and_include_provisional_ones() {
    // 仮の Source A (review に取得済みの値)、仮の Source B (review に何もない)、リンクの提案 1 件
    // list_proposals → [Source A (changed true), Source B (changed false), Link]
}

#[test]
fn adopting_source_without_slug_is_invalid() {
    // Source B (slug "") を decide で Adopt → Err(Invalid)。review.json は変わらない
}

#[test]
fn rejecting_source_is_invalid() {
    // Source A を decide で Reject → Err(Invalid)。CLI の `--reject source:...` も同じ
}

#[test]
fn apply_merges_adopted_sources_and_keeps_undecided_ones_on_review() {
    // Source A を採用、Source C (取得済み) は未判断
    // apply → main の A は取得した値、C は仮のまま。review の C は取得した値のまま (書き戻し)
    // Summary { sources: 1, .. }、message "merge: sources 1"
}

#[test]
fn edit_sets_field_and_marks_user() {
    // edit(Slug, "suzuki2019") → review の slug "suzuki2019"、provenance.slug "user"
    // edit(Year, "20x9") → Err(Invalid)
    // 別の Source が main で "taken2019" → edit(Slug, "taken2019") → Err(Invalid)
    // edit(Slug, "Bad Slug") → Err(Invalid) (小文字の ASCII 英数字だけ)
    // review に行がない仮の Source (B) への edit → main の行を元に review に書く
}

#[test]
fn source_deleted_on_main_drops_its_proposal_and_decision() {
    // 採用した Source を main で (Literature ごと) 消してから apply → Ok、判断は捨てられる
}
```

`src/sources.rs` の単体テスト `fetch_states_reads_pending_and_failed`。`tests/cli_agent.rs` に `review_lists_source_proposals` (`--review --json` に `{"key":"source:isbn:...","type":"source","slug":...,"title":...}`、人向けの行は `source:<id>  <slug か (no slug)>  <title>`)。

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --test review source`
Expected: FAIL

- [ ] **Step 3: 書く**

spec の「出典の提案」と「`apply` (`m`) の変更」のとおり。
- 手順 3 の「review から消す」は、`changed` の出典なら main の行を review に `load` する。`changed == false` のものは何もしない
- 手順 6 の書き戻しも `changed` のものだけ
- `endpoints_exist` にあたる確認: main に同じ ID の Source があること
- `decide` は、Source の提案で `Adopt` かつ slug が空なら `Invalid("set a slug before adopting")`、`Reject` なら `Invalid("sources cannot be rejected")`
- `edit` は、`ensure_review` のあと review の行 (なければ main の行) に値を入れて `load`。`Slug` は `unique_slug` を使わず、main と review の他の Source と重なれば `Invalid`

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/review.rs src/sources.rs src/cli.rs tests/review.rs tests/cli_agent.rs
git commit -m "feat: Review, edit, and merge source proposals"
```

---

### Task 9: TUI の出典のレビュー

**Files:**
- Modify: `src/tui/store.rs` (trait、`CtxStore`、`FakeStore`)
- Modify: `src/tui/app.rs`、`src/tui/view.rs`
- Test: 各ファイルの `#[cfg(test)]`

**Interfaces:**
- Consumes: Task 8 の `Proposal::Source`、`Field`、`edit`、`FetchState`、`fetch_states`、`source_ref::source_url`
- Produces:
  - `Store::edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error>`
  - `Store::fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error>` (提案を読み直すときに一緒に呼ぶ)
  - `App::review_counts() -> (usize, usize, usize)` (links, hubs, sources)。見出しは `review N  (links L / hub H / source S)`

- [ ] **Step 1: 失敗するテストを書く** (`FakeStore` に出典の提案を入れて)

```rust
#[test]
fn source_proposal_shows_fields_with_their_origin() {
    // TestBackend に描く → "isbn:9784774142043"、"title"、"(NDL)"、"slug"、"(rule *)" が出る。"[a]" や "[o]" は出ない
}
#[test]
fn unchanged_source_shows_fetch_state() { /* FetchState::Failed → "fetch failed"、Fetching → "fetching"、なし → "not fetched" */ }
#[test]
fn adopt_without_slug_shows_message() { /* slug "" の出典で a → decide は呼ばれず、画面の下に "Set a slug before adopting (c)" */ }
#[test]
fn reject_and_reason_do_nothing_on_source() { /* d と A → decide も入力欄もなし、メッセージもなし */ }
#[test]
fn change_on_source_picks_field_then_edits() {
    // c → 項目の一覧 (title, author, year, slug)。slug を選んで Enter → 入力欄 (今の値が入っている)
    // 入力して Enter → edit_source(id, Field::Slug, 値) が呼ばれ、提案を読み直す
    // edit_source が Invalid → 入力欄を閉じずに理由を画面の下に出す
}
#[test]
fn open_source_on_review_opens_source_url() { /* o → source_url(id) を開く要求 (今の inbox の o と同じ経路) */ }
#[test]
fn help_on_source_proposal_lists_source_keys() { /* ? → a, c, o, n, N, u, Ctrl-r, m, Esc が出て、A と d は出ない */ }
```

- [ ] **Step 2: 実行して失敗を確かめる**

Run: `nix develop -c cargo test --lib tui::`
Expected: FAIL

- [ ] **Step 3: 書く**

- 出典の画面は spec の「TUI の出典の画面」の図。各行は `項目名  値  (取得元)`、取得元に `*` があれば `(rule *)` の形。`changed == false` なら値の代わりに 1 行で状態 (`fetching` / `fetch failed` / `not fetched`)
- 項目の一覧は今の `HubPicker` と同じ作り (`SourceFieldPicker`)。入力欄は `LineInput`
- `?` の一覧は、カーソルの提案の種類で出すキーを変える (今の Link と Hub の分け方に合わせる)

- [ ] **Step 4: 実行して通ることを確かめる**

Run: `nix develop -c cargo test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/tui
git commit -m "feat: Review and edit source proposals in the TUI"
```

---

### Task 10: 説明と仕上げの確認

**Files:**
- Modify: `skill/SKILL.md` (「ふだんは使わない操作」に `--register-sources`、レビューの節に出典の提案の鍵 `source:<id>` と「却下できない」、`ZETTELIST_GOOGLE_BOOKS_KEY`)
- Modify: `docs/superpowers/specs/2026-11-19-zettelist-design.md` の「builder に任せること」に、計画 4a で決めたもの (Crossref の対応表、ホストの表、ページの読み方) を 1 行ずつ

- [ ] **Step 1: 説明を書く**

skill の文書にある既存のオプションの書き方に合わせる。

- [ ] **Step 2: 全体を確かめる**

Run: `nix develop -c cargo test && nix develop -c cargo clippy --all-targets -- -D warnings && nix build`
Expected: すべて通る

- [ ] **Step 3: 本物の API で 1 回だけ確かめる** (手で。テストには入れない)

手元の `TestServer` と同じ手順の使い捨てのサーバー (`spike/check4.sh` の立て方) で、`zl -s 9784774142043 "メモ"`、`zl -s 10.1145/3290605.3300233 "メモ"`、`zl -s https://arxiv.org/abs/1706.03762 "メモ"` を書き、`zl --worker` のあと `zl --review` に 3 件の出典の提案が出て、slug が `yamamoto2010`、`amershi2019`、`vaswani2017` になることを確かめる。結果を `docs/superpowers/notes/2026-12-13-sources-check.md` の末尾に足す。

- [ ] **Step 4: Commit**

```bash
git add skill docs
git commit -m "docs: Describe source registration"
```
