# 出典の元の値の直し (計画 4b) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** レビューの `c` で出典の `input` を直すと、引用しているメモが全部正しい出典に移り、書誌を取り直す。

**Architecture:** 新しい `src/relink.rs` が、一時ブランチ `relink` で Literature を作り直して main にマージする。`ops::change_source_input` がジョブの後始末と worker の起動を足し、TUI は `Store` 越しにそれを呼ぶ。

**Tech Stack:** Rust、既存の `zettelist` ライブラリと ratatui。依存は足さない

**Spec:** `docs/superpowers/specs/2026-12-26-source-input-edit-design.md`

## Global Constraints

- ロックは `review.lock`、`write.lock` の順。一時ブランチの名前は `relink`。衝突のやり直しは合計 3 回まで
- 既存の CLI の出力と終了コードは変えない。TUI の文言は英語で、画面にキーの案内を足さない
- テストは `nix develop -c cargo test`。外部の API への通信はしない
- 文書は日本語、絵文字なし。`sed -i` と Python は使わない。リポジトリ全体の `cargo fmt` はしない

## Review Focus

1. review で題などを直した出典の `input` を直す → 409 にならず、直後の `ensure_review` も通る (Task 1 `relink_after_review_edit_keeps_review_mergeable`)
2. 昇格済みのメモ → Permanent とのつながりが残る (Task 1 `relink_moves_all_notes_to_a_new_source`)
3. 書誌の取得中に直す → 古い Source が review に戻らない (Task 1 `register_drops_result_when_source_was_relinked_during_fetch`)
4. 前に落ちて残った `relink` ブランチ → 消してやり直す (Task 1 `relink_replaces_a_leftover_branch`)
5. 採用済みの出典を直し、あとで元の値に戻す → 古い採用の判断が生き返らない (Task 1 `relink_after_review_edit_keeps_review_mergeable`)

---

### Task 1: 付け替え (`src/relink.rs`)

**Files:**
- Create: `src/relink.rs`、`tests/relink.rs`
- Modify: `src/lib.rs` (`pub mod relink;`)、`src/notes.rs` (`resolve_source` と `parse_created` を `pub(crate)` に)、`src/sources.rs` (`register`)
- Test: `tests/relink.rs`、`tests/sources.rs`

**Interfaces:**
- Consumes: `notes::resolve_source(og, raw) -> Result<(String, Option<Value>), Error>`、`review::{lock_review, ReviewState}`、`propose::ensure_review`
- Produces:

```rust
pub struct Relinked {
    pub id: String,        // 移した先の Source の ID
    pub notes: usize,      // 移した Literature の件数
    pub created: bool,     // 仮の Source を新しく作ったか
}
/// ロックは自分で取る。`state_path` は review.json
pub fn relink(og: &Omnigraph, state_path: &Path, review_lock: &Path, id: &str, input: &str) -> Result<Relinked, Error>
```

- [ ] **Step 1: 失敗するテストを書く** (`TestServer`。Source `isbn:9784000000001` を 2 件の Literature が引用し、1 件は locator `p.10` と埋め込みを持ち、Permanent に昇格済み)
  - `relink_moves_all_notes_to_a_new_source`: `978-4-7741-4204-3` に直す → `Relinked { id: "isbn:9784774142043", notes: 2, created: true }`。main の Cites は 2 件とも新しい ID、本文、`created`、locator、埋め込み、DerivedFromLit が前と同じ。古い Source はなく、新しい Source は `slug: ""`、`input: "978-4-7741-4204-3"`。`branches()` に `relink` がない
  - `relink_to_a_registered_source_creates_nothing`: 登録済みの slug `yamamoto2010` に直す → `created: false`、登録済みの Source の行は変わらない
  - `relink_rejects_unknown_and_same_source`: `nosuchslug`、空、`978-4-00-000000-1` (同じ ID) はどれも `Error::Invalid` で、main は変わらない
  - `relink_after_review_edit_keeps_review_mergeable`: `sources::edit` で題と slug を直し、`decide` で採用してから `relink` → 成功し、`ensure_review` が通り、`review.json` に古い鍵の判断がなく、`list_proposals` の出典は新しい ID だけ
  - `relink_replaces_a_leftover_branch`: 先に `branch create relink from main` しておいても成功する
  - `tests/sources.rs` の `register_drops_result_when_source_was_relinked_during_fetch`: 取得の途中 (`Fetch::get` の中) で `relink` を呼ぶ偽の `Fetch` を渡す → `register` は `Ok(())`、review に古い ID の Source がない
- [ ] **Step 2: 失敗を確かめる** `nix develop -c cargo test --test relink --test sources` → コンパイルエラー
- [ ] **Step 3: 書く。** 順序:
  1. `lock_review(review_lock)`、`lock_file(&og.write_lock())`、main の古い Source を読む (なければ `Invalid("no source '<id>'")`)、`resolve_source(og, input.trim())`、同じ ID なら `Invalid("it is the same source as before")`
  2. `ensure_review`、review の古い Source に main の行を `load`、`review.json` から `source:<id>` の判断と `reinsert` を除いて保存
  3. 最大 3 回: 残った `relink` ブランチを消す、`branch create relink from main`、main から Literature (slug、body、created、embedding、locator) と DerivedFromLit を読む、`relink` で Literature を消し、作り直した行を 1 回の `load` で書き、古い Source を消す、`og.merge("relink", "main")`。衝突がなければ終わり
  4. 成否によらず `relink` ブランチを消す (消せなくても結果は変えない)。3 回とも衝突なら `Error::Transient`
  - `register` は `ensure_review` のあとに main の Source を読み直し、ないか slug が空でなければ `Ok(())` で終わる
- [ ] **Step 4: 通ることを確かめる** 同じコマンド → PASS
- [ ] **Step 5: Commit** `feat: Move notes to another source through a temporary branch`

### Task 2: レビューの `c` から直す

**Files:**
- Modify: `src/ops.rs`、`src/sources.rs` (`Field::Input`)、`src/tui/store.rs`、`src/tui/app.rs`、`src/tui/view.rs`、`docs/superpowers/specs/2026-12-13-zettelist-sources-design.md` (4b の行にこの設計への参照)
- Test: `tests/relink.rs`、`src/tui/app.rs`

**Interfaces:**
- Consumes: Task 1 の `relink`、`Relinked`
- Produces: `ops::change_source_input(ctx: &Ctx, id: &str, input: &str) -> Result<Done<Relinked>, Error>`、`Store::change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error>`

- [ ] **Step 1: 失敗するテストを書く**
  - `tests/relink.rs` の `change_source_input_queues_registration_and_discards_old_failure`: 古い ID の `RegisterSource` を失敗の一覧に置く → 直したあと失敗の一覧は空、待ち行列に新しい ID の `RegisterSource` が 1 件。登録済みの出典へ直したときは積まない
  - `src/tui/app.rs` の `change_input_on_source_moves_to_the_new_source`: 項目は `[Title, Author, Year, Slug, Input]`。`input` を選ぶと今の `input` が入り、`Enter` で `change_source_input` が呼ばれ (`edit_source` は呼ばれない)、入力欄が閉じ、読み直しが起き、文は `Source changed (2 notes)`。`Invalid` なら入力欄を閉じずに理由を出す
  - 既存の `change_on_source_picks_field_then_edits` の項目の一覧を 5 つに直す
- [ ] **Step 2: 失敗を確かめる** `nix develop -c cargo test` → コンパイルエラー
- [ ] **Step 3: 書く。** `change_source_input` は `relink` のあと、古い ID の失敗した `RegisterSource` を捨て、`created` なら新しい ID の `RegisterSource` を積み、worker を起動する。後処理の失敗は `queue_warning` にする。TUI は成功したら取り消しとやり直しの履歴を空にし、新しい出典に合わせて読み直す。警告があれば `merge` と同じく ` / ` でつないでエラーの色で出す。`sources::edit` に `Field::Input` が来たら `Invalid`
- [ ] **Step 4: 全体を確かめる** `nix develop -c cargo test`、`nix develop -c cargo clippy --all-targets` → PASS、新しい警告なし
- [ ] **Step 5: Commit** `feat: Correct a source's input from the review`
