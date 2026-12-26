# zettelist: 出典の登録 (計画 4a) の設計

状態: 承認済み (2026-12-13)。出典の登録の方針、レビューの画面とキーは本体の設計 `docs/superpowers/specs/2026-11-19-zettelist-design.md` の「出典の登録」「レビュー」「キー操作」と、運用文書の「slug」「出典」に従う。この文書は、計画 4a の範囲と作り方だけを決める。

## 目的

未登録の出典つきでメモを書くと、いまは仮の Source (`title` に元の値、`kind: other`、slug は空) ができるだけで、書誌は誰も取りに行かない。計画 4a で、worker が書誌を取り、slug を作り、利用者が TUI のレビューで確かめて main に入れられるようにする。

- 利用者の価値: 出典の登録の手作業を減らす。利用者は元の値 (DOI、ISBN、arXiv ID、URL) を渡し、レビューで確かめるだけでよい
- 制約: LLM を使わない。外部の API は無料でキーの要らないものだけ。書くときに待たせない (取得は worker で行う)

## 計画を 2 つに分ける (2026-12-13 に利用者が決定)

| 計画 | 中身 |
|---|---|
| 4a (この文書) | `Job::RegisterSource`、Crossref、国立国会図書館サーチ、openBD、Google Books、arXiv、ページのメタデータ、slug の規則と重なりの確認、TUI の出典の提案 (採用、`o`、題、著者、年、slug の手直し) |
| 4b (2026-12-26、`2026-12-26-source-input-edit-design.md`) | レビューの「直す」で元の値 (`input`) を書き換え、新しい ID の Source を作って Cites を付け替える。lindera で漢字の名前の読みを取るのは見送った |

slug は著者の姓をローマ字にして作るので、漢字の名前は読みが要る。4a では、読みの取れない日本人の名前は slug を空にして `*` を付け、利用者がレビューの `c` で slug を打つ。読みが取れないのは次の 3 つ。

- 和書のうち、国立国会図書館サーチにも openBD にもなく、Google Books にだけある本 (刊行直後の本など)。Google Books の著者は `山本陽平` の形で、姓と名の区切りも読みもない
- 日本語の Web 記事。ページのメタデータの著者は漢字だけ
- 日本語の論文。Crossref の `family` が漢字のことがある

国立国会図書館サーチと openBD は和書の読みを返すので、本の多くは slug まで自動で決まる。4b の lindera (漢字の名前から読みを推測する辞書) が要るかは、4a を使ってから、本だけでなく Web 記事と論文で手で打つ回数も見て決める。

## 入れないもの

- lindera、元の値の書き換えと Cites の付け替え (4b)
- 出典の却下 (本体の設計のとおり、出典の提案は採用か直すだけ)
- 出典の取り直しのキー (失敗したジョブは、今ある失敗の一覧から やり直す)
- CLI からの出典のレビュー (`--review` などの出典版)。CLI の `--proposals` や `--decide` に出典を足すかは下の「builder に任せること」

## 作り方

| 項目 | 選んだもの | 選ばなかったもの |
|---|---|---|
| 取ってきた書誌の置き場 (2026-12-13 に利用者が決定) | worker が、main の仮の Source と同じ ID の Source を、取ってきた値で review ブランチに書く。採用したものは `m` でリンクや Hub と一緒に main へ入る | 手元のファイルに置き、採用時に main へ直接書く: 作るのは楽だが、本体の設計の「review ブランチで確かめる」に反し、Studio から見えない |

### Omnigraph の動き (2026-12-13 に確認済み)

詳細は `docs/superpowers/notes/2026-12-13-sources-check.md`。review で Source の項目を書き換えて main にマージすると main の値が変わり、main と同じ値に書き戻すと差分は消える。main で同じ Source を指す Cites が増えても、取り込みで review の値は残る。

衝突するのは、main 側でも同じ Source を書き換えたか消したとき (Studio で直したとき) だけ。そのとき `branch merge` は 409 で、`merge_conflicts` に `type_name: Source` と `kind` (`divergent_update` か `delete_vs_update`) が出て、何も変わらない。

- `ensure_review` は、main の取り込みが Source の衝突で 409 になったら、`divergent_update` の Source は review を main の値で書き戻し、`delete_vs_update` の Source は review から (それを指す Literature ごと) 消して、取り込みをやり直す
- 方針は main を優先し、その Source の提案と判断を知らせずに捨てる (Studio で main を直すのはまれで、直したならそれが利用者の意図のため。builder の判断)
- Source 以外の衝突は、今と同じくエラーにする

### 書くとき (`src/notes.rs`、`src/ops.rs`)

- `write_note` が仮の Source を新しく作ったときだけ、`Job::RegisterSource { id }` を待ち行列に積む。CLI と TUI のどちらから書いても同じ (`ops.rs` の書き込みと、worker の `WriteNote` の両方)
- 既存の Source (仮のものも含む) を指したときは積まない

### 4a より前の仮の Source (2026-12-13 に利用者が決定)

- `zl --register-sources` を足す。main で slug が空の Source それぞれに `Job::RegisterSource` を 1 回積み、worker を起動して、積んだ件数を出す (`--json` なら JSON で)
- 待ち行列か失敗の一覧に同じ ID のジョブがすでにあれば、積まない
- 起動時に自動では積まない

### worker の `RegisterSource`

1. main の Source を ID で読む。slug が空でなければ (すでに登録済み)、何もせず終わる
2. ID の種類で取得元を選ぶ (本体の設計の「出典の登録」の表)
   - `doi:` は Crossref。`arxiv:` は arXiv API。`url:` はページを取ってメタデータを読む
   - `isbn:` は下の「ISBN の取得元」の順に引き、最初に本が見つかった取得元の値を使う (本ごとに切り替え、項目ごとには混ぜない。builder の判断)
3. 項目 (`title`、`author`、`year`、`kind`、`url`、`accessed`) と、slug を作るための姓を決める
4. slug を作る (下の「slug」)
5. `review.lock` を取り、`ensure_review` で main を取り込んでから、review に Source を書く。`input` と `id` は変えない。review の Source にすでに利用者が直した項目 (取得元が `user`) があれば、その項目は上書きしない (取得が遅れて終わったときや、失敗の一覧からやり直したときに、手直しを消さないため。builder の判断)
6. `provenance` に項目ごとの取得元を書く (下の「provenance」)

失敗の分け方は今の worker と同じ。

- 一時的: オフライン、タイムアウト、HTTP 5xx と 429、omnigraph-server が止まっている
- 何度やっても同じ: 404、API の応答に書誌がない (ISBN では、引いた取得元のどれにもない)、ページにメタデータが 1 つもない (題すら取れない)

### ISBN の取得元 (2026-12-13 に利用者が決定: 収録範囲の大きいものから引く)

本体の設計の「ISBN (国内書) は openBD、ISBN (洋書) は Google Books」を、次に置き換える。確認の結果は `docs/superpowers/notes/2026-12-13-sources-check.md`。

| ISBN | 引く順 | 理由 |
|---|---|---|
| 978-4 (日本) | 1. 国立国会図書館サーチ 2. openBD 3. Google Books | 国立国会図書館は納本でほぼすべての和書を持ち、読みもある。openBD は 2023-08 から大半が国立国会図書館の写しで、版元ドットコム会員社の刊行前の本だけ先に載る。Google Books は読みがないので最後 |
| それ以外 (洋書) | 1. Google Books 2. 国立国会図書館サーチ | 洋書 17 冊で Google Books は 15 冊、国立国会図書館サーチは 13 冊 (確かめられた 15 冊のうち)。合わせると 17 冊すべて。openBD は洋書を持たない |

- Google Books は、環境変数 `ZETTELIST_GOOGLE_BOOKS_KEY` があるときだけ引く。キーは `X-Goog-Api-Key` ヘッダーで渡す。設定ファイルには書かせない (設定ファイルを dotfiles で公開しても漏れないため。builder の判断)。キーがなければその段を飛ばす (キーなしの Google Books は 429 しか返さない)
- ある取得元が一時的な失敗 (429 など) なら、次の取得元を引く。次の取得元に本があればそれを使う。どの取得元にもなく、一時的な失敗が 1 つでもあれば、ジョブ全体を一時的な失敗としてやり直す (国立国会図書館サーチの 429 は全体の同時アクセスの上限で出るので、ほかで取れるなら待たない。builder の判断)
- 国立国会図書館サーチは OpenSearch (`https://ndlsearch.ndl.go.jp/api/opensearch?isbn=<ISBN>`)。読みは `dcndl:creatorTranscription` (`ヤマモト, ヨウヘイ, 1975-`)。年は `2010.5`、`c2017` などの形から 4 桁を取る。洋書の著者は `Kleppmann, Martin` の形が多いが、`Diamond Jared` のように読点のないものもある。個人の非営利の利用は申請不要
- openBD の読みは `onix.DescriptiveDetail.Contributor[].PersonName.collationkey`。載っていない本は `[null]`

`url:` で題だけ取れて著者も日付もないときは失敗にせず、本体の設計の「スクリプトで埋まらないとき」で埋めて提案する。

### slug

運用文書の規則: `<第一著者の姓><年>`、重なれば `b`、`c` … を付ける (1 つ目に `a` は付けない)。著者のない Web 記事は `<サイト名><年>`。

- 姓: Crossref は `family`、arXiv と Google Books は著者名の最後の語 (`Van der Kolk` は `kolk` になって外れるので、レビューで直す)、国立国会図書館サーチと openBD は、和書なら読み (「スズキ, イチロウ」) の読点より前をカナからローマ字に (`wana_kana`)、洋書なら著者名の読点より前 (読点がなければ最初の語)
- カナのローマ字は `wana_kana` の `to_romaji` のまま。長音は落とさない (`サトウ` は `satou`、`オオノ` は `oono`。2026-12-13 に利用者が決定。読みから 1 つに決まり、`オオノ` と `オノ` が同じにならないため)
- 小文字の ASCII 英数字だけにする。アクセント記号は外す (`Müller` は `muller`)。それ以外の記号と空白は除く
- 姓が漢字などで ASCII にできない (読みがない) ときは slug を空にし、`*` を付ける
- 年がないとき: Web 記事は閲覧日の年で埋めて `*` を付ける。それ以外は slug を空にする
- 重なりの確認: main と review の両方の Source の slug を見る。自分自身は除く。worker と TUI の手直しの両方で同じ関数を使う

### provenance

`provenance` は文字列の項目のまま、項目名から取得元への JSON のオブジェクトを入れる。取得元の名前の後ろの `*` は「推測で埋めた」印。

```json
{"title":"openBD","author":"openBD","year":"openBD","kind":"rule","slug":"rule"}
{"title":"page","year":"accessed*","slug":"rule*"}
{"slug":"user"}
```

- 取得元の名前: `Crossref`、`NDL`、`openBD`、`Google Books`、`arXiv`、`page`、`rule` (規則で決めた)、`accessed` (閲覧日で埋めた)、`user` (レビューで利用者が直した)
- 仮の Source の `"{}"` はそのまま読める

### 出典の提案

- 提案の種類に `Proposal::Source` を足す。鍵は `source:<id>`
- 出典の提案は、次のどちらかに当たる Source
  1. review で、main と項目の値が違う Source (取得が済んだもの、利用者が直したもの)
  2. main で slug が空の Source のうち、1 に当たらないもの。画面では、待ち行列にジョブがあれば「取得中」、失敗の一覧にあれば「取得に失敗」、どちらにもなければ「未取得」と出し、`c` で手で埋められる
- 並び順は本体の設計のとおり 出典、リンク、Hub
- 採用 (`a`): slug が空のままなら採用できない (画面の下に理由を出す)。採用は `review.json` に記録し、`m` で main に入る
- `A` と `d` は出典では何もしない (本体の設計のキーの表のとおり)。`n` / `N` (次 / 前)、`u` / `Ctrl-r` (判断の取り消し / やり直し)、`m`、`Esc` はリンクや Hub と同じ
- `u` は今と同じく直前の判断を取り消す。手直しの書き込みは取り消さない (もう一度 `c` で直す)

### `apply` (`m`) の変更

今のリンクと Hub の流れに、出典を同じ形で足す。

- 手順 2: 判断のない出典の提案を `reinsert` に書く。中身は review にある Source の行 (全項目)
- 手順 3: 判断のない出典は、review の Source を main の値に書き戻す (リンクの「review から消す」にあたる)。「2. main で slug が空」の提案は review に差分がないので、何もしない
- 手順 5: merge で、採用した出典の値が main に入る
- 手順 6: 判断のない出典の行を review に書き戻す
- `Summary` とバックアップの文に出典の件数を足す
- main で Source が消えていたら (Studio で消したとき)、その提案と判断は、リンクと同じく知らせずに捨てる

### TUI の出典の画面

本体の設計の図から、キーの案内を除いたもの。今の inbox やリンクの画面と同じく、画面にキーの案内 (`[a]採用` や `[o] 元のページを開く` など) は出さず、キーの説明は `?` のキーの一覧に任せる (2026-12-13 に利用者が決定)。出典のキー (`a` `c` `o` `n` `u` `m`) は、`?` の一覧のレビューの節に出す。

```
Source  isbn:9784xxxxxxxxx
  input   978-4-xxxx-xxxx-x
  title   ノートの技法          (NDL)
  author  鈴木一郎              (NDL)
  year    2019                (NDL)
  slug    suzuki2019          (rule)
```

- `o`: URL はそのまま、`doi:` は `https://doi.org/<DOI>`、`arxiv:` は `https://arxiv.org/abs/<ID>`、`isbn:` は `https://books.google.com/books?vid=ISBN<ISBN>` を開く (今の inbox の `o` と同じ関数)
- `c`: 項目 (`title`、`author`、`year`、`slug`) を選び、1 行の入力欄で直す。`Enter` で review の Source に書き、その項目の取得元を `user` にする。`year` は数字でなければ受け付けない。`slug` は重なりの確認に通らなければ受け付けない (理由を出す)。`author` を直しても slug は作り直さない (slug は別に直す)
- 直したあとも判断は付かない。`a` で採用する
- 書き込みは、今の Hub の選び直し (`Store::rehub`) と同じく、`Store` 越しにその場で呼ぶ

### HTTP

- 外部の API は https なので、`ureq` に TLS (rustls) の機能を足す。新しい HTTP のクレートは足さない
- User-Agent は `zettelist/<版>` とし、利用者のメールアドレスなどは入れない
- タイムアウトは 1 回 10 秒

## builder に任せること

- Crossref の `type` と `kind` の対応表、URL のドメインと `kind` の対応表 (本体の設計で builder に任せたもの)
- ページの HTML からメタデータを読む方法 (パーサーのクレートを足すか、手で読むか)
- URL の記事のサイト名の取り方 (`og:site_name`、なければホスト名から)
- テストで外部の API を偽物にする方法 (取得元ごとの trait か、関数の差し替えか)。実際の API への通信はテストでは行わない
- CLI の `--proposals` と `--decide` に出典を足すか (足すなら JSON の形)

## 4b に引き継ぐこと

- lindera (IPADIC か UniDic) で漢字の名前を姓と名に分けて読みを取る。辞書をバイナリに埋め込むと数十 MB 大きくなるので、埋め込むか、初回に取ってくるかを 4b で決める
- 「直す」で `input` を書き換えたときの、新しい ID の Source への Cites の付け替え (計画 2 の Task 1 と同じ形の確認から始める)
