//! 出典の元の値を打ち間違えたときに、引用しているメモを正しい出典へ移す。

use crate::error::Error;
use crate::notes::{parse_created, resolve_source};
use crate::omnigraph::Omnigraph;
use crate::paths::lock_file;
use crate::propose::{ensure_review, MAIN, REVIEW};
use crate::review::{lock_review, Proposal, ReviewState};
use crate::sources;
use serde_json::{json, Map, Value};
use std::path::Path;

/// 付け替えに使う一時ブランチ。
const RELINK: &str = "relink";
/// main へのマージが衝突したときに、最新の main から作り直す回数 (最初の 1 回を含む)。
const ATTEMPTS: usize = 3;

/// 付け替えの結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relinked {
    /// 移した先の Source の ID
    pub id: String,
    /// 移した Literature の件数
    pub notes: usize,
    /// 仮の Source を新しく作ったか (書誌の取得が要る)
    pub created: bool,
}

/// `id` の Source を引用する Literature を全部 `input` の出典へ移し、古い Source を消す。main をすぐ変える。
///
/// Cites は `@card(1..1)` で、更新も、差し替えの追加と削除もできない。Literature ごと作り直すしかないので、
/// 途中の状態が main に出ないよう、一時ブランチで作り直してからマージする。
/// `review.lock` と `write.lock` を自分で取るので、呼ぶ側は持ったまま呼ばないこと。
pub fn relink(
    og: &Omnigraph,
    state_path: &Path,
    review_lock: &Path,
    id: &str,
    input: &str,
) -> Result<Relinked, Error> {
    let _review = lock_review(review_lock)?;
    let _write = lock_file(&og.write_lock())?;

    let old = sources::read(og, MAIN, id)?.ok_or_else(|| Error::Invalid(format!("no source '{id}'")))?;
    let (new_id, provisional) = resolve_source(og, input.trim())?;
    if new_id == id {
        return Err(Error::Invalid("it is the same source as before".to_string()));
    }

    // review で書き換えたままの Source を main で消すと、次の取り込みが衝突して通らない。先に main の値へ戻す
    ensure_review(og)?;
    let reviewed = sources::read(og, REVIEW, id)?.unwrap_or_else(|| old.clone());
    og.load(REVIEW, &[old.line()])?;

    let result = move_notes(og, id, &new_id, provisional.as_ref());
    // 残っても次の付け替えの始めに消すので、消せなくても結果は変えない
    let _ = og.statement(&format!("branch delete {RELINK}"));
    match result {
        Ok(notes) => {
            // 付け替えは済んでいるので、失敗にしない (残っても、消えた出典の判断は次の apply が捨てる)
            let _ = forget_decision(state_path, id);
            Ok(Relinked { id: new_id, notes, created: provisional.is_some() })
        }
        Err(e) => {
            // 付け替えなかったので、取ってきた書誌と手直しを review に戻す。
            // 戻せなければ判断を捨てる (見ていない書誌が採用になるのを防ぐ)
            if og.load(REVIEW, &[reviewed.line()]).is_err() {
                forget_decision(state_path, id)?;
            }
            Err(e)
        }
    }
}

/// 古い出典への判断を捨てる。残すと、あとで元の値に戻したときに、見ていない書誌が採用になる。
fn forget_decision(state_path: &Path, id: &str) -> Result<(), Error> {
    let key = format!("source:{id}");
    let mut state = ReviewState::load(state_path)?;
    state.decisions.remove(&key);
    state.reinsert.retain(|p: &Proposal| p.key() != key);
    state.save(state_path)
}

fn move_notes(og: &Omnigraph, id: &str, new_id: &str, provisional: Option<&Value>) -> Result<usize, Error> {
    let mut conflicts = Vec::new();
    // Studio などは write.lock を取らないので、間に古い出典へのメモが増えるとマージが衝突する。
    // worker の埋め込みの書き込みは衝突せず、マージしたあとも残る
    for _ in 0..ATTEMPTS {
        if og.branches()?.iter().any(|b| b == RELINK) {
            og.statement(&format!("branch delete {RELINK}"))?;
        }
        og.statement(&format!("branch create {RELINK} from {MAIN}"))?;
        let notes = rebuild(og, id, new_id, provisional)?;
        conflicts = match og.merge(RELINK, MAIN) {
            Ok(conflicts) => conflicts,
            // マージは済んだのに応答だけ届かなかったときは、成功として続ける
            Err(_) if matches!(sources::read(og, MAIN, id), Ok(None)) => Vec::new(),
            Err(e) => return Err(e),
        };
        if conflicts.is_empty() {
            return Ok(notes);
        }
    }
    let kinds: Vec<&str> = conflicts.iter().map(|c| c.kind.as_str()).collect();
    Err(Error::Transient(format!("the notes changed while moving them ({}); try again", kinds.join(", "))))
}

/// 一時ブランチの上で、`id` を引用する Literature を `new_id` を引用する形に作り直す。件数を返す。
fn rebuild(og: &Omnigraph, id: &str, new_id: &str, provisional: Option<&Value>) -> Result<usize, Error> {
    let notes = og.query(
        RELINK,
        "query q($id: String) { match { $s: Source { id: $id } $l: Literature $l $c:cites $s } \
         return { $l.slug as slug, $l.body as body, $l.created as created, $l.embedding as embedding, \
         $c.locator as locator } }",
        json!({ "id": id }),
    )?;
    let derived = og.query(
        RELINK,
        "query q($id: String) { match { $s: Source { id: $id } $l: Literature $l cites $s \
         $p: Permanent $p derivedFromLit $l } return { $p.slug as permanent, $l.slug as slug } }",
        json!({ "id": id }),
    )?;

    let mut lines: Vec<Value> = provisional.cloned().into_iter().collect();
    for n in &notes {
        lines.extend(literature_lines(n, new_id)?);
    }
    for d in &derived {
        lines.push(json!({"edge":"DerivedFromLit","from":d.get("permanent"),"to":d.get("slug")}));
    }

    for n in &notes {
        og.mutate(
            RELINK,
            "query d($s: String) { delete Literature where slug = $s }",
            json!({ "s": n.get("slug") }),
        )?;
    }
    og.load(RELINK, &lines)?;
    og.mutate(RELINK, "query d($id: String) { delete Source where id = $id }", json!({ "id": id }))?;
    Ok(notes.len())
}

/// 読んだ Literature 1 件と、`source_id` への Cites の行。
fn literature_lines(n: &Map<String, Value>, source_id: &str) -> Result<[Value; 2], Error> {
    let slug = n.get("slug");
    let created = n
        .get("created")
        .and_then(Value::as_str)
        .and_then(parse_created)
        .ok_or_else(|| Error::Permanent(format!("cannot read created of note {slug:?}")))?;
    let mut data = json!({
        "slug": slug,
        "body": n.get("body"),
        "created": created.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
    });
    if let Some(v) = n.get("embedding").filter(|v| !v.is_null()) {
        data["embedding"] = v.clone();
    }
    let mut cites = Map::new();
    if let Some(locator) = n.get("locator").filter(|v| !v.is_null()) {
        cites.insert("locator".to_string(), locator.clone());
    }
    Ok([
        json!({"type":"Literature","data":data}),
        json!({"edge":"Cites","from":slug,"to":source_id,"data":cites}),
    ])
}
