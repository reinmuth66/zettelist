# 計画 4a の確認 (2026-12-13)

設計書 `docs/superpowers/specs/2026-12-13-zettelist-sources-design.md` の不確定事項を、設計の承認の前に確かめた結果。

## Omnigraph (0.18.0)

手順は `spike/check4.sh` (使い捨ての空のグラフとサーバーを 127.0.0.1:8091 に立てる。運用のサーバーには触れない)。出力は `spike/check4.out` (git には入れない)。

| 確認 | 結果 |
|---|---|
| 1. review で Source の項目を `load --mode merge` で書き換え、review を main にマージする | main の値が変わる。Cites はそのまま。`branch diff` には `op: update` と、全項目の `before` / `after` が出る |
| 2. review で書き換えたあと、main と同じ値に書き戻す | `branch diff` の `changes` が空になる。マージしても main は変わらない |
| 3. review で書き換えたあと、main で同じ Source を指す Literature と Cites が増え、`branch merge main into review` する | review の書き換えは残り、新しい Cites も入る |
| 4. 3 のあとで review を main にマージする | 衝突しない。main に review の値が入る |
| 5a. review と main の両方で同じ Source を書き換え、どちらの向きでマージしても | 409 `conflict`。`merge_conflicts` に `{"entity_kind":"node","type_name":"Source","entity_id":"isbn:4","kind":"divergent_update"}`。何も変わらない (`effects: none`) |
| 5c. 5a の review 側を、main と同じ値に書き戻す | 衝突が解け、両方向のマージが通る |
| 5d. review で書き換えた Source を、main で (その Literature ごと) 消し、`branch merge main into review` する | 409 `conflict`、`kind: delete_vs_update` |
| 5d の続き. review からも同じ Source と Literature を消す | 衝突が解け、マージが通る |

分かったこと: zl が main の取り込み (`ensure_review`) で 409 の `merge_conflicts` を受けたら、`type_name: Source` のものを `divergent_update` なら main の値で review を書き戻し、`delete_vs_update` なら review から消して、やり直せばよい。

## 外部の API (キーなし)

| 取得元 | 結果 |
|---|---|
| Crossref `https://api.crossref.org/works/<DOI>` | 200。`type` (例 `proceedings-article`)、`title` (配列)、`author[].family` / `given` / `sequence`、`issued.date-parts` |
| openBD `https://api.openbd.jp/v1/get?isbn=<ISBN>` | 200。載っていない本は `[null]`。`summary.title` / `pubdate` (`201005`)、著者の読みは `onix.DescriptiveDetail.Contributor[].PersonName.collationkey` (`ヤマモト, ヨウヘイ`)。洋書は載っていない |
| arXiv `https://export.arxiv.org/api/query?id_list=<ID>` | 200。Atom の XML。`entry/title`、`entry/author/name`、`entry/published` |
| Google Books `https://www.googleapis.com/books/v1/volumes?q=isbn:<ISBN>` | キーなしでは、何度試しても 429 `RESOURCE_EXHAUSTED` (`Queries per day`、キーなしの全利用者で共有の枠)。使えないと見てよい |
| 国立国会図書館サーチ `https://ndlsearch.ndl.go.jp/api/opensearch?isbn=<ISBN>` | 200。`dc:title`、`dc:creator` (`山本, 陽平, 1975-`)、読み `dcndl:creatorTranscription` (`ヤマモト, ヨウヘイ, 1975-`)、`dcterms:issued` (`2010.5`)。1 回目は 429 (同時アクセスの上限、一時的) |
| Open Library `https://openlibrary.org/api/books?bibkeys=ISBN:<ISBN>&format=json&jscmd=data` | 200。洋書は `title`、`authors[].name`、`publish_date`。和書は題がローマ字になっていて使えない |

### ISBN の取得元の比較 (Google Books の代わり)

洋書 4 冊 (9781449373320、9780135957059、9781542866507、9780393354324) と和書 2 冊 (9784774142043、9784167158057) で比べた。

| 取得元 | 洋書 | 和書 | 気づいたこと |
|---|---|---|---|
| 国立国会図書館サーチ (OpenSearch) | 4 冊とも | 2 冊とも | 和書は読み (`dcndl:creatorTranscription`) つき。間を 6 秒空ければ 429 は出なかった。連続して投げると 429 (同時アクセスの制限。数値は非公開)。年は `2017`、`c2017`、`2010.5` などの形。著者は `Kleppmann, Martin` の形が多いが `Diamond Jared` (読点なし) もある。個人の非営利の利用は申請不要 (継続して使うときは連絡のお願いあり。https://ndlsearch.ndl.go.jp/help/api/specifications) |
| Open Library (`api/books`) | 3 冊。9780135957059 は題なしの壊れた版 (出版社が `MEXC Referral Code` のスパム、2026-11 に作られた) を返した | 題がローマ字 | 誰でも編集できるのでスパムが混ざる。`search.json` は作品単位で、`first_publish_year` は初版の年 (1999) になり、手元の版の年 (2019) と違う |
| Harvard LibraryCloud | 1 冊だけ | 未確認 | 足りない |
| Crossref (`filter=isbn:`) | 0 冊 | 未確認 | 一般の本には DOI がない |
| Library of Congress (SRU、loc.gov の JSON) | 応答なし | - | 使えない |
| Wikidata (P212) | 0 冊 | - | 足りない |

### 収録範囲 (追加の確認)

- openBD: 2023-07-25 の告知で、JPRO からのデータ配信が止まり、2023-08-28 から版元ドットコム会員社 (約 520 社) 以外の書誌は国立国会図書館の CC-BY の書誌に切り替わった。今の API (バージョン 1) は少なくとも 60 か月 (2028 年 8 月ごろまで) 続け、その後はバージョン 2 を検討中 (https://openbd.jp/news/20230725.html)。`/v1/coverage` は 1,956,504 件、うち 978-4 が 1,741,856 件。試した洋書 9 冊は 0 冊
- 国立国会図書館サーチの洋書: 実在を確かめられた 15 冊のうち 13 冊が載っていた (Designing Data-Intensive Applications、The Pragmatic Programmer、How to Take Smart Notes、Guns Germs and Steel、Crafting Interpreters、Thinking in Systems、Introduction to Algorithms、Thinking Fast and Slow、Atomic Habits、Python Crash Course、Outliers、Database Internals、Effective Java)。載っていなかったのは Rust for Rustaceans と C# in Depth。ほかに 2 冊は 429 が続いて確かめられなかった
- Open Library は、国立国会図書館サーチに載っていなかった 2 冊を両方返した
- 国立国会図書館サーチの 429 は、こちらの間隔を 10〜15 秒空けても出ることがある (全体の同時アクセスの上限のため)。応答の `totalResults` の要素は名前空間の接頭辞が付かない形もあるので、接頭辞に頼らずに読む
- Google Books は、キーなしでは確かめられなかった (429)
- Google Books (利用者の API キー、Books API だけに制限、`X-Goog-Api-Key` ヘッダーで渡す): 洋書 17 冊のうち 15 冊。載っていなかったのは Thinking Fast and Slow と Outliers (どちらも国立国会図書館サーチにはある)。国立国会図書館サーチに無かった Rust for Rustaceans と C# in Depth は両方あった。国立国会図書館サーチと Google Books を合わせると、17 冊全部が取れた。年は `2021-12-21`、`2019-10`、`2017` の形。著者は `Bessel A. Van der Kolk` のように、最後の語が姓にならない名前もある。和書 3 冊も載っていたが、著者は `山本陽平` のように姓と名の区切りも読みもない

## ページのメタデータ

| ページ | 取れたもの |
|---|---|
| YouTube の動画 | `og:site_name`、`og:title`。JSON-LD あり |
| Speaker Deck | `og:site_name`、`og:title`。JSON-LD に `datePublished` と `author` (入れ子の `Person`) |
| arXiv の abs ページ | `citation_title`、`citation_author` (`姓, 名`)、`og:` |
| Rust Blog の記事 | `og:title` だけ (日付は URL のパスにだけある) |

題はどのページでも取れた。著者と日付は、ページによって無い。

## Rust のクレート (nix の開発環境で、使い捨ての crate で確かめた)

- `ureq` 3.5 の `rustls` の機能 (ring と webpki-roots) で、openBD に https でつながった。追加のシステムライブラリは要らない
- `wana_kana` 5.0.1 の `to_romaji`: `ヤマモト` は `yamamoto`、`サトウ` は `satou`、`オオノ` は `oono`、`シュンイチロウ` は `shun'ichirou`、`キッカワ` は `kikkawa`。長音は母音を重ねて書く

## 計画 4a の仕上げの確認 (2026-12-13、本物の API)

`nix build` で作った `zl` を、使い捨てのサーバー (127.0.0.1:8093、`spike/check4.sh` と同じ立て方) に向けて動かした。Google Books のキーはなし。

| 書いたもの | 出典の提案の slug | 題 |
|---|---|---|
| `zl -s 9784774142043 "メモ"` | `yamamoto2010` | Webを支える技術 : HTTP、URI、HTML、そしてREST (NDL) |
| `zl -s 10.1145/3290605.3300233 "メモ"` | `amershi2019` | Guidelines for Human-AI Interaction |
| `zl -s https://arxiv.org/abs/1706.03762 "メモ"` | `vaswani2017` | Attention Is All You Need |
| `zl -s https://blog.rust-lang.org/2026/11/27/Rust-1.100.1/ "メモ"` | `blogrustlangorg2026` | Announcing Rust 1.100.1 \| Rust Blog (著者も日付もないので、サイト名と閲覧日の年) |

- `zl --worker` で 4 件とも取れ、失敗はなかった
- `--adopt source:isbn:9784774142043` のあと `--merge --yes` で `Merged (1 sources, 0 links, 0 hubs)`。main のその Source は `yamamoto2010`、`provenance` は `{"author":"NDL","kind":"rule","slug":"rule","title":"NDL","year":"NDL"}`。未判断の 3 件は review に残った
- `--reject source:doi:...` は `sources cannot be rejected` で終了コード 2
- TUI の実画面は確かめていない (手元に tmux がなく、端末を自動で操作できなかった)。描画はテスト (`TestBackend`) で確かめている
