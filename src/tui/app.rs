use crate::error::Error;
use crate::notes::{InboxItem, Near, NewNote, Note, NoteKind, SourceSummary};
use crate::ops::{Done, WriteOutcome};
use crate::queue::Entry;
use crate::review::{Decision, HubSummary, Proposal, Rehubbed};
use crate::source_ref::{kind_hint, source_url};
use crate::sources::{FetchState, Field};
use crate::tui::draft;
use crate::tui::input::LineInput;
use crate::tui::keys::{Action, Keymap, Resolved, Screen};
use crate::tui::store::{BgResult, InboxSnapshot, ReviewSnapshot, Store};
use crate::tui::theme::Theme;
use chrono::{DateTime, Local, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Message {
    kind: MessageKind,
    text: String,
}

pub struct Settings {
    pub inbox_similarity: f32,
    pub locator: bool,
    pub theme: Theme,
    pub keys: Keymap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Quit,
    Edit { draft: String },
    Open(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteField {
    Body,
    Source,
    Locator,
}

pub struct WriteForm {
    pub body: LineInput,
    pub source: LineInput,
    pub locator: LineInput,
    pub focus: WriteField,
    sources: Vec<SourceSummary>,
}

impl WriteForm {
    /// 出典の入力に前方一致する最初の登録済み slug の残りを返す。
    pub fn source_suggestion(&self) -> Option<&str> {
        let input = self.source.text();
        if input.is_empty() {
            return None;
        }
        if self.sources.iter().any(|s| s.slug == input) {
            return None;
        }
        self.sources
            .iter()
            .find_map(|s| s.slug.strip_prefix(input).filter(|rest| !rest.is_empty()))
    }

    /// 位置の欄に出す薄い入力例を返す。位置に入力があれば出さない。
    pub fn locator_hint(&self) -> Option<&'static str> {
        if !self.locator.text().is_empty() {
            return None;
        }
        let src = self.source.text().trim();
        if src.is_empty() {
            return None;
        }
        let kind = self
            .sources
            .iter()
            .find(|s| s.slug == src)
            .map(|s| s.kind.as_str())
            .or_else(|| kind_hint(src))?;
        match kind {
            "book" => Some("p.42 / ch.3"),
            "paper" => Some("sec.3.2 / fig.4"),
            "article" => Some("heading"),
            "video" => Some("12:30"),
            "talk" => Some("slide 14"),
            _ => None,
        }
    }
}

enum PromoteState {
    Title {
        from: Vec<(NoteKind, String)>,
        input: LineInput,
    },
    Editing {
        from: Vec<(NoteKind, String)>,
        title: String,
    },
}

pub struct HubPicker {
    pub hubs: Vec<HubSummary>,
    pub cursor: usize,
}

pub struct SourceFieldPicker {
    pub fields: [Field; 5],
    pub cursor: usize,
}

impl SourceFieldPicker {
    fn new() -> Self {
        Self {
            fields: [Field::Title, Field::Author, Field::Year, Field::Slug, Field::Input],
            cursor: 0,
        }
    }
}

pub struct SourceEdit {
    pub id: String,
    pub field: Field,
    pub input: LineInput,
}

enum ReviewEdit {
    Decide {
        cursor: usize,
        key: String,
        prev: Option<Decision>,
        next: Option<Decision>,
    },
    Rehub {
        cursor: usize,
        hub_slug: String,
        rehubbed: Rehubbed,
    },
}

pub struct App {
    store: Box<dyn Store>,
    settings: Settings,
    screen: Screen,
    inbox: Vec<InboxItem>,
    embeddings: HashMap<(NoteKind, String), Vec<f32>>,
    similar_cache: HashMap<(NoteKind, String), Vec<Near>>,
    similar_pending: HashSet<(NoteKind, String)>,
    inbox_generation: u64,
    inbox_reload_generation: u64,
    inbox_reload_pending: bool,
    selected: HashSet<(NoteKind, String)>,
    cursor: usize,
    detail_scroll: Cell<u16>,
    pending_key: Option<KeyEvent>,
    message: Option<Message>,
    review_count: usize,
    failed_count: usize,
    show_help: bool,
    write_form: Option<WriteForm>,
    promote: Option<PromoteState>,
    saved_promote_body: Option<String>,
    confirm_delete: Option<Vec<(NoteKind, String)>>,
    proposals: Vec<Proposal>,
    review_decisions: BTreeMap<String, Decision>,
    review_cursor: usize,
    review_notes: HashMap<String, Note>,
    review_notes_pending: HashSet<String>,
    review_generation: u64,
    review_loaded: bool,
    review_reload_pending: bool,
    review_focus_key: Option<String>,
    saving: usize,
    promoting: usize,
    promoting_notes: HashSet<(NoteKind, String)>,
    /// 保存に失敗して、まだ欄に戻せていないメモと、そのエラー
    failed_writes: VecDeque<(NewNote, String)>,
    /// 保存が終わったら終える
    quit_pending: bool,
    hubs: Vec<HubSummary>,
    fetch_states: HashMap<String, FetchState>,
    review_undo: Vec<ReviewEdit>,
    review_redo: Vec<ReviewEdit>,
    review_reason: Option<LineInput>,
    hub_picker: Option<HubPicker>,
    source_field_picker: Option<SourceFieldPicker>,
    source_edit: Option<SourceEdit>,
    confirm_merge: bool,
    failed: Vec<Entry>,
    failed_cursor: usize,
    failed_scroll: u16,
    confirm_discard: Option<String>,
}

impl App {
    pub fn new(store: Box<dyn Store>, settings: Settings) -> Self {
        let mut app = Self {
            store,
            settings,
            screen: Screen::Inbox,
            inbox: Vec::new(),
            embeddings: HashMap::new(),
            similar_cache: HashMap::new(),
            similar_pending: HashSet::new(),
            inbox_generation: 0,
            inbox_reload_generation: 0,
            inbox_reload_pending: false,
            selected: HashSet::new(),
            cursor: 0,
            detail_scroll: Cell::new(0),
            pending_key: None,
            message: None,
            review_count: 0,
            failed_count: 0,
            show_help: false,
            write_form: None,
            promote: None,
            saved_promote_body: None,
            confirm_delete: None,
            proposals: Vec::new(),
            review_decisions: BTreeMap::new(),
            review_cursor: 0,
            review_notes: HashMap::new(),
            review_notes_pending: HashSet::new(),
            review_generation: 0,
            review_loaded: false,
            review_reload_pending: false,
            review_focus_key: None,
            saving: 0,
            promoting: 0,
            promoting_notes: HashSet::new(),
            failed_writes: VecDeque::new(),
            quit_pending: false,
            hubs: Vec::new(),
            fetch_states: HashMap::new(),
            review_undo: Vec::new(),
            review_redo: Vec::new(),
            review_reason: None,
            hub_picker: None,
            source_field_picker: None,
            source_edit: None,
            confirm_merge: false,
            failed: Vec::new(),
            failed_cursor: 0,
            failed_scroll: 0,
            confirm_discard: None,
        };
        app.reload_inbox();
        app
    }

    fn set_info(&mut self, msg: impl Into<String>) {
        self.message = Some(Message {
            kind: MessageKind::Info,
            text: msg.into(),
        });
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.message = Some(Message {
            kind: MessageKind::Error,
            text: msg.into(),
        });
    }

    fn record_error(&mut self, msg: String) {
        if self.message.is_none() {
            self.set_error(msg);
        }
    }

    pub fn reload_inbox(&mut self) {
        self.inbox_reload_generation = self.inbox_reload_generation.wrapping_add(1);
        self.inbox_reload_pending = false;
        self.inbox_generation = self.inbox_generation.wrapping_add(1);
        self.similar_cache.clear();
        self.similar_pending.clear();
        self.store.clear_pending_similar();
        self.embeddings.clear();
        self.detail_scroll.set(0);

        match self.store.inbox() {
            Ok(mut items) => {
                items.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.slug.cmp(&b.slug)));
                self.inbox = items;
                if self.inbox.is_empty() {
                    self.cursor = 0;
                    self.selected.clear();
                } else {
                    self.cursor = self.cursor.min(self.inbox.len() - 1);
                    self.selected
                        .retain(|k| self.inbox.iter().any(|i| i.kind == k.0 && i.slug == k.1));
                }
            }
            Err(e) => {
                self.inbox.clear();
                self.cursor = 0;
                self.selected.clear();
                self.record_error(e.to_string());
            }
        }

        match self.store.inbox_embeddings() {
            Ok(emb) => self.embeddings = emb,
            Err(e) => self.record_error(e.to_string()),
        }

        match self.store.proposals() {
            Ok((props, _state)) => self.review_count = props.len(),
            Err(e) => self.record_error(e.to_string()),
        }

        match self.store.failed() {
            Ok(entries) => self.failed_count = entries.len(),
            Err(e) => self.record_error(e.to_string()),
        }

        self.ensure_similar_permanent();
        self.prefetch_similar_permanent();
        self.poll_background();
    }

    fn ensure_similar_permanent(&mut self) {
        let Some(item) = self.inbox.get(self.cursor) else {
            return;
        };
        let key = (item.kind, item.slug.clone());
        if self.similar_cache.contains_key(&key) {
            return;
        }
        let embedding = self.embeddings.get(&key).cloned();
        self.similar_pending.insert(key.clone());
        self.store.request_similar_permanent(
            self.inbox_generation,
            item.kind,
            &item.slug,
            embedding,
            true,
        );
        self.poll_background();
    }

    fn prefetch_similar_permanent(&mut self) {
        let len = self.inbox.len();
        if len <= 1 {
            return;
        }
        let mut order = Vec::with_capacity(len - 1);
        for dist in 1..len {
            if self.cursor + dist < len {
                order.push(self.cursor + dist);
            }
            if let Some(prev) = self.cursor.checked_sub(dist) {
                order.push(prev);
            }
        }
        for idx in order {
            let kind = self.inbox[idx].kind;
            let slug = self.inbox[idx].slug.clone();
            let key = (kind, slug.clone());
            if self.similar_cache.contains_key(&key) || self.similar_pending.contains(&key) {
                continue;
            }
            let embedding = self.embeddings.get(&key).cloned();
            self.similar_pending.insert(key);
            self.store
                .request_similar_permanent(self.inbox_generation, kind, &slug, embedding, false);
        }
    }

    fn request_inbox_reload(&mut self) {
        self.inbox_reload_generation = self.inbox_reload_generation.wrapping_add(1);
        self.inbox_reload_pending = true;
        self.store.request_inbox_reload(self.inbox_reload_generation);
    }

    fn return_to_inbox(&mut self) {
        self.screen = Screen::Inbox;
        self.show_help = false;
        self.request_inbox_reload();
        self.poll_background();
    }

    fn apply_inbox_snapshot(&mut self, mut snapshot: InboxSnapshot) {
        let current_key = self.current_item().map(|i| (i.kind, i.slug.clone()));
        snapshot
            .inbox
            .sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.slug.cmp(&b.slug)));
        self.inbox = snapshot.inbox;
        if self.inbox.is_empty() {
            self.cursor = 0;
            self.selected.clear();
            self.detail_scroll.set(0);
        } else {
            let kept = current_key.and_then(|(kind, slug)| {
                self.inbox.iter().position(|i| i.kind == kind && i.slug == slug)
            });
            match kept {
                Some(idx) => {
                    self.cursor = idx;
                }
                None => {
                    self.cursor = self.cursor.min(self.inbox.len() - 1);
                    self.detail_scroll.set(0);
                }
            }
            self.selected
                .retain(|k| self.inbox.iter().any(|i| i.kind == k.0 && i.slug == k.1));
        }
        self.embeddings = snapshot.embeddings;
        self.review_count = snapshot.review_count;
        self.failed_count = snapshot.failed_count;

        self.inbox_generation = self.inbox_generation.wrapping_add(1);
        self.similar_cache.clear();
        self.similar_pending.clear();
        self.store.clear_pending_similar();
        if self.screen == Screen::Inbox {
            self.ensure_similar_permanent();
            self.prefetch_similar_permanent();
        }
    }

    pub fn has_pending_loads(&self) -> bool {
        !self.similar_pending.is_empty()
            || !self.review_notes_pending.is_empty()
            || self.inbox_reload_pending
            || self.review_reload_pending
            || self.saving > 0
            || self.promoting > 0
    }

    /// 初めてレビュー画面を開いて一覧の読み込みを待っている間 true。
    pub fn is_review_loading(&self) -> bool {
        !self.review_loaded && self.review_reload_pending
    }

    /// 裏で書き込み中のメモがあるか。
    pub fn is_saving(&self) -> bool {
        self.saving > 0
    }

    /// 裏で昇格中のノートがあるか。
    pub fn is_promoting(&self) -> bool {
        self.promoting > 0
    }

    /// 保存が終わったら終える予約が入っているか。
    pub fn is_quit_pending(&self) -> bool {
        self.quit_pending
    }

    /// 終える予約があり、保存と昇格が全部終わって、戻すメモも無いとき true。
    pub fn should_quit(&self) -> bool {
        self.quit_pending && self.saving == 0 && self.promoting == 0 && self.failed_writes.is_empty()
    }

    /// inbox から開く欄や確認が、どれも開いていないか。
    fn can_restore_form(&self) -> bool {
        self.screen == Screen::Inbox
            && self.write_form.is_none()
            && self.promote.is_none()
            && self.confirm_delete.is_none()
            && !self.show_help
            && self.hub_picker.is_none()
            && self.source_field_picker.is_none()
            && self.source_edit.is_none()
            && self.review_reason.is_none()
            && !self.confirm_merge
            && self.confirm_discard.is_none()
    }

    /// 保存に失敗したメモを、戻せる状態になったら 1 件ずつ欄に戻す。
    fn restore_failed_write(&mut self) {
        if self.failed_writes.is_empty() || !self.can_restore_form() {
            return;
        }
        let Some((note, err)) = self.failed_writes.pop_front() else {
            return;
        };
        self.open_write_form_with(&note.body, note.source.as_deref().unwrap_or(""), note.locator.as_deref().unwrap_or(""));
        self.set_error(err);
    }

    pub fn poll_background(&mut self) -> bool {
        let changed = self.poll_background_inner();
        self.restore_failed_write();
        changed
    }

    fn poll_background_inner(&mut self) -> bool {
        let mut changed = false;
        loop {
            let events = self.store.poll_background();
            if events.is_empty() {
                break;
            }
            for ev in events {
                match ev {
                    BgResult::InboxReload { generation, result } => {
                        if generation != self.inbox_reload_generation {
                            continue;
                        }
                        self.inbox_reload_pending = false;
                        match result {
                            Ok(snapshot) => self.apply_inbox_snapshot(snapshot),
                            Err(e) => self.record_error(e.to_string()),
                        }
                        changed = true;
                    }
                    BgResult::ReviewReload { generation, result } => {
                        if generation != self.review_generation {
                            continue;
                        }
                        self.review_reload_pending = false;
                        match result {
                            Ok(snapshot) => self.apply_review_snapshot(snapshot),
                            Err(e) => self.record_error(e.to_string()),
                        }
                        changed = true;
                    }
                    BgResult::SimilarPermanent {
                        generation,
                        key,
                        result,
                    } => {
                        if generation != self.inbox_generation {
                            continue;
                        }
                        self.similar_pending.remove(&key);
                        match result {
                            Ok(list) => {
                                self.similar_cache.insert(key, list);
                            }
                            Err(e) => {
                                let is_current = self
                                    .current_item()
                                    .is_some_and(|i| i.kind == key.0 && i.slug == key.1);
                                if is_current {
                                    self.record_error(e.to_string());
                                }
                            }
                        }
                        changed = true;
                    }
                    BgResult::Write { note, result } => {
                        self.finish_write(note, result);
                        changed = true;
                    }
                    BgResult::Promote {
                        from,
                        body,
                        result,
                        ..
                    } => {
                        self.finish_promote_result(from, body, result);
                        changed = true;
                    }
                    BgResult::ReviewNote {
                        generation,
                        slug,
                        result,
                    } => {
                        if generation != self.review_generation {
                            continue;
                        }
                        self.review_notes_pending.remove(&slug);
                        match result {
                            Ok(note) => {
                                self.review_notes.insert(slug, note);
                            }
                            Err(e) => {
                                let is_current = match self.current_proposal() {
                                    Some(Proposal::Link { from, to, .. }) => from == &slug || to == &slug,
                                    Some(Proposal::Hub { note, .. }) => note == &slug,
                                    Some(Proposal::Source { .. }) | None => false,
                                };
                                if is_current {
                                    self.record_error(e.to_string());
                                }
                            }
                        }
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Effect> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        let effect = self.on_key_inner(key);
        self.restore_failed_write();
        effect
    }

    fn on_key_inner(&mut self, key: KeyEvent) -> Option<Effect> {
        self.message = None;
        // 終了の予約は、q を押し直さない限り、ほかのキーで取り消す
        self.quit_pending = false;

        if self.show_help {
            self.show_help = false;
            self.pending_key = None;
            return None;
        }

        if self.write_form.is_some() {
            self.handle_write_key(key);
            return None;
        }
        if matches!(self.promote, Some(PromoteState::Title { .. })) {
            return self.handle_promote_title_key(key);
        }
        if self.confirm_delete.is_some() {
            self.handle_confirm_delete_key(key);
            return None;
        }
        if self.review_reason.is_some() {
            self.handle_review_reason_key(key);
            return None;
        }
        if self.hub_picker.is_some() {
            self.handle_hub_picker_key(key);
            return None;
        }
        if self.source_field_picker.is_some() {
            self.handle_source_field_picker_key(key);
            return None;
        }
        if self.source_edit.is_some() {
            self.handle_source_edit_key(key);
            return None;
        }
        if self.confirm_merge {
            self.handle_confirm_merge_key(key);
            return None;
        }
        if self.confirm_discard.is_some() {
            self.handle_confirm_discard_key(key);
            return None;
        }

        let pending = self.pending_key.take();
        match self.settings.keys.resolve(self.screen, pending, key) {
            Resolved::Pending => {
                self.pending_key = Some(key);
                None
            }
            Resolved::Nothing => None,
            Resolved::Action(action) => self.handle_action(action),
        }
    }

    pub fn on_paste(&mut self, text: &str) {
        if self.show_help {
            return;
        }
        if let Some(form) = self.write_form.as_mut() {
            let target = match form.focus {
                WriteField::Body => &mut form.body,
                WriteField::Source => &mut form.source,
                WriteField::Locator => &mut form.locator,
            };
            target.insert_str(text);
            return;
        }
        if let Some(PromoteState::Title { input, .. }) = self.promote.as_mut() {
            input.insert_str(text);
            return;
        }
        if let Some(input) = self.review_reason.as_mut() {
            input.insert_str(text);
            return;
        }
        if let Some(edit) = self.source_edit.as_mut() {
            edit.input.insert_str(text);
        }
    }

    fn handle_action(&mut self, action: Action) -> Option<Effect> {
        if self.screen == Screen::Review {
            return self.handle_review_action(action);
        }
        if self.screen == Screen::Failed {
            self.handle_failed_action(action);
            return None;
        }

        match action {
            Action::Down => {
                if self.cursor + 1 < self.inbox.len() {
                    self.cursor += 1;
                    self.detail_scroll.set(0);
                    self.ensure_similar_permanent();
                }
            }
            Action::Up => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.detail_scroll.set(0);
                    self.ensure_similar_permanent();
                }
            }
            Action::Top => {
                if !self.inbox.is_empty() && self.cursor != 0 {
                    self.cursor = 0;
                    self.detail_scroll.set(0);
                    self.ensure_similar_permanent();
                }
            }
            Action::Bottom => {
                if !self.inbox.is_empty() {
                    let last = self.inbox.len() - 1;
                    if self.cursor != last {
                        self.cursor = last;
                        self.detail_scroll.set(0);
                        self.ensure_similar_permanent();
                    }
                }
            }
            Action::ScrollDown => {
                self.detail_scroll.set(self.detail_scroll.get().saturating_add(5));
            }
            Action::ScrollUp => {
                self.detail_scroll.set(self.detail_scroll.get().saturating_sub(5));
            }
            Action::Help => {
                self.show_help = !self.show_help;
            }
            Action::Quit => {
                if self.saving > 0 || self.promoting > 0 {
                    self.quit_pending = true;
                } else {
                    return Some(Effect::Quit);
                }
            }
            Action::Toggle => {
                if let Some(item) = self.inbox.get(self.cursor) {
                    let key = (item.kind, item.slug.clone());
                    if !self.selected.remove(&key) {
                        self.selected.insert(key);
                    }
                }
            }
            Action::ClearSelection => {
                self.selected.clear();
            }
            Action::Write => {
                if self.selected.is_empty() {
                    self.open_write_form();
                } else {
                    self.open_promote_title();
                }
            }
            Action::Delete => {
                self.open_confirm_delete();
            }
            Action::OpenSource => {
                if let Some(item) = self.current_item() {
                    if item.kind == NoteKind::Literature {
                        if let Some(url) = item.source_id.as_deref().and_then(source_url) {
                            return Some(Effect::Open(url));
                        }
                    }
                }
            }
            Action::ToReview => {
                self.screen = Screen::Review;
                self.show_help = false;
                self.review_cursor = 0;
                self.review_focus_key = None;
                self.review_undo.clear();
                self.review_redo.clear();
                self.review_reason = None;
                self.hub_picker = None;
                self.source_field_picker = None;
                self.source_edit = None;
                self.confirm_merge = false;
                self.reload_review();
            }
            Action::ToFailed => {
                self.screen = Screen::Failed;
                self.show_help = false;
                self.failed_cursor = 0;
                self.failed_scroll = 0;
                self.confirm_discard = None;
                self.reload_failed();
            }
            _ => {}
        }
        None
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|m| m.text.as_str())
    }

    pub fn message_kind(&self) -> Option<MessageKind> {
        self.message.as_ref().map(|m| m.kind)
    }

    pub fn set_message(&mut self, msg: impl Into<String>) {
        self.set_error(msg);
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn inbox(&self) -> &[InboxItem] {
        &self.inbox
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn current_item(&self) -> Option<&InboxItem> {
        self.inbox.get(self.cursor)
    }

    pub fn is_selected(&self, item: &InboxItem) -> bool {
        self.selected.contains(&(item.kind, item.slug.clone()))
    }

    pub fn is_similar_to_cursor(&self, item: &InboxItem) -> bool {
        let Some(cur) = self.current_item() else {
            return false;
        };
        if cur.kind == item.kind && cur.slug == item.slug {
            return false;
        }
        let Some(va) = self.embeddings.get(&(cur.kind, cur.slug.clone())) else {
            return false;
        };
        let Some(vb) = self.embeddings.get(&(item.kind, item.slug.clone())) else {
            return false;
        };
        cosine_similarity(va, vb).is_some_and(|s| s >= self.settings.inbox_similarity)
    }

    pub fn current_similar_permanent(&self) -> &[Near] {
        let Some(item) = self.current_item() else {
            return &[];
        };
        self.similar_cache
            .get(&(item.kind, item.slug.clone()))
            .map(|v| &v[..v.len().min(3)])
            .unwrap_or(&[])
    }

    pub fn old_count(&self, now: DateTime<Utc>) -> usize {
        self.inbox.iter().filter(|i| i.is_old(now)).count()
    }

    pub fn review_count(&self) -> usize {
        self.review_count
    }

    pub fn failed_count(&self) -> usize {
        self.failed_count
    }

    pub fn detail_scroll(&self) -> u16 {
        self.detail_scroll.get()
    }

    pub fn clamp_detail_scroll(&self, max: u16) {
        self.detail_scroll.set(self.detail_scroll.get().min(max));
    }

    pub fn show_help(&self) -> bool {
        self.show_help
    }

    pub fn write_form(&self) -> Option<&WriteForm> {
        self.write_form.as_ref()
    }

    pub fn promote_title(&self) -> Option<&LineInput> {
        match &self.promote {
            Some(PromoteState::Title { input, .. }) => Some(input),
            _ => None,
        }
    }

    pub fn confirm_delete_count(&self) -> Option<usize> {
        self.confirm_delete.as_ref().map(Vec::len)
    }

    pub fn failed(&self) -> &[Entry] {
        &self.failed
    }

    pub fn failed_cursor(&self) -> usize {
        self.failed_cursor
    }

    pub fn current_failed(&self) -> Option<&Entry> {
        self.failed.get(self.failed_cursor)
    }

    pub fn failed_scroll(&self) -> u16 {
        self.failed_scroll
    }

    pub fn confirm_discard(&self) -> bool {
        self.confirm_discard.is_some()
    }

    pub fn proposals(&self) -> &[Proposal] {
        &self.proposals
    }

    pub fn review_cursor(&self) -> usize {
        self.review_cursor
    }

    pub fn current_proposal(&self) -> Option<&Proposal> {
        self.proposals.get(self.review_cursor)
    }

    pub fn current_decision(&self) -> Option<&Decision> {
        let prop = self.current_proposal()?;
        self.review_decisions.get(&prop.key())
    }

    pub fn review_counts(&self) -> (usize, usize, usize) {
        let mut links = 0;
        let mut hubs = 0;
        let mut sources = 0;
        for p in &self.proposals {
            match p {
                Proposal::Source { .. } => sources += 1,
                Proposal::Link { .. } => links += 1,
                Proposal::Hub { .. } => hubs += 1,
            }
        }
        (links, hubs, sources)
    }

    pub fn source_fetch_state(&self, id: &str) -> FetchState {
        self.fetch_states
            .get(id)
            .copied()
            .unwrap_or(FetchState::NotFetched)
    }

    pub fn source_field_picker(&self) -> Option<&SourceFieldPicker> {
        self.source_field_picker.as_ref()
    }

    pub fn source_edit(&self) -> Option<&SourceEdit> {
        self.source_edit.as_ref()
    }

    pub fn review_note(&self, slug: &str) -> Option<&Note> {
        self.review_notes.get(slug)
    }

    pub fn hub_title(&self, slug: &str) -> Option<&str> {
        self.hubs
            .iter()
            .find(|h| h.slug == slug)
            .map(|h| h.title.as_str())
    }

    pub fn review_reason(&self) -> Option<&LineInput> {
        self.review_reason.as_ref()
    }

    pub fn hub_picker(&self) -> Option<&HubPicker> {
        self.hub_picker.as_ref()
    }

    pub fn confirm_merge_counts(&self) -> Option<(usize, usize)> {
        if !self.confirm_merge {
            return None;
        }
        let mut adopted = 0;
        let mut rejected = 0;
        for p in &self.proposals {
            match self.review_decisions.get(&p.key()) {
                Some(Decision::Adopt { .. }) => adopted += 1,
                Some(Decision::Reject) => rejected += 1,
                None => {}
            }
        }
        Some((adopted, rejected))
    }

    pub fn reload_review(&mut self) {
        self.review_generation = self.review_generation.wrapping_add(1);
        self.review_reload_pending = true;
        self.review_notes_pending.clear();
        self.store.clear_pending_review_notes();
        self.detail_scroll.set(0);
        self.store.request_review_reload(self.review_generation);
        self.poll_background();
    }

    fn apply_review_snapshot(&mut self, snapshot: ReviewSnapshot) {
        let target_key = self
            .review_focus_key
            .take()
            .or_else(|| self.current_proposal().map(Proposal::key));
        self.review_loaded = true;
        self.review_count = snapshot.proposals.len();
        self.proposals = snapshot.proposals;
        self.review_decisions = snapshot.state.decisions;
        self.hubs = snapshot.hubs;
        self.fetch_states = snapshot.fetch_states;
        if self.proposals.is_empty() {
            self.review_cursor = 0;
            self.detail_scroll.set(0);
        } else if let Some(pos) = target_key
            .as_deref()
            .and_then(|key| self.proposals.iter().position(|p| p.key() == key))
        {
            self.review_cursor = pos;
        } else {
            self.review_cursor = self.review_cursor.min(self.proposals.len() - 1);
            self.detail_scroll.set(0);
        }
        if self.screen == Screen::Review {
            self.ensure_review_notes();
            self.prefetch_review_notes();
        }
    }

    fn ensure_review_notes(&mut self) {
        let Some(prop) = self.proposals.get(self.review_cursor).cloned() else {
            return;
        };
        match prop {
            Proposal::Source { .. } => {}
            Proposal::Link { from, to, .. } => {
                self.request_review_note(&to, true);
                self.request_review_note(&from, true);
            }
            Proposal::Hub { note, .. } => {
                self.request_review_note(&note, true);
            }
        }
        self.poll_background();
    }

    fn prefetch_review_notes(&mut self) {
        let len = self.proposals.len();
        if len <= 1 {
            return;
        }
        let mut order = Vec::with_capacity(len - 1);
        for dist in 1..len {
            if self.review_cursor + dist < len {
                order.push(self.review_cursor + dist);
            }
            if let Some(prev) = self.review_cursor.checked_sub(dist) {
                order.push(prev);
            }
        }
        let mut slugs = Vec::new();
        for idx in order {
            match &self.proposals[idx] {
                Proposal::Source { .. } => {}
                Proposal::Link { from, to, .. } => {
                    slugs.push(from.clone());
                    slugs.push(to.clone());
                }
                Proposal::Hub { note, .. } => {
                    slugs.push(note.clone());
                }
            }
        }
        for slug in slugs {
            self.request_review_note(&slug, false);
        }
    }

    fn request_review_note(&mut self, slug: &str, urgent: bool) {
        if self.review_notes.contains_key(slug) {
            return;
        }
        if !urgent && self.review_notes_pending.contains(slug) {
            return;
        }
        self.review_notes_pending.insert(slug.to_string());
        self.store
            .request_review_note(self.review_generation, slug, urgent);
    }

    fn handle_review_action(&mut self, action: Action) -> Option<Effect> {
        match action {
            Action::Quit | Action::Back => {
                self.return_to_inbox();
                return None;
            }
            Action::Help => {
                self.show_help = !self.show_help;
                return None;
            }
            _ => {}
        }

        if self.proposals.is_empty() {
            return None;
        }

        match action {
            Action::Next => {
                if self.review_cursor + 1 < self.proposals.len() {
                    self.review_cursor += 1;
                    self.detail_scroll.set(0);
                    self.ensure_review_notes();
                }
            }
            Action::Prev => {
                if self.review_cursor > 0 {
                    self.review_cursor -= 1;
                    self.detail_scroll.set(0);
                    self.ensure_review_notes();
                }
            }
            Action::ScrollDown => {
                self.detail_scroll.set(self.detail_scroll.get().saturating_add(5));
            }
            Action::ScrollUp => {
                self.detail_scroll.set(self.detail_scroll.get().saturating_sub(5));
            }
            Action::Adopt => {
                if let Some(Proposal::Source { row, .. }) = self.current_proposal() {
                    if row.slug.is_empty() {
                        self.set_error("Set a slug before adopting (c)");
                        return None;
                    }
                }
                self.apply_review_decision(Decision::Adopt { reason: None });
            }
            Action::AdoptWithReason => {
                if matches!(self.current_proposal(), Some(Proposal::Link { .. })) {
                    self.pending_key = None;
                    self.review_reason = Some(LineInput::new(""));
                }
            }
            Action::Reject => {
                if matches!(self.current_proposal(), Some(Proposal::Source { .. })) {
                    return None;
                }
                self.apply_review_decision(Decision::Reject);
            }
            Action::Change => match self.current_proposal() {
                Some(Proposal::Hub { hub, .. }) => {
                    let hubs = self
                        .hubs
                        .iter()
                        .filter(|h| h.slug != *hub)
                        .cloned()
                        .collect();
                    self.pending_key = None;
                    self.hub_picker = Some(HubPicker { hubs, cursor: 0 });
                }
                Some(Proposal::Source { .. }) => {
                    self.pending_key = None;
                    self.source_field_picker = Some(SourceFieldPicker::new());
                }
                _ => {}
            },
            Action::OpenSource => {
                if let Some(Proposal::Source { row, .. }) = self.current_proposal() {
                    if let Some(url) = source_url(&row.id) {
                        return Some(Effect::Open(url));
                    }
                }
            }
            Action::Undo => self.undo_review(),
            Action::Redo => self.redo_review(),
            Action::Merge => {
                self.pending_key = None;
                self.confirm_merge = true;
            }
            _ => {}
        }
        None
    }

    fn apply_review_decision(&mut self, decision: Decision) {
        let Some(prop) = self.current_proposal().cloned() else {
            return;
        };
        let key = prop.key();
        let prev = self.review_decisions.get(&key).cloned();
        match self.store.decide(&key, Some(decision.clone())) {
            Ok(()) => {
                self.review_decisions.insert(key.clone(), decision.clone());
                self.review_undo.push(ReviewEdit::Decide {
                    cursor: self.review_cursor,
                    key,
                    prev,
                    next: Some(decision),
                });
                self.review_redo.clear();
                if self.review_cursor + 1 < self.proposals.len() {
                    self.review_cursor += 1;
                    self.detail_scroll.set(0);
                    self.ensure_review_notes();
                }
            }
            Err(e) => self.handle_review_error(e),
        }
    }

    fn set_cached_decision(&mut self, key: &str, decision: Option<Decision>) {
        match decision {
            Some(d) => {
                self.review_decisions.insert(key.to_string(), d);
            }
            None => {
                self.review_decisions.remove(key);
            }
        }
    }

    fn handle_review_error(&mut self, err: Error) {
        match err {
            Error::Invalid(msg) => {
                self.set_error(msg);
                self.reload_review();
            }
            other => {
                self.set_error(other.to_string());
            }
        }
    }

    fn undo_review(&mut self) {
        let Some(edit) = self.review_undo.pop() else {
            return;
        };
        match edit {
            ReviewEdit::Decide { cursor, key, prev, next } => {
                match self.store.decide(&key, prev.clone()) {
                    Ok(()) => {
                        self.set_cached_decision(&key, prev.clone());
                        self.review_redo.push(ReviewEdit::Decide { cursor, key, prev, next });
                        if !self.proposals.is_empty() {
                            self.review_cursor = cursor.min(self.proposals.len() - 1);
                        }
                        self.detail_scroll.set(0);
                        self.ensure_review_notes();
                    }
                    Err(e) => {
                        self.review_undo.push(ReviewEdit::Decide { cursor, key, prev, next });
                        self.handle_review_error(e);
                    }
                }
            }
            ReviewEdit::Rehub { cursor, hub_slug, rehubbed } => {
                match self.store.unrehub(&rehubbed) {
                    Ok(()) => {
                        self.review_redo.push(ReviewEdit::Rehub { cursor, hub_slug, rehubbed });
                        self.review_cursor = cursor;
                        self.reload_review();
                    }
                    Err(e) => {
                        self.review_undo.push(ReviewEdit::Rehub { cursor, hub_slug, rehubbed });
                        self.handle_review_error(e);
                    }
                }
            }
        }
    }

    fn redo_review(&mut self) {
        let Some(edit) = self.review_redo.pop() else {
            return;
        };
        match edit {
            ReviewEdit::Decide { cursor, key, prev, next } => {
                match self.store.decide(&key, next.clone()) {
                    Ok(()) => {
                        self.set_cached_decision(&key, next.clone());
                        self.review_undo.push(ReviewEdit::Decide { cursor, key, prev, next });
                        if !self.proposals.is_empty() {
                            self.review_cursor = cursor.min(self.proposals.len() - 1);
                        }
                        self.detail_scroll.set(0);
                        self.ensure_review_notes();
                    }
                    Err(e) => {
                        self.review_redo.push(ReviewEdit::Decide { cursor, key, prev, next });
                        self.handle_review_error(e);
                    }
                }
            }
            ReviewEdit::Rehub { cursor, hub_slug, rehubbed } => {
                match self.store.rehub(&rehubbed.old_key, &hub_slug) {
                    Ok(new_rehubbed) => {
                        self.review_undo.push(ReviewEdit::Rehub {
                            cursor,
                            hub_slug,
                            rehubbed: new_rehubbed,
                        });
                        self.review_cursor = cursor;
                        self.reload_review();
                    }
                    Err(e) => {
                        self.review_redo.push(ReviewEdit::Rehub { cursor, hub_slug, rehubbed });
                        self.handle_review_error(e);
                    }
                }
            }
        }
    }

    fn handle_review_reason_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.review_reason = None;
            }
            KeyCode::Enter => {
                let Some(input) = self.review_reason.take() else {
                    return;
                };
                let trimmed = input.text().trim();
                let reason = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
                self.apply_review_decision(Decision::Adopt { reason });
            }
            _ => {
                if let Some(input) = self.review_reason.as_mut() {
                    input.handle(key);
                }
            }
        }
    }

    fn handle_hub_picker_key(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) => {
                self.hub_picker = None;
            }
            (KeyCode::Char('j') | KeyCode::Down, KeyModifiers::NONE) => {
                if let Some(p) = self.hub_picker.as_mut() {
                    if p.cursor + 1 < p.hubs.len() {
                        p.cursor += 1;
                    }
                }
            }
            (KeyCode::Char('k') | KeyCode::Up, KeyModifiers::NONE) => {
                if let Some(p) = self.hub_picker.as_mut() {
                    if p.cursor > 0 {
                        p.cursor -= 1;
                    }
                }
            }
            (KeyCode::Enter, _) => {
                let Some(picker) = self.hub_picker.take() else {
                    return;
                };
                let Some(chosen) = picker.hubs.get(picker.cursor).cloned() else {
                    return;
                };
                let Some(prop) = self.current_proposal().cloned() else {
                    return;
                };
                let key = prop.key();
                match self.store.rehub(&key, &chosen.slug) {
                    Ok(rehubbed) => {
                        self.review_undo.push(ReviewEdit::Rehub {
                            cursor: self.review_cursor,
                            hub_slug: chosen.slug,
                            rehubbed,
                        });
                        self.review_redo.clear();
                        self.reload_review();
                    }
                    Err(e) => self.handle_review_error(e),
                }
            }
            _ => {}
        }
    }

    fn handle_source_field_picker_key(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) => {
                self.source_field_picker = None;
            }
            (KeyCode::Char('j') | KeyCode::Down, KeyModifiers::NONE) => {
                if let Some(p) = self.source_field_picker.as_mut() {
                    if p.cursor + 1 < p.fields.len() {
                        p.cursor += 1;
                    }
                }
            }
            (KeyCode::Char('k') | KeyCode::Up, KeyModifiers::NONE) => {
                if let Some(p) = self.source_field_picker.as_mut() {
                    if p.cursor > 0 {
                        p.cursor -= 1;
                    }
                }
            }
            (KeyCode::Enter, _) => {
                let Some(picker) = self.source_field_picker.take() else {
                    return;
                };
                let field = picker.fields[picker.cursor];
                let Some(Proposal::Source { row, .. }) = self.current_proposal() else {
                    return;
                };
                let current = match field {
                    Field::Title => row.title.clone(),
                    Field::Author => row.author.clone().unwrap_or_default(),
                    Field::Year => row.year.map(|y| y.to_string()).unwrap_or_default(),
                    Field::Slug => row.slug.clone(),
                    Field::Input => row.input.clone(),
                };
                self.source_edit = Some(SourceEdit {
                    id: row.id.clone(),
                    field,
                    input: LineInput::new(&current),
                });
            }
            _ => {}
        }
    }

    fn handle_source_edit_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.source_edit = None;
            }
            KeyCode::Enter => {
                let Some((id, field, value)) = self
                    .source_edit
                    .as_ref()
                    .map(|e| (e.id.clone(), e.field, e.input.text().to_string()))
                else {
                    return;
                };
                if field == Field::Input {
                    self.change_source_input(&id, &value);
                    return;
                }
                match self.store.edit_source(&id, field, &value) {
                    Ok(()) => {
                        self.source_edit = None;
                        self.review_focus_key = Some(format!("source:{id}"));
                        self.reload_review();
                    }
                    Err(Error::Invalid(msg)) => {
                        self.set_error(msg);
                    }
                    Err(other) => {
                        self.set_error(other.to_string());
                    }
                }
            }
            _ => {
                if let Some(edit) = self.source_edit.as_mut() {
                    edit.input.handle(key);
                }
            }
        }
    }

    /// 出典の元の値を直す。通れば出典の ID が変わるので、取り消しの履歴は捨てる。
    fn change_source_input(&mut self, id: &str, input: &str) {
        match self.store.change_source_input(id, input) {
            Ok(done) => {
                self.source_edit = None;
                self.review_undo.clear();
                self.review_redo.clear();
                self.review_focus_key = Some(format!("source:{}", done.value.id));
                self.show_done(
                    format!("Source changed ({} notes)", done.value.notes),
                    [done.queue_warning, done.worker_warning],
                );
                self.reload_review();
            }
            Err(e) => self.set_error(e.to_string()),
        }
    }

    /// 済んだ操作の文を出す。後処理の警告があれば、つないでエラーとして出す。
    fn show_done(&mut self, mut msg: String, warnings: [Option<String>; 2]) {
        let has_warning = warnings.iter().any(Option::is_some);
        for w in warnings.into_iter().flatten() {
            msg.push_str(" / ");
            msg.push_str(&w);
        }
        if has_warning {
            self.set_error(msg);
        } else {
            self.set_info(msg);
        }
    }

    fn handle_confirm_merge_key(&mut self, key: KeyEvent) {
        self.confirm_merge = false;
        if matches!((key.code, key.modifiers), (KeyCode::Char('y'), KeyModifiers::NONE)) {
            match self.store.merge() {
                Ok(done) => {
                    let s = done.value;
                    self.show_done(
                        format!("Merged ({} sources, {} links, {} hubs)", s.sources, s.links, s.hubs),
                        [done.queue_warning, done.worker_warning],
                    );
                    self.review_undo.clear();
                    self.review_redo.clear();
                    self.reload_review();
                }
                Err(e) => self.handle_review_error(e),
            }
        }
    }

    fn open_promote_title(&mut self) {
        let from: Vec<(NoteKind, String)> = self
            .inbox
            .iter()
            .filter(|i| {
                self.is_selected(i) && !self.promoting_notes.contains(&(i.kind, i.slug.clone()))
            })
            .map(|i| (i.kind, i.slug.clone()))
            .collect();
        if from.is_empty() {
            return;
        }
        self.pending_key = None;
        self.promote = Some(PromoteState::Title {
            from,
            input: LineInput::new(""),
        });
    }

    fn handle_promote_title_key(&mut self, key: KeyEvent) -> Option<Effect> {
        match key.code {
            KeyCode::Esc => {
                self.promote = None;
                None
            }
            KeyCode::Enter => {
                let Some(PromoteState::Title { from, input }) = self.promote.take() else {
                    return None;
                };
                let title = input.text().trim().to_string();
                if title.is_empty() {
                    return None;
                }
                let draft = draft::build(self.saved_promote_body.as_deref());
                self.promote = Some(PromoteState::Editing { from, title });
                Some(Effect::Edit { draft })
            }
            _ => {
                if let Some(PromoteState::Title { input, .. }) = self.promote.as_mut() {
                    input.handle(key);
                }
                None
            }
        }
    }

    /// `$EDITOR` 終了後の結果を受け取って昇格を裏で開始、または取り消す。
    pub fn finish_promote(&mut self, body: Result<String, String>) {
        let Some(PromoteState::Editing { from, title }) = self.promote.take() else {
            return;
        };
        let text = match body {
            Ok(t) => t,
            Err(reason) => {
                if reason.trim().is_empty() {
                    self.set_info("Promotion cancelled");
                } else {
                    self.set_error(format!("Promotion cancelled: {reason}"));
                }
                return;
            }
        };
        let Some(parsed) = draft::parse(&text) else {
            self.set_info("Promotion cancelled");
            return;
        };
        self.selected.clear();
        self.promoting += 1;
        self.promoting_notes.extend(from.iter().cloned());
        self.store.request_promote(from, title, parsed);
        self.poll_background();
    }

    fn finish_promote_result(
        &mut self,
        from: Vec<(NoteKind, String)>,
        body: String,
        result: Result<Done<String>, Error>,
    ) {
        self.promoting = self.promoting.saturating_sub(1);
        for key in &from {
            self.promoting_notes.remove(key);
        }
        match result {
            Ok(done) => {
                self.saved_promote_body = None;
                let mut msg = format!("Promoted {}", done.value);
                let has_warning = done.queue_warning.is_some() || done.worker_warning.is_some();
                for w in [done.queue_warning, done.worker_warning].into_iter().flatten() {
                    msg.push_str(" / ");
                    msg.push_str(&w);
                }
                if has_warning {
                    self.set_error(msg);
                } else {
                    self.set_info(msg);
                }
                self.request_inbox_reload();
            }
            Err(e) => {
                self.quit_pending = false;
                self.saved_promote_body = Some(body);
                self.set_error(format!("{e} (your text is kept for the next promotion draft)"));
            }
        }
    }

    fn open_confirm_delete(&mut self) {
        if self.inbox.is_empty() {
            return;
        }
        let targets: Vec<(NoteKind, String)> = if self.selected.is_empty() {
            self.current_item()
                .map(|i| vec![(i.kind, i.slug.clone())])
                .unwrap_or_default()
        } else {
            self.inbox
                .iter()
                .filter(|i| self.is_selected(i))
                .map(|i| (i.kind, i.slug.clone()))
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        self.pending_key = None;
        self.confirm_delete = Some(targets);
    }

    fn handle_confirm_delete_key(&mut self, key: KeyEvent) {
        let Some(targets) = self.confirm_delete.take() else {
            return;
        };
        if matches!((key.code, key.modifiers), (KeyCode::Char('y'), KeyModifiers::NONE)) {
            match self.store.delete(&targets) {
                Ok(()) => {
                    self.selected.clear();
                    self.reload_inbox();
                }
                Err(e) => {
                    self.set_error(e.to_string());
                    self.reload_inbox();
                }
            }
        }
    }

    fn reload_failed(&mut self) {
        self.failed_scroll = 0;
        match self.store.failed() {
            Ok(entries) => {
                self.failed = entries;
                self.failed_count = self.failed.len();
                if self.failed.is_empty() {
                    self.failed_cursor = 0;
                } else {
                    self.failed_cursor = self.failed_cursor.min(self.failed.len() - 1);
                }
            }
            Err(e) => {
                self.failed.clear();
                self.failed_cursor = 0;
                self.record_error(e.to_string());
            }
        }
    }

    fn record_done_warnings(&mut self, queue_warning: Option<String>, worker_warning: Option<String>) {
        let warnings: Vec<String> = [queue_warning, worker_warning].into_iter().flatten().collect();
        if !warnings.is_empty() {
            self.set_error(warnings.join(" / "));
        }
    }

    fn handle_failed_action(&mut self, action: Action) {
        match action {
            Action::Quit | Action::Back => {
                self.confirm_discard = None;
                self.return_to_inbox();
            }
            Action::Help => {
                self.show_help = !self.show_help;
            }
            Action::Down => {
                if self.failed_cursor + 1 < self.failed.len() {
                    self.failed_cursor += 1;
                    self.failed_scroll = 0;
                }
            }
            Action::Up => {
                if self.failed_cursor > 0 {
                    self.failed_cursor -= 1;
                    self.failed_scroll = 0;
                }
            }
            Action::Top => {
                if !self.failed.is_empty() && self.failed_cursor != 0 {
                    self.failed_cursor = 0;
                    self.failed_scroll = 0;
                }
            }
            Action::Bottom => {
                if !self.failed.is_empty() {
                    let last = self.failed.len() - 1;
                    if self.failed_cursor != last {
                        self.failed_cursor = last;
                        self.failed_scroll = 0;
                    }
                }
            }
            Action::ScrollDown => {
                self.failed_scroll = self.failed_scroll.saturating_add(5);
            }
            Action::ScrollUp => {
                self.failed_scroll = self.failed_scroll.saturating_sub(5);
            }
            Action::Retry => {
                if let Some(entry) = self.failed.get(self.failed_cursor) {
                    let id = entry.id.clone();
                    match self.store.retry(&id) {
                        Ok(done) => self.record_done_warnings(done.queue_warning, done.worker_warning),
                        Err(e) => self.record_error(e.to_string()),
                    }
                    self.reload_failed();
                }
            }
            Action::Discard => {
                if let Some(entry) = self.failed.get(self.failed_cursor) {
                    self.pending_key = None;
                    self.confirm_discard = Some(entry.id.clone());
                }
            }
            Action::RetryAll if !self.failed.is_empty() => {
                match self.store.retry_all() {
                    Ok(done) => self.record_done_warnings(done.queue_warning, done.worker_warning),
                    Err(e) => self.record_error(e.to_string()),
                }
                self.reload_failed();
            }
            _ => {}
        }
    }

    fn handle_confirm_discard_key(&mut self, key: KeyEvent) {
        let Some(id) = self.confirm_discard.take() else {
            return;
        };
        if matches!((key.code, key.modifiers), (KeyCode::Char('y'), KeyModifiers::NONE)) {
            if let Err(e) = self.store.discard(&id) {
                self.record_error(e.to_string());
            }
            self.reload_failed();
        }
    }

    fn open_write_form(&mut self) {
        self.open_write_form_with("", "", "");
    }

    fn open_write_form_with(&mut self, body: &str, source: &str, locator: &str) {
        let sources = match self.store.sources() {
            Ok(list) => list,
            Err(e) => {
                self.record_error(e.to_string());
                Vec::new()
            }
        };
        self.pending_key = None;
        self.write_form = Some(WriteForm {
            body: LineInput::new(body),
            source: LineInput::new(source),
            locator: LineInput::new(locator),
            focus: WriteField::Body,
            sources,
        });
    }

    fn handle_write_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.write_form = None;
                return;
            }
            KeyCode::Enter => {
                self.submit_write_form();
                return;
            }
            KeyCode::BackTab => {
                self.step_write_focus(false);
                return;
            }
            KeyCode::Tab => {
                let forward = !key.modifiers.contains(KeyModifiers::SHIFT);
                self.step_write_focus(forward);
                return;
            }
            _ => {}
        }

        let Some(form) = self.write_form.as_mut() else {
            return;
        };

        if form.focus == WriteField::Source
            && matches!(
                (key.code, key.modifiers),
                (KeyCode::Right, KeyModifiers::NONE) | (KeyCode::Char('e'), KeyModifiers::CONTROL)
            )
            && form.source.is_at_end()
        {
            if let Some(rest) = form.source_suggestion() {
                let full = format!("{}{}", form.source.text(), rest);
                form.source = LineInput::new(&full);
                return;
            }
        }

        let target = match form.focus {
            WriteField::Body => &mut form.body,
            WriteField::Source => &mut form.source,
            WriteField::Locator => &mut form.locator,
        };
        target.handle(key);
    }

    fn step_write_focus(&mut self, forward: bool) {
        let has_locator = self.settings.locator;
        let Some(form) = self.write_form.as_mut() else {
            return;
        };
        form.focus = match (form.focus, forward, has_locator) {
            (WriteField::Body, true, _) => WriteField::Source,
            (WriteField::Source, true, true) => WriteField::Locator,
            (WriteField::Source, true, false) => WriteField::Body,
            (WriteField::Locator, true, _) => WriteField::Body,
            (WriteField::Body, false, true) => WriteField::Locator,
            (WriteField::Body, false, false) => WriteField::Source,
            (WriteField::Source, false, _) => WriteField::Body,
            (WriteField::Locator, false, _) => WriteField::Source,
        };
    }

    fn submit_write_form(&mut self) {
        let Some(form) = self.write_form.as_ref() else {
            return;
        };
        let body = form.body.text().to_string();
        if body.trim().is_empty() {
            return;
        }
        let source_str = form.source.text().trim();
        let source = if source_str.is_empty() {
            None
        } else {
            Some(source_str.to_string())
        };
        let locator_str = form.locator.text().trim();
        let locator = if source.is_some() && !locator_str.is_empty() {
            Some(locator_str.to_string())
        } else {
            None
        };

        let note = NewNote {
            body,
            source,
            locator,
            created: Local::now(),
        };

        self.write_form = None;
        self.saving += 1;
        self.store.request_write(note);
        self.poll_background();
    }

    fn finish_write(&mut self, note: NewNote, result: Result<Done<WriteOutcome>, Error>) {
        self.saving = self.saving.saturating_sub(1);
        match result {
            Ok(done) => {
                let (mut msg, mut is_err) = match done.value {
                    WriteOutcome::Saved(slug) => (format!("Saved {slug}"), false),
                    WriteOutcome::Queued(e) => {
                        let m = if e.is_transient() {
                            "omnigraph-server is unreachable; queued the note".to_string()
                        } else {
                            format!("Could not write; queued the note: {e}")
                        };
                        (m, true)
                    }
                };
                for w in [done.queue_warning, done.worker_warning].into_iter().flatten() {
                    is_err = true;
                    msg.push_str(" / ");
                    msg.push_str(&w);
                }
                // 既にエラーが出ていれば消さずに、後ろに足す
                let prior_err = match (self.message_kind(), self.message()) {
                    (Some(MessageKind::Error), Some(m)) => Some(m.to_string()),
                    _ => None,
                };
                if let Some(prior) = prior_err {
                    self.set_error(format!("{prior} | {msg}"));
                } else if is_err {
                    self.set_error(msg);
                } else {
                    self.set_info(msg);
                }
                if self.screen == Screen::Inbox {
                    self.reload_inbox();
                }
            }
            Err(e) => {
                // 書いた中身を取っておき、戻せる状態になったら欄に戻す。終了の予約は取り消す
                self.quit_pending = false;
                self.failed_writes.push_back((note, e.to_string()));
            }
        }
    }

    pub fn help_keys(&self) -> Vec<(String, &'static str)> {
        let mut out: Vec<(String, &'static str)> = Vec::new();
        let label = |act: Action| self.settings.keys.label(self.screen, act);

        match self.screen {
            Screen::Inbox => {
                let pairs = [
                    (
                        Action::Write,
                        if self.selected.is_empty() {
                            "Write a new note"
                        } else {
                            "Promote the selection to a permanent note"
                        },
                    ),
                    (Action::Toggle, "Select / unselect"),
                    (Action::ClearSelection, "Clear the selection"),
                ];
                for (act, desc) in pairs {
                    if let Some(k) = label(act) {
                        out.push((k, desc));
                    }
                }
                if !self.inbox.is_empty() {
                    if let Some(k) = label(Action::Delete) {
                        out.push((k, "Delete (asks first)"));
                    }
                }
                for (act, desc) in [
                    (Action::ToReview, "Go to review"),
                    (Action::ToFailed, "Go to failed jobs"),
                ] {
                    if let Some(k) = label(act) {
                        out.push((k, desc));
                    }
                }
                if self.current_item().is_some_and(|i| {
                    i.kind == NoteKind::Literature
                        && i.source_id.as_deref().and_then(source_url).is_some()
                }) {
                    if let Some(k) = label(Action::OpenSource) {
                        out.push((k, "Open the source page"));
                    }
                }
            }
            Screen::Review => {
                if let Some(prop) = self.current_proposal() {
                    if let Some(k) = label(Action::Adopt) {
                        out.push((k, "Adopt and go to the next"));
                    }
                    if matches!(prop, Proposal::Link { .. }) {
                        if let Some(k) = label(Action::AdoptWithReason) {
                            out.push((k, "Adopt with a reason"));
                        }
                    }
                    if !matches!(prop, Proposal::Source { .. }) {
                        if let Some(k) = label(Action::Reject) {
                            out.push((k, "Reject and go to the next"));
                        }
                    }
                    match prop {
                        Proposal::Hub { .. } => {
                            if let Some(k) = label(Action::Change) {
                                out.push((k, "Choose another hub"));
                            }
                        }
                        Proposal::Source { row, .. } => {
                            if let Some(k) = label(Action::Change) {
                                out.push((k, "Edit a field"));
                            }
                            if source_url(&row.id).is_some() {
                                if let Some(k) = label(Action::OpenSource) {
                                    out.push((k, "Open the source page"));
                                }
                            }
                        }
                        Proposal::Link { .. } => {}
                    }
                    if let (Some(n), Some(p)) = (label(Action::Next), label(Action::Prev)) {
                        out.push((format!("{n} / {p}"), "Next / previous without deciding"));
                    }
                    if let (Some(u), Some(r)) = (label(Action::Undo), label(Action::Redo)) {
                        out.push((format!("{u} / {r}"), "Undo / redo the last decision"));
                    }
                    if let Some(k) = label(Action::Merge) {
                        out.push((k, "Merge adopted proposals into main (asks first)"));
                    }
                }
                if let Some(k) = label(Action::Back) {
                    out.push((k, "Back to inbox"));
                }
            }
            Screen::Failed => {
                if !self.failed.is_empty() {
                    for (act, desc) in [
                        (Action::Retry, "Retry"),
                        (Action::Discard, "Discard (asks first)"),
                        (Action::RetryAll, "Retry all"),
                    ] {
                        if let Some(k) = label(act) {
                            out.push((k, desc));
                        }
                    }
                }
                if let Some(k) = label(Action::Back) {
                    out.push((k, "Back to inbox"));
                }
            }
        }

        if let (Some(d), Some(u)) = (label(Action::Down), label(Action::Up)) {
            out.push((format!("{d} / {u}"), "Move down / up"));
        }
        if let (Some(t), Some(b)) = (label(Action::Top), label(Action::Bottom)) {
            out.push((format!("{t} / {b}"), "Go to top / bottom"));
        }
        if let (Some(sd), Some(su)) = (label(Action::ScrollDown), label(Action::ScrollUp)) {
            out.push((format!("{sd} / {su}"), "Scroll the right pane down / up"));
        }
        if let Some(k) = label(Action::Help) {
            out.push((k, "Show this list"));
        }
        if let Some(k) = label(Action::Quit) {
            let desc = if self.screen == Screen::Inbox {
                "Quit"
            } else {
                "Back to inbox"
            };
            out.push((k, desc));
        }

        out.extend([
            ("Enter / Esc".to_string(), "Save / cancel (in a field)"),
            ("Tab / Shift-Tab".to_string(), "Next / previous field"),
            ("← → Ctrl-a Ctrl-e".to_string(), "Move cursor, line start, line end"),
            ("Ctrl-w / Ctrl-u".to_string(), "Delete word / delete to line start"),
        ]);

        out
    }
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        None
    } else {
        Some(dot / denom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::tui::store::FakeStore;
    use chrono::Duration;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};

    fn item(slug: &str, body: &str, days_ago: i64) -> InboxItem {
        InboxItem {
            kind: NoteKind::Fleeting,
            slug: slug.to_string(),
            body: body.to_string(),
            created: Utc::now() - Duration::days(days_ago),
            source_slug: None,
            source_id: None,
            locator: None,
        }
    }

    fn settings() -> Settings {
        Settings {
            inbox_similarity: 0.5,
            locator: false,
            theme: Theme::default(),
            keys: Keymap::default(),
        }
    }

    fn three_store() -> FakeStore {
        FakeStore {
            inbox: vec![
                item("20261117000001", "1つ目", 3),
                item("20261118000001", "2つ目", 2),
                item("20261119000001", "3つ目", 1),
            ],
            ..Default::default()
        }
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    #[test]
    fn j_k_move_cursor_and_stop_at_ends() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('k'));
        assert_eq!(app.cursor(), 0);
        app.on_key(key('j'));
        app.on_key(key('j'));
        app.on_key(key('j'));
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn gg_and_g_jump() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('G'));
        assert_eq!(app.cursor(), 2);
        app.on_key(key('g'));
        app.on_key(key('g'));
        assert_eq!(app.cursor(), 0);
        app.on_key(key('g'));
        app.on_key(key('j'));
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn space_toggles_and_esc_clears_selection() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key(' '));
        assert!(app.is_selected(&app.inbox()[0]));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.is_selected(&app.inbox()[0]));
    }

    #[test]
    fn q_on_inbox_quits() {
        let mut app = App::new(Box::new(three_store()), settings());
        assert_eq!(app.on_key(key('q')), Some(Effect::Quit));
    }

    #[test]
    fn q_on_review_returns_to_inbox() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('r'));
        assert_eq!(app.screen(), Screen::Review);
        assert_eq!(app.on_key(key('q')), None);
        assert_eq!(app.screen(), Screen::Inbox);
    }

    #[test]
    fn similar_mark_follows_cursor() {
        let mut store = three_store();
        store.embeddings.insert((NoteKind::Fleeting, "20261117000001".into()), vec![1.0, 0.0]);
        store.embeddings.insert((NoteKind::Fleeting, "20261118000001".into()), vec![1.0, 0.0]);
        store.embeddings.insert((NoteKind::Fleeting, "20261119000001".into()), vec![0.0, 1.0]);
        let mut app = App::new(Box::new(store), settings());
        assert!(!app.is_similar_to_cursor(&app.inbox()[0]));
        assert!(app.is_similar_to_cursor(&app.inbox()[1]));
        assert!(!app.is_similar_to_cursor(&app.inbox()[2]));
        app.on_key(key('G'));
        assert!(!app.is_similar_to_cursor(&app.inbox()[0]));
        assert!(!app.is_similar_to_cursor(&app.inbox()[1]));
    }

    #[test]
    fn server_down_shows_message_and_keeps_running() {
        let store = FakeStore {
            fail_with: Some(Error::Transient("届きません".into())),
            ..Default::default()
        };
        let mut app = App::new(Box::new(store), settings());
        assert!(app.message().is_some_and(|m| m.contains("届きません")));
        app.on_key(key('j'));
        assert_eq!(app.on_key(key('q')), Some(Effect::Quit));
    }

    #[test]
    fn unbound_key_does_nothing() {
        let mut app = App::new(Box::new(three_store()), settings());
        assert_eq!(app.on_key(key('z')), None);
        assert_eq!(app.cursor(), 0);
        assert_eq!(app.message(), None);
    }

    fn type_text(app: &mut App, s: &str) {
        for c in s.chars() {
            app.on_key(key(c));
        }
    }

    #[test]
    fn write_saves_fleeting() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, "箇条書きは考えを止める");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let st = store.borrow();
        assert!(st.calls.iter().any(|c| c == "write"));
        assert_eq!(st.written.len(), 1);
        assert_eq!(st.written[0].body, "箇条書きは考えを止める");
        assert_eq!(st.written[0].source, None);
        assert_eq!(st.written[0].locator, None);
        assert!(app.message().is_some_and(|m| m.contains("Saved")));
        assert!(app.write_form().is_none());
    }

    #[test]
    fn write_with_source_saves_literature() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, "メモ本文");
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        type_text(&mut app, "ahrens2017");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let st = store.borrow();
        assert_eq!(st.written.len(), 1);
        assert_eq!(st.written[0].source.as_deref(), Some("ahrens2017"));
        assert_eq!(st.written[0].locator, None);
    }

    #[test]
    fn write_empty_body_does_nothing() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(store.borrow().written.is_empty());
        assert!(app.write_form().is_some());
    }

    #[test]
    fn write_esc_cancels() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, "消える");
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        assert!(store.borrow().written.is_empty());
        assert!(app.write_form().is_none());
    }

    #[test]
    fn source_completion_accepts_with_right_arrow() {
        use crate::notes::SourceSummary;

        let mut store = three_store();
        store.sources = vec![SourceSummary {
            slug: "ahrens2017".into(),
            kind: "book".into(),
        }];
        let mut app = App::new(Box::new(store), settings());
        app.on_key(key('i'));
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        type_text(&mut app, "ahr");
        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));

        assert_eq!(app.write_form().unwrap().source.text(), "ahrens2017");
    }

    #[test]
    fn locator_field_only_when_enabled() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('i'));
        assert_eq!(app.write_form().unwrap().focus, WriteField::Body);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.write_form().unwrap().focus, WriteField::Source);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.write_form().unwrap().focus, WriteField::Body);

        let mut s = settings();
        s.locator = true;
        let mut app2 = App::new(Box::new(three_store()), s);
        app2.on_key(key('i'));
        app2.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app2.write_form().unwrap().focus, WriteField::Source);
        app2.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app2.write_form().unwrap().focus, WriteField::Locator);
        app2.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app2.write_form().unwrap().focus, WriteField::Body);
    }

    #[test]
    fn queued_write_reports_queue() {
        use crate::ops::{Done, WriteOutcome};
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut store = three_store();
        store.write_result = Some(Ok(Done {
            value: WriteOutcome::Queued(Error::Transient("timeout".into())),
            queue_warning: None,
            worker_warning: None,
        }));
        let store = Rc::new(RefCell::new(store));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, "あとで送る");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(app.message().is_some_and(|m| m.contains("queued the note")));
        assert!(app.write_form().is_none());
    }

    #[test]
    fn write_closes_form_at_once_and_saves_in_background() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, "裏で保存する");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(app.write_form().is_none());
        assert!(app.is_saving());
        assert!(app.has_pending_loads());

        // 保存中に別のキーを押しても、保存中の表示は消えない
        app.on_key(key('j'));
        assert!(app.is_saving());

        store.borrow_mut().flush_background();
        app.poll_background();
        assert!(!app.is_saving());
        assert!(app.message().is_some_and(|m| m.contains("Saved")));
        assert_eq!(store.borrow().written.len(), 1);
    }

    #[test]
    fn invalid_write_reopens_form_with_the_text() {
        let mut store = three_store();
        store.write_result = Some(Err(Error::Invalid("source 'ここなの' is not registered".into())));
        let mut app = App::new(Box::new(store), settings());
        app.on_key(key('i'));
        type_text(&mut app, "人と交流する時間");
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        type_text(&mut app, "ここなの");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(!app.is_saving());
        let form = app.write_form().expect("form is reopened");
        assert_eq!(form.body.text(), "人と交流する時間");
        assert_eq!(form.source.text(), "ここなの");
        assert!(app.message().is_some_and(|m| m.contains("not registered")));
    }

    type Shared = std::rc::Rc<std::cell::RefCell<FakeStore>>;

    /// 保存の結果を flush するまで返さない store と App。書く欄に "body" を打って Enter まで済ませる。
    fn saving_app(result: Option<Result<Done<WriteOutcome>, Error>>, body: &str) -> (App, Shared) {
        let mut raw = three_store();
        raw.defer_background = true;
        raw.write_result = result;
        let store: Shared = std::rc::Rc::new(std::cell::RefCell::new(raw));
        let mut app = App::new(Box::new(std::rc::Rc::clone(&store)), settings());
        app.on_key(key('i'));
        type_text(&mut app, body);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        (app, store)
    }

    fn finish_bg(app: &mut App, store: &Shared) {
        store.borrow_mut().flush_background();
        app.poll_background();
    }

    #[test]
    fn any_failed_write_restores_the_text() {
        let (mut app, store) = saving_app(Some(Err(Error::Permanent("queue is not writable".into()))), "消さない");
        assert!(app.write_form().is_none());
        finish_bg(&mut app, &store);
        let form = app.write_form().expect("form is reopened");
        assert_eq!(form.body.text(), "消さない");
        assert!(app.message().is_some_and(|m| m.contains("queue is not writable")));
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
    }

    #[test]
    fn queued_write_does_not_restore_the_text() {
        let done = Done {
            value: WriteOutcome::Queued(Error::Transient("down".into())),
            queue_warning: None,
            worker_warning: None,
        };
        let (mut app, store) = saving_app(Some(Ok(done)), "待ち行列");
        finish_bg(&mut app, &store);
        assert!(app.write_form().is_none());
    }

    #[test]
    fn failed_note_is_kept_while_another_form_is_open() {
        let (mut app, store) = saving_app(Some(Err(Error::Invalid("bad source".into()))), "先のメモ");
        app.on_key(key('i'));
        type_text(&mut app, "次のメモ");
        finish_bg(&mut app, &store);
        assert_eq!(app.write_form().unwrap().body.text(), "次のメモ");

        // 次のメモを保存して欄が閉じると、取っておいたメモが戻る
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.write_form().expect("restored").body.text(), "先のメモ");
        assert!(app.message().is_some_and(|m| m.contains("bad source")));
    }

    #[test]
    fn failed_note_waits_for_the_delete_confirmation() {
        let (mut app, store) = saving_app(Some(Err(Error::Invalid("bad source".into()))), "確認の後");
        app.on_key(key('d'));
        assert!(app.confirm_delete_count().is_some());
        finish_bg(&mut app, &store);
        assert!(app.write_form().is_none());
        assert!(app.confirm_delete_count().is_some());

        app.on_key(key('n'));
        assert!(app.confirm_delete_count().is_none());
        // 確認への答えは本文に入らない
        assert_eq!(app.write_form().expect("restored").body.text(), "確認の後");
    }

    #[test]
    fn quit_while_saving_waits_for_the_save() {
        let (mut app, store) = saving_app(None, "x");
        assert_eq!(app.on_key(key('q')), None);
        assert!(app.is_quit_pending());
        assert!(!app.should_quit());
        finish_bg(&mut app, &store);
        assert!(app.should_quit());
    }

    #[test]
    fn quit_while_saving_is_cancelled_by_a_failed_save() {
        let (mut app, store) = saving_app(Some(Err(Error::Invalid("bad source".into()))), "残す");
        app.on_key(key('q'));
        finish_bg(&mut app, &store);
        assert!(!app.should_quit());
        assert!(!app.is_quit_pending());
        assert_eq!(app.write_form().expect("restored").body.text(), "残す");
        assert!(app.message().is_some_and(|m| m.contains("bad source")));
    }

    #[test]
    fn saved_does_not_hide_an_earlier_error() {
        let (mut app, store) = saving_app(None, "x");
        store.borrow_mut().fail_with = Some(Error::Permanent("delete boom".into()));
        app.on_key(key('d'));
        app.on_key(key('y'));
        assert!(app.is_saving());
        assert!(app.message().is_some_and(|m| m.contains("delete boom")));
        finish_bg(&mut app, &store);
        let msg = app.message().unwrap();
        assert!(msg.contains("delete boom") && msg.contains("Saved"), "{msg}");
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
    }

    #[test]
    fn i_with_selection_does_not_open_write_form() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key(' '));
        app.on_key(key('i'));
        assert!(app.write_form().is_none());
    }

    #[test]
    fn promote_runs_in_background_and_reloads_inbox_asynchronously() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();
        store.borrow_mut().calls.clear();

        app.on_key(key(' '));
        app.on_key(key('j'));
        app.on_key(key(' '));
        app.on_key(key('i'));
        type_text(&mut app, "小さいノート");
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let Some(Effect::Edit { draft }) = eff else {
            panic!("expected Edit");
        };
        assert_eq!(draft, "");

        app.finish_promote(Ok("# 見出し\n本文".to_string()));

        // 裏で昇格が出て、選択はすぐ外れ、画面下に Promoting... が描かれる
        assert!(!app.is_selected(&app.inbox()[0]));
        assert!(!app.is_selected(&app.inbox()[1]));
        assert!(app.has_pending_loads());
        assert!(app.message().is_none());
        let screen = render_screen(&app, 100, 20);
        assert!(screen.contains("Promoting..."), "{screen}");
        {
            let st = store.borrow();
            assert!(st.calls.iter().any(|c| c == "promote"));
            assert!(!st.calls.iter().any(|c| c == "inbox"));
            assert_eq!(st.promoted.len(), 1);
            assert_eq!(
                st.promoted[0].from,
                vec![
                    (NoteKind::Fleeting, "20261117000001".to_string()),
                    (NoteKind::Fleeting, "20261118000001".to_string()),
                ]
            );
            assert_eq!(st.promoted[0].title, "小さいノート");
            assert_eq!(st.promoted[0].body, "# 見出し\n本文");
        }

        // 結果が届くと Promoted が出て、inbox の読み直しが裏で出る
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.message_kind(), Some(MessageKind::Info));
        assert!(app.message().is_some_and(|m| m.contains("Promoted 20261125000000")));
        let after = render_screen(&app, 100, 20);
        assert!(!after.contains("Promoting..."), "{after}");
        assert!(store.borrow().calls.iter().any(|c| c == "inbox_reload"));
        assert!(!store.borrow().calls.iter().any(|c| c == "inbox"));
    }

    #[test]
    fn cannot_promote_same_note_again_while_promoting() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        app.on_key(key(' '));
        app.on_key(key('i'));
        type_text(&mut app, "最初の昇格");
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(eff, Some(Effect::Edit { .. })));
        app.finish_promote(Ok("本文".to_string()));
        assert_eq!(store.borrow().promoted.len(), 1);

        // 昇格中のノートをもう一度選んで i を押しても、題の入力欄は開かず 2 回目は出ない
        app.on_key(key(' '));
        app.on_key(key('i'));
        assert!(app.promote_title().is_none());
        assert_eq!(store.borrow().promoted.len(), 1);

        // 別のノートを選べば昇格できる
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(key('j'));
        app.on_key(key(' '));
        app.on_key(key('i'));
        assert!(app.promote_title().is_some());
    }

    #[test]
    fn quit_while_promoting_waits_for_the_promotion() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        app.on_key(key(' '));
        app.on_key(key('i'));
        type_text(&mut app, "題");
        let _ = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.finish_promote(Ok("本文".to_string()));

        assert_eq!(app.on_key(key('q')), None);
        assert!(app.is_quit_pending());
        assert!(!app.should_quit());

        store.borrow_mut().flush_background();
        app.poll_background();
        assert!(app.should_quit());
    }

    #[test]
    fn whitespace_only_body_cancels_promotion() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key(' '));
        app.on_key(key('i'));
        type_text(&mut app, "題");
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(eff, Some(Effect::Edit { .. })));

        app.finish_promote(Ok("   \n\t  ".to_string()));
        assert!(store.borrow().promoted.is_empty());
        assert_eq!(app.message(), Some("Promotion cancelled"));
    }

    #[test]
    fn empty_title_cancels_promotion() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key(' '));
        app.on_key(key('i'));
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(eff, None);
        assert!(!store.borrow().calls.iter().any(|c| c == "promote"));
    }

    #[test]
    fn editor_failure_cancels_promotion() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key(' '));
        app.on_key(key('i'));
        type_text(&mut app, "題名");
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(eff, Some(Effect::Edit { .. })));

        app.finish_promote(Err("vi が見つかりません".to_string()));
        assert!(!store.borrow().calls.iter().any(|c| c == "promote"));
        assert!(app.message().is_some_and(|m| m.contains("vi が見つかりません")));
    }

    #[test]
    fn delete_asks_and_y_deletes() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('d'));
        assert!(!store.borrow().calls.iter().any(|c| c == "delete"));
        app.on_key(key('y'));
        let st = store.borrow();
        assert!(st.calls.iter().any(|c| c == "delete"));
        assert_eq!(st.deleted.len(), 1);
        assert_eq!(st.deleted[0], vec![(NoteKind::Fleeting, "20261117000001".to_string())]);
        assert_eq!(st.inbox.len(), 2);
    }

    #[test]
    fn delete_other_key_cancels() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('d'));
        app.on_key(key('n'));
        let st = store.borrow();
        assert!(!st.calls.iter().any(|c| c == "delete"));
        assert_eq!(st.inbox.len(), 3);
    }

    #[test]
    fn open_only_for_literature_with_url() {
        let mut store = three_store();
        store.inbox.push(InboxItem {
            kind: NoteKind::Literature,
            slug: "20261120000001".into(),
            body: "論文メモ".into(),
            created: Utc::now(),
            source_slug: Some("smith2020".into()),
            source_id: Some("doi:10.1/x".into()),
            locator: None,
        });
        let mut app = App::new(Box::new(store), settings());
        assert_eq!(app.on_key(key('o')), None);
        app.on_key(key('G'));
        assert_eq!(
            app.on_key(key('o')),
            Some(Effect::Open("https://doi.org/10.1/x".to_string()))
        );
    }

    fn review_store() -> FakeStore {
        use crate::notes::Note;
        use crate::review::{HubSummary, Proposal};

        let mut store = three_store();
        store.proposals = vec![
            Proposal::Link {
                from: "a".into(),
                to: "b".into(),
                similarity: 0.82,
            },
            Proposal::Link {
                from: "a".into(),
                to: "c".into(),
                similarity: 0.71,
            },
            Proposal::Hub {
                hub: "hub1".into(),
                note: "a".into(),
            },
        ];
        store.notes.insert(
            "a".into(),
            Note {
                kind: NoteKind::Permanent,
                slug: "a".into(),
                title: Some("ノートA".into()),
                body: "Aの本文".into(),
                created: Utc::now(),
            },
        );
        store.notes.insert(
            "b".into(),
            Note {
                kind: NoteKind::Permanent,
                slug: "b".into(),
                title: Some("ノートB".into()),
                body: "Bの本文".into(),
            created: Utc::now(),
            },
        );
        store.notes.insert(
            "c".into(),
            Note {
                kind: NoteKind::Permanent,
                slug: "c".into(),
                title: Some("ノートC".into()),
                body: "Cの本文".into(),
                created: Utc::now(),
            },
        );
        store.hubs = vec![
            HubSummary {
                slug: "hub1".into(),
                title: "最初のHub".into(),
            },
            HubSummary {
                slug: "hub2".into(),
                title: "別のHub".into(),
            },
        ];
        store
    }

    #[test]
    fn adopt_records_and_moves_next() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));
        assert_eq!(app.review_cursor(), 1);
        let st = store.borrow();
        assert_eq!(
            st.review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Adopt { reason: None })
        );
    }

    #[test]
    fn adopt_with_reason() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('A'));
        type_text(&mut app, "同じ主張");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.review_cursor(), 1);
        let st = store.borrow();
        assert_eq!(
            st.review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Adopt {
                reason: Some("同じ主張".to_string())
            })
        );
    }

    #[test]
    fn adopt_with_blank_reason_is_none() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('A'));
        type_text(&mut app, "  ");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let st = store.borrow();
        assert_eq!(
            st.review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Adopt { reason: None })
        );
    }

    #[test]
    fn capital_a_does_nothing_on_hub() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('n'));
        app.on_key(key('n'));
        assert_eq!(app.review_cursor(), 2);
        app.on_key(key('A'));
        assert!(app.review_reason().is_none());
        assert!(!store.borrow().calls.iter().any(|c| c == "decide"));
    }

    #[test]
    fn reject_records_and_moves_next() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('d'));
        assert_eq!(app.review_cursor(), 1);
        let st = store.borrow();
        assert_eq!(
            st.review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Reject)
        );
    }

    #[test]
    fn undo_and_redo_decision() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));
        assert_eq!(app.review_cursor(), 1);

        app.on_key(key('u'));
        assert_eq!(app.review_cursor(), 0);
        assert_eq!(store.borrow().review_state.decisions.get("link:a:b"), None);

        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert_eq!(
            store.borrow().review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Adopt { reason: None })
        );
    }

    #[test]
    fn new_decision_clears_redo() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));
        app.on_key(key('u'));
        app.on_key(key('d'));
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert_eq!(
            store.borrow().review_state.decisions.get("link:a:b"),
            Some(&crate::review::Decision::Reject)
        );
    }

    #[test]
    fn change_hub_calls_rehub_and_undo_calls_unrehub() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('n'));
        app.on_key(key('n'));
        app.on_key(key('c'));
        assert!(app.hub_picker().is_some());
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.hub_picker().is_none());
        assert!(store.borrow().calls.iter().any(|c| c == "rehub"));

        app.on_key(key('u'));
        assert!(store.borrow().calls.iter().any(|c| c == "unrehub"));

        store.borrow_mut().calls.clear();
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert!(store.borrow().calls.iter().any(|c| c == "rehub"));
    }

    #[test]
    fn merge_asks_then_merges() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));
        app.on_key(key('m'));
        assert!(!store.borrow().calls.iter().any(|c| c == "merge"));
        assert!(app.confirm_merge_counts().is_some());

        app.on_key(key('y'));
        assert!(store.borrow().calls.iter().any(|c| c == "merge"));
        assert!(app.message().is_some_and(|m| m.contains("Merged")));
    }

    #[test]
    fn vanished_proposal_reloads() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        store.borrow_mut().calls.clear();
        store.borrow_mut().fail_with = Some(Error::Invalid("提案 'link:a:b' はありません".into()));

        app.on_key(key('a'));
        assert_eq!(app.message(), Some("提案 'link:a:b' はありません"));
        assert!(store.borrow().calls.iter().any(|c| c == "review_reload"));
    }

    #[test]
    fn esc_returns_to_inbox() {
        let mut app = App::new(Box::new(review_store()), settings());
        app.on_key(key('r'));
        assert_eq!(app.screen(), Screen::Review);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.screen(), Screen::Inbox);
    }

    fn failed_store() -> FakeStore {
        use crate::queue::{Entry, Job};
        use std::time::SystemTime;

        let mut store = three_store();
        store.failed = vec![
            Entry {
                id: "100-1".into(),
                job: Job::Embed {
                    kind: NoteKind::Fleeting,
                    slug: "20261117000001".into(),
                },
                attempts: 3,
                not_before: SystemTime::UNIX_EPOCH,
                last_error: Some("1 回目のエラー\n詳しい理由".into()),
            },
            Entry {
                id: "200-1".into(),
                job: Job::Promote {
                    slug: "20261118000001".into(),
                },
                attempts: 3,
                not_before: SystemTime::UNIX_EPOCH,
                last_error: Some("2 回目のエラー".into()),
            },
        ];
        store
    }

    #[test]
    fn f_opens_failed_list() {
        let mut app = App::new(Box::new(failed_store()), settings());
        app.on_key(key('f'));
        assert_eq!(app.screen(), Screen::Failed);
        assert_eq!(app.failed().len(), 2);
    }

    #[test]
    fn enter_retries_and_reloads() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(failed_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('f'));
        store.borrow_mut().calls.clear();

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let calls = &store.borrow().calls;
        let retry_pos = calls.iter().position(|c| c == "retry").expect("retry called");
        let failed_pos = calls.iter().rposition(|c| c == "failed").expect("failed reloaded");
        assert!(retry_pos < failed_pos);
        assert_eq!(app.failed().len(), 1);
    }

    #[test]
    fn x_asks_then_discards() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(failed_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('f'));
        store.borrow_mut().calls.clear();

        app.on_key(key('x'));
        assert!(app.confirm_discard());
        assert!(!store.borrow().calls.iter().any(|c| c == "discard"));

        app.on_key(key('y'));
        assert!(!app.confirm_discard());
        assert!(store.borrow().calls.iter().any(|c| c == "discard"));
        assert!(store.borrow().calls.iter().any(|c| c == "failed"));
        assert_eq!(app.failed().len(), 1);
    }

    #[test]
    fn capital_r_retries_all() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(failed_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('f'));
        store.borrow_mut().calls.clear();

        app.on_key(key('R'));
        let calls = &store.borrow().calls;
        let all_pos = calls.iter().position(|c| c == "retry_all").expect("retry_all called");
        let failed_pos = calls.iter().rposition(|c| c == "failed").expect("failed reloaded");
        assert!(all_pos < failed_pos);
        assert!(app.failed().is_empty());
    }

    #[test]
    fn help_lists_keys_and_closes_on_any_key() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('?'));
        assert!(app.show_help());
        assert!(!app.help_keys().is_empty());

        let eff = app.on_key(key('q'));
        assert!(eff.is_none());
        assert!(!app.show_help());

        app.on_key(key('?'));
        assert!(app.show_help());
        let eff2 = app.on_key(key('z'));
        assert!(eff2.is_none());
        assert!(!app.show_help());
    }

    #[test]
    fn on_paste_inserts_into_open_input_and_ignores_when_closed() {
        let mut app = App::new(Box::new(three_store()), settings());
        // 入力欄が閉じているときは何もしない
        app.on_paste("dy\nmy");
        assert!(app.confirm_delete_count().is_none());

        // 書く欄が開いているときは改行を空白にして差し込む
        app.on_key(key('i'));
        app.on_paste("1行目\r\n2行目\nd");
        assert_eq!(app.write_form().unwrap().body.text(), "1行目 2行目 d");
        assert!(app.write_form().is_some());

        // 題の欄でも同様
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(key(' '));
        app.on_key(key('i'));
        app.on_paste("題1\n題2");
        assert_eq!(app.promote_title().unwrap().text(), "題1 題2");

        // 理由の欄でも同様
        let mut review_app = App::new(Box::new(review_store()), settings());
        review_app.on_key(key('r'));
        review_app.on_key(key('A'));
        review_app.on_paste("理由1\n理由2");
        assert_eq!(review_app.review_reason().unwrap().text(), "理由1 理由2");
    }

    #[test]
    fn promote_failure_keeps_body_until_next_promote_succeeds() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        app.on_key(key(' '));
        app.on_key(key('i'));
        app.on_key(key('題'));
        let _ = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        store.borrow_mut().fail_with = Some(Error::Transient("一時失敗".into()));
        app.finish_promote(Ok("残すべき本文".into()));
        // 昇格が裏で失敗して返るまでは結果が出ていない
        assert!(app.message().is_none());
        store.borrow_mut().flush_background();
        assert!(app.poll_background());

        assert_eq!(app.message_kind(), Some(MessageKind::Error));
        assert!(
            app.message()
                .is_some_and(|m| m.contains("kept for the next promotion draft")),
            "msg={:?}",
            app.message()
        );

        // 失敗したので同じノートを再び選んで昇格をやり直せる。残した本文だけが入る
        app.on_key(key(' '));
        app.on_key(key('i'));
        app.on_key(key('題'));
        let eff = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let Effect::Edit { draft } = eff.unwrap() else {
            panic!("expected Edit");
        };
        assert_eq!(draft, "残すべき本文");

        // 成功したら捨てられる
        store.borrow_mut().fail_with = None;
        app.finish_promote(Ok(draft));
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.message_kind(), Some(MessageKind::Info));

        app.on_key(key(' '));
        app.on_key(key('i'));
        app.on_key(key('別'));
        let eff2 = app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let Effect::Edit { draft: draft2 } = eff2.unwrap() else {
            panic!("expected Edit");
        };
        assert_eq!(draft2, "");
    }

    #[test]
    fn delete_failure_reloads_inbox() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(three_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().calls.clear();
        store.borrow_mut().fail_with = Some(Error::Transient("途中で失敗".into()));

        app.on_key(key('d'));
        app.on_key(key('y'));
        assert_eq!(app.message(), Some("途中で失敗"));
        assert!(store.borrow().calls.iter().any(|c| c == "inbox"));
    }

    #[test]
    fn message_kind_is_info_on_success_and_error_on_failure() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(key('i'));
        app.on_key(key('a'));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.message_kind(), Some(MessageKind::Info));
        assert!(app.message().is_some_and(|m| m.contains("Saved")));

        app.set_message("失敗");
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
    }

    #[test]
    fn source_completion_hides_when_exact_match_exists() {
        let mut store = three_store();
        store.sources = vec![
            SourceSummary {
                slug: "ahrens2017".into(),
                kind: "book".into(),
            },
            SourceSummary {
                slug: "ahrens2017b".into(),
                kind: "book".into(),
            },
        ];
        let mut app = App::new(Box::new(store), settings());
        app.on_key(key('i'));
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for c in "ahrens2017".chars() {
            app.on_key(key(c));
        }
        assert_eq!(app.write_form().unwrap().source_suggestion(), None);
    }

    #[test]
    fn undo_and_redo_failure_restores_history() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(review_store()));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));
        assert!(app.current_decision().is_none()); // カーソルが次に進んだ

        // 1 回目の undo が失敗しても履歴が消えず、復旧後に undo できる
        store.borrow_mut().fail_with = Some(Error::Transient("server down".into()));
        app.on_key(key('u'));
        assert_eq!(app.message(), Some("server down"));

        store.borrow_mut().fail_with = None;
        app.on_key(key('u'));
        assert_eq!(app.review_cursor(), 0);
        assert!(app.current_decision().is_none());

        // redo も失敗時に履歴が消えず、復旧後に redo できる
        store.borrow_mut().fail_with = Some(Error::Transient("server down".into()));
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert_eq!(app.message(), Some("server down"));

        store.borrow_mut().fail_with = None;
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert!(matches!(app.current_decision(), Some(Decision::Adopt { .. })));
    }

    #[test]
    fn similar_permanent_requests_without_snapshot_embedding() {
        use std::cell::RefCell;
        use std::rc::Rc;

        // reload 時点で埋め込みがなくても、空をキャッシュせずバックグラウンドへ頼む
        let mut raw = three_store();
        raw.defer_background = true;
        raw.similar_permanent.insert(
            (NoteKind::Fleeting, "20261117000001".into()),
            vec![Near {
                kind: NoteKind::Permanent,
                slug: "p1".into(),
                title: Some("近いノート".into()),
                body: "本文".into(),
                similarity: 0.9,
            }],
        );
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        assert!(app.has_pending_loads());
        assert!(store.borrow().calls.iter().any(|c| c == "similar_permanent"));

        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert!(!app.has_pending_loads());
        assert_eq!(app.current_similar_permanent()[0].slug, "p1");
    }

    #[test]
    fn similar_permanent_loads_asynchronously_and_caches() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        raw.embeddings.insert((NoteKind::Fleeting, "20261117000001".into()), vec![1.0, 0.0]);
        raw.embeddings.insert((NoteKind::Fleeting, "20261118000001".into()), vec![0.0, 1.0]);
        raw.similar_permanent.insert(
            (NoteKind::Fleeting, "20261118000001".into()),
            vec![Near {
                kind: NoteKind::Permanent,
                slug: "p1".into(),
                title: Some("近いノート".into()),
                body: "本文".into(),
                similarity: 0.88,
            }],
        );
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());

        // 起動直後はバックグラウンド取得中
        assert!(app.has_pending_loads());

        // 未取得のノートへカーソル移動してもブロックしない
        app.on_key(key('j'));
        assert_eq!(app.cursor(), 1);
        assert!(app.has_pending_loads());
        assert!(app.current_similar_permanent().is_empty());

        // バックグラウンド完了後に反映される
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert!(!app.has_pending_loads());
        assert_eq!(app.current_similar_permanent().len(), 1);
        assert_eq!(app.current_similar_permanent()[0].slug, "p1");

        // 一度キャッシュしたノートに戻っても再リクエストしない
        store.borrow_mut().calls.clear();
        app.on_key(key('k'));
        app.on_key(key('j'));
        assert!(!store.borrow().calls.iter().any(|c| c == "similar_permanent"));
    }

    #[test]
    fn stale_background_result_after_reload_is_ignored() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        raw.embeddings.insert((NoteKind::Fleeting, "20261117000001".into()), vec![1.0, 0.0]);
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());

        // 1回目の結果を古い世代として保持しておき、reload_inbox を走らせる
        let stale = std::mem::take(&mut store.borrow_mut().pending_bg);
        app.reload_inbox();
        store.borrow_mut().ready_bg.extend(stale);

        // 古い世代の結果は無視される
        assert!(!app.poll_background());
        assert!(app.has_pending_loads());
    }

    #[test]
    fn review_notes_load_asynchronously_and_prefetch() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());

        app.on_key(key('r'));
        assert!(app.has_pending_loads());
        assert!(app.review_note("a").is_none());

        // 1 回目でレビュー一覧が届き、ノートの読み込みが積まれる
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert!(app.has_pending_loads());
        assert!(app.review_note("a").is_none());

        // 2 回目でノートが届く
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert!(!app.has_pending_loads());
        // 現在の提案 (a, b) だけでなく次の提案の c も先読みされている
        assert!(app.review_note("a").is_some());
        assert!(app.review_note("b").is_some());
        assert!(app.review_note("c").is_some());
    }

    #[test]
    fn returning_from_review_and_failed_reloads_inbox_in_background_and_keeps_cursor() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        raw.similar_permanent.insert(
            (NoteKind::Fleeting, "20261118000001".into()),
            vec![Near {
                kind: NoteKind::Permanent,
                slug: "p1".into(),
                title: Some("近いノート".into()),
                body: "本文".into(),
                similarity: 0.9,
            }],
        );
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        // 2 番目のノートに合わせておく
        app.on_key(key('j'));
        assert_eq!(app.current_item().unwrap().slug, "20261118000001");
        assert_eq!(app.current_similar_permanent().len(), 1);

        // review 画面へ移り、その間に inbox の先頭に古いノートが 1 件増え、proposals が空になった想定
        app.on_key(key('r'));
        {
            let mut st = store.borrow_mut();
            st.calls.clear();
            st.inbox.push(item("20261110000001", "さらに古いメモ", 10));
            st.proposals.clear();
        }

        // inbox に戻った直後は前の一覧と類似キャッシュをそのまま出し、同期の inbox は呼ばない
        app.on_key(key('q'));
        assert_eq!(app.screen(), Screen::Inbox);
        assert_eq!(app.inbox().len(), 3);
        assert_eq!(app.current_item().unwrap().slug, "20261118000001");
        assert_eq!(app.current_similar_permanent().len(), 1);
        assert!(app.has_pending_loads());
        assert!(!store.borrow().calls.iter().any(|c| c == "inbox"));
        assert!(store.borrow().calls.iter().any(|c| c == "inbox_reload"));

        // 裏の結果が届くと一覧・件数が差し替わり、カーソルは同じノート (index 2) に合う
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.inbox().len(), 4);
        assert_eq!(app.review_count(), 0);
        assert_eq!(app.cursor(), 2);
        assert_eq!(app.current_item().unwrap().slug, "20261118000001");

        // failed 画面から戻るときも非同期で、カーソル先のノートが消えていれば範囲内に収まる
        app.on_key(key('G'));
        assert_eq!(app.cursor(), 3);
        app.on_key(key('f'));
        {
            let mut st = store.borrow_mut();
            st.calls.clear();
            st.inbox.retain(|i| i.slug != "20261119000001");
        }
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.screen(), Screen::Inbox);
        assert_eq!(app.inbox().len(), 4);
        assert!(!store.borrow().calls.iter().any(|c| c == "inbox"));

        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.inbox().len(), 3);
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn stale_inbox_reload_result_is_ignored() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        // 1 回目の戻りで生成された結果を古い世代として退避する
        app.on_key(key('r'));
        store.borrow_mut().inbox = vec![item("20261117000001", "古い結果", 3)];
        app.on_key(key('q'));
        let stale = std::mem::take(&mut store.borrow_mut().pending_bg);

        // 2 回目の戻り (新しい世代)
        app.on_key(key('r'));
        store.borrow_mut().inbox = vec![
            item("20261117000001", "新しい結果1", 3),
            item("20261118000001", "新しい結果2", 2),
        ];
        app.on_key(key('q'));

        // 古い世代の結果を先に届けても無視される
        store.borrow_mut().ready_bg.extend(stale);
        assert!(!app.poll_background());
        assert_eq!(app.inbox().len(), 3);
        assert!(app.has_pending_loads());

        // 新しい世代の結果が届くと反映される
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.inbox().len(), 2);
        assert_eq!(app.inbox()[0].body, "新しい結果1");
    }

    #[test]
    fn failed_inbox_reload_keeps_previous_list_and_records_error() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        app.on_key(key('r'));
        store.borrow_mut().fail_with = Some(Error::Transient("reload boom".into()));
        app.on_key(key('q'));

        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.inbox().len(), 3);
        assert_eq!(app.message(), Some("reload boom"));
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
    }

    fn source_proposal(id: &str, slug: &str, changed: bool) -> Proposal {
        Proposal::Source {
            row: crate::sources::SourceRow {
                id: id.to_string(),
                slug: slug.to_string(),
                title: "Webを支える技術".to_string(),
                author: Some("山本陽平".to_string()),
                year: Some(2010),
                kind: "book".to_string(),
                url: None,
                input: "978-4-7741-4204-3".to_string(),
                provenance: r#"{"title":"NDL","author":"NDL","year":"NDL","slug":"rule"}"#.to_string(),
                accessed: None,
            },
            changed,
        }
    }

    #[test]
    fn adopt_without_slug_shows_message() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let raw = FakeStore {
            proposals: vec![source_proposal("isbn:9784774142043", "", true)],
            ..Default::default()
        };
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        app.on_key(key('a'));

        assert!(!store.borrow().calls.iter().any(|c| c == "decide"));
        assert_eq!(app.message(), Some("Set a slug before adopting (c)"));
        assert_eq!(app.message_kind(), Some(MessageKind::Error));
    }

    #[test]
    fn reject_and_reason_do_nothing_on_source() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let raw = FakeStore {
            proposals: vec![source_proposal("isbn:9784774142043", "yamamoto2010", true)],
            ..Default::default()
        };
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));

        app.on_key(key('d'));
        assert!(!store.borrow().calls.iter().any(|c| c == "decide"));
        assert!(app.message().is_none());

        app.on_key(key('A'));
        assert!(app.review_reason().is_none());
        assert!(!store.borrow().calls.iter().any(|c| c == "decide"));
        assert!(app.message().is_none());
    }

    #[test]
    fn change_on_source_picks_field_then_edits() {
        use crate::sources::Field;
        use std::cell::RefCell;
        use std::rc::Rc;

        let raw = FakeStore {
            proposals: vec![source_proposal("isbn:9784774142043", "yamamoto2010", true)],
            ..Default::default()
        };
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        store.borrow_mut().calls.clear();

        // c → 項目の一覧 (title, author, year, slug)
        app.on_key(key('c'));
        let picker = app.source_field_picker().expect("field picker should open");
        assert_eq!(picker.fields, [Field::Title, Field::Author, Field::Year, Field::Slug, Field::Input]);
        assert_eq!(picker.cursor, 0);

        // slug を選んで Enter → 入力欄 (今の値が入っている)
        app.on_key(key('j'));
        app.on_key(key('j'));
        app.on_key(key('j'));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.source_field_picker().is_none());
        let edit = app.source_edit().expect("edit input should open");
        assert_eq!(edit.field, Field::Slug);
        assert_eq!(edit.input.text(), "yamamoto2010");

        // edit_source が Invalid → 入力欄を閉じずに理由を画面の下に出す
        store.borrow_mut().edit_source_result =
            Some(Err(Error::Invalid("slug 'dup' is already used".into())));
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut app, "dup");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.source_edit().is_some());
        assert_eq!(app.message(), Some("slug 'dup' is already used"));
        assert_eq!(app.message_kind(), Some(MessageKind::Error));

        // 正常に書き換えて Enter → edit_source が呼ばれ、提案を読み直し、入力欄を閉じる
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut app, "yamamoto2010b");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.source_edit().is_none());
        let st = store.borrow();
        assert_eq!(
            st.source_edits.last(),
            Some(&(
                "isbn:9784774142043".to_string(),
                Field::Slug,
                "yamamoto2010b".to_string()
            ))
        );
        assert!(st.calls.iter().any(|c| c == "review_reload"));
        assert!(!st.calls.iter().any(|c| c == "decide"));
        assert!(app.current_decision().is_none());
    }

    #[test]
    fn change_input_on_source_moves_to_the_new_source() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let raw = FakeStore {
            proposals: vec![
                source_proposal("isbn:9780000000001", "", false),
                source_proposal("isbn:9780000000002", "", false),
            ],
            ..Default::default()
        };
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));
        store.borrow_mut().calls.clear();

        app.on_key(key('c'));
        for _ in 0..4 {
            app.on_key(key('j'));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let edit = app.source_edit().expect("edit input should open");
        assert_eq!((edit.field, edit.input.text()), (Field::Input, "978-4-7741-4204-3"));

        // Invalid → 入力欄を閉じずに理由を出す
        store.borrow_mut().change_source_input_result =
            Some(Err(Error::Invalid("source 'x' is not registered".into())));
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut app, "x");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.source_edit().is_some());
        assert_eq!(app.message(), Some("source 'x' is not registered"));

        // 通れば入力欄を閉じ、読み直して新しい出典に合わせる (先頭の出典が並びの後ろへ移る)
        store.borrow_mut().change_source_input_result = Some(Ok(Done {
            value: crate::relink::Relinked { id: "isbn:9780000000003".into(), notes: 2, created: true },
            queue_warning: None,
            worker_warning: None,
        }));
        store.borrow_mut().proposals = vec![
            source_proposal("isbn:9780000000002", "", false),
            source_proposal("isbn:9780000000003", "", false),
        ];
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut app, "9780000000003");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.source_edit().is_none());
        assert_eq!(app.message(), Some("Source changed (2 notes)"));
        assert_eq!(app.message_kind(), Some(MessageKind::Info));
        assert_eq!(app.review_cursor(), 1);
        let st = store.borrow();
        assert_eq!(
            st.source_inputs.last(),
            Some(&("isbn:9780000000001".to_string(), "9780000000003".to_string()))
        );
        assert!(st.source_edits.is_empty());
        assert!(st.calls.iter().any(|c| c == "review_reload"));
    }

    #[test]
    fn change_on_source_keeps_cursor_on_edited_source_when_order_changes() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let raw = FakeStore {
            proposals: vec![
                source_proposal("isbn:9780000000001", "", false),
                source_proposal("isbn:9780000000002", "", false),
            ],
            ..Default::default()
        };
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(key('r'));

        // 2 件目 (未取得・changed == false) に移動
        app.on_key(key('n'));
        assert_eq!(app.review_cursor(), 1);
        store.borrow_mut().calls.clear();

        // c → title を編集して Enter (changed == true になりリスト先頭へ移動する)
        app.on_key(key('c'));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        type_text(&mut app, "Edited Title");
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(app.source_edit().is_none());
        assert_eq!(app.review_cursor(), 0);
        match app.current_proposal() {
            Some(Proposal::Source { row, changed }) => {
                assert_eq!(row.id, "isbn:9780000000002");
                assert_eq!(row.title, "Edited Title");
                assert!(*changed);
            }
            other => panic!("expected edited source proposal, got {other:?}"),
        }
        // 編集が通ったあとに判断は付かない
        assert!(!store.borrow().calls.iter().any(|c| c == "decide"));
        assert!(app.current_decision().is_none());
    }

    #[test]
    fn open_source_on_review_opens_source_url() {
        let store = FakeStore {
            proposals: vec![source_proposal("isbn:9784774142043", "yamamoto2010", true)],
            ..Default::default()
        };
        let mut app = App::new(Box::new(store), settings());
        app.on_key(key('r'));

        assert_eq!(
            app.on_key(key('o')),
            Some(Effect::Open(
                "https://books.google.com/books?vid=ISBN9784774142043".to_string()
            ))
        );
    }

    fn render_screen(app: &App, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::tui::view::draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn opening_review_reloads_in_background_and_shows_loading_first() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();
        store.borrow_mut().calls.clear();

        // 初めて r を押した直後は同期の proposals を呼ばず、Loading... を出す
        app.on_key(key('r'));
        assert!(!store.borrow().calls.iter().any(|c| c == "proposals"));
        assert!(store.borrow().calls.iter().any(|c| c == "review_reload"));
        assert!(app.has_pending_loads());
        let first = render_screen(&app, 100, 20);
        assert!(first.contains("Loading..."), "{first}");
        assert!(!first.contains("No proposals"), "{first}");

        // 結果が届くと一覧が出る (さらにノートの先読みも届く)
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.proposals().len(), 3);
        store.borrow_mut().flush_background();
        app.poll_background();
        let loaded = render_screen(&app, 100, 20);
        assert!(!loaded.contains("Loading..."), "{loaded}");
        assert!(loaded.contains("review 3"), "{loaded}");

        // 一度戻ってから再度 r を押すと、届く前から前回の一覧が出ている
        app.on_key(key('q'));
        store.borrow_mut().flush_background();
        app.poll_background();
        {
            let mut st = store.borrow_mut();
            st.calls.clear();
            st.proposals = vec![Proposal::Link {
                from: "c".into(),
                to: "a".into(),
                similarity: 0.95,
            }];
        }

        app.on_key(key('r'));
        assert!(!store.borrow().calls.iter().any(|c| c == "proposals"));
        assert!(store.borrow().calls.iter().any(|c| c == "review_reload"));
        let cached = render_screen(&app, 100, 20);
        assert!(!cached.contains("Loading..."), "{cached}");
        assert!(cached.contains("review 3"), "{cached}");

        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.proposals().len(), 1);
    }

    #[test]
    fn stale_review_reload_result_is_ignored() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        // 1 回目の r で生成された結果を古い世代として退避する
        store.borrow_mut().proposals = vec![Proposal::Link {
            from: "old".into(),
            to: "b".into(),
            similarity: 0.5,
        }];
        app.on_key(key('r'));
        let stale = std::mem::take(&mut store.borrow_mut().pending_bg);

        // 2 回目の読み直し (新しい世代)
        store.borrow_mut().proposals = vec![Proposal::Link {
            from: "new".into(),
            to: "b".into(),
            similarity: 0.9,
        }];
        app.reload_review();

        // 古い世代の結果を先に届けても無視される
        store.borrow_mut().ready_bg.extend(stale);
        assert!(!app.poll_background());
        assert!(app.proposals().is_empty());
        assert!(app.has_pending_loads());

        // 新しい世代の結果が届くと反映される
        store.borrow_mut().flush_background();
        assert!(app.poll_background());
        assert_eq!(app.proposals().len(), 1);
        assert_eq!(app.proposals()[0].key(), "link:new:b");
    }

    #[test]
    fn review_reload_keeps_cursor_by_proposal_key() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = review_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        store.borrow_mut().flush_background();
        app.poll_background();

        app.on_key(key('r'));
        store.borrow_mut().flush_background();
        app.poll_background();

        // 3 件目 (hub:hub1:a) に合わせる
        app.on_key(key('n'));
        app.on_key(key('n'));
        assert_eq!(app.review_cursor(), 2);
        assert_eq!(app.current_proposal().unwrap().key(), "hub:hub1:a");

        // 並びが変わっても同じ提案を指す
        store.borrow_mut().proposals.reverse();
        app.reload_review();
        store.borrow_mut().flush_background();
        app.poll_background();
        assert_eq!(app.review_cursor(), 0);
        assert_eq!(app.current_proposal().unwrap().key(), "hub:hub1:a");

        // 末尾に移してから、その提案が消えた一覧が届くと範囲内に収まる
        app.on_key(key('n'));
        app.on_key(key('n'));
        assert_eq!(app.review_cursor(), 2);
        store.borrow_mut().proposals.pop();
        app.reload_review();
        store.borrow_mut().flush_background();
        app.poll_background();
        assert_eq!(app.review_cursor(), 1);
    }
}
