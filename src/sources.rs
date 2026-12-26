//! Source ノードの読み書きと、書誌取得による登録 (`Job::RegisterSource`)。

use crate::biblio;
use crate::error::Error;
use crate::http::Fetch;
use crate::omnigraph::Omnigraph;
use crate::propose::{ensure_review, MAIN, REVIEW};
use crate::queue::{Job, Queue};
use crate::source_ref;
use crate::source_slug;
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

const SOURCE_RETURN: &str = "$s.id as id, $s.slug as slug, $s.title as title, $s.author as author, \
    $s.year as year, $s.kind as kind, $s.url as url, $s.input as input, \
    $s.provenance as provenance, $s.accessed as accessed";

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
    pub provenance: String,
    pub accessed: Option<String>,
}

pub type Provenance = BTreeMap<String, String>;

impl SourceRow {
    /// `provenance` の JSON を読む。読めなければ空。
    pub fn provenance(&self) -> Provenance {
        serde_json::from_str(&self.provenance).unwrap_or_default()
    }

    pub fn set_provenance(&mut self, p: &Provenance) {
        self.provenance = serde_json::to_string(p).unwrap_or_else(|_| "{}".to_string());
    }

    /// `load` に渡す JSON 行 (`{"type":"Source","data":{...}}`)。`None` の項目は出さない。
    pub fn line(&self) -> Value {
        let mut data = Map::new();
        data.insert("id".to_string(), json!(self.id));
        data.insert("slug".to_string(), json!(self.slug));
        data.insert("title".to_string(), json!(self.title));
        if let Some(author) = &self.author {
            data.insert("author".to_string(), json!(author));
        }
        if let Some(year) = self.year {
            data.insert("year".to_string(), json!(year));
        }
        data.insert("kind".to_string(), json!(self.kind));
        if let Some(url) = &self.url {
            data.insert("url".to_string(), json!(url));
        }
        data.insert("input".to_string(), json!(self.input));
        data.insert("provenance".to_string(), json!(self.provenance));
        if let Some(accessed) = &self.accessed {
            data.insert("accessed".to_string(), json!(accessed));
        }
        json!({ "type": "Source", "data": data })
    }
}

fn row_from_map(map: Map<String, Value>) -> Result<SourceRow, Error> {
    serde_json::from_value(Value::Object(map))
        .map_err(|e| Error::Permanent(format!("cannot read Source row: {e}")))
}

pub fn read(og: &Omnigraph, branch: &str, id: &str) -> Result<Option<SourceRow>, Error> {
    let q = format!("query q($id: String) {{ match {{ $s: Source {{ id: $id }} }} return {{ {SOURCE_RETURN} }} }}");
    let rows = og.query(branch, &q, json!({ "id": id }))?;
    rows.into_iter().next().map(row_from_map).transpose()
}

pub fn read_all(og: &Omnigraph, branch: &str) -> Result<Vec<SourceRow>, Error> {
    let q = format!("query q() {{ match {{ $s: Source }} return {{ {SOURCE_RETURN} }} }}");
    let rows = og.query(branch, &q, json!({}))?;
    rows.into_iter().map(row_from_map).collect()
}

/// main で slug が空の Source の ID。
pub fn provisional_ids(og: &Omnigraph) -> Result<Vec<String>, Error> {
    let rows = og.query(
        MAIN,
        "query q($slug: String) { match { $s: Source { slug: $slug } } return { $s.id as id } }",
        json!({ "slug": "" }),
    )?;
    let mut ids: Vec<String> = rows
        .into_iter()
        .filter_map(|r| r.get("id").and_then(Value::as_str).map(String::from))
        .collect();
    ids.sort();
    Ok(ids)
}

fn used_slugs(og: &Omnigraph, exclude_id: &str) -> Result<HashSet<String>, Error> {
    let mut taken = HashSet::new();
    for branch in [MAIN, REVIEW] {
        let rows = og.query(
            branch,
            "query q() { match { $s: Source } return { $s.id as id, $s.slug as slug } }",
            json!({}),
        )?;
        for r in rows {
            let row_id = r.get("id").and_then(Value::as_str).unwrap_or_default();
            let slug = r.get("slug").and_then(Value::as_str).unwrap_or_default();
            if row_id != exclude_id && !slug.is_empty() {
                taken.insert(slug.to_string());
            }
        }
    }
    Ok(taken)
}

fn is_user(p: &Provenance, field: &str) -> bool {
    p.get(field).map(String::as_str) == Some("user")
}

/// main の Source を取得した書誌で埋め、review に書く。review に触る直前に review.lock を取る。
pub fn register(
    og: &Omnigraph,
    fetch: &dyn Fetch,
    google_key: Option<&str>,
    id: &str,
    today: NaiveDate,
    review_lock: &Path,
) -> Result<(), Error> {
    // 1. main の Source を読む。なければ終了。slug が空でなければすでに登録済み。
    let Some(main_row) = read(og, MAIN, id)? else {
        return Ok(());
    };
    if !main_row.slug.is_empty() {
        return Ok(());
    }

    // 2. 書誌を取得する。
    let found = match biblio::lookup(fetch, id, google_key) {
        Ok(found) => found,
        // 取得の間に別の出典へ直されて消えていたら、失敗の一覧に残さない
        Err(_) if matches!(read(og, MAIN, id), Ok(None)) => return Ok(()),
        Err(e) => return Err(e),
    };

    // 3. 各項目と provenance を決める。
    let mut prov = Provenance::new();
    prov.insert("title".to_string(), found.from.to_string());

    if found.author.is_some() {
        prov.insert("author".to_string(), found.from.to_string());
    }

    let is_url = id.starts_with("url:");
    let (year, year_guessed) = match found.year {
        Some(y) => {
            prov.insert("year".to_string(), found.from.to_string());
            (Some(y), false)
        }
        None if is_url => {
            prov.insert("year".to_string(), "accessed*".to_string());
            (Some(today.year()), true)
        }
        None => (None, false),
    };

    prov.insert("kind".to_string(), "rule".to_string());

    let url = if id.starts_with("isbn:") {
        None
    } else {
        source_ref::source_url(id).or_else(|| found.url.clone())
    };
    if url.is_some() {
        prov.insert("url".to_string(), "rule".to_string());
    }

    let accessed = if is_url {
        prov.insert("accessed".to_string(), "accessed".to_string());
        Some(today.format("%Y-%m-%d").to_string())
    } else {
        None
    };

    // 4 & 5. review.lock を取ってから ensure_review し、main と review の既存 slug を避けて slug を決め、
    // review 側で利用者が手直しした項目 (`user`) を残して書く。
    let _lock = crate::review::lock_review(review_lock)?;
    ensure_review(og)?;
    // 取得の間に、別の出典へ直されて消えたか、登録が済んでいたら書かない。
    // 消えた Source を review に書くと、次の apply で main に戻ってしまう
    if read(og, MAIN, id)?.is_none_or(|r| !r.slug.is_empty()) {
        return Ok(());
    }
    let taken = used_slugs(og, id)?;

    let slug_word = if let Some(s) = found.surname.as_deref() {
        Some(s)
    } else if found.author.is_none() && is_url {
        found.site.as_deref()
    } else {
        None
    };
    let (slug, slug_prov) = match slug_word.and_then(|w| source_slug::base_slug(w, year)) {
        Some(base) => {
            let s = source_slug::unique_slug(&base, &taken);
            let p = if year_guessed { "rule*" } else { "rule" };
            (s, p)
        }
        None => (String::new(), "rule*"),
    };
    prov.insert("slug".to_string(), slug_prov.to_string());

    let mut row = SourceRow {
        id: main_row.id,
        slug,
        title: found.title,
        author: found.author,
        year,
        kind: found.kind.to_string(),
        url,
        input: main_row.input,
        provenance: String::new(),
        accessed,
    };

    if let Some(existing) = read(og, REVIEW, id)? {
        let existing_prov = existing.provenance();
        if is_user(&existing_prov, "title") {
            row.title = existing.title;
            prov.insert("title".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "author") {
            row.author = existing.author;
            prov.insert("author".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "year") {
            row.year = existing.year;
            prov.insert("year".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "slug") {
            row.slug = existing.slug;
            prov.insert("slug".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "kind") {
            row.kind = existing.kind;
            prov.insert("kind".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "url") {
            row.url = existing.url;
            prov.insert("url".to_string(), "user".to_string());
        }
        if is_user(&existing_prov, "accessed") {
            row.accessed = existing.accessed;
            prov.insert("accessed".to_string(), "user".to_string());
        }
    }

    row.set_provenance(&prov);
    og.load(REVIEW, &[row.line()])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Author,
    Year,
    Slug,
    /// 元の値。ID が変わるので `edit` ではなく `ops::change_source_input` で直す
    Input,
}

/// review の Source の 1 項目を直し、取得元を user にする。review.lock を自分で取る。
pub fn edit(og: &Omnigraph, lock_path: &Path, id: &str, field: Field, value: &str) -> Result<(), Error> {
    let _lock = crate::review::lock_review(lock_path)?;
    ensure_review(og)?;

    let mut row = match read(og, REVIEW, id)? {
        Some(r) => r,
        None => read(og, MAIN, id)?.ok_or_else(|| Error::Invalid(format!("no source '{id}'")))?,
    };

    let field_key = match field {
        Field::Title => {
            let v = value.trim();
            if v.is_empty() {
                return Err(Error::Invalid("title cannot be empty".to_string()));
            }
            row.title = v.to_string();
            "title"
        }
        Field::Author => {
            let v = value.trim();
            row.author = if v.is_empty() { None } else { Some(v.to_string()) };
            "author"
        }
        Field::Year => {
            let v = value.trim();
            if v.is_empty() || !v.chars().all(|c| c.is_ascii_digit()) {
                return Err(Error::Invalid(format!("invalid year '{value}'")));
            }
            let y: i32 = v.parse().map_err(|_| Error::Invalid(format!("invalid year '{value}'")))?;
            row.year = Some(y);
            "year"
        }
        Field::Slug => {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
                return Err(Error::Invalid(format!("invalid slug '{value}'")));
            }
            let taken = used_slugs(og, id)?;
            if taken.contains(value) {
                return Err(Error::Invalid(format!("slug '{value}' is already used")));
            }
            row.slug = value.to_string();
            "slug"
        }
        Field::Input => return Err(Error::Invalid("changing the input moves the notes to another source".to_string())),
    };

    let mut prov = row.provenance();
    prov.insert(field_key.to_string(), "user".to_string());
    row.set_provenance(&prov);
    og.load(REVIEW, &[row.line()])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchState {
    Fetching,
    Failed,
    NotFetched,
}

/// 変わっていない (changed == false) 出典の提案ごとの状態。待ち行列にあれば Fetching、失敗の一覧にあれば Failed。
pub fn fetch_states(queue: &Queue) -> Result<HashMap<String, FetchState>, Error> {
    let mut states = HashMap::new();
    for entry in queue.failed()? {
        if let Job::RegisterSource { id } = entry.job {
            states.insert(id, FetchState::Failed);
        }
    }
    for entry in queue.pending()? {
        if let Job::RegisterSource { id } = entry.job {
            states.insert(id, FetchState::Fetching);
        }
    }
    Ok(states)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{Job, Queue};
    use tempfile::tempdir;

    #[test]
    fn fetch_states_reads_pending_and_failed() {
        let dir = tempdir().unwrap();
        let q = Queue::open(dir.path()).unwrap();
        q.push(Job::RegisterSource { id: "isbn:9784774142043".to_string() }).unwrap();
        q.push(Job::RegisterSource { id: "doi:10.1234/failed".to_string() }).unwrap();
        q.push(Job::Backup { message: "ignore".to_string() }).unwrap();

        let failed_entry = q
            .pending()
            .unwrap()
            .into_iter()
            .find(|e| e.job == Job::RegisterSource { id: "doi:10.1234/failed".to_string() })
            .unwrap();
        q.fail(failed_entry, "not found").unwrap();

        let states = fetch_states(&q).unwrap();
        assert_eq!(states.get("isbn:9784774142043"), Some(&FetchState::Fetching));
        assert_eq!(states.get("doi:10.1234/failed"), Some(&FetchState::Failed));
        assert_eq!(states.get("url:https://example.com"), None);
        assert_eq!(states.len(), 2);
    }
}
