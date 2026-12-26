//! Transfers: what is moving between the PC and a phone, then what finished. Every row has a checkbox; a
//! running file can be paused or cancelled, a waiting one paused, resumed or removed, a failed one retried,
//! a finished one removed from the list. Ticked rows are acted on together from the bar under the title.
//! Built from the same registry the transfer window draws (`transfers::rows`), so the two cannot disagree.

use std::{path::PathBuf, sync::Mutex};

use crate::{
    fluent::{self, rectf, round_rect, text, Align, Canvas, Font, RectF},
    pages::{Action, Desc, Hit, Role},
    tokens::SPACE,
    transfers::{self, State},
    widgets,
};

/// Where a transfer is in its life, for ordering and drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Running,
    Waiting,
    Done,
    Failed,
    Cancelled,
}

/// One row the person can tick: a transfer in the registry, or a file waiting in a phone's queue.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SelKey {
    Transfer(u64),
    Queued(String, u64),
}

/// One transfer as the page shows it (plain data, so the page tests need no registry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferRow {
    pub id: u64,
    pub name: String,
    /// The other device's id (hex).
    pub peer_id: String,
    pub peer: String,
    /// PC to phone.
    pub outgoing: bool,
    pub kind: Kind,
    pub done: u64,
    pub total: u64,
    pub percent: u32,
    /// The line under the name (the registry's wording).
    pub status: String,
    pub can_cancel: bool,
    pub can_retry: bool,
    /// Files a set's Retry would send again; 0 for a single file.
    pub retry_files: usize,
    /// The file being sent (outgoing rows): what Pause finds its place in the queue by.
    pub path: Option<PathBuf>,
}

impl From<&transfers::Row> for TransferRow {
    fn from(r: &transfers::Row) -> Self {
        TransferRow {
            id: r.id,
            // A file of several says where it is: "Holiday, 212 of 480".
            name: match r.batch_label() {
                Some(at) if r.can_cancel => format!("{}, {at}", r.name),
                _ => r.name.clone(),
            },
            peer_id: r.peer_id.clone(),
            peer: r.peer.clone(),
            outgoing: r.dir == transfers::Dir::Send,
            kind: match r.state {
                State::Active => Kind::Running,
                State::Waiting => Kind::Waiting,
                State::Done => Kind::Done,
                State::Failed(_) => Kind::Failed,
                State::Cancelled(_) => Kind::Cancelled,
            },
            done: r.done,
            total: r.total,
            percent: r.percent(),
            status: r.status_line(),
            can_cancel: r.can_cancel,
            can_retry: r.can_retry,
            retry_files: r.retry_files,
            path: r.path.clone(),
        }
    }
}

/// A file waiting in a phone's send queue (not started, paused, or its source is missing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedRow {
    /// The phone's queue key, for Remove.
    pub peer: String,
    pub id: u64,
    pub name: String,
    pub status: String,
    /// Held on its own (Resume applies to it).
    pub held: bool,
    /// The source file is gone (only Remove applies).
    pub needs_file: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransfersModel {
    pub rows: Vec<TransferRow>,
    /// Files waiting behind the ones sending, from the send queue.
    pub queued: Vec<QueuedRow>,
    /// The send queue is paused: the next file waits (Resume is offered).
    pub paused: bool,
    /// The ticked rows.
    pub selected: Vec<SelKey>,
    /// The Relay look is on.
    pub relay: bool,
    /// What the search field holds.
    pub query: String,
    /// How many rows the search leaves out.
    pub hidden: usize,
}

static SELECTION: Mutex<Vec<SelKey>> = Mutex::new(Vec::new());

/// Ticks or unticks one row.
pub fn toggle_selection(k: SelKey) {
    if let Ok(mut s) = SELECTION.lock() {
        match s.iter().position(|x| *x == k) {
            Some(at) => {
                s.remove(at);
            }
            None => s.push(k),
        }
    }
}

/// Replaces the ticked rows (Select all).
pub fn set_selection(keys: Vec<SelKey>) {
    if let Ok(mut s) = SELECTION.lock() {
        *s = keys;
    }
}

pub fn selection() -> Vec<SelKey> {
    SELECTION.lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn clear_selection() {
    set_selection(Vec::new());
}

impl TransfersModel {
    /// The registry's rows, ordered for the page.
    pub fn from_registry() -> Self {
        let rows = transfers::rows().iter().map(TransferRow::from).collect();
        let mut m = TransfersModel {
            rows: order(rows),
            queued: crate::core::queue_rows(),
            paused: crate::core::queue_paused(),
            selected: Vec::new(),
            relay: false,
            query: String::new(),
            hidden: 0,
        };
        // A ticked row that is gone (finished and dismissed, sent) is no longer ticked.
        if let Ok(mut s) = SELECTION.lock() {
            s.retain(|k| m.has(k));
            m.selected = s.clone();
        }
        m
    }

    fn has(&self, k: &SelKey) -> bool {
        match k {
            SelKey::Transfer(id) => self.rows.iter().any(|r| r.id == *id),
            SelKey::Queued(p, id) => self.queued.iter().any(|q| q.peer == *p && q.id == *id),
        }
    }

    /// Every row's key, in page order.
    pub fn keys(&self) -> Vec<SelKey> {
        self.rows
            .iter()
            .map(|r| SelKey::Transfer(r.id))
            .chain(
                self.queued
                    .iter()
                    .map(|q| SelKey::Queued(q.peer.clone(), q.id)),
            )
            .collect()
    }

    fn count(&self) -> usize {
        self.rows.len() + self.queued.len()
    }

    fn key_at(&self, p: usize) -> Option<SelKey> {
        self.keys().get(p).cloned()
    }

    fn all_selected(&self) -> bool {
        let k = self.keys();
        !k.is_empty() && k.iter().all(|x| self.selected.contains(x))
    }
}

impl TransfersModel {
    /// The list as the search leaves it.
    pub fn filtered(&self, query: &str) -> Self {
        let mut m = self.clone();
        let hit = |hay: String| crate::pages::timeline::words_match(&hay, query);
        m.query = query.to_owned();
        m.rows
            .retain(|r| hit(format!("{} {} {}", r.name, r.peer, r.status)));
        m.queued.retain(|q| hit(format!("{} {}", q.name, q.status)));
        m.hidden = self.total() - m.count();
        // A row that is not on screen is never ticked, so Delete cannot take what is not seen.
        let shown = m.keys();
        m.selected.retain(|k| shown.contains(k));
        m
    }

    /// Every row, whether the search shows it or not.
    fn total(&self) -> usize {
        self.count() + self.hidden
    }

    /// The list is long enough to search, or is being searched.
    pub fn searchable(&self) -> bool {
        self.total() > SEARCH_OVER || !self.query.is_empty()
    }
}

/// Where the search field is, on a list long enough to need one.
pub fn search_rect(r: RectF, view: RectF, s: f32, m: &TransfersModel) -> Option<RectF> {
    parts(r, view, s, m).search
}

/// Running first, then waiting (oldest first, the order they will finish in); then everything that has
/// ended, newest first.
pub fn order(mut rows: Vec<TransferRow>) -> Vec<TransferRow> {
    let live = |k: Kind| matches!(k, Kind::Running | Kind::Waiting);
    rows.sort_by(|a, b| match (live(a.kind), live(b.kind)) {
        (true, true) => (a.kind == Kind::Waiting, a.id).cmp(&(b.kind == Kind::Waiting, b.id)),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => b.id.cmp(&a.id),
    });
    rows
}

/// "42% \u{b7} 13 MB / 31 MB": the percentage, then done of total, always in this order.
pub fn progress_text(r: &TransferRow) -> String {
    format!(
        "{}% \u{b7} {} / {}",
        r.percent,
        transfers::fmt_bytes(r.done),
        transfers::fmt_bytes(r.total)
    )
}

/// The title and hint of the empty page.
pub fn empty_text() -> (&'static str, &'static str) {
    (
        crate::strings::TRANSFERS_EMPTY,
        crate::strings::TRANSFERS_EMPTY_HINT,
    )
}

/// The empty card's words: nothing yet, or nothing the search finds.
pub fn empty_words(m: &TransfersModel) -> (&'static str, &'static str) {
    if m.total() > 0 || !m.query.is_empty() {
        ("No matches", "Nothing in the list matches that search.")
    } else {
        empty_text()
    }
}

/// A button on one row, left to right as drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowBtn {
    Pause,
    Resume,
    Cancel,
    Retry,
    Remove,
}

impl RowBtn {
    fn label(self) -> &'static str {
        match self {
            RowBtn::Pause => "Pause",
            RowBtn::Resume => "Resume",
            RowBtn::Cancel => "Cancel",
            RowBtn::Retry => "Retry",
            RowBtn::Remove => "Remove",
        }
    }
}

/// What a transfer row offers. Pause is only for a file this PC is sending (it goes back to the queue,
/// held, and starts again at Resume).
pub fn transfer_buttons(r: &TransferRow) -> Vec<RowBtn> {
    let mut v = Vec::new();
    match r.kind {
        Kind::Running => {
            if r.outgoing && r.path.is_some() {
                v.push(RowBtn::Pause);
            }
            if r.can_cancel {
                v.push(RowBtn::Cancel);
            }
        }
        Kind::Waiting => {
            if r.can_cancel {
                v.push(RowBtn::Cancel);
            }
        }
        Kind::Failed | Kind::Cancelled => {
            if r.can_retry {
                v.push(RowBtn::Retry);
            }
            v.push(RowBtn::Remove);
        }
        Kind::Done => v.push(RowBtn::Remove),
    }
    v
}

/// What a queued file offers. While the whole queue is paused a waiting file is already paused.
pub fn queued_buttons(q: &QueuedRow, queue_paused: bool) -> Vec<RowBtn> {
    if q.held {
        vec![RowBtn::Resume, RowBtn::Remove]
    } else if q.needs_file || queue_paused {
        vec![RowBtn::Remove]
    } else {
        vec![RowBtn::Pause, RowBtn::Remove]
    }
}

fn buttons_at(m: &TransfersModel, p: usize) -> Vec<RowBtn> {
    match m.rows.get(p) {
        Some(t) => transfer_buttons(t),
        None => m
            .queued
            .get(p - m.rows.len())
            .map(|q| queued_buttons(q, m.paused))
            .unwrap_or_default(),
    }
}

fn name_at(m: &TransfersModel, p: usize) -> String {
    match m.rows.get(p) {
        Some(t) => t.name.clone(),
        None => m
            .queued
            .get(p - m.rows.len())
            .map(|q| q.name.clone())
            .unwrap_or_default(),
    }
}

/// The action of one row button.
fn row_action(m: &TransfersModel, p: usize, b: RowBtn) -> Option<Action> {
    if let Some(t) = m.rows.get(p) {
        return match b {
            RowBtn::Pause => (t.path.clone()).map(|p| Action::TransferHold(t.peer_id.clone(), p)),
            RowBtn::Cancel => Some(Action::TransferCancel(t.id)),
            RowBtn::Retry => Some(Action::TransferRetry(t.id)),
            RowBtn::Remove => Some(Action::TransferDismiss(t.id)),
            RowBtn::Resume => None,
        };
    }
    let q = m.queued.get(p - m.rows.len())?;
    let (peer, id) = (q.peer.clone(), q.id);
    Some(match b {
        RowBtn::Pause => Action::QueueHold(peer, id),
        RowBtn::Resume => Action::QueueRelease(peer, id),
        RowBtn::Remove | RowBtn::Cancel => Action::QueueRemove(peer, id),
        RowBtn::Retry => return None,
    })
}

/// A row's menu: what can be done with that file, by its name in the menu.
pub fn menu_of(m: &TransfersModel, p: usize) -> Vec<(&'static str, Action)> {
    let queued = p >= m.rows.len();
    let entry = |b| {
        let label = match b {
            RowBtn::Cancel => "Cancel",
            RowBtn::Remove if queued => "Cancel",
            RowBtn::Retry => "Retry",
            RowBtn::Remove => "Remove from the list",
            RowBtn::Pause | RowBtn::Resume => return None,
        };
        Some((label, row_action(m, p, b)?))
    };
    buttons_at(m, p).into_iter().filter_map(entry).collect()
}

/// The row a checkbox or row button id belongs to.
pub fn row_of_hit(id: u32) -> Option<usize> {
    if id >= ROW_BASE {
        Some(((id - ROW_BASE) / SLOTS) as usize)
    } else {
        id.checked_sub(CHECK_BASE).map(|p| p as usize)
    }
}

/// The id of a row's checkbox, which stands for the row where no control was hit.
pub fn check_id(p: usize) -> u32 {
    CHECK_BASE + p as u32
}

/// The row under a point: its checkbox, its words or its buttons.
pub fn row_at_point(
    r: RectF,
    view: RectF,
    s: f32,
    m: &TransfersModel,
    (x, y): (f32, f32),
) -> Option<usize> {
    parts(r, view, s, m).rows.iter().position(|row| {
        let top = row.check.top - (ROW_H / 2.0 - CHECK / 2.0) * s;
        x >= r.left && x <= r.right && y >= top && y < top + ROW_H * s
    })
}

/// What the bar under the title does to the ticked rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bulk {
    Pause,
    Resume,
    Cancel,
    Show,
    Remove,
}

const BULK: [Bulk; 5] = [
    Bulk::Pause,
    Bulk::Resume,
    Bulk::Cancel,
    Bulk::Show,
    Bulk::Remove,
];

impl Bulk {
    fn label(self) -> &'static str {
        match self {
            Bulk::Pause => "Pause",
            Bulk::Resume => "Resume",
            Bulk::Cancel => "Cancel",
            Bulk::Show => "In folder",
            Bulk::Remove => "Delete",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Bulk::Pause => "Pause selected",
            Bulk::Resume => "Resume selected",
            Bulk::Cancel => "Cancel selected",
            Bulk::Show => "Show in folder",
            Bulk::Remove => "Delete selected",
        }
    }

    fn wants(self) -> RowBtn {
        match self {
            Bulk::Pause => RowBtn::Pause,
            Bulk::Resume => RowBtn::Resume,
            Bulk::Cancel => RowBtn::Cancel,
            // No row button: `bulk_actions` answers it first.
            Bulk::Show | Bulk::Remove => RowBtn::Remove,
        }
    }
}

/// The actions of one bulk button over the ticked rows: each row only when it offers that button
/// (a queued file's Cancel is its Remove).
pub fn bulk_actions(m: &TransfersModel, b: Bulk) -> Vec<Action> {
    if b == Bulk::Show {
        let ticked = |t: &&TransferRow| m.selected.contains(&SelKey::Transfer(t.id));
        let path = m.rows.iter().filter(ticked).find_map(|t| t.path.as_ref());
        let show = |p: &PathBuf| Action::ShowInFolder(p.to_string_lossy().into_owned());
        return path.map(show).into_iter().collect();
    }
    let mut out = Vec::new();
    for (p, k) in m.keys().iter().enumerate() {
        if !m.selected.contains(k) {
            continue;
        }
        let offers = buttons_at(m, p);
        let want = b.wants();
        let hit = offers.contains(&want)
            || (want == RowBtn::Cancel && offers.contains(&RowBtn::Remove) && p >= m.rows.len());
        if !hit {
            continue;
        }
        let btn = if offers.contains(&want) {
            want
        } else {
            RowBtn::Remove
        };
        if let Some(a) = row_action(m, p, btn) {
            out.push(a);
        }
    }
    out
}

/// The Delete button of the bar: the window runs it, so that one Undo brings the rows back.
pub fn is_delete(id: u32) -> bool {
    id >= BULK_BASE && BULK.get((id - BULK_BASE) as usize) == Some(&Bulk::Remove)
}

/// The ticked rows that have ended (Delete takes them off the list) and the ticked queued files (it
/// cancels those). A moving file is left alone.
pub fn delete_of(m: &TransfersModel) -> (Vec<u64>, Vec<Action>) {
    let ended = m.rows.iter().filter(|t| {
        m.selected.contains(&SelKey::Transfer(t.id))
            && !matches!(t.kind, Kind::Running | Kind::Waiting)
    });
    let ticked = |q: &&QueuedRow| m.selected.contains(&SelKey::Queued(q.peer.clone(), q.id));
    let queued = m.queued.iter().filter(ticked);
    let queued = queued.map(|q| Action::QueueRemove(q.peer.clone(), q.id));
    (ended.map(|t| t.id).collect(), queued.collect())
}

/// Hit ids.
const QUEUE_BUTTON: u32 = 5;
const CANCEL_ALL: u32 = 6;
const SELECT_ALL: u32 = 7;
/// The ones in the title's line.
pub const HEAD_IDS: std::ops::RangeInclusive<u32> = QUEUE_BUTTON..=SELECT_ALL;
/// One per bulk button, in [`BULK`] order.
const BULK_BASE: u32 = 20;
/// One checkbox per row, by position.
const CHECK_BASE: u32 = 0x1000_0000;
/// Up to [`SLOTS`] buttons per row, by position and slot.
const ROW_BASE: u32 = 0x2000_0000;
const SLOTS: u32 = 4;

/// Sizes in logical px.
const BAR_ROW_H: f32 = 44.0;
const EMPTY_H: f32 = 184.0;
const ROW_H: f32 = 76.0;
const BUTTON_W: f32 = 88.0;
const BUTTON_H: f32 = 32.0;
const HEAD_BTN_W: f32 = 112.0;
/// What the head's title needs before its buttons.
const HEAD_TITLE_W: f32 = 112.0;
const BAR_H: f32 = 4.0;
const CHECK: f32 = 20.0;
/// More rows than this and the page has a search field.
const SEARCH_OVER: usize = 10;

#[cfg(test)]
pub(crate) fn sample_row(id: u64) -> TransferRow {
    TransferRow {
        id,
        name: format!("file{id}.bin"),
        peer_id: "phone-1".into(),
        peer: "Pixel 8".into(),
        outgoing: true,
        kind: Kind::Done,
        done: 1,
        total: 1,
        percent: 100,
        status: "status".into(),
        can_cancel: false,
        can_retry: false,
        retry_files: 0,
        path: None,
    }
}

struct RowParts {
    row: RectF,
    check: RectF,
    /// Left to right, as [`buttons_at`] lists them.
    btns: Vec<RectF>,
}

struct Parts {
    title: RectF,
    /// The search field, on its own line under the title.
    search: Option<RectF>,
    /// Select all, Pause or Resume queue and Cancel all, right of the title, left to right.
    select_all: Option<RectF>,
    queue: Option<RectF>,
    cancel_all: Option<RectF>,
    /// "N selected" and the bulk buttons, shown while rows are ticked.
    bar: Option<RectF>,
    bulk: Vec<(Bulk, RectF)>,
    card: RectF,
    rows: Vec<RowParts>,
    bottom: f32,
}

/// Select all, Pause or Resume queue and Cancel all, ending with the title's line.
fn head_buttons(line: RectF, s: f32, m: &TransfersModel) -> [Option<RectF>; 3] {
    let (count, total) = (m.count(), m.total());
    let mid = (line.top + line.bottom) / 2.0;
    let mut x = line.right;
    let mut next = |w: f32| {
        let l = (x - w * s).max(line.left);
        let rect = rectf(l, mid - BUTTON_H * s / 2.0, x, mid + BUTTON_H * s / 2.0);
        x = (l - widgets::grid(m.relay).buttons * s).max(line.left);
        rect
    };
    let cancel_all = (total > 0).then(|| next(HEAD_BTN_W));
    let queue = (total > 0 || m.paused).then(|| next(HEAD_BTN_W));
    // A narrow head keeps what stops things; Ctrl+A and the ticks still select.
    let others = f32::from(u8::from(cancel_all.is_some()) + u8::from(queue.is_some()));
    let taken = others * (HEAD_BTN_W + widgets::grid(m.relay).buttons);
    let fits = line.right - line.left >= (HEAD_TITLE_W + taken + HEAD_BTN_W) * s;
    [
        (count > 0 && fits).then(|| next(HEAD_BTN_W)),
        queue,
        cancel_all,
    ]
}

fn parts(r: RectF, view: RectF, s: f32, m: &TransfersModel) -> Parts {
    let g = widgets::grid(m.relay);
    let left = r.left + g.side * s;
    let right = (r.right - g.side * s).max(left);
    let title = widgets::title_line(r, view, s, m.relay);
    let count = m.count();
    let gap = g.buttons * s;
    let [select_all, queue, cancel_all] = head_buttons(title, s, m);
    let mut y = r.top + g.first * s;
    let search = m.searchable().then(|| {
        let field = rectf(left, y, right, y + crate::search_box::HEIGHT * s);
        y = field.bottom + gap;
        field
    });
    let (mut bar, mut bulk) = (None, Vec::new());
    if !m.selected.is_empty() && count > 0 {
        let b = rectf(left, y, right, y + BAR_ROW_H * s);
        // Relay's is a pane: its buttons keep the same distance to all three of its edges.
        let mut x = right - bar_pad(m.relay).1 * s;
        for kind in BULK.iter().rev() {
            if bulk_actions(m, *kind).is_empty() {
                continue;
            }
            let l = (x - BUTTON_W * s).max(left);
            bulk.push((
                *kind,
                rectf(
                    l,
                    b.top + (BAR_ROW_H - BUTTON_H) * s / 2.0,
                    x,
                    b.top + (BAR_ROW_H + BUTTON_H) * s / 2.0,
                ),
            ));
            x = (l - gap).max(left);
        }
        bulk.reverse();
        bar = Some(b);
        y = b.bottom + if m.relay { g.first * s } else { 0.0 };
    }
    if count == 0 {
        let mut card = rectf(left, y, right, y + EMPTY_H * s);
        if m.relay {
            // The words sit in the middle of the page, as on every empty page.
            card.bottom = card.bottom.max(r.bottom - g.foot * s);
        }
        return Parts {
            title,
            search,
            select_all,
            queue,
            cancel_all,
            bar,
            bulk,
            card,
            rows: Vec::new(),
            bottom: card.bottom + g.foot * s,
        };
    }
    let card = rectf(left, y, right, y + count as f32 * ROW_H * s);
    let (icon, end) = (g.icon * s, g.end * s);
    let rows = (0..count)
        .map(|k| {
            let t = card.top + k as f32 * ROW_H * s;
            let row = rectf(left, t, right, t + ROW_H * s);
            let cy = t + ROW_H * s / 2.0;
            let check = rectf(
                left + icon,
                cy - CHECK * s / 2.0,
                (left + icon + CHECK * s).min(right),
                cy + CHECK * s / 2.0,
            );
            let n = buttons_at(m, k).len();
            let mut x = (right - end).max(left);
            let mut btns = Vec::with_capacity(n);
            for _ in 0..n {
                let l = (x - BUTTON_W * s).max(left);
                btns.push(rectf(
                    l,
                    cy - BUTTON_H * s / 2.0,
                    x,
                    cy + BUTTON_H * s / 2.0,
                ));
                x = (l - gap).max(left);
            }
            btns.reverse();
            RowParts { row, check, btns }
        })
        .collect();
    Parts {
        title,
        search,
        select_all,
        queue,
        cancel_all,
        bar,
        bulk,
        card,
        rows,
        bottom: card.bottom + g.foot * s,
    }
}

/// The insets of the line over the ticked rows: its words at the left, its buttons at the right.
const fn bar_pad(relay: bool) -> (f32, f32) {
    if relay {
        (SPACE[3], (BAR_ROW_H - BUTTON_H) / 2.0)
    } else {
        (0.0, 0.0)
    }
}

pub fn layout(r: RectF, view: RectF, s: f32, m: &TransfersModel) -> Vec<Hit> {
    let p = parts(r, view, s, m);
    let mut hits = Vec::new();
    for (k, rp) in p.rows.iter().enumerate() {
        // The box is drawn at 20 px and takes clicks on 32.
        let out = (BUTTON_H - CHECK) / 2.0 * s;
        let c = rp.check;
        hits.push(Hit {
            id: CHECK_BASE + k as u32,
            r: rectf(c.left - out, c.top - out, c.right + out, c.bottom + out),
        });
        for (slot, b) in rp.btns.iter().enumerate().take(SLOTS as usize) {
            hits.push(Hit {
                id: ROW_BASE + k as u32 * SLOTS + slot as u32,
                r: *b,
            });
        }
    }
    for (i, kind) in BULK.iter().enumerate() {
        if let Some((_, rect)) = p.bulk.iter().find(|(b, _)| b == kind) {
            hits.push(Hit {
                id: BULK_BASE + i as u32,
                r: *rect,
            });
        }
    }
    for (id, rect) in [
        (SELECT_ALL, p.select_all),
        (QUEUE_BUTTON, p.queue),
        (CANCEL_ALL, p.cancel_all),
    ] {
        if let Some(r) = rect {
            hits.push(Hit { id, r });
        }
    }
    hits
}

/// `width` in pixels; the height in logical px.
pub fn content_height(width: f32, s: f32, m: &TransfersModel) -> f32 {
    let page = rectf(0.0, 0.0, width, 0.0);
    parts(page, page, s, m).bottom / s
}

fn checkbox(c: &Canvas, r: RectF, on: bool) {
    let pal = c.p;
    if on {
        let radius = fluent::control_radius(c, &r);
        round_rect(c, &r, Some((pal.primary, 1.0)), None, radius, false);
        fluent::icon(c, fluent::glyph::CHECK, r, pal.on_primary);
    } else {
        let radius = fluent::control_radius(c, &r);
        round_rect(c, &r, None, Some(pal.outline_strong), radius, false);
    }
}

/// The title and the buttons for the whole list.
pub fn draw_head(c: &mut Canvas, line: RectF, m: &TransfersModel) {
    text(c, Font::Title, "Transfers", line, c.p.text, Align::Left);
    let select = if m.all_selected() {
        "Clear selection"
    } else {
        "Select all"
    };
    let labels = [
        (select, false),
        (queue_label(m), m.paused),
        ("Cancel all", false),
    ];
    for (r, (label, accent)) in head_buttons(line, c.s, m).into_iter().zip(labels) {
        if let Some(r) = r {
            fluent::button(c, r, label, accent);
        }
    }
}

pub fn draw(c: &mut Canvas, r: RectF, view: RectF, m: &TransfersModel, was: Option<&super::Was>) {
    let (s, pal) = (c.s, c.p);
    let p = parts(r, view, s, m);
    if !m.relay {
        draw_head(c, p.title, m);
    }
    if let Some(bar) = p.bar {
        if m.relay {
            widgets::card(c, bar);
        }
        let label = format!("{} selected", m.selected.len());
        let t = rectf(
            bar.left + bar_pad(m.relay).0 * s,
            bar.top,
            p.bulk.first().map_or(bar.right, |(_, b)| b.left),
            bar.bottom,
        );
        text(c, Font::Body, &label, t, pal.text, Align::Left);
        for (kind, rect) in &p.bulk {
            fluent::button(c, *rect, kind.label(), false);
        }
    }
    // While the rows are on their way: the list as it stood before.
    let old = was.and_then(|w| {
        let o = w.transfers.as_deref()?;
        Some((parts(r, view, s, o), o.keys(), w))
    });
    let reach = view.bottom - view.top;
    let to_go = |then: f32, now: f32| {
        old.as_ref().map_or(0.0, |o| {
            super::left_to_go(then, now, o.2.shift, o.2.t, reach)
        })
    };
    if !(m.relay && m.count() == 0) {
        // The card grows or closes with its rows.
        let mut card = p.card;
        if let Some((o, _, _)) = &old {
            card.top += to_go(o.card.top, p.card.top);
            card.bottom += to_go(o.card.bottom, p.card.bottom);
        }
        widgets::card(c, card);
    }
    if m.count() == 0 {
        let (title, hint) = empty_words(m);
        widgets::empty_state(c, p.card, fluent::glyph::SEND, title, hint);
        return;
    }
    let keys = m.keys();
    for (k, rp) in p.rows.iter().enumerate() {
        let was_at = old.as_ref().and_then(|(o, was_keys, w)| {
            let i = was_keys.iter().position(|key| Some(key) == keys.get(k))?;
            Some((i, to_go(o.rows.get(i)?.check.top, rp.check.top), w.t))
        });
        let _moved = was_at.map(|(_, dy, _)| fluent::moved(c, dy));
        // A row on its way to the top keeps its line until it is there.
        if k > 0 || was_at.is_some_and(|(i, _, t)| i > 0 && t < 1.0) {
            widgets::row_divider(c, p.card, rp.row.top);
        }
        let selected = keys.get(k).is_some_and(|key| m.selected.contains(key));
        draw_row(c, k, rp, m, selected);
    }
    // Rows on their way out stay where the card takes them until the rows after have closed over them.
    let Some((o, was_keys, w)) = &old else { return };
    let Some(was) = w.transfers.as_deref() else {
        return;
    };
    let card_dy = p.card.top - o.card.top + to_go(o.card.top, p.card.top);
    let now_at = |key: &SelKey| keys.iter().position(|k| k == key);
    for (i, (key, rp)) in was_keys.iter().zip(&o.rows).enumerate() {
        if now_at(key).is_some() {
            continue;
        }
        let top = rp.row.top + card_dy;
        let next = was_keys[i + 1..].iter().find_map(now_at);
        let end = match next.and_then(|k| Some((k, p.rows.get(k)?))) {
            Some((k, n)) => {
                let j = was_keys.iter().position(|key| Some(key) == keys.get(k));
                let dy = j.and_then(|j| Some(to_go(o.rows.get(j)?.check.top, n.check.top)));
                n.row.top + dy.unwrap_or(0.0)
            }
            None => top + (rp.row.bottom - rp.row.top) * (1.0 - w.t),
        };
        let end = end.min(rp.row.bottom + card_dy);
        if end <= top {
            continue;
        }
        let _cut = fluent::cut(c, rectf(rp.row.left, top, rp.row.right, end));
        let _moved = fluent::moved(c, card_dy);
        if i > 0 {
            widgets::row_divider(c, o.card, rp.row.top);
        }
        draw_row(c, i, rp, was, was.selected.contains(key));
    }
}

/// Row `k` of `m`: its box, icon, words, progress and buttons.
/// Where a row's words start and end: after the box and the arrow, before its buttons.
fn words_span(rp: &RowParts, s: f32, relay: bool) -> (f32, f32) {
    let gap = widgets::grid(relay).words * s;
    let tx = rp.check.right + gap + 20.0 * s + gap;
    let tr = (rp.btns.first().map_or(rp.row.right, |b| b.left) - SPACE[2] * s).max(tx);
    (tx, tr)
}

/// Where the name starts under the row's top: the words and the bar, or the words alone, stand in the middle.
fn words_top(bar: bool) -> f32 {
    if bar {
        10.0
    } else {
        18.0
    }
}

/// The file's name, if the row of the box or button with this hit id cuts it off.
pub fn name_cut(id: u32, r: RectF, view: RectF, s: f32, m: &TransfersModel) -> Option<String> {
    let k = match id {
        CHECK_BASE..ROW_BASE => id - CHECK_BASE,
        _ => id.checked_sub(ROW_BASE)? / SLOTS,
    } as usize;
    let rows = parts(r, view, s, m).rows;
    let (tx, tr) = words_span(rows.get(k)?, s, m.relay);
    let name = name_at(m, k);
    let width = fluent::line_layout(Font::Body, s, &name)?.width();
    (width > tr - tx + 0.5).then_some(name)
}

fn draw_row(c: &mut Canvas, k: usize, rp: &RowParts, m: &TransfersModel, selected: bool) {
    let (s, pal) = (c.s, c.p);
    checkbox(c, rp.check, selected);
    let (name, line, outgoing, bad, progress) = match m.rows.get(k) {
        Some(t) => (
            t.name.clone(),
            if t.kind == Kind::Running {
                progress_text(t)
            } else {
                t.status.clone()
            },
            t.outgoing,
            t.kind == Kind::Failed,
            matches!(t.kind, Kind::Running | Kind::Waiting).then_some(t.percent),
        ),
        None => match m.queued.get(k - m.rows.len()) {
            Some(q) => (q.name.clone(), q.status.clone(), true, false, None),
            None => return,
        },
    };
    let row = rp.row;
    let (tx, tr) = words_span(rp, s, m.relay);
    let gap = widgets::grid(m.relay).words * s;
    let cy = (row.top + row.bottom) / 2.0;
    let g = rectf(
        rp.check.right + gap,
        cy - 10.0 * s,
        rp.check.right + gap + 20.0 * s,
        cy + 10.0 * s,
    );
    // Arriving is the mirror of sending, in both looks: never the paper plane, which says "send".
    let glyph = if outgoing {
        fluent::glyph::UPLOAD
    } else {
        fluent::glyph::DOWNLOAD
    };
    let (tone, plain) = if bad {
        (pal.danger, pal.danger)
    } else {
        (pal.primary, pal.text2)
    };
    widgets::lead_icon(c, glyph, g, tone, plain);
    let top = row.top + words_top(progress.is_some()) * s;
    let name_r = rectf(tx, top, tr, top + 22.0 * s);
    text(c, Font::Body, &name, name_r, pal.text, Align::Left);
    let meta = rectf(tx, name_r.bottom, tr, name_r.bottom + 18.0 * s);
    // A live counter in the Relay look: tabular figures, so "44% · 62 MB" does not jitter as it counts.
    let caption = if pal.relay {
        fluent::text_figures
    } else {
        text
    };
    caption(
        c,
        Font::Caption,
        &line,
        meta,
        if bad { pal.danger } else { pal.text2 },
        Align::Left,
    );
    if let Some(percent) = progress {
        let bar = rectf(
            tx,
            meta.bottom + 6.0 * s,
            tr,
            meta.bottom + (6.0 + BAR_H) * s,
        );
        round_rect(
            c,
            &bar,
            Some((pal.stroke, 1.0)),
            None,
            BAR_H * s / 2.0,
            false,
        );
        let w = (bar.right - bar.left) * percent.min(100) as f32 / 100.0;
        if w > 0.0 {
            let fill = rectf(bar.left, bar.top, bar.left + w, bar.bottom);
            round_rect(
                c,
                &fill,
                Some((pal.primary, 1.0)),
                None,
                BAR_H * s / 2.0,
                false,
            );
        }
    }
    for (b, rect) in buttons_at(m, k).iter().zip(&rp.btns) {
        // A set says how many it would send again.
        let again = m.rows.get(k).map_or(0, |r| r.retry_files);
        let counted = (*b == RowBtn::Retry && again > 0).then(|| format!("Retry {again}"));
        let label = counted.as_deref().unwrap_or(b.label());
        fluent::button(c, *rect, label, *b == RowBtn::Retry);
    }
}

fn queue_label(m: &TransfersModel) -> &'static str {
    if m.paused {
        "Resume queue"
    } else {
        "Pause queue"
    }
}

/// Everything the bar does ends by unticking the rows it acted on.
fn then_clear(mut v: Vec<Action>) -> Option<Action> {
    if v.is_empty() {
        return None;
    }
    v.push(Action::ClearSelection);
    Some(Action::Many(v))
}

fn control(id: u32, m: &TransfersModel) -> Option<(Desc, Action)> {
    let button =
        |name: String, hint, action| Some((Desc::new(name, Role::Button).hint(hint), action));
    let toggle = |d: Desc, on, action| {
        let mut d = d;
        d.toggled = Some(on);
        Some((d, action))
    };
    let queue = "Stops or restarts sending; incoming files continue";
    let all = |title| {
        Desc::new("Select all", Role::Toggle)
            .title(title)
            .hint("Ticks every row, or clears all ticks")
    };
    match id {
        QUEUE_BUTTON if m.paused => button(queue_label(m).into(), queue, Action::QueueResume),
        QUEUE_BUTTON => button(queue_label(m).into(), queue, Action::QueuePause),
        CANCEL_ALL => button(
            "Cancel all".into(),
            "Cancels everything being sent or waiting to send",
            Action::QueueCancelAll,
        ),
        SELECT_ALL if m.all_selected() => {
            toggle(all("Clear selection"), true, Action::ClearSelection)
        }
        SELECT_ALL => toggle(all("Select all"), false, Action::SelectAll(m.keys())),
        BULK_BASE..CHECK_BASE => {
            let b = *BULK.get((id - BULK_BASE) as usize)?;
            let (title, hint) = match b {
                Bulk::Pause => ("Pause", "Holds the ticked files"),
                Bulk::Resume => ("Resume", "Releases the ticked held files"),
                Bulk::Cancel => ("Cancel", "Cancels the ticked files"),
                Bulk::Show => (
                    "Show in folder",
                    "Opens the folder of the first ticked file",
                ),
                Bulk::Remove => (
                    "Delete",
                    "Takes ticked files off the list; nothing is deleted",
                ),
            };
            let keys = if b == Bulk::Remove { "Delete" } else { "" };
            Some((
                Desc::new(b.name(), Role::Button)
                    .title(title)
                    .hint(hint)
                    .keys(keys),
                then_clear(bulk_actions(m, b))?,
            ))
        }
        CHECK_BASE..ROW_BASE => {
            let p = (id - CHECK_BASE) as usize;
            let key = m.key_at(p)?;
            let on = m.selected.contains(&key);
            toggle(
                Desc::new(format!("Select {}", name_at(m, p)), Role::Toggle)
                    .title("Select")
                    .hint("Ticks this file for the buttons above")
                    .icon_only(),
                on,
                Action::ToggleSelect(key),
            )
        }
        _ => {
            let n = id.checked_sub(ROW_BASE)?;
            let p = (n / SLOTS) as usize;
            let b = *buttons_at(m, p).get((n % SLOTS) as usize)?;
            let (title, hint) = match b {
                RowBtn::Pause => ("Pause", "Holds this file until you resume it"),
                RowBtn::Resume => ("Resume", "Puts this file back in the send queue"),
                RowBtn::Cancel => ("Cancel", "Stops this transfer"),
                RowBtn::Retry => ("Retry", "Sends the file again"),
                RowBtn::Remove => (
                    "Remove",
                    "Takes it off the list or queue; the file is not deleted",
                ),
            };
            let name = format!("{} {}", b.label(), name_at(m, p));
            Some((
                Desc::new(name, Role::Button).title(title).hint(hint),
                row_action(m, p, b)?,
            ))
        }
    }
}

/// The id the keyboard focus should have after the list changed from `was` to `now`: the same file, the same
/// button, or its checkbox when that button went. None when the file is gone. Rows are drawn by position, so a
/// focus left on a place would act on whatever file moved there.
pub fn follow(id: u32, was: &TransfersModel, now: &TransfersModel) -> Option<u32> {
    let rows = was.count() as u32;
    let (p, slot) = if (CHECK_BASE..CHECK_BASE + rows).contains(&id) {
        ((id - CHECK_BASE) as usize, None)
    } else if (ROW_BASE..ROW_BASE + rows * SLOTS).contains(&id) {
        let n = id - ROW_BASE;
        ((n / SLOTS) as usize, Some((n % SLOTS) as usize))
    } else {
        return Some(id);
    };
    let key = was.key_at(p)?;
    let q = now.keys().iter().position(|k| *k == key)?;
    let check = CHECK_BASE + q as u32;
    let Some(slot) = slot else {
        return Some(check);
    };
    let kept = buttons_at(was, p)
        .get(slot)
        .and_then(|b| buttons_at(now, q).iter().position(|x| x == b));
    Some(kept.map_or(check, |s| ROW_BASE + q as u32 * SLOTS + s as u32))
}

pub fn describe(hit: &Hit, m: &TransfersModel) -> Option<Desc> {
    control(hit.id, m).map(|c| c.0)
}

pub fn click(hit: &Hit, m: &TransfersModel) -> Option<Action> {
    control(hit.id, m).map(|c| c.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dropped folder can queue thousands of files.
    #[test]
    fn in_a_list_of_thousands_every_checkbox_ticks_its_own_row() {
        let m = TransfersModel {
            rows: (0..2_500).map(|i| row(i, Kind::Done, 1, 1)).collect(),
            ..Default::default()
        };
        let mut ids = std::collections::HashSet::new();
        for h in layout(rectf(0.0, 0.0, 900.0, 200_000.0), page(), 1.0, &m) {
            assert!(ids.insert(h.id), "id {} names two controls", h.id);
        }
    }
    use crate::fluent::rectf;

    fn row(id: u64, kind: Kind, done: u64, total: u64) -> TransferRow {
        TransferRow {
            id,
            name: format!("file{id}.bin"),
            peer_id: "phone-1".into(),
            peer: "Pixel 8".into(),
            outgoing: true,
            kind,
            done,
            total,
            percent: (done * 100).checked_div(total).unwrap_or(0) as u32,
            status: "status".into(),
            can_cancel: matches!(kind, Kind::Running | Kind::Waiting),
            can_retry: kind == Kind::Failed,
            retry_files: 0,
            path: Some(PathBuf::from(format!(r"C:\file{id}.bin"))),
        }
    }

    fn page() -> crate::fluent::RectF {
        rectf(0.0, 0.0, 800.0, 2000.0)
    }

    #[test]
    fn the_title_and_its_buttons_never_touch() {
        let m = |relay| TransfersModel {
            rows: vec![sample_row(1)],
            relay,
            ..Default::default()
        };
        let (_, relay_r, relay_view) = crate::main_window::relay_list(640.0, 480.0, 1.0);
        let native = crate::main_window::home_page(crate::look::Look::Native, 640.0, 480.0, 1.0);
        for (relay, r, view) in [(false, native, native), (true, relay_r, relay_view)] {
            let line = widgets::title_line(r, view, 1.0, relay);
            let title = fluent::line_layout(Font::Title, 1.0, "Transfers")
                .expect("measured")
                .width();
            let [all, queue, cancel] =
                head_buttons(line, 1.0, &m(relay)).map(|r| r.expect("shown"));
            assert!(
                line.left + title + 8.0 <= all.left,
                "relay {relay}: title ends {}, first button starts {}",
                line.left + title,
                all.left
            );
            for b in [all, queue, cancel] {
                assert!((b.right - b.left - 112.0).abs() < 0.05, "relay {relay}");
            }
            assert!((queue.left - all.right - 8.0).abs() < 0.05);
        }
        // The words of a row with no progress bar stand in its middle.
        let name = words_top(false);
        assert_eq!(name + 40.0, ROW_H - name);
        assert_eq!(words_top(true), 10.0);
    }

    fn queued(id: u64, status: &str) -> QueuedRow {
        QueuedRow {
            peer: "phone-1".into(),
            id,
            name: format!("queued{id}.bin"),
            status: status.into(),
            held: status == "Paused",
            needs_file: status == "Needs the file again",
        }
    }

    fn hit_for(m: &TransfersModel, name: &str) -> Hit {
        layout(page(), page(), 1.0, m)
            .into_iter()
            .find(|h| describe(h, m).is_some_and(|d| d.name == name))
            .unwrap_or_else(|| panic!("no control named {name}"))
    }

    /// Enter on a focused "Cancel" must stop that file, however the list moved meanwhile.
    #[test]
    fn keyboard_focus_stays_with_its_file_when_the_list_moves() {
        let listed = |rows: Vec<TransferRow>| TransfersModel {
            rows,
            ..Default::default()
        };
        let running = |id| row(id, Kind::Running, 1, 10);
        let was = listed(vec![running(1), running(2)]);
        let cancel = hit_for(&was, "Cancel file1.bin").id;
        // A newer file joins above the focused one.
        let now = listed(vec![running(3), running(1), running(2)]);
        let id = follow(cancel, &was, &now).expect("still listed");
        let hit = Hit { id, r: page() };
        assert_eq!(click(&hit, &now), Some(Action::TransferCancel(1)));
        // It finishes, so there is no Cancel left: the focus stays on that file.
        let done = listed(vec![running(2), row(1, Kind::Done, 10, 10)]);
        let id = follow(cancel, &was, &done).expect("still listed");
        let hit = Hit { id, r: page() };
        assert_eq!(describe(&hit, &done).unwrap().name, "Select file1.bin");
        // It is gone: the focus moves to no other file.
        assert_eq!(follow(cancel, &was, &listed(vec![running(2)])), None);
        // Controls that are not rows keep their place.
        assert_eq!(follow(CANCEL_ALL, &was, &now), Some(CANCEL_ALL));
    }

    #[test]
    fn transfers_page_lists_active_then_finished() {
        let rows = order(vec![
            row(1, Kind::Done, 10, 10),
            row(2, Kind::Running, 5, 10),
            row(3, Kind::Done, 10, 10),
            row(4, Kind::Waiting, 0, 10),
            row(5, Kind::Failed, 1, 10),
        ]);
        let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();
        // Running, then waiting; then everything finished, newest first.
        assert_eq!(ids, vec![2, 4, 5, 3, 1]);
    }

    #[test]
    fn an_empty_transfers_page_says_so() {
        let (title, hint) = empty_text();
        assert_eq!(title, crate::strings::TRANSFERS_EMPTY);
        assert!(!hint.is_empty());
        assert!(layout(page(), page(), 1.0, &TransfersModel::default()).is_empty());
    }

    #[test]
    fn transfer_progress_format_has_stable_field_order() {
        let r = row(1, Kind::Running, 13_002_342, 30_932_992);
        assert_eq!(progress_text(&r), "42% \u{b7} 13 MB / 31 MB");
    }

    #[test]
    fn every_hit_has_a_name() {
        let m = TransfersModel {
            rows: vec![
                row(1, Kind::Running, 1, 10),
                row(2, Kind::Failed, 1, 10),
                row(3, Kind::Done, 10, 10),
            ],
            queued: vec![queued(5, "Waiting"), queued(6, "Paused")],
            selected: vec![SelKey::Transfer(1)],
            ..Default::default()
        };
        let hits = layout(page(), page(), 1.0, &m);
        assert!(hits.len() > 10);
        for h in &hits {
            let d = describe(h, &m).expect("described");
            assert!(!d.name.is_empty());
        }
    }

    #[test]
    fn each_row_offers_what_fits_its_state() {
        use RowBtn::*;
        assert_eq!(
            transfer_buttons(&row(1, Kind::Running, 1, 10)),
            vec![Pause, Cancel]
        );
        let mut incoming = row(2, Kind::Running, 1, 10);
        incoming.outgoing = false;
        assert_eq!(
            transfer_buttons(&incoming),
            vec![Cancel],
            "no Pause for what arrives"
        );
        assert_eq!(
            transfer_buttons(&row(3, Kind::Waiting, 0, 10)),
            vec![Cancel]
        );
        assert_eq!(
            transfer_buttons(&row(4, Kind::Failed, 1, 10)),
            vec![Retry, Remove]
        );
        assert_eq!(transfer_buttons(&row(5, Kind::Done, 10, 10)), vec![Remove]);
        assert_eq!(
            queued_buttons(&queued(1, "Waiting"), false),
            vec![Pause, Remove]
        );
        assert_eq!(
            queued_buttons(&queued(2, "Paused"), false),
            vec![Resume, Remove]
        );
        assert_eq!(
            queued_buttons(&queued(3, "Waiting"), true),
            vec![Remove],
            "the whole queue is paused already"
        );
        assert_eq!(
            queued_buttons(&queued(4, "Needs the file again"), false),
            vec![Remove]
        );
    }

    #[test]
    fn row_buttons_do_what_they_say() {
        let m = TransfersModel {
            rows: vec![row(7, Kind::Running, 1, 10), row(9, Kind::Failed, 1, 10)],
            queued: vec![queued(5, "Waiting"), queued(6, "Paused")],
            ..Default::default()
        };
        let a = |name: &str| click(&hit_for(&m, name), &m);
        assert_eq!(
            a("Pause file7.bin"),
            Some(Action::TransferHold(
                "phone-1".into(),
                PathBuf::from(r"C:\file7.bin")
            ))
        );
        assert_eq!(a("Cancel file7.bin"), Some(Action::TransferCancel(7)));
        assert_eq!(a("Retry file9.bin"), Some(Action::TransferRetry(9)));
        assert_eq!(a("Remove file9.bin"), Some(Action::TransferDismiss(9)));
        assert_eq!(
            a("Pause queued5.bin"),
            Some(Action::QueueHold("phone-1".into(), 5))
        );
        assert_eq!(
            a("Resume queued6.bin"),
            Some(Action::QueueRelease("phone-1".into(), 6))
        );
        assert_eq!(
            a("Remove queued6.bin"),
            Some(Action::QueueRemove("phone-1".into(), 6))
        );
    }

    #[test]
    fn the_queue_button_pauses_then_resumes_and_cancel_all_clears() {
        let mut m = TransfersModel {
            rows: vec![row(7, Kind::Running, 1, 10)],
            ..Default::default()
        };
        assert_eq!(
            click(&hit_for(&m, "Pause queue"), &m),
            Some(Action::QueuePause)
        );
        assert_eq!(
            click(&hit_for(&m, "Cancel all"), &m),
            Some(Action::QueueCancelAll)
        );
        m.paused = true;
        assert_eq!(
            click(&hit_for(&m, "Resume queue"), &m),
            Some(Action::QueueResume)
        );
        assert!(
            layout(page(), page(), 1.0, &TransfersModel::default()).is_empty(),
            "nothing to pause, no buttons"
        );
    }

    #[test]
    fn a_page_with_only_queued_files_is_not_the_empty_state() {
        let m = TransfersModel {
            queued: vec![queued(1, "Paused")],
            paused: true,
            ..Default::default()
        };
        assert!(content_height(800.0, 1.0, &m) > 0.0);
        for x in layout(page(), page(), 1.0, &m) {
            assert!(x.r.bottom <= content_height(page().right, 1.0, &m) + 0.5);
        }
        hit_for(&m, "Resume queued1.bin");
        hit_for(&m, "Remove queued1.bin");
    }

    #[test]
    fn ticking_rows_shows_the_bar_and_it_acts_on_exactly_those_rows() {
        let mut m = TransfersModel {
            rows: vec![
                row(1, Kind::Running, 1, 10),
                row(2, Kind::Waiting, 0, 10),
                row(3, Kind::Done, 10, 10),
            ],
            queued: vec![queued(5, "Waiting"), queued(6, "Paused")],
            ..Default::default()
        };
        let no_bar = layout(page(), page(), 1.0, &m);
        assert!(
            !no_bar
                .iter()
                .any(|h| describe(h, &m).is_some_and(|d| d.name.ends_with(" selected"))),
            "nothing ticked, no bar"
        );
        assert_eq!(
            click(&hit_for(&m, "Select file1.bin"), &m),
            Some(Action::ToggleSelect(SelKey::Transfer(1)))
        );
        m.selected = vec![
            SelKey::Transfer(1),
            SelKey::Transfer(3),
            SelKey::Queued("phone-1".into(), 5),
            SelKey::Queued("phone-1".into(), 6),
        ];
        assert_eq!(
            bulk_actions(&m, Bulk::Pause),
            vec![
                Action::TransferHold("phone-1".into(), PathBuf::from(r"C:\file1.bin")),
                Action::QueueHold("phone-1".into(), 5)
            ]
        );
        assert_eq!(
            bulk_actions(&m, Bulk::Resume),
            vec![Action::QueueRelease("phone-1".into(), 6)]
        );
        assert_eq!(
            bulk_actions(&m, Bulk::Cancel),
            vec![
                Action::TransferCancel(1),
                Action::QueueRemove("phone-1".into(), 5),
                Action::QueueRemove("phone-1".into(), 6)
            ],
            "a queued file's Cancel is its Remove"
        );
        assert_eq!(
            bulk_actions(&m, Bulk::Remove),
            vec![
                Action::TransferDismiss(3),
                Action::QueueRemove("phone-1".into(), 5),
                Action::QueueRemove("phone-1".into(), 6)
            ]
        );
        // The bar's buttons exist and each ends by unticking.
        let pause = click(&hit_for(&m, "Pause selected"), &m);
        match pause {
            Some(Action::Many(v)) => {
                assert_eq!(v.last(), Some(&Action::ClearSelection));
                assert_eq!(v.len(), 3);
            }
            other => panic!("{other:?}"),
        }
        // Unticked rows are never touched.
        m.selected = vec![SelKey::Transfer(2)];
        assert_eq!(
            bulk_actions(&m, Bulk::Pause),
            vec![],
            "a waiting transfer has no Pause"
        );
        assert_eq!(
            bulk_actions(&m, Bulk::Cancel),
            vec![Action::TransferCancel(2)]
        );
    }

    #[test]
    fn select_all_ticks_everything_then_clears_and_checkboxes_tell_their_state() {
        let mut m = TransfersModel {
            rows: vec![row(1, Kind::Running, 1, 10)],
            queued: vec![queued(5, "Waiting")],
            ..Default::default()
        };
        assert_eq!(
            click(&hit_for(&m, "Select all"), &m),
            Some(Action::SelectAll(vec![
                SelKey::Transfer(1),
                SelKey::Queued("phone-1".into(), 5)
            ]))
        );
        m.selected = m.keys();
        assert_eq!(
            click(&hit_for(&m, "Select all"), &m),
            Some(Action::ClearSelection)
        );
        let h = hit_for(&m, "Select file1.bin");
        assert_eq!(describe(&h, &m).unwrap().toggled, Some(true));
        m.selected.clear();
        let h = hit_for(&m, "Select file1.bin");
        assert_eq!(describe(&h, &m).unwrap().toggled, Some(false));
    }

    fn long(n: u64) -> TransfersModel {
        TransfersModel {
            rows: (1..=n).map(|i| row(i, Kind::Done, 10, 10)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn search_comes_with_the_eleventh_row_and_stays_while_it_narrows() {
        let field = |m: &TransfersModel| search_rect(page(), page(), 1.0, m);
        assert_eq!(field(&long(10)), None);
        assert!(field(&long(11)).is_some());
        let one = long(11).filtered("FILE3.BIN");
        assert_eq!(one.keys(), [SelKey::Transfer(3)]);
        assert!(field(&one).is_some(), "the field stays with one row left");
        assert!(field(&long(11).filtered("pixel")).is_some());
        assert_eq!(long(11).filtered("pixel").keys().len(), 11, "by phone too");
        let none = long(11).filtered("zebra");
        assert!(none.keys().is_empty());
        assert!(field(&none).is_some());
        assert_eq!(empty_words(&none).0, "No matches");
        // The whole queue can still be stopped from here.
        hit_for(&none, "Cancel all");
        hit_for(&none, "Pause queue");
    }

    #[test]
    fn a_row_the_search_hides_is_not_ticked_or_acted_on() {
        let mut m = long(11);
        m.selected = vec![SelKey::Transfer(2), SelKey::Transfer(3)];
        let one = m.filtered("file3");
        assert_eq!(one.selected, [SelKey::Transfer(3)]);
        assert_eq!(delete_of(&one).0, [3]);
        assert_eq!(
            click(&hit_for(&one, "Remove file3.bin"), &one),
            Some(Action::TransferDismiss(3))
        );
        m.selected.clear();
        let one = m.filtered("file3");
        assert_eq!(
            click(&hit_for(&one, "Select all"), &one),
            Some(Action::SelectAll(vec![SelKey::Transfer(3)]))
        );
    }

    #[test]
    fn the_search_field_has_its_own_line() {
        let mut m = long(11);
        m.selected = vec![SelKey::Transfer(1)];
        let (_, relay_r, relay_view) = crate::main_window::relay_list(640.0, 480.0, 1.0);
        let native = crate::main_window::home_page(crate::look::Look::Native, 640.0, 480.0, 1.0);
        for (relay, r, view) in [(false, native, native), (true, relay_r, relay_view)] {
            m.relay = relay;
            let f = search_rect(r, view, 1.0, &m).expect("shown");
            assert_eq!(f.bottom - f.top, 32.0);
            assert!(f.left >= r.left && f.right <= r.right);
            for h in layout(r, view, 1.0, &m) {
                let apart = h.r.bottom <= f.top || h.r.top >= f.bottom;
                assert!(apart, "relay {relay}: control {} on the field", h.id);
            }
        }
    }

    #[test]
    fn hits_stay_inside_the_content_height() {
        let m = TransfersModel {
            rows: (1..=6).map(|i| row(i, Kind::Done, 10, 10)).collect(),
            selected: vec![SelKey::Transfer(2)],
            ..Default::default()
        };
        let h = content_height(800.0, 1.5, &m);
        for x in layout(rectf(0.0, 0.0, 800.0, 10.0), page(), 1.5, &m) {
            assert!(x.r.bottom <= h * 1.5 + 0.5);
        }
    }
}
