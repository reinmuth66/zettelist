# zettelist: 出典の元の値の直し (計画 4b) の設計

状態: 承認済み (2026-12-26)。本体の設計 `2026-11-19-zettelist-design.md` の「レビュー」と、4a の設計 `2026-12-13-zettelist-sources-design.md` の「4b に引き継ぐこと」に従う。

## 目的

ISBN や URL を打ち間違えて書いたメモの出典を、レビューの `c` で直せるようにする。いまはメモを消して書き直すしかない。

## 操作

1. レビューで出典を開き、`c` から `input` を選び、正しい値を打って `Enter`
2. その出典を引用するメモ (Literature) が全部、正しい出典に移る。本文、日時、埋め込み、locator、Permanent とのつながりは残る。古い出典は消える
3. `m` を待たず、すぐ main に入る。書誌は worker が取り直し、画面は「fetching」になる
4. いつもどおり `a`、`m` で採用する

## 規則

- 値の読み方はメモを書くときの `-s` と同じ。登録済みの slug か、すでにある ID なら、そこへ付け替えるだけで取り直さない
- 登録のない slug (読めない値、空を含む) と、同じ出典になる値は、理由を出して受け付けない。何も変えない
- 古い出典で手直しした項目と判断は引き継がない (別の出典の書誌のため)。古い出典の、失敗した取得のジョブは捨てる
- `u` では戻らない。戻すときはもう一度 `c` で直す

## 作り方

| 案 | 判断 |
|---|---|
| 一時ブランチ `relink` で Literature を作り直し、main にマージする | 採用。main には 1 回で入るので、途中で落ちても main は壊れない |
| Cites だけを直す | できない。エッジは更新できず、`@card(1..1)` のため 2 本目の追加も先の削除も拒否され、1 つの mutate に挿入と削除を混ぜられない |
| ID を変えずに `input` だけ書き換える | 採らない。後で正しい ISBN でメモを書くと、同じ本の Source が 2 つできる |

使い捨てのサーバー (omnigraph 0.18.0) で確かめたこと (2026-12-26):

- 一時ブランチで Literature を消し、同じ slug で Literature、新しい Source、Cites、DerivedFromLit を書き、古い Source を消して main にマージすると通る
- その間に main で古い Source を指すメモが増えると、マージは 409 (`orphan_edge`) で、main は変わらない
- review で古い Source を書き換えたまま main を取り込むと 409 (`delete_vs_update`) になり、今の `ensure_review` の直し方 (review から Literature ごと消す) では、作り直した Literature の Cites が `orphan_edge` になって通らない。だから main を変える前に、review の古い Source を main の値に書き戻す

競合の扱い:

- `review.lock`、`write.lock` の順に取り、終わりまで持つ (`write.lock` を持って `review.lock` を取る処理はない)
- worker の埋め込みの書き込みは `write.lock` を取らないので、マージが衝突しうる。最新の main から作り直し、3 回とも衝突したら一時的な失敗として理由を出す
- 前に落ちて残った `relink` ブランチは、始めに消す
- 古い出典の書誌を worker が取っている最中に直すと、worker が古い Source を review に書き、次の `m` で main に戻ってしまう。`register` は `review.lock` を取ったあとに main の Source を読み直し、なければ何も書かない

## 入れないもの

- lindera (漢字の名前の読み)。4a を使った実績は出典 1 件で、slug を手で打ったその 1 件もチャンネル名のため、辞書では解決しない。辞書はバイナリを数十 MB 大きくする。姓の読みを手で打つ回数が目立ってきたら、改めて決める
- CLI からの直し。採用して main に入れたあとの出典の直し
