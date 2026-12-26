use crate::error::Error;
use crate::notes::{self, InboxItem, Near, NewNote, Note, NoteKind, SourceSummary};
use crate::omnigraph::Omnigraph;
use crate::ops::{self, Done, WriteOutcome};
use crate::paths::Paths;
use crate::queue::{Entry, Queue};
use crate::relink::Relinked;
use crate::review::{self, Decision, HubSummary, Proposal, Rehubbed, ReviewState, Summary};
use crate::sources::{self, FetchState, Field};
use crate::Ctx;
use std::collections::{HashMap, VecDeque};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;

/// バックグラウンドで読み直した inbox の一覧と件数。
#[derive(Debug)]
pub struct InboxSnapshot {
    pub inbox: Vec<InboxItem>,
    pub embeddings: HashMap<(NoteKind, String), Vec<f32>>,
    pub review_count: usize,
    pub failed_count: usize,
}

/// バックグラウンドで読み直したレビュー画面の一覧と状態。
#[derive(Debug)]
pub struct ReviewSnapshot {
    pub proposals: Vec<Proposal>,
    pub state: ReviewState,
    pub hubs: Vec<HubSummary>,
    pub fetch_states: HashMap<String, FetchState>,
}

/// バックグラウンド取得の結果。
#[derive(Debug)]
pub enum BgResult {
    InboxReload {
        generation: u64,
        result: Result<InboxSnapshot, Error>,
    },
    ReviewReload {
        generation: u64,
        result: Result<ReviewSnapshot, Error>,
    },
    SimilarPermanent {
        generation: u64,
        key: (NoteKind, String),
        result: Result<Vec<Near>, Error>,
    },
    ReviewNote {
        generation: u64,
        slug: String,
        result: Result<Note, Error>,
    },
    /// 書き込みの結果。入力の誤りで戻すとき用に、書いたメモも返す。
    Write {
        note: NewNote,
        result: Result<Done<WriteOutcome>, Error>,
    },
    /// 昇格の結果。失敗したときに本文を残すため、元の情報も返す。
    Promote {
        from: Vec<(NoteKind, String)>,
        title: String,
        body: String,
        result: Result<Done<String>, Error>,
    },
}

/// TUI と裏のデータ (Omnigraph、waiting queue、review.json) の境界。
pub trait Store {
    fn inbox(&mut self) -> Result<Vec<InboxItem>, Error>;
    fn inbox_embeddings(&mut self) -> Result<HashMap<(NoteKind, String), Vec<f32>>, Error>;
    /// inbox の一覧・埋め込み・件数を裏で読み直す。結果は `poll_background` の `BgResult::InboxReload` で返る。
    fn request_inbox_reload(&mut self, generation: u64);
    fn request_similar_permanent(
        &mut self,
        generation: u64,
        kind: NoteKind,
        slug: &str,
        embedding: Option<Vec<f32>>,
        urgent: bool,
    );
    fn clear_pending_similar(&mut self);
    fn sources(&mut self) -> Result<Vec<SourceSummary>, Error>;
    /// メモの書き込みを裏で行う。結果は `poll_background` の `BgResult::Write` で返る。
    fn request_write(&mut self, note: NewNote);
    /// 昇格の書き込みを裏で行う。結果は `poll_background` の `BgResult::Promote` で返る。
    fn request_promote(&mut self, from: Vec<(NoteKind, String)>, title: String, body: String);
    fn delete(&mut self, notes: &[(NoteKind, String)]) -> Result<(), Error>;
    fn proposals(&mut self) -> Result<(Vec<Proposal>, ReviewState), Error>;
    /// レビュー画面の提案一覧・判断・Hub・書誌取得状態を裏で読み直す。結果は `poll_background` の `BgResult::ReviewReload` で返る。
    fn request_review_reload(&mut self, generation: u64);
    fn request_review_note(&mut self, generation: u64, slug: &str, urgent: bool);
    fn clear_pending_review_notes(&mut self);
    fn poll_background(&mut self) -> Vec<BgResult>;
    fn hubs(&mut self) -> Result<Vec<HubSummary>, Error>;
    fn decide(&mut self, key: &str, decision: Option<Decision>) -> Result<(), Error>;
    fn rehub(&mut self, key: &str, hub: &str) -> Result<Rehubbed, Error>;
    fn unrehub(&mut self, r: &Rehubbed) -> Result<(), Error>;
    fn edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error>;
    fn change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error>;
    fn fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error>;
    fn merge(&mut self) -> Result<Done<Summary>, Error>;
    fn failed(&mut self) -> Result<Vec<Entry>, Error>;
    fn retry(&mut self, id: &str) -> Result<Done<()>, Error>;
    fn retry_all(&mut self) -> Result<Done<usize>, Error>;
    fn discard(&mut self, id: &str) -> Result<(), Error>;
}

#[derive(Clone)]
enum BgRequest {
    InboxReload {
        generation: u64,
    },
    ReviewReload {
        generation: u64,
    },
    SimilarPermanent {
        generation: u64,
        kind: NoteKind,
        slug: String,
        embedding: Option<Vec<f32>>,
    },
    ReviewNote {
        generation: u64,
        slug: String,
    },
    Write(NewNote),
    Promote {
        from: Vec<(NoteKind, String)>,
        title: String,
        body: String,
    },
}

enum WriteOp {
    Write(NewNote),
    Promote {
        from: Vec<(NoteKind, String)>,
        title: String,
        body: String,
    },
}

impl BgRequest {
    fn into_worker_stopped(self) -> BgResult {
        let err = || Error::Permanent("background worker stopped unexpectedly".to_string());
        match self {
            BgRequest::InboxReload { generation } => BgResult::InboxReload {
                generation,
                result: Err(err()),
            },
            BgRequest::ReviewReload { generation } => BgResult::ReviewReload {
                generation,
                result: Err(err()),
            },
            BgRequest::SimilarPermanent {
                generation,
                kind,
                slug,
                ..
            } => BgResult::SimilarPermanent {
                generation,
                key: (kind, slug),
                result: Err(err()),
            },
            BgRequest::ReviewNote { generation, slug } => BgResult::ReviewNote {
                generation,
                slug,
                result: Err(err()),
            },
            BgRequest::Write(note) => BgResult::Write {
                note,
                result: Err(err()),
            },
            BgRequest::Promote { from, title, body } => BgResult::Promote {
                from,
                title,
                body,
                result: Err(err()),
            },
        }
    }
}

#[derive(Default)]
struct WorkQueue {
    in_flight: Option<BgRequest>,
    writes: VecDeque<WriteOp>,
    inbox_reload: Option<u64>,
    review_reload: Option<u64>,
    urgent_similar: Option<(u64, NoteKind, String, Option<Vec<f32>>)>,
    urgent_notes: VecDeque<(u64, String)>,
    prefetch: VecDeque<BgRequest>,
    closed: bool,
}

impl WorkQueue {
    fn pop(&mut self) -> Option<BgRequest> {
        if let Some(op) = self.writes.pop_front() {
            return Some(match op {
                WriteOp::Write(note) => BgRequest::Write(note),
                WriteOp::Promote { from, title, body } => BgRequest::Promote { from, title, body },
            });
        }
        if let Some(generation) = self.inbox_reload.take() {
            return Some(BgRequest::InboxReload { generation });
        }
        if let Some(generation) = self.review_reload.take() {
            return Some(BgRequest::ReviewReload { generation });
        }
        if let Some((generation, kind, slug, embedding)) = self.urgent_similar.take() {
            return Some(BgRequest::SimilarPermanent {
                generation,
                kind,
                slug,
                embedding,
            });
        }
        if let Some((generation, slug)) = self.urgent_notes.pop_front() {
            return Some(BgRequest::ReviewNote { generation, slug });
        }
        self.prefetch.pop_front()
    }
}

struct BgWorker {
    queue: Arc<(Mutex<WorkQueue>, Condvar)>,
    rx: mpsc::Receiver<BgResult>,
    handle: Option<thread::JoinHandle<()>>,
}

impl BgWorker {
    fn spawn(og: Omnigraph, paths: Paths, min_similarity: f32) -> Self {
        Self::spawn_with(move |req| match req {
            BgRequest::InboxReload { generation } => {
                let result = (|| -> Result<InboxSnapshot, Error> {
                    let inbox = notes::inbox(&og)?;
                    let embeddings = notes::inbox_embeddings(&og)?;
                    let review_count = review::list_proposals(&og)?.len();
                    let failed_count = Queue::open(&paths.state)?.failed()?.len();
                    Ok(InboxSnapshot {
                        inbox,
                        embeddings,
                        review_count,
                        failed_count,
                    })
                })();
                BgResult::InboxReload { generation, result }
            }
            BgRequest::ReviewReload { generation } => {
                let result = (|| -> Result<ReviewSnapshot, Error> {
                    let proposals = review::list_proposals(&og)?;
                    let state = ReviewState::load(&paths.review_json())?;
                    let hubs = review::hubs(&og)?;
                    let fetch_states = Queue::open(&paths.state)
                        .and_then(|queue| sources::fetch_states(&queue))?;
                    Ok(ReviewSnapshot {
                        proposals,
                        state,
                        hubs,
                        fetch_states,
                    })
                })();
                BgResult::ReviewReload { generation, result }
            }
            BgRequest::SimilarPermanent {
                generation,
                kind,
                slug,
                embedding,
            } => {
                let result =
                    ops::similar_permanent_in(&og, min_similarity, kind, &slug, embedding.as_deref());
                BgResult::SimilarPermanent {
                    generation,
                    key: (kind, slug),
                    result,
                }
            }
            BgRequest::ReviewNote { generation, slug } => {
                let result = notes::show_permanent(&og, &slug);
                BgResult::ReviewNote {
                    generation,
                    slug,
                    result,
                }
            }
            BgRequest::Write(note) => {
                let result = Queue::open(&paths.state)
                    .and_then(|queue| ops::write_with(&og, &queue, &paths, note.clone()));
                BgResult::Write { note, result }
            }
            BgRequest::Promote { from, title, body } => {
                let result = Queue::open(&paths.state)
                    .and_then(|queue| ops::promote_with(&og, &queue, &paths, &from, &title, &body));
                BgResult::Promote {
                    from,
                    title,
                    body,
                    result,
                }
            }
        })
    }

    fn spawn_with<F>(mut handle_req: F) -> Self
    where
        F: FnMut(BgRequest) -> BgResult + Send + 'static,
    {
        let queue = Arc::new((Mutex::new(WorkQueue::default()), Condvar::new()));
        let worker_queue = Arc::clone(&queue);
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || loop {
            let req = {
                let (lock, cvar) = &*worker_queue;
                let mut q = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                loop {
                    if let Some(req) = q.pop() {
                        q.in_flight = Some(req.clone());
                        break req;
                    }
                    if q.closed {
                        return;
                    }
                    q = match cvar.wait(q) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
            };
            let res = handle_req(req);
            {
                let (lock, _) = &*worker_queue;
                if let Ok(mut q) = lock.lock() {
                    q.in_flight = None;
                }
            }
            if tx.send(res).is_err() {
                return;
            }
        });
        Self {
            queue,
            rx,
            handle: Some(handle),
        }
    }

    fn request_inbox_reload(&self, generation: u64) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.inbox_reload = Some(generation);
        cvar.notify_one();
    }

    fn request_review_reload(&self, generation: u64) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.review_reload = Some(generation);
        cvar.notify_one();
    }

    fn request_similar_permanent(
        &self,
        generation: u64,
        kind: NoteKind,
        slug: String,
        embedding: Option<Vec<f32>>,
        urgent: bool,
    ) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.prefetch.retain(|r| {
            !matches!(r, BgRequest::SimilarPermanent { kind: k, slug: s, .. } if *k == kind && *s == slug)
        });
        if urgent {
            let prev = q.urgent_similar.replace((generation, kind, slug, embedding));
            if let Some((pg, pk, ps, pe)) = prev {
                let is_same = q
                    .urgent_similar
                    .as_ref()
                    .is_some_and(|(_, k, s, _)| *k == pk && *s == ps);
                if !is_same {
                    q.prefetch.push_front(BgRequest::SimilarPermanent {
                        generation: pg,
                        kind: pk,
                        slug: ps,
                        embedding: pe,
                    });
                }
            }
        } else if !q
            .urgent_similar
            .as_ref()
            .is_some_and(|(_, k, s, _)| *k == kind && *s == slug)
        {
            q.prefetch.push_back(BgRequest::SimilarPermanent {
                generation,
                kind,
                slug,
                embedding,
            });
        }
        cvar.notify_one();
    }

    fn request_write(&self, note: NewNote) {
        let (lock, cvar) = &*self.queue;
        // メモを落とさないよう、ロックが毒されていても積む
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.writes.push_back(WriteOp::Write(note));
        cvar.notify_one();
    }

    fn request_promote(&self, from: Vec<(NoteKind, String)>, title: String, body: String) {
        let (lock, cvar) = &*self.queue;
        // 昇格を落とさないよう、ロックが毒されていても積む
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.writes.push_back(WriteOp::Promote { from, title, body });
        cvar.notify_one();
    }

    fn request_review_note(&self, generation: u64, slug: String, urgent: bool) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.prefetch
            .retain(|r| !matches!(r, BgRequest::ReviewNote { slug: s, .. } if *s == slug));
        if urgent {
            q.urgent_notes.retain(|(_, s)| *s != slug);
            q.urgent_notes.push_front((generation, slug));
        } else if !q.urgent_notes.iter().any(|(_, s)| *s == slug) {
            q.prefetch.push_back(BgRequest::ReviewNote { generation, slug });
        }
        cvar.notify_one();
    }

    fn clear_pending_similar(&self) {
        let (lock, _) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.urgent_similar = None;
        q.prefetch
            .retain(|r| !matches!(r, BgRequest::SimilarPermanent { .. }));
    }

    fn clear_pending_review_notes(&self) {
        let (lock, _) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.urgent_notes.clear();
        q.prefetch.retain(|r| !matches!(r, BgRequest::ReviewNote { .. }));
    }

    fn poll(&self) -> Vec<BgResult> {
        let mut results = Vec::new();
        let mut disconnected = false;
        loop {
            match self.rx.try_recv() {
                Ok(res) => results.push(res),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            let (lock, _) = &*self.queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(req) = q.in_flight.take() {
                results.push(req.into_worker_stopped());
            }
            while let Some(req) = q.pop() {
                results.push(req.into_worker_stopped());
            }
        }
        results
    }
}

impl Drop for BgWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.queue;
        {
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            // 読み出しは捨てる。書き込みは worker が済ませてから終わる (メモを失わないため)
            q.inbox_reload = None;
            q.review_reload = None;
            q.urgent_similar = None;
            q.urgent_notes.clear();
            q.prefetch.clear();
            q.closed = true;
            cvar.notify_all();
        }
        // 途中の 1 件と残りの書き込みが終わるのを待つ。og.query の一時ファイルも残さない。
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// 実環境向けの `Store`。`Ctx` を通して Omnigraph と待ち行列へつなぐ。
pub struct CtxStore {
    ctx: Ctx,
    bg: BgWorker,
}

impl CtxStore {
    pub fn new(ctx: Ctx) -> Self {
        let bg = BgWorker::spawn(ctx.og.clone(), ctx.paths.clone(), ctx.config.link.inbox_similarity);
        Self { ctx, bg }
    }
}

impl Store for CtxStore {
    fn inbox(&mut self) -> Result<Vec<InboxItem>, Error> {
        notes::inbox(&self.ctx.og)
    }

    fn inbox_embeddings(&mut self) -> Result<HashMap<(NoteKind, String), Vec<f32>>, Error> {
        notes::inbox_embeddings(&self.ctx.og)
    }

    fn request_inbox_reload(&mut self, generation: u64) {
        self.bg.request_inbox_reload(generation);
    }

    fn request_similar_permanent(
        &mut self,
        generation: u64,
        kind: NoteKind,
        slug: &str,
        embedding: Option<Vec<f32>>,
        urgent: bool,
    ) {
        self.bg
            .request_similar_permanent(generation, kind, slug.to_string(), embedding, urgent);
    }

    fn clear_pending_similar(&mut self) {
        self.bg.clear_pending_similar();
    }

    fn sources(&mut self) -> Result<Vec<SourceSummary>, Error> {
        notes::sources(&self.ctx.og)
    }

    fn request_write(&mut self, note: NewNote) {
        self.bg.request_write(note);
    }

    fn request_promote(&mut self, from: Vec<(NoteKind, String)>, title: String, body: String) {
        self.bg.request_promote(from, title, body);
    }

    fn delete(&mut self, notes: &[(NoteKind, String)]) -> Result<(), Error> {
        notes::delete_notes(&self.ctx.og, notes)
    }

    fn proposals(&mut self) -> Result<(Vec<Proposal>, ReviewState), Error> {
        let props = review::list_proposals(&self.ctx.og)?;
        let state = ReviewState::load(&self.ctx.paths.review_json())?;
        Ok((props, state))
    }

    fn request_review_reload(&mut self, generation: u64) {
        self.bg.request_review_reload(generation);
    }

    fn request_review_note(&mut self, generation: u64, slug: &str, urgent: bool) {
        self.bg.request_review_note(generation, slug.to_string(), urgent);
    }

    fn clear_pending_review_notes(&mut self) {
        self.bg.clear_pending_review_notes();
    }

    fn poll_background(&mut self) -> Vec<BgResult> {
        self.bg.poll()
    }

    fn hubs(&mut self) -> Result<Vec<HubSummary>, Error> {
        review::hubs(&self.ctx.og)
    }

    fn decide(&mut self, key: &str, decision: Option<Decision>) -> Result<(), Error> {
        review::decide(
            &self.ctx.og,
            &self.ctx.paths.review_json(),
            &self.ctx.paths.review_lock(),
            key,
            decision,
        )
    }

    fn rehub(&mut self, key: &str, hub: &str) -> Result<Rehubbed, Error> {
        review::rehub(
            &self.ctx.og,
            &self.ctx.paths.review_json(),
            &self.ctx.paths.review_lock(),
            key,
            hub,
        )
    }

    fn unrehub(&mut self, r: &Rehubbed) -> Result<(), Error> {
        review::unrehub(
            &self.ctx.og,
            &self.ctx.paths.review_json(),
            &self.ctx.paths.review_lock(),
            r,
        )
    }

    fn edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error> {
        sources::edit(&self.ctx.og, &self.ctx.paths.review_lock(), id, field, value)
    }

    fn change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error> {
        ops::change_source_input(&self.ctx, id, input)
    }

    fn fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error> {
        sources::fetch_states(&self.ctx.queue)
    }

    fn merge(&mut self) -> Result<Done<Summary>, Error> {
        ops::merge(&self.ctx)
    }

    fn failed(&mut self) -> Result<Vec<Entry>, Error> {
        self.ctx.queue.failed()
    }

    fn retry(&mut self, id: &str) -> Result<Done<()>, Error> {
        ops::retry(&self.ctx, id)
    }

    fn retry_all(&mut self) -> Result<Done<usize>, Error> {
        ops::retry_all(&self.ctx)
    }

    fn discard(&mut self, id: &str) -> Result<(), Error> {
        self.ctx.queue.discard_failed(id)
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotedCall {
    pub from: Vec<(NoteKind, String)>,
    pub title: String,
    pub body: String,
}

#[cfg(test)]
#[derive(Default)]
pub struct FakeStore {
    pub inbox: Vec<InboxItem>,
    pub embeddings: HashMap<(NoteKind, String), Vec<f32>>,
    pub similar_permanent: HashMap<(NoteKind, String), Vec<Near>>,
    pub sources: Vec<SourceSummary>,
    pub proposals: Vec<Proposal>,
    pub review_state: ReviewState,
    pub notes: HashMap<String, Note>,
    pub hubs: Vec<HubSummary>,
    pub fetch_states: HashMap<String, FetchState>,
    pub failed: Vec<Entry>,
    pub calls: Vec<String>,
    pub written: Vec<NewNote>,
    pub promoted: Vec<PromotedCall>,
    pub deleted: Vec<Vec<(NoteKind, String)>>,
    pub source_edits: Vec<(String, Field, String)>,
    pub write_result: Option<Result<Done<WriteOutcome>, Error>>,
    pub edit_source_result: Option<Result<(), Error>>,
    pub source_inputs: Vec<(String, String)>,
    pub change_source_input_result: Option<Result<Done<Relinked>, Error>>,
    pub fail_with: Option<Error>,
    pub defer_background: bool,
    pub pending_bg: Vec<BgResult>,
    pub ready_bg: Vec<BgResult>,
}

#[cfg(test)]
impl FakeStore {
    pub fn flush_background(&mut self) {
        self.ready_bg.append(&mut self.pending_bg);
    }

    fn push_bg(&mut self, ev: BgResult) {
        if self.defer_background {
            self.pending_bg.push(ev);
        } else {
            self.ready_bg.push(ev);
        }
    }

    fn check_err(&mut self, name: &str) -> Result<(), Error> {
        self.calls.push(name.to_string());
        if let Some(ref e) = self.fail_with {
            return Err(match e {
                Error::Transient(m) => Error::Transient(m.clone()),
                Error::Permanent(m) => Error::Permanent(m.clone()),
                Error::Invalid(m) => Error::Invalid(m.clone()),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
impl Store for FakeStore {
    fn inbox(&mut self) -> Result<Vec<InboxItem>, Error> {
        self.check_err("inbox")?;
        Ok(self.inbox.clone())
    }

    fn inbox_embeddings(&mut self) -> Result<HashMap<(NoteKind, String), Vec<f32>>, Error> {
        self.check_err("inbox_embeddings")?;
        Ok(self.embeddings.clone())
    }

    fn request_inbox_reload(&mut self, generation: u64) {
        let result = self.check_err("inbox_reload").map(|()| InboxSnapshot {
            inbox: self.inbox.clone(),
            embeddings: self.embeddings.clone(),
            review_count: self.proposals.len(),
            failed_count: self.failed.len(),
        });
        self.push_bg(BgResult::InboxReload { generation, result });
    }

    fn request_similar_permanent(
        &mut self,
        generation: u64,
        kind: NoteKind,
        slug: &str,
        _embedding: Option<Vec<f32>>,
        _urgent: bool,
    ) {
        let result = self
            .check_err("similar_permanent")
            .map(|()| self.similar_permanent.get(&(kind, slug.to_string())).cloned().unwrap_or_default());
        self.push_bg(BgResult::SimilarPermanent {
            generation,
            key: (kind, slug.to_string()),
            result,
        });
    }

    fn clear_pending_similar(&mut self) {
        self.pending_bg
            .retain(|e| !matches!(e, BgResult::SimilarPermanent { .. }));
    }

    fn sources(&mut self) -> Result<Vec<SourceSummary>, Error> {
        self.check_err("sources")?;
        Ok(self.sources.clone())
    }

    fn request_write(&mut self, note: NewNote) {
        let result = self.check_err("write").and_then(|()| {
            self.written.push(note.clone());
            if let Some(res) = self.write_result.take() {
                return res;
            }
            let slug = notes::note_slug(note.created.naive_local());
            Ok(Done {
                value: WriteOutcome::Saved(slug),
                queue_warning: None,
                worker_warning: None,
            })
        });
        self.push_bg(BgResult::Write { note, result });
    }

    fn request_promote(&mut self, from: Vec<(NoteKind, String)>, title: String, body: String) {
        let result = self.check_err("promote").map(|()| {
            self.promoted.push(PromotedCall {
                from: from.clone(),
                title: title.clone(),
                body: body.clone(),
            });
            Done {
                value: "20261125000000".to_string(),
                queue_warning: None,
                worker_warning: None,
            }
        });
        self.push_bg(BgResult::Promote {
            from,
            title,
            body,
            result,
        });
    }

    fn delete(&mut self, notes: &[(NoteKind, String)]) -> Result<(), Error> {
        self.check_err("delete")?;
        self.deleted.push(notes.to_vec());
        self.inbox.retain(|item| !notes.iter().any(|(k, s)| *k == item.kind && s == &item.slug));
        Ok(())
    }

    fn proposals(&mut self) -> Result<(Vec<Proposal>, ReviewState), Error> {
        self.check_err("proposals")?;
        Ok((self.proposals.clone(), self.review_state.clone()))
    }

    fn request_review_reload(&mut self, generation: u64) {
        let result = self.check_err("review_reload").map(|()| ReviewSnapshot {
            proposals: self.proposals.clone(),
            state: self.review_state.clone(),
            hubs: self.hubs.clone(),
            fetch_states: self.fetch_states.clone(),
        });
        self.push_bg(BgResult::ReviewReload { generation, result });
    }

    fn request_review_note(&mut self, generation: u64, slug: &str, _urgent: bool) {
        let result = self.check_err("note").and_then(|()| {
            self.notes
                .get(slug)
                .cloned()
                .ok_or_else(|| Error::Permanent(format!("note not found: {slug}")))
        });
        self.push_bg(BgResult::ReviewNote {
            generation,
            slug: slug.to_string(),
            result,
        });
    }

    fn clear_pending_review_notes(&mut self) {
        self.pending_bg.retain(|e| !matches!(e, BgResult::ReviewNote { .. }));
    }

    fn poll_background(&mut self) -> Vec<BgResult> {
        std::mem::take(&mut self.ready_bg)
    }

    fn hubs(&mut self) -> Result<Vec<HubSummary>, Error> {
        self.check_err("hubs")?;
        Ok(self.hubs.clone())
    }

    fn decide(&mut self, key: &str, decision: Option<Decision>) -> Result<(), Error> {
        self.check_err("decide")?;
        match decision {
            Some(d) => {
                self.review_state.decisions.insert(key.to_string(), d);
            }
            None => {
                self.review_state.decisions.remove(key);
            }
        }
        Ok(())
    }

    fn rehub(&mut self, key: &str, hub: &str) -> Result<Rehubbed, Error> {
        self.check_err("rehub")?;
        Ok(Rehubbed {
            old_key: key.to_string(),
            new_key: format!("hub:{hub}:"),
            hub: hub.to_string(),
            note: String::new(),
            created: true,
            previous: None,
            new_previous: None,
        })
    }

    fn unrehub(&mut self, _r: &Rehubbed) -> Result<(), Error> {
        self.check_err("unrehub")?;
        Ok(())
    }

    fn change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error> {
        self.check_err("change_source_input")?;
        self.source_inputs.push((id.to_string(), input.to_string()));
        self.change_source_input_result.take().expect("change_source_input_result を入れてから呼ぶ")
    }

    fn edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error> {
        self.check_err("edit_source")?;
        self.source_edits
            .push((id.to_string(), field, value.to_string()));
        if let Some(res) = self.edit_source_result.take() {
            return res;
        }
        for p in &mut self.proposals {
            if let Proposal::Source { row, changed } = p {
                if row.id == id {
                    match field {
                        Field::Title => row.title = value.to_string(),
                        Field::Author => {
                            row.author = if value.is_empty() {
                                None
                            } else {
                                Some(value.to_string())
                            };
                        }
                        Field::Year => row.year = value.parse().ok(),
                        Field::Slug => row.slug = value.to_string(),
                        Field::Input => panic!("input は change_source_input で直す"),
                    }
                    *changed = true;
                }
            }
        }
        let mut sources = Vec::new();
        let mut rest = Vec::new();
        for p in self.proposals.drain(..) {
            match p {
                Proposal::Source { row, changed } => sources.push((changed, row)),
                other => rest.push(other),
            }
        }
        sources.sort_by(|(cx, rx), (cy, ry)| (!*cx).cmp(&!*cy).then_with(|| rx.id.cmp(&ry.id)));
        self.proposals = sources
            .into_iter()
            .map(|(changed, row)| Proposal::Source { row, changed })
            .chain(rest)
            .collect();
        Ok(())
    }

    fn fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error> {
        self.check_err("fetch_states")?;
        Ok(self.fetch_states.clone())
    }

    fn merge(&mut self) -> Result<Done<Summary>, Error> {
        self.check_err("merge")?;
        Ok(Done {
            value: Summary { links: 0, hubs: 0, sources: 0 },
            queue_warning: None,
            worker_warning: None,
        })
    }

    fn failed(&mut self) -> Result<Vec<Entry>, Error> {
        self.check_err("failed")?;
        Ok(self.failed.clone())
    }

    fn retry(&mut self, id: &str) -> Result<Done<()>, Error> {
        self.check_err("retry")?;
        self.failed.retain(|e| e.id != id);
        Ok(Done { value: (), queue_warning: None, worker_warning: None })
    }

    fn retry_all(&mut self) -> Result<Done<usize>, Error> {
        self.check_err("retry_all")?;
        let count = self.failed.len();
        self.failed.clear();
        Ok(Done { value: count, queue_warning: None, worker_warning: None })
    }

    fn discard(&mut self, id: &str) -> Result<(), Error> {
        self.check_err("discard")?;
        self.failed.retain(|e| e.id != id);
        Ok(())
    }
}

#[cfg(test)]
impl Store for std::rc::Rc<std::cell::RefCell<FakeStore>> {
    fn inbox(&mut self) -> Result<Vec<InboxItem>, Error> { self.borrow_mut().inbox() }
    fn inbox_embeddings(&mut self) -> Result<HashMap<(NoteKind, String), Vec<f32>>, Error> { self.borrow_mut().inbox_embeddings() }
    fn request_inbox_reload(&mut self, generation: u64) { self.borrow_mut().request_inbox_reload(generation) }
    fn request_similar_permanent(
        &mut self,
        generation: u64,
        kind: NoteKind,
        slug: &str,
        embedding: Option<Vec<f32>>,
        urgent: bool,
    ) {
        self.borrow_mut()
            .request_similar_permanent(generation, kind, slug, embedding, urgent);
    }
    fn clear_pending_similar(&mut self) { self.borrow_mut().clear_pending_similar() }
    fn sources(&mut self) -> Result<Vec<SourceSummary>, Error> { self.borrow_mut().sources() }
    fn request_write(&mut self, note: NewNote) { self.borrow_mut().request_write(note) }
    fn request_promote(&mut self, from: Vec<(NoteKind, String)>, title: String, body: String) {
        self.borrow_mut().request_promote(from, title, body);
    }
    fn delete(&mut self, notes: &[(NoteKind, String)]) -> Result<(), Error> { self.borrow_mut().delete(notes) }
    fn proposals(&mut self) -> Result<(Vec<Proposal>, ReviewState), Error> { self.borrow_mut().proposals() }
    fn request_review_reload(&mut self, generation: u64) { self.borrow_mut().request_review_reload(generation) }
    fn request_review_note(&mut self, generation: u64, slug: &str, urgent: bool) {
        self.borrow_mut().request_review_note(generation, slug, urgent);
    }
    fn clear_pending_review_notes(&mut self) { self.borrow_mut().clear_pending_review_notes() }
    fn poll_background(&mut self) -> Vec<BgResult> { self.borrow_mut().poll_background() }
    fn hubs(&mut self) -> Result<Vec<HubSummary>, Error> { self.borrow_mut().hubs() }
    fn decide(&mut self, key: &str, decision: Option<Decision>) -> Result<(), Error> { self.borrow_mut().decide(key, decision) }
    fn rehub(&mut self, key: &str, hub: &str) -> Result<Rehubbed, Error> { self.borrow_mut().rehub(key, hub) }
    fn unrehub(&mut self, r: &Rehubbed) -> Result<(), Error> { self.borrow_mut().unrehub(r) }
    fn edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error> {
        self.borrow_mut().edit_source(id, field, value)
    }
    fn change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error> {
        self.borrow_mut().change_source_input(id, input)
    }
    fn fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error> {
        self.borrow_mut().fetch_states()
    }
    fn merge(&mut self) -> Result<Done<Summary>, Error> { self.borrow_mut().merge() }
    fn failed(&mut self) -> Result<Vec<Entry>, Error> { self.borrow_mut().failed() }
    fn retry(&mut self, id: &str) -> Result<Done<()>, Error> { self.borrow_mut().retry(id) }
    fn retry_all(&mut self) -> Result<Done<usize>, Error> { self.borrow_mut().retry_all() }
    fn discard(&mut self, id: &str) -> Result<(), Error> { self.borrow_mut().discard(id) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{App, Effect, MessageKind, Settings};
    use crate::tui::keys::Keymap;
    use crate::tui::theme::Theme;
    use chrono::Local;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::time::{Duration, Instant};

    fn test_note(body: &str) -> NewNote {
        NewNote {
            body: body.to_string(),
            source: None,
            locator: None,
            created: Local::now(),
        }
    }

    fn wait_for_worker_exit(worker: &BgWorker) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !worker.handle.as_ref().is_some_and(|h| h.is_finished()) {
            assert!(Instant::now() < deadline, "worker thread did not finish in time");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn bg_worker_reports_in_flight_and_queued_writes_when_thread_panics() {
        let (started_tx, started_rx) = mpsc::channel();
        let (panic_tx, panic_rx) = mpsc::channel();
        let worker = BgWorker::spawn_with(move |_req| {
            let _ = started_tx.send(());
            let _ = panic_rx.recv();
            panic!("boom");
        });

        worker.request_write(test_note("first"));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.request_write(test_note("second"));
        panic_tx.send(()).unwrap();
        wait_for_worker_exit(&worker);

        let results = worker.poll();
        assert_eq!(results.len(), 2);
        let bodies: Vec<String> = results
            .into_iter()
            .map(|r| match r {
                BgResult::Write { note, result } => {
                    assert!(matches!(result, Err(Error::Permanent(_))));
                    note.body
                }
                other => panic!("unexpected result: {other:?}"),
            })
            .collect();
        assert_eq!(bodies, vec!["first", "second"]);

        // スレッド終了後の追加依頼もすべて Err で返る
        worker.request_write(test_note("third"));
        worker.request_promote(vec![(NoteKind::Fleeting, "f1".into())], "t".into(), "b".into());
        worker.request_inbox_reload(1);
        worker.request_similar_permanent(2, NoteKind::Fleeting, "s1".into(), None, true);
        worker.request_review_note(3, "p1".into(), true);
        worker.request_review_reload(4);

        let after = worker.poll();
        assert_eq!(after.len(), 6);
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::Write { note, result: Err(Error::Permanent(_)) } if note.body == "third"
        )));
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::Promote { title, body, result: Err(Error::Permanent(_)), .. } if title == "t" && body == "b"
        )));
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::InboxReload { generation: 1, result: Err(Error::Permanent(_)) }
        )));
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::SimilarPermanent { generation: 2, key: (NoteKind::Fleeting, s), result: Err(Error::Permanent(_)) } if s == "s1"
        )));
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::ReviewNote { generation: 3, slug, result: Err(Error::Permanent(_)) } if slug == "p1"
        )));
        assert!(after.iter().any(|r| matches!(
            r,
            BgResult::ReviewReload { generation: 4, result: Err(Error::Permanent(_)) }
        )));
    }

    struct BgTestStore {
        inner: FakeStore,
        bg: BgWorker,
    }

    impl Store for BgTestStore {
        fn inbox(&mut self) -> Result<Vec<InboxItem>, Error> { self.inner.inbox() }
        fn inbox_embeddings(&mut self) -> Result<HashMap<(NoteKind, String), Vec<f32>>, Error> {
            self.inner.inbox_embeddings()
        }
        fn request_inbox_reload(&mut self, generation: u64) {
            self.bg.request_inbox_reload(generation);
        }
        fn request_similar_permanent(
            &mut self,
            generation: u64,
            kind: NoteKind,
            slug: &str,
            embedding: Option<Vec<f32>>,
            urgent: bool,
        ) {
            self.bg
                .request_similar_permanent(generation, kind, slug.to_string(), embedding, urgent);
        }
        fn clear_pending_similar(&mut self) { self.bg.clear_pending_similar(); }
        fn sources(&mut self) -> Result<Vec<SourceSummary>, Error> { self.inner.sources() }
        fn request_write(&mut self, note: NewNote) { self.bg.request_write(note); }
        fn request_promote(&mut self, from: Vec<(NoteKind, String)>, title: String, body: String) {
            self.bg.request_promote(from, title, body);
        }
        fn delete(&mut self, notes: &[(NoteKind, String)]) -> Result<(), Error> { self.inner.delete(notes) }
        fn proposals(&mut self) -> Result<(Vec<Proposal>, ReviewState), Error> { self.inner.proposals() }
        fn request_review_reload(&mut self, generation: u64) {
            self.bg.request_review_reload(generation);
        }
        fn request_review_note(&mut self, generation: u64, slug: &str, urgent: bool) {
            self.bg.request_review_note(generation, slug.to_string(), urgent);
        }
        fn clear_pending_review_notes(&mut self) { self.bg.clear_pending_review_notes(); }
        fn poll_background(&mut self) -> Vec<BgResult> { self.bg.poll() }
        fn hubs(&mut self) -> Result<Vec<HubSummary>, Error> { self.inner.hubs() }
        fn decide(&mut self, key: &str, decision: Option<Decision>) -> Result<(), Error> {
            self.inner.decide(key, decision)
        }
        fn rehub(&mut self, key: &str, hub: &str) -> Result<Rehubbed, Error> { self.inner.rehub(key, hub) }
        fn unrehub(&mut self, r: &Rehubbed) -> Result<(), Error> { self.inner.unrehub(r) }
        fn edit_source(&mut self, id: &str, field: Field, value: &str) -> Result<(), Error> {
            self.inner.edit_source(id, field, value)
        }
        fn change_source_input(&mut self, id: &str, input: &str) -> Result<Done<Relinked>, Error> {
            self.inner.change_source_input(id, input)
        }
        fn fetch_states(&mut self) -> Result<HashMap<String, FetchState>, Error> {
            self.inner.fetch_states()
        }
        fn merge(&mut self) -> Result<Done<Summary>, Error> { self.inner.merge() }
        fn failed(&mut self) -> Result<Vec<Entry>, Error> { self.inner.failed() }
        fn retry(&mut self, id: &str) -> Result<Done<()>, Error> { self.inner.retry(id) }
        fn retry_all(&mut self) -> Result<Done<usize>, Error> { self.inner.retry_all() }
        fn discard(&mut self, id: &str) -> Result<(), Error> { self.inner.discard(id) }
    }

    #[test]
    fn app_recovers_from_bg_worker_panic() {
        let (started_tx, started_rx) = mpsc::channel();
        let (panic_tx, panic_rx) = mpsc::channel();
        let bg = BgWorker::spawn_with(move |req| match req {
            BgRequest::Write(_) => {
                let _ = started_tx.send(());
                let _ = panic_rx.recv();
                panic!("worker crashed during write");
            }
            other => other.into_worker_stopped(),
        });

        let store = BgTestStore {
            inner: FakeStore::default(),
            bg,
        };
        let settings = Settings {
            inbox_similarity: 0.5,
            locator: false,
            theme: Theme::default(),
            keys: Keymap::default(),
        };
        let mut app = App::new(Box::new(store), settings);

        // 書き込みフォームを開いて送信する
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.on_paste("unsaved memo");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(app.is_saving());

        // 保存中に q を押して終了を予約する
        assert_eq!(
            app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
            None
        );
        assert!(app.is_quit_pending());

        // ワーカーを panic させる
        panic_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.poll_background() {
            assert!(Instant::now() < deadline, "app did not observe worker panic");
            thread::sleep(Duration::from_millis(5));
        }

        // Saving... が消え、書いた中身が欄に戻り、エラーが出て、終了予約も外れる
        assert!(!app.is_saving());
        assert!(!app.is_quit_pending());
        assert!(!app.has_pending_loads());
        let form = app.write_form().expect("write form should be restored");
        assert_eq!(form.body.text(), "unsaved memo");
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
        assert!(app.message().is_some_and(|m| m.contains("stopped")));

        // フォームを閉じてレビュー画面へ行って戻っても、読み込み待ちが残らず終了できる
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert!(!app.has_pending_loads());
        assert_eq!(
            app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
            Some(Effect::Quit)
        );
    }
}
