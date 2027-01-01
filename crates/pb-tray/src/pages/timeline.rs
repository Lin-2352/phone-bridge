//! Timeline: what moved between this PC and its phones, newest first and
//! grouped by local day. File rows offer Open and Show in folder, disabled
//! when the saved file is gone. `build` turns the store's entries into a
//! [`TimelineModel`] once per model change (labels, rows, offsets); layout
//! and draw then touch only the items in view.

use std::{ops::Range, sync::Arc};

use crate::{
    fluent::{self, rectf, text, Align, Canvas, Font, RectF},
    pages::{timeline_view::Expansion, Action, Hit},
    timeline::{self, Dir, Entry, Kind},
    tokens::SPACE,
    widgets,
};

/// Shown on a row whose file is gone, and toasted when its button is used.
pub const MISSING: &str = "File moved or deleted";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Present,
    Missing,
}

/// Whether the saved file is still there.
pub fn file_state(path: &str) -> FileState {
    if std::path::Path::new(path).exists() {
        FileState::Present
    } else {
        FileState::Missing
    }
}

const DAY_SECS: i64 = 86_400;

/// The local day number (days since 1970-01-01) of Unix time `at`.
pub(crate) fn local_day(at: u64, tz_offset_s: i64) -> i64 {
    (at as i64 + tz_offset_s).div_euclid(DAY_SECS)
}

/// (year, month 1-12, day 1-31) of a day number (proleptic Gregorian).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// "Today", "Yesterday", else "Mon 27 Oct".
pub(crate) fn day_label(day: i64, today: i64) -> String {
    const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTH: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    match today - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let (_, m, d) = civil(day);
            // 1970-01-01 was a Thursday.
            let wd = (day + 4).rem_euclid(7) as usize;
            format!("{} {d} {}", WEEK[wd], MONTH[m as usize - 1])
        }
    }
}

/// Local "14:05" of Unix time `at`.
pub(crate) fn clock(at: u64, tz_offset_s: i64) -> String {
    let secs = (at as i64 + tz_offset_s).rem_euclid(DAY_SECS);
    format!("{:02}:{:02}", secs / 3600, secs / 60 % 60)
}

/// Entries (newest first) as runs of one local day: ("Today", indices),
/// ("Yesterday", ...), ("Mon 27 Oct", ...). `tz_offset_s` is local minus
/// UTC.
#[cfg(test)]
pub fn group_by_day(entries: &[Entry], now: u64, tz_offset_s: i64) -> Vec<(String, Vec<usize>)> {
    days_of(entries, now, tz_offset_s)
        .into_iter()
        .map(|(_, l, v)| (l, v))
        .collect()
}

/// `group_by_day` with each run's local day number first.
fn days_of(entries: &[Entry], now: u64, tz_offset_s: i64) -> Vec<(i64, String, Vec<usize>)> {
    let today = local_day(now, tz_offset_s);
    let mut out: Vec<(i64, String, Vec<usize>)> = Vec::new();
    for (k, e) in entries.iter().enumerate() {
        let day = local_day(e.at, tz_offset_s);
        match out.last_mut() {
            Some((d, _, v)) if *d == day => v.push(k),
            _ => out.push((day, day_label(day, today), vec![k])),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowModel {
    pub kind: Kind,
    pub title: String,
    pub meta: String,
    /// A file with a saved path; the buttons act on it.
    pub file: Option<String>,
    /// The text itself, for one sent on purpose since Relay started.
    pub said: Option<Arc<str>>,
    /// A kept text that may not show: the row has the eye.
    pub hidden: bool,
    pub link: bool,
    /// Which phone, as hex.
    pub peer_id: Option<String>,
    /// Today's rows say how long ago; this is the same line with the clock time.
    pub full: Option<String>,
    /// When (Unix seconds) and the local offset, to say it again later.
    pub at: u64,
    pub tz: i64,
    /// Stable across inserts (from the entry's own fields): the row's hit
    /// ids, so focus and a click in flight stay on this entry.
    pub key: u32,
}

/// One local day's entries, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// Days since 1970-01-01, local.
    pub day: i64,
    pub label: String,
    pub rows: Vec<RowModel>,
}

/// A day header as drawn: chevron, label and item count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayHead {
    pub day: i64,
    pub label: String,
    pub count: usize,
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Day(DayHead),
    Row(RowModel),
}

/// Which kind of row History shows; the search narrows within it. A sound session is under All only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Files,
    Texts,
    Links,
    Notifications,
}

impl Filter {
    pub const ALL: [Filter; 5] = [
        Filter::All,
        Filter::Files,
        Filter::Texts,
        Filter::Links,
        Filter::Notifications,
    ];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Files => "Files",
            Filter::Texts => "Texts",
            Filter::Links => "Links",
            Filter::Notifications => "Notifications",
        }
    }

    /// A picture from the clipboard is a file to the person.
    fn keeps(self, x: &RowModel) -> bool {
        match self {
            Filter::All => true,
            Filter::Files => matches!(x.kind, Kind::File | Kind::ClipImage),
            Filter::Texts => x.kind == Kind::ClipText && !x.link,
            Filter::Links => x.kind == Kind::ClipText && x.link,
            Filter::Notifications => x.kind == Kind::Notification,
        }
    }
}

/// The filter buttons' ids, just under the collapse / expand all one.
const FILTER_BASE: u32 = ALL_ID - 16;
/// With rows ticked, the filter line holds these two instead.
const SEL_SHOW: u32 = FILTER_BASE + 8;
const SEL_DELETE: u32 = FILTER_BASE + 9;

/// "3 selected", Show in folder, Delete.
fn selection_rects(r: RectF, s: f32, relay: bool) -> [RectF; 3] {
    let [a, ..] = chip_rects(r, s, relay);
    let at = |x: f32, w: f32| rectf(x, a.top, x + w * s, a.bottom);
    let label = at(a.left, 104.0);
    let show = at(label.right, 136.0);
    [label, show, at(show.right + 8.0 * s, 88.0)]
}

/// The row a whole-row hit stands for.
pub fn row_key_of(id: u32, m: &TimelineModel) -> Option<u32> {
    match control(id, m)? {
        Control::Row(x) => Some(x.key),
        _ => None,
    }
}

impl TimelineModel {
    /// Says today's times as of `now`. True when a line changed.
    pub fn retime(&mut self, now: u64) -> bool {
        let mut changed = false;
        let groups = Arc::make_mut(&mut self.groups);
        for x in groups.iter_mut().flat_map(|g| g.rows.iter_mut()) {
            changed |= retime_row(x, now);
        }
        for i in &mut self.items {
            if let Item::Row(x) = i {
                retime_row(x, now);
            }
        }
        changed
    }

    /// The rows on screen, top to bottom.
    pub fn row_keys(&self) -> Vec<u32> {
        self.items
            .iter()
            .filter_map(|i| match i {
                Item::Row(x) => Some(x.key),
                Item::Day(_) => None,
            })
            .collect()
    }

    /// The first ticked row that has a file.
    pub fn selected_file(&self) -> Option<&str> {
        self.items.iter().find_map(|i| match i {
            Item::Row(x) if self.selected.contains(&x.key) => x.file.as_deref(),
            _ => None,
        })
    }
}

/// The line of filter buttons above the list, logical px; each button's width there.
const CHIPS_H: f32 = 40.0;
const CHIP_W: [f32; 5] = [56.0, 64.0, 64.0, 64.0, 112.0];

fn filter_of(id: u32) -> Option<Filter> {
    Filter::ALL
        .get(id.checked_sub(FILTER_BASE)? as usize)
        .copied()
}

impl TimelineModel {
    /// The filter buttons show whenever there is a history to narrow.
    fn has_chips(&self) -> bool {
        self.history_on
            && (!self.groups.is_empty() || self.filter != Filter::All || !self.query.is_empty())
    }
}

/// The filter buttons, on the line between the head and the first day; narrower than they like if they must be.
fn chip_rects(r: RectF, s: f32, relay: bool) -> [RectF; 5] {
    let side = widgets::grid(relay).side * s;
    let gap = 8.0 * s;
    let want: f32 = CHIP_W.iter().sum::<f32>() * s;
    let room = (r.right - r.left - 2.0 * side - 4.0 * gap).max(0.0);
    let k = (room / want).min(1.0) * s;
    let top = r.top + list_off(relay) * s - CHIPS_H * s;
    let mut x = r.left + side;
    CHIP_W.map(|w| {
        let b = rectf(x, top, x + w * k, top + BUTTON_H * s);
        x += w * k + gap;
        b
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimelineModel {
    pub filter: Filter,
    /// The rows ticked with Ctrl or Shift, all of them shown.
    pub selected: Vec<u32>,
    pub history_on: bool,
    /// Every day with all its rows; `items` shows the open ones.
    pub groups: Arc<Vec<Group>>,
    /// Which days `items` has open.
    pub exp: Expansion,
    /// Day headers and rows, top to bottom.
    pub items: Vec<Item>,
    /// Top of each item in logical px, from the top of the list.
    pub tops: Vec<u32>,
    /// The list's height in logical px.
    pub height: u32,
    /// Each day's card behind its rows, as (top, bottom) like `tops`.
    pub cards: Vec<(u32, u32)>,
    /// The search text this list is filtered by (empty: everything).
    pub query: String,
    /// The Relay look is on.
    pub relay: bool,
}

/// Sizes in logical px.
const ROW_H: u32 = 56;
const OPEN_W: f32 = 72.0;
const SHOW_W: f32 = 120.0;
const BUTTON_H: f32 = 32.0;
/// The search box in the Relay look, beside the page's buttons.
const SEARCH_W: f32 = 320.0;
/// Top of the list in the page, logical px.
const fn list_off(relay: bool) -> f32 {
    widgets::grid(relay).first + CHIPS_H
}

/// A day header's height, and the gap above every day but the first. In the Relay look a day is one card that starts
/// with its header; elsewhere only its rows are.
const fn day_h(relay: bool) -> (u32, u32) {
    if relay {
        (40, 12)
    } else {
        (32, 0)
    }
}
const ALL_W: f32 = 112.0;
const MORE_W: f32 = 32.0;

/// Hit ids: file buttons use 2 key + 1 and 2 key + 2 (below 2^31 + 3);
/// day headers `DAY_BASE + day`; the collapse / expand all control `ALL_ID`.
const DAY_BASE: u32 = 0xC000_0000;
pub const ALL_ID: u32 = 0xFFFF_0000;
/// A whole row (below the day ids, above the 2 key + n button ids).
const ROW_BASE: u32 = 0x8000_1000;

fn row_id(key: u32) -> u32 {
    ROW_BASE + (key & 0x1FFF_FFFF)
}

/// A row's "..." button: above the whole-row ids, below the day ids.
const MORE_BASE: u32 = 0xA000_2000;

pub fn more_id(key: u32) -> u32 {
    MORE_BASE + (key & 0x0FFF_FFFF)
}

/// Every hit id that belongs to the row with `key`.
pub fn hit_ids(key: u32) -> [u32; 4] {
    [row_id(key), open_id(key), open_id(key) + 1, more_id(key)]
}

/// What the row's "..." menu and its context menu offer. A text's own entries are there only while Relay
/// still holds the text (it is never written down).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAct {
    Reveal,
    Open,
    Show,
    Copy,
    SendAgain,
    OpenLink,
    CopyPath,
    Details,
    Delete,
}

impl RowAct {
    pub fn label(self) -> &'static str {
        match self {
            RowAct::Reveal => "Show text",
            RowAct::Open => "Open",
            RowAct::Show => "Show in folder",
            RowAct::Copy => "Copy",
            RowAct::SendAgain => "Send again",
            RowAct::OpenLink => "Open link",
            RowAct::CopyPath => "Copy path",
            RowAct::Details => "Details",
            RowAct::Delete => "Delete from History",
        }
    }
}

/// The menu entries for a row, in order.
pub fn row_actions(x: &RowModel) -> Vec<RowAct> {
    let mut v = Vec::new();
    if x.hidden {
        v.push(RowAct::Reveal);
    } else if x.file.is_some() {
        v.extend([RowAct::Open, RowAct::Show, RowAct::CopyPath]);
    } else if let Some(t) = &x.said {
        v.extend([RowAct::Copy, RowAct::SendAgain]);
        if is_link(t) {
            v.push(RowAct::OpenLink);
        }
    }
    v.push(RowAct::Details);
    v.push(RowAct::Delete);
    v
}

/// The Details line for a kept file that is no longer where Relay saved it.
pub const FILE_GONE: &str = "This file was moved or deleted, so it cannot be opened.";

/// Why a click on the row does not open anything, in the phone's words; None when it opens.
/// `present`: the row's file is where Relay saved it.
pub fn why_not(x: &RowModel, present: bool) -> Option<String> {
    use crate::app_name::APP_NAME;
    let keeps = |what: &str| format!("{APP_NAME} keeps only {what}");
    if x.hidden {
        return Some("Press the eye to show this text.".to_owned());
    }
    if x.said.is_some() {
        return Some("A message has no file to open. Use Copy.".to_owned());
    }
    Some(match (x.kind, &x.file) {
        (_, Some(_)) if present => return None,
        (_, Some(_)) => FILE_GONE.to_owned(),
        (Kind::File, None) => {
            "Sent files are not kept here, so they cannot be reopened.".to_owned()
        }
        (Kind::ClipText, None) => keeps("the length of copied text, never the text itself."),
        (Kind::ClipImage, None) => keeps("the size of a picture, never the picture."),
        (Kind::Notification, None) => keeps("the app name of a notification, never its content."),
        (Kind::Audio, None) => keeps("who shared audio and for how long, never the audio."),
    })
}

/// The text of the Details dialog for a row: why it cannot open (when it cannot), then its facts.
pub fn details(x: &RowModel, present: bool) -> String {
    let mut s = why_not(x, present).map(|w| w + "\n").unwrap_or_default();
    let when = x.full.as_ref().unwrap_or(&x.meta);
    s.push_str(&format!("{}\n{when}", x.title));
    if let Some(p) = &x.file {
        s.push_str(&format!("\nSaved to: {p}"));
    }
    s
}

/// The row's first line: the message itself while it may show, else what passed.
fn heading(x: &RowModel) -> std::borrow::Cow<'_, str> {
    match &x.said {
        Some(t) => one_line(t).into(),
        None => x.title.as_str().into(),
    }
}

/// A text as one line: its first 40 words.
pub fn one_line(t: &str) -> String {
    t.split_whitespace().take(40).collect::<Vec<_>>().join(" ")
}

/// A message row's button, left of "...": the eye while hidden, else Copy.
fn text_button(row: RectF, s: f32, relay: bool, hidden: bool) -> RectF {
    let more = more_rect(row, s, relay);
    let w = if hidden { MORE_W } else { 96.0 };
    let r = (more.left - SPACE[1] * s).max(row.left);
    rectf((r - w * s).max(row.left), more.top, r, more.bottom)
}

/// Whether `row` matches a search: every word in the query appears in the
/// title, the caption or a message text that may show now, ignoring case.
pub fn matches(row: &RowModel, query: &str) -> bool {
    let full = row.full.as_deref().unwrap_or_default();
    let said = row.said.as_deref().unwrap_or_default();
    words_match(&format!("{} {} {full} {said}", row.title, row.meta), query)
}

/// Every word of the search is somewhere in `hay`, whatever its case.
pub fn words_match(hay: &str, query: &str) -> bool {
    let hay = hay.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| hay.contains(w))
}

fn day_id(day: i64) -> u32 {
    DAY_BASE + day.clamp(0, 0x3FFE_0000) as u32
}

fn item_h(i: &Item, relay: bool) -> u32 {
    match i {
        Item::Day(_) => day_h(relay).0,
        Item::Row(_) => ROW_H,
    }
}

/// The entry's own number, kept to 30 bits so `HIT_BASE + 2 * key + 2` stays far inside u32.
pub fn entry_key(e: &Entry) -> u32 {
    e.id & 0x3FFF_FFFF
}

/// "just now", "10 min ago", "2 h ago" for a time today; None for another day, or one still to come.
fn ago(at: u64, now: u64, tz_offset_s: i64) -> Option<String> {
    let secs = now.checked_sub(at)?;
    (local_day(at, tz_offset_s) == local_day(now, tz_offset_s)).then(|| match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    })
}

fn retime_row(x: &mut RowModel, now: u64) -> bool {
    let full = x.full.as_ref().unwrap_or(&x.meta).clone();
    let said = ago(x.at, now, x.tz).and_then(|a| {
        let head = full.strip_suffix(&clock(x.at, x.tz))?;
        Some(format!("{head}{a}"))
    });
    let (meta, full) = match said {
        Some(short) => (short, Some(full)),
        None => (full, None),
    };
    let changed = meta != x.meta;
    (x.meta, x.full) = (meta, full);
    changed
}

pub fn row(e: &Entry, tz_offset_s: i64) -> RowModel {
    let (arrow, way) = match e.dir {
        Dir::ToPhone => ('\u{2191}', "To"),
        Dir::ToPc => ('\u{2193}', "From"),
    };
    RowModel {
        kind: e.kind,
        title: timeline::summary(e),
        meta: format!(
            "{arrow} {way} {} \u{b7} {}",
            e.peer,
            clock(e.at, tz_offset_s)
        ),
        file: match (e.kind, &e.path) {
            (Kind::File, Some(p)) => Some(p.clone()),
            _ => None,
        },
        said: e.said.clone(),
        hidden: e.kept.is_some() && e.said.is_none(),
        link: timeline::was_link(e.id) || e.said.as_deref().is_some_and(is_link),
        peer_id: e.peer_id.clone(),
        full: None,
        at: e.at,
        tz: tz_offset_s,
        key: entry_key(e),
    }
}

/// Ctrl+click or Shift+click on `key`, one of the rows `order` shows. Ctrl ticks or unticks it; Shift
/// takes every row from the last Ctrl+clicked one to it.
pub fn pick<K: Clone + PartialEq>(
    keys: &mut Vec<K>,
    anchor: &mut Option<K>,
    order: &[K],
    key: &K,
    shift: bool,
) {
    let at = |k: &K| order.iter().position(|x| x == k);
    let from = anchor.as_ref().filter(|_| shift).and_then(at);
    if let (Some(a), Some(b)) = (from, at(key)) {
        *keys = order[a.min(b)..=a.max(b)].to_vec();
        return;
    }
    match keys.iter().position(|x| x == key) {
        Some(i) => {
            keys.remove(i);
        }
        None => keys.push(key.clone()),
    }
    *anchor = Some(key.clone());
}

pub use crate::timeline::is_link;

/// Labels, rows and offsets; whether files are still there is asked when
/// rows are laid out (`layout`), not here.
pub fn build(entries: &[Entry], history_on: bool, now: u64, tz_offset_s: i64) -> TimelineModel {
    let m = TimelineModel {
        history_on,
        ..Default::default()
    };
    if !history_on {
        return m;
    }
    let groups = days_of(entries, now, tz_offset_s)
        .into_iter()
        .map(|(day, label, idx)| Group {
            day,
            label,
            rows: idx
                .into_iter()
                .map(|k| row(&entries[k], tz_offset_s))
                .collect(),
        })
        .collect();
    let mut built = TimelineModel {
        groups: Arc::new(groups),
        ..m
    }
    .with_expansion(&Expansion::default());
    built.retime(now);
    built
}

/// Where the user is looking, so a rebuilt list can put the same thing back
/// at the same place (see [`TimelineModel::anchor`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    row: Option<u32>,
    day: i64,
    /// Page offset minus the item's top, logical px.
    delta: f32,
}

impl TimelineModel {
    /// The days, newest first.
    pub fn days(&self) -> Vec<i64> {
        self.groups.iter().map(|g| g.day).collect()
    }

    /// True when every day is open: the control then says "Collapse all".
    pub fn all_open(&self) -> bool {
        self.exp.all_open(&self.days())
    }

    /// The same entries with the days opened or closed as `exp` says:
    /// items, offsets, cards and height are recomputed.
    /// The same list narrowed to the rows matching `query` and not in
    /// `hidden` (deleted, waiting for the undo window to pass). Days left
    /// with no rows disappear; the days' open state is kept.
    pub fn filtered(&self, query: &str, hidden: &std::collections::HashSet<u32>) -> TimelineModel {
        let q = query.trim();
        let groups: Vec<Group> = self
            .groups
            .iter()
            .filter_map(|g| {
                let rows: Vec<RowModel> = g
                    .rows
                    .iter()
                    .filter(|r| !hidden.contains(&r.key) && self.filter.keeps(r))
                    .filter(|r| q.is_empty() || matches(r, q))
                    .cloned()
                    .collect();
                (!rows.is_empty()).then(|| Group {
                    day: g.day,
                    label: g.label.clone(),
                    rows,
                })
            })
            .collect();
        TimelineModel {
            history_on: self.history_on,
            groups: Arc::new(groups),
            query: q.to_owned(),
            filter: self.filter,
            relay: self.relay,
            ..Default::default()
        }
        .with_expansion(&self.exp)
    }

    pub fn with_expansion(&self, exp: &Expansion) -> TimelineModel {
        let mut m = TimelineModel {
            history_on: self.history_on,
            groups: self.groups.clone(),
            exp: exp.clone(),
            query: self.query.clone(),
            filter: self.filter,
            relay: self.relay,
            ..Default::default()
        };
        let days = self.days();
        let (head, gap) = day_h(self.relay);
        let mut y = 0;
        for (i, g) in self.groups.iter().enumerate() {
            let open = exp.is_open(&days, i);
            if i > 0 {
                y += gap;
            }
            let day = y;
            m.tops.push(y);
            y += head;
            m.items.push(Item::Day(DayHead {
                day: g.day,
                label: g.label.clone(),
                count: g.rows.len(),
                open,
            }));
            let top = if self.relay { day } else { y };
            for r in g.rows.iter().filter(|_| open) {
                m.tops.push(y);
                y += ROW_H;
                m.items.push(Item::Row(r.clone()));
            }
            if y > top {
                m.cards.push((top, y));
            }
        }
        m.height = y;
        m
    }

    /// The item at page offset `offset` (logical px), as something that
    /// survives a rebuild. None at the very top (nothing to hold: new
    /// entries should show) or when the list is empty.
    pub fn anchor(&self, offset: f32) -> Option<Anchor> {
        if offset <= 0.5 || self.items.is_empty() {
            return None;
        }
        let k = self
            .tops
            .partition_point(|&t| list_off(self.relay) + t as f32 <= offset)
            .saturating_sub(1);
        let day = self.items[..=k].iter().rev().find_map(|i| match i {
            Item::Day(d) => Some(d.day),
            Item::Row(_) => None,
        })?;
        let row = match &self.items[k] {
            Item::Row(x) => Some(x.key),
            Item::Day(_) => None,
        };
        Some(Anchor {
            row,
            day,
            delta: offset - (list_off(self.relay) + self.tops[k] as f32),
        })
    }

    /// The page offset that puts the anchored item back at the same place;
    /// its day header when the row is no longer listed; None when both are
    /// gone.
    pub fn restore(&self, a: &Anchor) -> Option<f32> {
        let top = |k: usize| list_off(self.relay) + self.tops[k] as f32;
        if let Some(key) = a.row {
            if let Some(k) = self
                .items
                .iter()
                .position(|i| matches!(i, Item::Row(x) if x.key == key))
            {
                return Some(top(k) + a.delta);
            }
        }
        let k = self
            .items
            .iter()
            .position(|i| matches!(i, Item::Day(d) if d.day == a.day))?;
        Some(top(k) + if a.row.is_some() { 0.0 } else { a.delta })
    }
}

/// The row's caption line as drawn: says so first when its file is gone,
/// so a narrow row still shows it.
pub fn shown_meta(x: &RowModel, present: bool) -> String {
    if x.file.is_some() && !present {
        format!("{MISSING} \u{b7} {}", x.meta)
    } else {
        x.meta.clone()
    }
}

/// Top of the list in pixels.
fn list_top(r: RectF, s: f32, relay: bool) -> f32 {
    r.top + list_off(relay) * s
}

/// Items to lay out and draw: those overlapping `view` (the visible pane,
/// in pixels) plus one on each side. `r` is the scrolled content rect.
pub fn visible(r: RectF, view: RectF, s: f32, m: &TimelineModel) -> Range<usize> {
    let top = list_top(r, s, m.relay);
    let (y0, y1) = ((view.top - top) / s, (view.bottom - top) / s);
    let n = m.items.len();
    // `tops` ascend, so both ends are binary searches: the item holding y0
    // (none when the view is past the end), through the last one starting
    // above y1.
    let first = if y0 >= m.height as f32 {
        n
    } else {
        m.tops
            .partition_point(|&t| t as f32 <= y0)
            .saturating_sub(1)
    };
    let end = m.tops.partition_point(|&t| (t as f32) < y1);
    let start = first.saturating_sub(1).min(n);
    start..(end + 1).min(n).max(start)
}

/// The search box left of the Collapse / Expand all control, in the title's line `line`.
pub fn search_rect(line: RectF, s: f32, relay: bool) -> RectF {
    let all = all_rect(line, s);
    let right = all.left - SPACE[2] * s;
    let after = line.left + if relay { 100.0 } else { 150.0 } * s;
    let left = if relay {
        after.max(right - SEARCH_W * s)
    } else {
        after
    };
    let left = left.min(all.left);
    rectf(left, all.top, right.max(left), all.bottom)
}

/// The Collapse all / Expand all control, at the end of the title's line.
fn all_rect(line: RectF, s: f32) -> RectF {
    let mid = (line.top + line.bottom) / 2.0;
    rectf(
        (line.right - ALL_W * s).max(line.left),
        mid - BUTTON_H * s / 2.0,
        line.right,
        mid + BUTTON_H * s / 2.0,
    )
}

/// Item `k`'s rect in pixels.
fn item_rect(r: RectF, s: f32, m: &TimelineModel, k: usize) -> RectF {
    let top = list_top(r, s, m.relay) + m.tops[k] as f32 * s;
    let h = item_h(&m.items[k], m.relay) as f32 * s;
    let side = widgets::grid(m.relay).side * s;
    let left = r.left + side;
    rectf(left, top, (r.right - side).max(left), top + h)
}

/// The "..." button at the right end of a row.
fn more_rect(row: RectF, s: f32, relay: bool) -> RectF {
    let pad = widgets::grid(relay).end * s;
    let cy = (row.top + row.bottom) / 2.0;
    let r = (row.right - pad).max(row.left);
    rectf(
        (r - MORE_W * s).max(row.left),
        cy - BUTTON_H * s / 2.0,
        r,
        cy + BUTTON_H * s / 2.0,
    )
}

/// Narrower rows keep Open only; Show in folder stays in the "..." menu.
const BOTH_BUTTONS_W: f32 = 480.0;

/// Open and Show in folder, left of the "..." button. Show in folder is empty on a narrow row.
fn buttons(row: RectF, s: f32, relay: bool) -> (RectF, RectF) {
    let cy = (row.top + row.bottom) / 2.0;
    let (t, b) = (cy - BUTTON_H * s / 2.0, cy + BUTTON_H * s / 2.0);
    let show_r = (more_rect(row, s, relay).left - SPACE[1] * s).max(row.left);
    let narrow = row.right - row.left < BOTH_BUTTONS_W * s;
    let show_l = if narrow {
        show_r
    } else {
        (show_r - SHOW_W * s).max(row.left)
    };
    let open_r = if narrow {
        show_r
    } else {
        (show_l - SPACE[1] * s).max(row.left)
    };
    let open_l = (open_r - OPEN_W * s).max(row.left);
    (rectf(open_l, t, open_r, b), rectf(show_l, t, show_r, b))
}

/// Hit ids: a row's Open is 2 key + 1, its Show in folder 2 key + 2.
pub fn open_id(key: u32) -> u32 {
    2 * key + 1
}

/// Hits of the rows in view whose file is there, as the window's file
/// cache knows it (`files::lookup`, never blocking).
pub fn layout(r: RectF, view: RectF, s: f32, m: &TimelineModel) -> Vec<Hit> {
    layout_with(r, view, s, m, &files::lookup)
}

/// `layout` with the file check given: a missing file's buttons are drawn
/// disabled and take no clicks.
pub fn layout_with(
    r: RectF,
    view: RectF,
    s: f32,
    m: &TimelineModel,
    state: &dyn Fn(&str) -> FileState,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let all = all_rect(widgets::title_line(r, view, s, m.relay), s);
    if !m.items.is_empty() && (m.relay || (all.bottom > view.top && all.top < view.bottom)) {
        hits.push(Hit { id: ALL_ID, r: all });
    }
    if !m.selected.is_empty() {
        let [_, show, delete] = selection_rects(r, s, m.relay);
        hits.push(Hit {
            id: SEL_SHOW,
            r: show,
        });
        hits.push(Hit {
            id: SEL_DELETE,
            r: delete,
        });
    } else if m.has_chips() {
        for (k, r) in chip_rects(r, s, m.relay).into_iter().enumerate() {
            hits.push(Hit {
                id: FILTER_BASE + k as u32,
                r,
            });
        }
    }
    // Every item has hits, in view or not: Tab can walk the whole list (the
    // window scrolls the focused one into view) and so can a screen reader.
    // The Open / Show buttons exist only for rows near the view: each needs
    // a (cached, off-thread) check that its file is still there.
    let near = visible(r, view, s, m);
    for k in 0..m.items.len() {
        let x = match &m.items[k] {
            Item::Row(x) => x,
            Item::Day(d) => {
                hits.push(Hit {
                    id: day_id(d.day),
                    r: item_rect(r, s, m, k),
                });
                continue;
            }
        };
        if near.contains(&k)
            && x.file
                .as_deref()
                .is_some_and(|p| state(p) == FileState::Present)
        {
            let (open, show) = buttons(item_rect(r, s, m, k), s, m.relay);
            hits.push(Hit {
                id: open_id(x.key),
                r: open,
            });
            if show.right > show.left {
                hits.push(Hit {
                    id: open_id(x.key) + 1,
                    r: show,
                });
            }
        }
        if x.file.is_none() && (x.hidden || x.said.is_some()) {
            hits.push(Hit {
                id: open_id(x.key),
                r: text_button(item_rect(r, s, m, k), s, m.relay, x.hidden),
            });
        }
        hits.push(Hit {
            id: more_id(x.key),
            r: more_rect(item_rect(r, s, m, k), s, m.relay),
        });
        // After its buttons: a click on a button reaches the button first.
        hits.push(Hit {
            id: row_id(x.key),
            r: item_rect(r, s, m, k),
        });
    }
    hits
}

/// `width` in pixels; the height in logical px (0 for the empty state).
pub fn content_height(width: f32, s: f32, m: &TimelineModel) -> f32 {
    let _ = (width, s);
    if m.items.is_empty() {
        0.0
    } else {
        list_off(m.relay) + m.height as f32 + widgets::grid(m.relay).foot
    }
}

/// Title and body of the empty state: history off, or nothing yet.
pub fn empty_text(m: &TimelineModel) -> (&'static str, &'static str) {
    if m.history_on && m.query.is_empty() && m.filter != Filter::All {
        ("No matches", "Nothing of this kind in the history.")
    } else if m.history_on && !m.query.is_empty() {
        ("No matches", "Nothing in the history matches that search.")
    } else if m.history_on {
        (
            "Nothing has moved yet",
            "Files, clipboard and notifications you share will appear here.",
        )
    } else {
        (
            "History is off",
            "Turn on history in Settings to see what moved between your devices.",
        )
    }
}

fn glyph(k: Kind) -> char {
    match k {
        Kind::File => '\u{E8A5}',
        Kind::ClipText => fluent::glyph::CLIPBOARD,
        Kind::ClipImage => '\u{EB9F}',
        Kind::Notification => '\u{EA8F}',
        Kind::Audio => '\u{E767}',
    }
}

/// The day header's chevron, day and count.
fn day_parts(r: RectF, s: f32, relay: bool) -> [RectF; 3] {
    // The chevron stands over the rows' icons and the day over their words.
    let g = widgets::grid(relay);
    let (at, gap, pad) = (g.icon * s, g.words * s, g.end * s);
    let chev = rectf(r.left + at, r.top, r.left + at + 20.0 * s, r.bottom);
    let label = rectf(chev.right + gap, r.top, r.right - 96.0 * s, r.bottom);
    let cnt = rectf(r.right - 96.0 * s - pad, r.top, r.right - pad, r.bottom);
    [chev, label, cnt]
}

/// A day header row: chevron (down when open, right when closed), the day
/// and how many entries it holds.
fn day_header(c: &Canvas, r: RectF, d: &DayHead, relay: bool, turn: f32) {
    let (s, pal) = (c.s, c.p);
    let [chev, label, cnt] = day_parts(r, s, relay);
    let g = if d.open { '\u{E70D}' } else { '\u{E76C}' };
    {
        let _turned = (turn != 0.0).then(|| fluent::turned(c, &chev, turn));
        fluent::icon(c, g, chev, pal.text2);
    }
    text(c, Font::BodyStrong, &d.label, label, pal.text, Align::Left);
    let n = if d.count == 1 {
        "1 item".to_string()
    } else {
        format!("{} items", d.count)
    };
    text(c, Font::Caption, &n, cnt, pal.text2, Align::Right);
}

/// A row's "..." button: the system's icon for it, centred like every other icon (a text ellipsis sits on the
/// baseline, low in its button).
fn more_button(c: &Canvas, r: RectF) {
    fluent::button(c, r, "", false);
    fluent::icon(c, fluent::glyph::MORE, r, c.p.text);
}

/// The title and, once there are rows, the control that opens or closes every day.
pub fn draw_head(c: &mut Canvas, line: RectF, m: &TimelineModel) {
    text(c, Font::Title, "History", line, c.p.text, Align::Left);
    if !m.items.is_empty() {
        let all = if m.all_open() {
            "Collapse all"
        } else {
            "Expand all"
        };
        fluent::button(c, all_rect(line, c.s), all, false);
    }
}

/// `hits` is this frame's `layout`: a file row without its hits is drawn
/// as missing, so the picture always matches what takes clicks.
/// The same row or day in another build of the list.
fn same_item(a: &Item, b: &Item) -> bool {
    match (a, b) {
        (Item::Day(a), Item::Day(b)) => a.day == b.day,
        (Item::Row(a), Item::Row(b)) => a.key == b.key,
        _ => false,
    }
}

fn draw_item(
    c: &mut Canvas,
    ir: RectF,
    item: &Item,
    relay: bool,
    turn: f32,
    present: &dyn Fn(&RowModel) -> bool,
) {
    let s = c.s;
    // Only Relay draws these, and there a day's header is the first line of its card.
    if matches!(item, Item::Row(_)) {
        widgets::row_divider(c, ir, ir.top);
    }
    match item {
        Item::Day(d) => day_header(c, ir, d, relay, turn),
        Item::Row(x) if x.file.is_none() => {
            let more = more_rect(ir, s, relay);
            let button =
                (x.hidden || x.said.is_some()).then(|| text_button(ir, s, relay, x.hidden));
            let text_r = rectf(
                ir.left,
                ir.top,
                button.map_or(more.left, |b| b.left),
                ir.bottom,
            );
            let meta = line(x, true, drawn_room(text_r, s, relay), s);
            widgets::row(c, text_r, glyph(x.kind), &heading(x), &meta, "", relay);
            more_button(c, more);
            match (button, &x.said) {
                (Some(b), Some(t)) => {
                    let word = if crate::copied::is(t) {
                        crate::copied::WORD
                    } else {
                        "Copy"
                    };
                    crate::copied::button(c, b, word);
                }
                (Some(b), None) => {
                    fluent::button_of(c, b, Some('\u{E7B3}'), "", fluent::ButtonKind::Plain)
                }
                _ => {}
            }
        }
        Item::Row(x) => {
            let present = present(x);
            let (open, show) = buttons(ir, s, relay);
            more_button(c, more_rect(ir, s, relay));
            let text_r = rectf(ir.left, ir.top, open.left, ir.bottom);
            let meta = line(x, present, drawn_room(text_r, s, relay), s);
            widgets::row(c, text_r, glyph(x.kind), &x.title, &meta, "", relay);
            if present {
                fluent::button(c, open, "Open", false);
            } else {
                fluent::button_of(c, open, None, "Open", fluent::ButtonKind::Off);
            }
            if show.right > show.left {
                let kind = if present {
                    fluent::ButtonKind::Plain
                } else {
                    fluent::ButtonKind::Off
                };
                fluent::button_of(c, show, None, "Show in folder", kind);
            }
        }
    }
}

/// The card of the day whose heading is item `head`: the one that starts before the next heading.
fn card_of(m: &TimelineModel, head: usize) -> Option<(u32, u32)> {
    let next = m.items[head + 1..]
        .iter()
        .position(|i| matches!(i, Item::Day(_)))
        .map_or(u32::MAX, |n| m.tops[head + 1 + n]);
    let from = m.tops[head];
    m.cards.iter().copied().find(|c| c.0 >= from && c.0 < next)
}

pub fn draw(
    c: &mut Canvas,
    r: RectF,
    view: RectF,
    m: &TimelineModel,
    hits: &[Hit],
    was: Option<&super::Was>,
) {
    let (s, g) = (c.s, widgets::grid(m.relay));
    // Relay's stands on the head, where the window draws it.
    if !m.relay && (!m.items.is_empty() || m.has_chips()) {
        draw_head(c, widgets::title_line(r, view, s, false), m);
    }
    if !m.selected.is_empty() {
        let [label, show, delete] = selection_rects(r, s, m.relay);
        let n = format!("{} selected", m.selected.len());
        fluent::text(
            c,
            fluent::Font::Body,
            &n,
            label,
            c.p.text,
            fluent::Align::Left,
        );
        let kind = if m.selected_file().is_some() {
            fluent::ButtonKind::Plain
        } else {
            fluent::ButtonKind::Off
        };
        fluent::button_of(c, show, None, "Show in folder", kind);
        fluent::button(c, delete, "Delete", false);
    } else if m.has_chips() {
        for (f, b) in Filter::ALL.into_iter().zip(chip_rects(r, s, m.relay)) {
            let kind = if f == m.filter {
                fluent::ButtonKind::Accent
            } else {
                fluent::ButtonKind::Plain
            };
            fluent::button_of(c, b, None, f.label(), kind);
        }
    }
    if m.items.is_empty() {
        let (title, body) = empty_text(m);
        let mut area = r;
        if m.relay || m.has_chips() {
            area.top = list_top(r, s, m.relay);
            let foot = if m.relay { g.foot * s } else { 0.0 };
            area.bottom = (r.bottom - foot).max(area.top);
        }
        return widgets::empty_state(c, area, '\u{E81C}', title, body);
    }
    let range = visible(r, view, s, m);
    if range.is_empty() {
        return;
    }
    // The cards of the days in view (one per day, so at most about 30).
    let top = list_top(r, s, m.relay);
    // While the rows are on their way: where each stood before, as what is left to go.
    let old = was.and_then(|w| w.timeline.as_deref().map(|o| (o, w)));
    let reach = view.bottom - view.top;
    let left_of = |k: usize| -> Option<f32> {
        let (o, w) = old?;
        let i = o.items.iter().position(|i| same_item(i, &m.items[k]))?;
        let (then, now) = (o.tops[i] as f32 * s, m.tops[k] as f32 * s);
        Some(super::left_to_go(then, now, w.shift, w.t, reach))
    };
    // Where each card ends in this frame, by the top of its day. A day's card may start below its heading (Native)
    // and may be going away, so it is measured from the heading, then and now.
    let mut card_ends = Vec::new();
    let heads: Vec<usize> = (0..m.items.len())
        .filter(|&k| matches!(m.items[k], Item::Day(_)))
        .collect();
    for (n, &h) in heads.iter().enumerate() {
        let next = heads.get(n + 1).copied().unwrap_or(m.items.len());
        if next <= range.start || h >= range.end {
            continue;
        }
        let new = card_of(m, h);
        let was_here = old.and_then(|(o, _)| {
            let i = o.items.iter().position(|i| same_item(i, &m.items[h]))?;
            Some((o.tops[i], card_of(o, i)))
        });
        let then = was_here.and_then(|(head, card)| card.map(|c| (c.0 - head, c.1 - head)));
        // How far below its heading the card starts.
        let Some(lead) = new.map(|c| c.0 - m.tops[h]).or(then.map(|c| c.0)) else {
            continue;
        };
        let ends = new.map_or(lead, |c| c.1 - m.tops[h]);
        let dy = left_of(h).unwrap_or(0.0);
        let bottom = match (old, was_here) {
            (Some((_, w)), Some((head, _))) => {
                let was_end = then.map_or(lead, |c| c.1);
                let (a, b) = ((head + was_end) as f32 * s, (m.tops[h] + ends) as f32 * s);
                top + b + super::left_to_go(a, b, w.shift, w.t, reach)
            }
            _ => top + (m.tops[h] + ends) as f32 * s + dy,
        };
        let card = rectf(
            r.left + g.side * s,
            top + (m.tops[h] + lead) as f32 * s + dy,
            (r.right - g.side * s).max(r.left + g.side * s),
            bottom,
        );
        if card.bottom - card.top > s {
            widgets::card(c, card);
        }
        card_ends.push((m.tops[h], card.bottom));
    }
    for k in range {
        let mut ir = item_rect(r, s, m, k);
        let mut cut = None;
        if old.is_some() {
            match left_of(k) {
                Some(dy) => {
                    ir.top += dy;
                    ir.bottom += dy;
                }
                // A row that was not there is uncovered as the rows after it move off.
                None => {
                    cut = (k + 1..m.items.len())
                        .find_map(|j| left_of(j).map(|dy| item_rect(r, s, m, j).top + dy));
                    // And never outside its day's card, which is still growing to take it.
                    let day = m.items[..k].iter().rposition(|i| matches!(i, Item::Day(_)));
                    if let Some(end) = day.and_then(|d| card_ends.iter().find(|c| c.0 == m.tops[d]))
                    {
                        cut = Some(cut.map_or(end.1, |at: f32| at.min(end.1)));
                    }
                }
            }
        }
        if cut.is_some_and(|end| end <= ir.top) {
            continue;
        }
        let _cut = cut.map(|end| fluent::cut(c, rectf(ir.left, ir.top, ir.right, end)));
        let present = |x: &RowModel| hits.iter().any(|h| h.id == open_id(x.key));
        // A day that just opened or closed turns its arrow to where it now points.
        let turn = match (&m.items[k], old) {
            (Item::Day(d), Some((o, w)))
                if o.items
                    .iter()
                    .any(|i| matches!(i, Item::Day(x) if x.day == d.day && x.open != d.open)) =>
            {
                (1.0 - w.t) * if d.open { -90.0 } else { 90.0 }
            }
            _ => 0.0,
        };
        draw_item(c, ir, &m.items[k], m.relay, turn, &present);
        if matches!(&m.items[k], Item::Row(x) if m.selected.contains(&x.key)) {
            let radius = fluent::row_radius(c);
            fluent::round_rect(c, &ir, None, Some(c.p.primary), radius, false);
        }
    }
    // Rows on their way out stay where their day takes them until the rows after have closed over them.
    let Some((o, w)) = old else { return };
    let now_at = |item: &Item| m.items.iter().position(|i| same_item(i, item));
    let mut day = None;
    for (i, item) in o.items.iter().enumerate() {
        if matches!(item, Item::Day(_)) {
            day = Some(i);
        }
        let mut ir = item_rect(r, s, o, i);
        // Where it stood, moved along with its day if the day stays.
        let header = day.and_then(|h| now_at(&o.items[h]).map(|now| (h, now)));
        let dy = match header {
            Some((then, now)) => {
                let moved = (m.tops[now] as f32 - o.tops[then] as f32) * s;
                moved + left_of(now).unwrap_or(0.0)
            }
            None => w.shift * (1.0 - w.t),
        };
        ir.top += dy;
        ir.bottom += dy;
        if ir.bottom <= view.top || ir.top >= view.bottom || now_at(item).is_some() {
            continue;
        }
        // Covered from below by the next one that stays, or by its card closing.
        let next = o.items[i + 1..].iter().find_map(now_at);
        let end = match next {
            Some(k) => item_rect(r, s, m, k).top + left_of(k).unwrap_or(0.0),
            None => ir.top + (ir.bottom - ir.top) * (1.0 - w.t),
        };
        // Never outside its day's card, which is closing over it.
        let card = header.and_then(|(_, now)| card_ends.iter().find(|c| c.0 == m.tops[now]));
        let end = card.map_or(end, |c| end.min(c.1));
        if end <= ir.top {
            continue;
        }
        let _cut = fluent::cut(c, rectf(ir.left, ir.top, ir.right, end.min(ir.bottom)));
        draw_item(c, ir, item, m.relay, 0.0, &|_| true);
    }
}

/// What a hit id stands for. Rows are found by key, so a click that spans an insert still acts on the pressed row.
enum Control<'a> {
    AllDays,
    Filter(Filter),
    SelShow,
    SelDelete,
    Day(&'a Group),
    Row(&'a RowModel),
    Open(&'a RowModel),
    ShowInFolder(&'a RowModel),
    More(&'a RowModel),
}

fn control(id: u32, m: &TimelineModel) -> Option<Control<'_>> {
    if id == ALL_ID {
        return Some(Control::AllDays);
    }
    if !m.selected.is_empty() {
        if id == SEL_SHOW {
            return Some(Control::SelShow);
        }
        if id == SEL_DELETE {
            return Some(Control::SelDelete);
        }
    }
    if let Some(f) = filter_of(id) {
        return Some(Control::Filter(f));
    }
    if id >= DAY_BASE {
        let day = m.groups.iter().find(|g| day_id(g.day) == id);
        return day.map(Control::Day);
    }
    m.items.iter().find_map(|i| match i {
        Item::Row(x) if row_id(x.key) == id => Some(Control::Row(x)),
        Item::Row(x) if open_id(x.key) == id => Some(Control::Open(x)),
        Item::Row(x) if open_id(x.key) + 1 == id => Some(Control::ShowInFolder(x)),
        Item::Row(x) if more_id(x.key) == id => Some(Control::More(x)),
        _ => None,
    })
}

pub fn describe(hit: &Hit, m: &TimelineModel) -> Option<super::Desc> {
    use super::{Desc, Role};
    let button = |name: String| Desc::new(name, Role::Button);
    Some(match control(hit.id, m)? {
        Control::AllDays if m.all_open() => button("Collapse all days".into())
            .title("Collapse all")
            .hint("Closes or opens all days at once"),
        Control::AllDays => button("Expand all days".into())
            .title("Expand all")
            .hint("Closes or opens all days at once"),
        Control::Filter(f) => {
            let mut d = Desc::new(f.label(), Role::Radio).hint("Shows only this kind in History");
            d.selected = m.filter == f;
            d
        }
        Control::SelShow => {
            let d =
                button("Show in folder".into()).hint("Opens the folder of the first selected file");
            match m.selected_file() {
                Some(_) => d,
                None => d.off("None of the selected rows has a file"),
            }
        }
        Control::SelDelete => button("Delete".into())
            .hint("Takes the selected rows out of History; files stay")
            .keys("Delete"),
        Control::Day(g) => {
            let open = m
                .items
                .iter()
                .any(|i| matches!(i, Item::Day(d) if d.day == g.day && d.open));
            let mut d = Desc::new(format!("{}, {} items", g.label, g.rows.len()), Role::Header)
                .hint("Opens or closes this day")
                .keys("Left/Right");
            d.expanded = Some(open);
            d
        }
        Control::Row(x) => {
            let mut d = Desc::new(format!("{}, {}", heading(x), x.meta), Role::Item)
                .hint("Opens the file, or shows details if it cannot open")
                .keys("Enter");
            d.selected = m.selected.contains(&x.key);
            d
        }
        Control::Open(x) if x.hidden => button(format!("Show text, {}", x.meta))
            .title("Show text")
            .hint("Shows this message for 60 seconds")
            .icon_only(),
        Control::Open(x) if x.file.is_none() => button("Copy the text".into())
            .title("Copy")
            .hint("Puts this text on this PC's clipboard"),
        Control::Open(x) => button(format!("Open {}", x.title))
            .title("Open")
            .hint("Opens the file"),
        Control::ShowInFolder(x) => button(format!("Show {} in folder", x.title))
            .title("Show in folder")
            .hint("Opens the folder with this file selected"),
        Control::More(x) => button(format!("More actions for {}", heading(x)))
            .title("More actions")
            .hint("Copy path, details or delete")
            .keys("Menu key, Shift+F10")
            .icon_only(),
    })
}

/// A row's tooltip: its full title and caption, only when one of them is cut where it is drawn.
/// `title` and `meta` are (laid-out width, room) in pixels.
pub fn row_tip(x: &RowModel, meta: &str, title: (f32, f32), caption: (f32, f32)) -> Option<String> {
    let cut = |(w, room): (f32, f32)| w > room + 0.5;
    (cut(title) || cut(caption)).then(|| format!("{}\n{}", x.title, meta))
}

/// The rooms a row's title and caption get in the row rect `ir` at scale `s` (as `draw` lays it out).
pub fn row_text_rooms(ir: RectF, s: f32, x: &RowModel, relay: bool) -> (f32, f32) {
    let right = if x.file.is_some() {
        buttons(ir, s, relay).0.left
    } else {
        more_rect(ir, s, relay).left
    };
    let (_, title, meta, _) =
        widgets::row_layout(rectf(ir.left, ir.top, right, ir.bottom), s, 0.0, relay);
    (title.right - title.left, meta.right - meta.left)
}

fn drawn_room(text_r: RectF, s: f32, relay: bool) -> f32 {
    // As `widgets::row` lays it out, with its empty trailing column.
    let meta = widgets::row_layout(text_r, s, 1.0, relay).2;
    meta.right - meta.left
}

/// The row's second line as drawn: how long ago where that fits, else the shorter clock line.
fn line(x: &RowModel, present: bool, room: f32, s: f32) -> String {
    let short = shown_meta(x, present);
    let Some(full) = &x.full else { return short };
    let width = fluent::line_layout(fluent::Font::Caption, s, &short).map_or(0.0, |l| l.width());
    if width <= room {
        return short;
    }
    let mut clock = x.clone();
    clock.meta = full.clone();
    shown_meta(&clock, present)
}

/// The row under a row body hit (not its buttons), for the tooltip.
pub fn row_at<'a>(hit: &Hit, m: &'a TimelineModel) -> Option<&'a RowModel> {
    match control(hit.id, m)? {
        Control::Row(x) => Some(x),
        _ => None,
    }
}

#[cfg(test)]
pub fn click(hit: &Hit, m: &TimelineModel) -> Option<Action> {
    click_with(hit, m, &|_| FileState::Present)
}

/// What a click on `hit` does; `state` says whether a row's file is still there (a cached check).
pub fn click_with(
    hit: &Hit,
    m: &TimelineModel,
    state: &dyn Fn(&str) -> FileState,
) -> Option<Action> {
    Some(match control(hit.id, m)? {
        Control::Filter(f) => Action::TimelineFilter(f),
        Control::SelShow => Action::ShowSelected,
        Control::SelDelete => Action::DeleteSelected,
        Control::AllDays => Action::TimelineAll(!m.all_open()),
        Control::Day(g) => Action::TimelineDay(g.day),
        // A kept file opens (the tray re-checks it is there); anything else shows its Details.
        Control::Row(x) => match &x.file {
            Some(p) if state(p) != FileState::Missing => Action::OpenFile(p.clone()),
            _ => Action::TimelineDetails(x.key),
        },
        Control::Open(x) if x.hidden => Action::Reveal(x.key),
        Control::Open(x) => match &x.file {
            Some(p) => Action::OpenFile(p.clone()),
            None => Action::CopyText(x.said.as_deref()?.to_owned()),
        },
        Control::ShowInFolder(x) => Action::ShowInFolder(x.file.clone()?),
        Control::More(x) => Action::TimelineMenu(x.key),
    })
}

/// Whether the rows' files are there, checked off the UI thread: a save
/// folder on a slow or offline share must never stall the window. Layout
/// asks for the rows in view; a path not checked yet counts as present (the
/// click re-checks before acting).
pub mod files {
    use std::{
        collections::{HashMap, HashSet},
        sync::{Arc, Mutex, OnceLock},
        time::{Duration, Instant},
    };

    use super::{file_state, FileState};

    /// A result is reused this long before the path is checked again.
    pub const FRESH: Duration = Duration::from_millis(2500);
    /// Checks running at once; a hung share holds at most this many threads.
    const MAX_RUNNING: usize = 8;

    type Notify = Arc<dyn Fn() + Send + Sync>;

    #[derive(Default)]
    struct Cache {
        known: HashMap<String, (FileState, Instant)>,
        running: HashSet<String>,
        notify: Option<Notify>,
    }

    fn cache() -> &'static Mutex<Cache> {
        static C: OnceLock<Mutex<Cache>> = OnceLock::new();
        C.get_or_init(Default::default)
    }

    fn lock() -> std::sync::MutexGuard<'static, Cache> {
        cache().lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Called (from a worker thread) when a path's state changed, so the
    /// window repaints. It must only post.
    pub fn set_notify(f: impl Fn() + Send + Sync + 'static) {
        lock().notify = Some(Arc::new(f));
    }

    /// The last known state (Present until checked); starts a check on a
    /// worker when it is unknown or older than `FRESH`. Never blocks.
    pub fn lookup(path: &str) -> FileState {
        let mut c = lock();
        let known = c.known.get(path).copied();
        if known.is_some_and(|(_, at)| at.elapsed() < FRESH) {
            return known.map_or(FileState::Present, |k| k.0);
        }
        if !c.running.contains(path) && c.running.len() < MAX_RUNNING {
            c.running.insert(path.to_owned());
            let p = path.to_owned();
            std::thread::spawn(move || {
                let st = file_state(&p);
                record(&p, st);
            });
        }
        known.map_or(FileState::Present, |k| k.0)
    }

    /// A fresh result for `path` (a worker's, or the click's re-check);
    /// tells the window when it changes what the row shows.
    pub fn record(path: &str, st: FileState) {
        let notify = {
            let mut c = lock();
            c.running.remove(path);
            let before = c
                .known
                .insert(path.to_owned(), (st, Instant::now()))
                .map_or(FileState::Present, |k| k.0);
            (before != st).then(|| c.notify.clone()).flatten()
        };
        if let Some(f) = notify {
            f();
        }
    }
}

#[cfg(test)]
#[path = "timeline_days_tests.rs"]
mod days_tests;

#[cfg(test)]
mod eye_tests {
    use super::*;

    #[test]
    fn a_hidden_message_has_the_eye_and_a_shown_one_has_copy() {
        let mut e = crate::timeline::clip_text_entry("Pixel 8", Dir::ToPc, "meet at five", false);
        e.kept = Some(vec![1].into());
        let hidden = row(&e, 0);
        assert!(hidden.hidden);
        assert_eq!(hidden.title, "Text, 12 characters");
        assert_eq!(heading(&hidden), "Text, 12 characters");
        assert_eq!(
            row_actions(&hidden),
            [RowAct::Reveal, RowAct::Details, RowAct::Delete]
        );
        assert!(!details(&hidden, true).contains("meet"));

        e.said = Some("meet at\nfive".into());
        let shown = row(&e, 0);
        assert!(!shown.hidden);
        assert_eq!(heading(&shown), "meet at five");
        assert!(row_actions(&shown).contains(&RowAct::Copy));
        assert!(
            !details(&shown, true).contains("meet"),
            "Details outlives the 60 s"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ellipsis was a text character, so it sat on the baseline, low in its button.
    #[cfg(windows)]
    #[test]
    fn search_looks_inside_message_text_only_while_it_shows() {
        let mut e =
            crate::timeline::clip_text_entry("Pixel 8", Dir::ToPc, "meet at the north gate", false);
        e.kept = Some(vec![1].into());
        assert!(!matches(&row(&e, 0), "north"), "hidden");
        e.said = Some("meet at the north gate".into());
        assert!(matches(&row(&e, 0), "NORTH gate pixel"));
    }

    #[test]
    fn the_more_dots_stand_in_the_middle_of_their_button() {
        use crate::look::Look;
        for (look, dark) in [Look::Native, Look::Relay]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let shot = crate::d2d::Shot {
                look,
                dark,
                high_contrast: false,
                s: 1.25,
            };
            let paint = |dots: bool| {
                crate::d2d::render_surface(
                    crate::look::SurfaceKind::MainWindow,
                    shot,
                    80,
                    80,
                    |c, _| {
                        let r = rectf(20.0, 20.0, 60.0, 60.0);
                        if dots {
                            more_button(c, r);
                        } else {
                            fluent::button(c, r, "", false);
                        }
                    },
                )
            };
            let ink = crate::d2d::seen_changes(&paint(false), &paint(true), 80);
            let top = ink.iter().map(|p| p.1).min().expect("the dots are drawn");
            let bottom = ink.iter().map(|p| p.1).max().unwrap() + 1;
            let middle = (top + bottom) as f32 / 2.0;
            assert!(
                (middle - 40.0).abs() <= 1.0,
                "{look:?} dark {dark}: ink {top}..{bottom}"
            );
        }
    }
    use crate::timeline::{self, Dir};

    /// Fri 15 Jan 2027 00:00 UTC.
    const DAY: u64 = 1_799_971_200;
    const H: u64 = 3600;

    fn text(at: u64) -> Entry {
        Entry {
            at,
            ..timeline::clip_text_entry("Pixel 8", Dir::ToPc, "hello", false)
        }
    }

    fn file(at: u64, path: &str) -> Entry {
        Entry {
            at,
            ..timeline::file_entry(
                "Pixel 8",
                Dir::ToPc,
                "report.pdf",
                1200,
                Some(std::path::Path::new(path)),
            )
        }
    }

    fn labels(g: &[(String, Vec<usize>)]) -> Vec<&str> {
        g.iter().map(|(l, _)| l.as_str()).collect()
    }

    #[test]
    fn groups_today_yesterday_and_dates() {
        let now = DAY + 8 * H;
        let entries = [
            text(now - 60),
            text(now - 2 * H),
            text(DAY - 12 * H),
            text(now - 3 * 24 * H),
            text(now - 13 * 24 * H),
        ];
        let g = group_by_day(&entries, now, 0);
        assert_eq!(
            labels(&g),
            ["Today", "Yesterday", "Tue 12 Jan", "Sat 2 Jan"]
        );
        assert_eq!(g[0].1, vec![0, 1]);
        assert_eq!(g[1].1, vec![2]);
        assert_eq!(g[3].1, vec![4]);
        // India (+5:30): 18:00 UTC is 23:30 the same day there, and 19:00
        // UTC is already 00:30 the next day.
        let now = DAY + 19 * H;
        let late = [text(DAY + 18 * H)];
        assert_eq!(labels(&group_by_day(&late, now, 0)), ["Today"]);
        assert_eq!(labels(&group_by_day(&late, now, 19_800)), ["Yesterday"]);
        // West of UTC (-5:00): 03:00 UTC is still the day before.
        let early = [text(DAY + 3 * H)];
        assert_eq!(
            labels(&group_by_day(&early, DAY + 8 * H, -18_000)),
            ["Yesterday"]
        );
        assert!(group_by_day(&[], now, 0).is_empty());
    }

    #[test]
    fn every_hit_is_described_with_day_state_and_row_names() {
        let now = DAY + 8 * H;
        let entries = [
            file(now - 60, r"C:/x/a.pdf"),
            text(now - 120),
            text(now - 2 * 86_400),
        ];
        let m = build(&entries, true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Present);
        let mut ids = std::collections::HashSet::new();
        for h in &hits {
            assert!(ids.insert(h.id), "duplicate id {}", h.id);
            let d = describe(h, &m).expect("described");
            assert!(!d.name.is_empty());
            if d.role == super::super::Role::Header {
                assert!(d.expanded.is_some());
            }
        }
        let rows = hits
            .iter()
            .filter_map(|h| describe(h, &m))
            .filter(|d| d.role == super::super::Role::Item)
            .count();
        assert_eq!(
            rows,
            3.min(m.items.iter().filter(|i| matches!(i, Item::Row(_))).count())
        );
        // A file row's click opens it.
        let row = hits
            .iter()
            .find(|h| matches!(click(h, &m), Some(Action::OpenFile(_))) && h.id >= ROW_BASE)
            .expect("the file row opens on click");
        assert!(describe(row, &m).is_some());
    }

    #[test]
    fn search_narrows_rows_and_drops_empty_days() {
        let now = DAY + 8 * H;
        let entries = [
            file(now - 60, r"C:/x/report.pdf"),
            text(now - 120),
            text(now - 2 * 86_400),
        ];
        let m = build(&entries, true, now, 0);
        let all: usize = m.groups.iter().map(|g| g.rows.len()).sum();
        assert_eq!(all, 3);
        let none = std::collections::HashSet::new();
        assert_eq!(m.filtered("", &none).groups.len(), m.groups.len());
        let f = m.filtered("REPORT", &none);
        assert_eq!(f.groups.len(), 1);
        assert_eq!(f.groups[0].rows.len(), 1);
        assert_eq!(f.query, "REPORT");
        assert!(m.filtered("zzz", &none).items.is_empty());
        // Several words all have to match; the caption counts.
        assert_eq!(m.filtered("text characters", &none).groups.len(), 2);
    }

    #[test]
    fn a_deleted_row_is_hidden_until_the_undo_passes() {
        let now = DAY + 8 * H;
        let entries = [text(now - 60), text(now - 120)];
        let m = build(&entries, true, now, 0);
        let key = m.groups[0].rows[0].key;
        let mut hidden = std::collections::HashSet::new();
        hidden.insert(key);
        let f = m.filtered("", &hidden);
        assert_eq!(f.groups[0].rows.len(), 1);
        assert!(f.groups[0].rows.iter().all(|r| r.key != key));
        hidden.clear();
        assert_eq!(m.filtered("", &hidden).groups[0].rows.len(), 2);
    }

    #[test]
    fn row_menu_offers_copy_path_only_for_files_and_never_repeats_the_buttons() {
        let now = DAY + 8 * H;
        let entries = [file(now - 60, r"C:/x/a.pdf"), text(now - 120)];
        let m = build(&entries, true, now, 0);
        let rows: Vec<&RowModel> = m.groups[0].rows.iter().collect();
        let file_row = rows.iter().find(|r| r.file.is_some()).unwrap();
        let text_row = rows.iter().find(|r| r.file.is_none()).unwrap();
        assert_eq!(
            row_actions(file_row),
            [
                RowAct::Open,
                RowAct::Show,
                RowAct::CopyPath,
                RowAct::Details,
                RowAct::Delete
            ]
        );
        assert_eq!(row_actions(text_row), [RowAct::Details, RowAct::Delete]);
        assert!(details(file_row, true).contains("a.pdf"));
    }

    #[test]
    fn a_click_on_a_row_that_is_not_a_file_opens_details() {
        let now = DAY + 8 * H;
        let m = build(&[text(now - 60)], true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Present);
        let key = match &m.items.iter().find(|i| matches!(i, Item::Row(_))) {
            Some(Item::Row(x)) => x.key,
            _ => panic!("a row"),
        };
        let body = hits.iter().find(|h| h.id == row_id(key)).expect("row body");
        assert_eq!(
            click_with(body, &m, &|_| FileState::Present),
            Some(Action::TimelineDetails(key))
        );
    }

    #[test]
    fn a_click_on_a_file_that_is_gone_opens_details() {
        let now = DAY + 8 * H;
        let m = build(&[file(now - 60, r"C:/x/gone.pdf")], true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Missing);
        let key = match &m.items.iter().find(|i| matches!(i, Item::Row(_))) {
            Some(Item::Row(x)) => x.key,
            _ => panic!("a row"),
        };
        let body = hits.iter().find(|h| h.id == row_id(key)).expect("row body");
        assert_eq!(
            click_with(body, &m, &|_| FileState::Missing),
            Some(Action::TimelineDetails(key))
        );
        assert!(matches!(
            click_with(body, &m, &|_| FileState::Present),
            Some(Action::OpenFile(_))
        ));
    }

    #[test]
    fn times_read_minutes_ago_today() {
        let now = DAY + 8 * H;
        let meta = |at: u64, seen_at: u64| {
            let m = build(&[text(at)], true, seen_at, 0);
            m.groups[0].rows[0].clone()
        };
        let x = meta(now - 600, now);
        assert!(x.meta.ends_with("10 min ago"), "{}", x.meta);
        assert!(x.full.as_deref().is_some_and(|f| f.ends_with("07:50")));
        assert!(matches(&x, "07:50"), "the clock time is still searched");
        assert!(meta(now - 30, now).meta.ends_with("just now"));
        assert!(meta(now - 2 * H, now).meta.ends_with("2 h ago"));
        // Across midnight and with the PC's clock set back, the clock time is what is true.
        assert!(meta(DAY - 60, now).meta.ends_with("23:59"));
        assert!(meta(now + 600, now).meta.ends_with("08:10"));
        // A minute later the same row says so.
        let mut m = build(&[text(now - 600)], true, now, 0);
        m.retime(now + 60);
        assert!(m.groups[0].rows[0].meta.ends_with("11 min ago"));
    }

    #[test]
    fn shift_selects_a_range() {
        let order = [10, 11, 12, 13, 14];
        let (mut keys, mut anchor) = (Vec::new(), None);
        pick(&mut keys, &mut anchor, &order, &11, false);
        assert_eq!(keys, [11]);
        pick(&mut keys, &mut anchor, &order, &13, true);
        assert_eq!(keys, [11, 12, 13]);
        // Shift again, the other way: the range starts at the same row.
        pick(&mut keys, &mut anchor, &order, &10, true);
        assert_eq!(keys, [10, 11]);
        pick(&mut keys, &mut anchor, &order, &14, false);
        assert_eq!(keys, [10, 11, 14]);
        pick(&mut keys, &mut anchor, &order, &11, false);
        assert_eq!(keys, [10, 14]);
    }

    /// The filter and selection buttons say what they are, not a day that never was.
    #[test]
    fn filter_and_selection_buttons_have_their_own_actions() {
        let now = DAY + 8 * H;
        // A file that is there: a missing one would be reported to other tests' file-check listener.
        let entries = [file(
            now - 60,
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        )];
        let mut m = build(&entries, true, now, 0);
        let page = rectf(0.0, 0.0, 900.0, 2000.0);
        let clicks = |m: &TimelineModel| -> Vec<Action> {
            layout(page, page, 1.0, m)
                .iter()
                .filter_map(|h| click(h, m))
                .collect()
        };
        for f in Filter::ALL {
            assert!(clicks(&m).contains(&Action::TimelineFilter(f)), "{f:?}");
        }
        m.selected = m.row_keys();
        let ticked = clicks(&m);
        assert!(ticked.contains(&Action::ShowSelected), "{ticked:?}");
        assert!(ticked.contains(&Action::DeleteSelected), "{ticked:?}");
    }

    #[test]
    fn filter_and_search_narrow_together() {
        let now = DAY + 8 * H;
        let said = |t: &str| {
            let mut e = text(now - 60).saying(t);
            e.id = crate::timeline::next_id();
            e
        };
        let entries = [
            file(now - 60, r"C:/x/notes.pdf"),
            said("notes for monday"),
            said("https://example.com/notes"),
            said("https://example.com/menu"),
            crate::timeline::notification_entry("Pixel 8", "Notes"),
        ];
        let all = build(&entries, true, now, 0);
        let shown = |filter, query: &str| {
            let mut base = all.clone();
            base.filter = filter;
            let m = base.filtered(query, &Default::default());
            let rows = m.groups.iter().map(|g| g.rows.len()).sum::<usize>();
            (rows, m.filter)
        };
        assert_eq!(shown(Filter::All, ""), (5, Filter::All));
        assert_eq!(shown(Filter::Files, ""), (1, Filter::Files));
        assert_eq!(shown(Filter::Texts, ""), (1, Filter::Texts));
        assert_eq!(shown(Filter::Links, ""), (2, Filter::Links));
        assert_eq!(shown(Filter::Notifications, ""), (1, Filter::Notifications));
        // A link that arrived by itself is not kept as text, but is still a link.
        let synced = build(
            &[crate::timeline::clip_text_entry(
                "Pixel 8",
                Dir::ToPc,
                "https://example.com",
                false,
            )],
            true,
            now,
            0,
        );
        let mut base = synced.clone();
        base.filter = Filter::Links;
        assert_eq!(base.filtered("", &Default::default()).groups.len(), 1);
        // The search reads a row's words: what a text said is not among them.
        assert_eq!(shown(Filter::Files, "report"), (1, Filter::Files));
        assert_eq!(shown(Filter::Links, "text"), (2, Filter::Links));
        assert_eq!(
            shown(Filter::Notifications, "monday"),
            (0, Filter::Notifications)
        );
    }

    #[test]
    fn details_say_why_a_row_cannot_open() {
        let now = DAY + 8 * H;
        let rows = |e: Entry| -> RowModel {
            let m = build(&[e], true, now, 0);
            match m.items.into_iter().find(|i| matches!(i, Item::Row(_))) {
                Some(Item::Row(x)) => x,
                _ => panic!("a row"),
            }
        };
        let t = rows(text(now - 60));
        assert!(details(&t, true)
            .starts_with("Relay keeps only the length of copied text, never the text itself.\n"));
        let f = rows(file(now - 60, r"C:/x/a.pdf"));
        let kept = details(&f, true);
        assert!(why_not(&f, true).is_none(), "a kept file opens: no why");
        assert!(kept.starts_with(&f.title) && kept.contains("Saved to: "));
        assert!(details(&f, false)
            .starts_with("This file was moved or deleted, so it cannot be opened.\n"));
    }

    #[test]
    fn a_row_that_fits_has_no_tooltip_and_a_cut_one_has_one() {
        let now = DAY + 8 * H;
        let m = build(&[text(now - 60)], true, now, 0);
        let x = match m.items.iter().find(|i| matches!(i, Item::Row(_))) {
            Some(Item::Row(x)) => x.clone(),
            _ => panic!("a row"),
        };
        // Title 100 px and caption 120 px wide in rooms of 300 px: nothing is cut.
        assert_eq!(row_tip(&x, &x.meta, (100.0, 300.0), (120.0, 300.0)), None);
        assert_eq!(
            row_tip(&x, &x.meta, (400.0, 300.0), (120.0, 300.0)),
            Some(format!("{}\n{}", x.title, x.meta)),
            "a cut title shows the full text"
        );
        assert!(row_tip(&x, &x.meta, (100.0, 300.0), (301.0, 300.0)).is_some());
    }

    #[test]
    fn the_more_button_asks_for_the_row_menu() {
        let now = DAY + 8 * H;
        let m = build(&[text(now - 60)], true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Present);
        let more = hits
            .iter()
            .find(|h| matches!(click(h, &m), Some(Action::TimelineMenu(_))))
            .expect("a more button");
        assert!(describe(more, &m).unwrap().name.starts_with("More actions"));
    }

    #[test]
    fn lists_and_settings_fit_every_width_scroll_to_their_end_and_are_easy_to_hit() {
        use crate::main_window::{home_page, relay_list, Page};
        use crate::pages::{content_height, layout, settings};
        for relay in [false, true] {
            for w in [640.0, 752.0, 1000.0, 1920.0] {
                let mut model = crate::review_samples::main_model();
                let entries: Vec<Entry> = (0..30).map(|k| text(DAY - k * 60)).collect();
                model.timeline = std::sync::Arc::new(build(&entries, true, DAY, 0));
                let phone = model.devices.devices[0].clone();
                model.devices.devices = vec![phone; 12];
                model.set_relay(relay);
                let r = if relay {
                    relay_list(w, 480.0, 1.0).1
                } else {
                    home_page(crate::look::Look::Native, w, 480.0, 1.0)
                };
                // As tall as anything, so nothing is clipped away.
                let tall = rectf(r.left, r.top - 100.0, r.right, 100_000.0);
                let subs = crate::settings_groups::pages()
                    .into_iter()
                    .flat_map(|(p, _)| [(Page::Settings, p, true), (Page::Settings, p, false)]);
                let lists = [Page::Timeline, Page::Devices, Page::Transfers]
                    .map(|p| (p, settings::Page::Devices, true));
                for (page, sub, open) in lists.into_iter().chain(subs) {
                    (model.settings.sub, model.settings.open) = (sub, open);
                    let end = r.top + content_height(page, r.right - r.left, 1.0, &model);
                    let at = format!("{page:?} {sub:?} {w} relay {relay} open {open}");
                    for h in layout(page, r, tall, 1.0, &model) {
                        let (width, height) = (h.r.right - h.r.left, h.r.bottom - h.r.top);
                        assert!(width >= 32.0 && height >= 32.0, "{at}: {h:?}");
                        assert!(h.r.left >= r.left && h.r.right <= r.right, "{at}: {h:?}");
                        // Everything that scrolls ends within the page's height; Settings' links stay put.
                        let fixed = matches!(
                            crate::pages::click(page, &h, &model),
                            Some(crate::pages::Action::SettingsPage(_))
                        );
                        assert!(fixed || h.r.bottom <= end + 0.5, "{at}: {h:?} {end}");
                    }
                }
            }
        }
    }

    #[test]
    fn rows_heads_and_buttons_share_their_edges() {
        use crate::pages::{devices, transfers};
        let view = rectf(0.0, 0.0, 800.0, 600.0);
        let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() < 0.05, "{what}: {a} {b}");
        for relay in [false, true] {
            let g = widgets::grid(relay);
            let (left, right) = (view.left + g.side, view.right - g.side);
            let what = |page: &str| format!("{page}, relay {relay}");

            let entries = [text(DAY)];
            let mut m = build(&entries, true, DAY, 0);
            m.relay = relay;
            let m = m.with_expansion(&Expansion::default());
            let [chev, label, count] = day_parts(item_rect(view, 1.0, &m, 0), 1.0, relay);
            near(chev.left, left + g.icon, &what("day chevron"));
            near(
                label.left,
                left + g.icon + 20.0 + g.words,
                &what("day name"),
            );
            near(count.right, right - g.end, &what("day count"));
            let row = item_rect(view, 1.0, &m, 1);
            near(row.left, left, &what("History card"));
            let more = more_rect(row, 1.0, relay);
            near(more.right, right - g.end, &what("History more"));
            near(more.right - more.left, 32.0, &what("History more width"));
            let line = widgets::title_line(view, view, 1.0, relay);
            let head_end = if relay { right - g.end } else { right };
            near(all_rect(line, 1.0).right, head_end, &what("History head"));

            let t = transfers::TransfersModel {
                rows: vec![transfers::sample_row(1)],
                relay,
                ..Default::default()
            };
            let hits: Vec<Hit> = transfers::layout(view, view, 1.0, &t)
                .into_iter()
                .filter(|h| !transfers::HEAD_IDS.contains(&h.id))
                .collect();
            let l = hits.iter().map(|h| h.r.left).fold(f32::MAX, f32::min);
            let r = hits.iter().map(|h| h.r.right).fold(0.0, f32::max);
            // The box's hit reaches 6 px past the 20 px box.
            near(l + 6.0, left + g.icon, &what("Transfers box"));
            near(r, right - g.end, &what("Transfers button"));

            let d = devices::DevicesModel {
                devices: vec![("Pixel 8".into(), "18CF-F6D8".into(), false)],
                relay,
                ..Default::default()
            };
            let r = devices::layout(view, view, 1.0, &d)
                .iter()
                .filter(|h| h.id != devices::PAIR_HEAD)
                .map(|h| h.r.right)
                .fold(0.0, f32::max);
            near(r, right - g.end, &what("Devices button"));
        }
    }

    fn page() -> (RectF, RectF) {
        // Content rect not scrolled, and the visible pane.
        (
            rectf(0.0, 0.0, 800.0, 100_000.0),
            rectf(0.0, 0.0, 800.0, 600.0),
        )
    }

    #[test]
    fn missing_file_rows_disable_open_and_say_so() {
        let dir = std::env::temp_dir().join(format!("pb-tl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("report.pdf");
        std::fs::write(&path, b"x").unwrap();
        let p = path.to_string_lossy().into_owned();
        let now = DAY + 8 * H;
        let entries = [file(now - 60, &p), text(now - 120)];
        let m = build(&entries, true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &file_state);
        // Open and Show in folder on the file row; nothing on the text row.
        let hits: Vec<Hit> = hits.into_iter().filter(|h| h.id < ROW_BASE).collect();
        assert_eq!(hits.len(), 2);
        assert_eq!(file_state(&p), FileState::Present);
        // Gone between the layout and the click: the page cannot know yet,
        // so the click still asks, and the tray's re-check refuses.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(click(&hits[0], &m), Some(Action::OpenFile(p.clone())));
        assert_eq!(click(&hits[1], &m), Some(Action::ShowInFolder(p.clone())));
        assert_eq!(file_state(&p), FileState::Missing);
        // The next model disables the buttons and says why.
        let m = build(&entries, true, now, 0);
        assert!(layout_with(r, view, 1.0, &m, &file_state)
            .iter()
            .all(|h| h.id >= ROW_BASE));
        let row = m
            .items
            .iter()
            .find_map(|i| match i {
                Item::Row(x) if x.kind == Kind::File => Some(x),
                _ => None,
            })
            .unwrap();
        // Drawn without its hits, the row says why.
        let shown = shown_meta(row, false);
        assert!(shown.starts_with(MISSING), "{shown}");
        assert_eq!(shown_meta(row, true), row.meta);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thousand_entries_lay_out_only_visible_rows() {
        let now = DAY + 8 * H;
        // About 33 a day over 30 days: many day headers between rows.
        let entries: Vec<Entry> = (0..1000)
            .map(|k| file(now - k as u64 * 2600, &format!("C:\\x\\{k}.pdf")))
            .collect();
        let m = build(&entries, true, now, 0);
        let mut exp = m.exp.clone();
        exp.set_all(&m.days(), true);
        let m = m.with_expansion(&exp);
        assert!(m.items.len() > 1000, "rows and day headers");
        assert_eq!(m.tops.len(), m.items.len());
        let (full, view) = page();
        let view_h = 600.0;
        // In view: at most view / 32 (the shortest item) + 2 overscan + 1.
        let most = (view_h / 32.0) as usize + 3;
        for (s, offset) in [(1.0, 0.0), (1.0, 30_000.0), (1.5, 20_000.0)] {
            let r = rectf(full.left, -offset * s, full.right, full.bottom * s);
            let v = rectf(view.left, 0.0, view.right, view_h * s);
            let range = visible(r, v, s, &m);
            assert!(!range.is_empty());
            assert!(range.len() <= most, "{range:?} at {offset}");
            let hits = layout_with(r, v, s, &m, &|_| FileState::Present);
            // Buttons only near the view; one whole-row hit per row.
            let buttons = hits.iter().filter(|h| h.id < ROW_BASE).count();
            assert!(buttons <= 2 * range.len());
            let rows = m.items.iter().filter(|i| matches!(i, Item::Row(_))).count();
            assert_eq!(
                hits.iter()
                    .filter(|h| (ROW_BASE..MORE_BASE).contains(&h.id))
                    .count(),
                rows
            );
            assert!(!hits.is_empty());
            // Every hit is in view or on the one overscan row beside it.
            let near = 2.0 * 56.0 * s;
            for h in hits.iter().filter(|h| h.id < ROW_BASE) {
                assert!(
                    h.r.bottom >= v.top - near && h.r.top <= v.bottom + near,
                    "{h:?} outside {v:?} at {offset}"
                );
            }
        }
        let h = content_height(800.0, 1.0, &m);
        assert!(h >= m.height as f32);
        assert!(m.height >= 1000 * 56);
    }

    #[test]
    fn history_off_shows_the_empty_state() {
        let now = DAY + 8 * H;
        let entries = [text(now - 60)];
        let off = build(&entries, false, now, 0);
        assert!(!off.history_on);
        assert!(off.items.is_empty());
        let (r, view) = page();
        assert!(layout_with(r, view, 1.0, &off, &|_| FileState::Present).is_empty());
        assert_eq!(content_height(800.0, 1.0, &off), 0.0);
        assert_eq!(empty_text(&off).0, "History is off");
        let none = build(&[], true, now, 0);
        assert_eq!(content_height(800.0, 1.0, &none), 0.0);
        assert_eq!(empty_text(&none).0, "Nothing has moved yet");
        let some = build(&entries, true, now, 0);
        assert!(content_height(800.0, 1.0, &some) > 0.0);
    }

    #[test]
    fn rows_show_direction_peer_and_time() {
        let now = DAY + 8 * H;
        let mut e = text(DAY + 14 * H + 5 * 60 - 12 * H);
        e.dir = Dir::ToPhone;
        let m = build(&[e], true, now, 19_800);
        let Item::Row(row) = &m.items[1] else {
            panic!("a row after its day")
        };
        assert_eq!(row.title, "Text, 5 characters");
        // 02:05 UTC is 07:35 in India.
        assert_eq!(
            row.full.as_deref(),
            Some("\u{2191} To Pixel 8 \u{b7} 07:35")
        );
        assert_eq!(row.meta, "\u{2191} To Pixel 8 \u{b7} 5 h ago");
        assert_eq!(row.file, None);
    }

    #[test]
    #[allow(unsafe_code)]
    fn timeline_and_devices_draw_in_a_hidden_window() {
        use crate::{
            d2d::{Backdrop, Surface},
            fluent::{palette, Canvas},
            pages::devices,
        };
        let now = DAY + 8 * H;
        let entries: Vec<Entry> = (0..300)
            .map(|k| file(now - k as u64 * 2600, &format!("C:\\gone\\{k}.pdf")))
            .collect();
        let full = build(&entries, true, now, 19_800);
        let empty = build(&[], false, now, 0);
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
                .expect("surface");
        surface
            .draw(|dc| {
                let mut c = Canvas {
                    dc,
                    s: 1.0,
                    p: palette(),
                };
                let view = rectf(0.0, 0.0, 600.0, 400.0);
                for offset in [0.0, 5_000.0, full.height as f32] {
                    let r = rectf(0.0, -offset, 600.0, 20_000.0);
                    let hits = layout_with(r, view, 1.0, &full, &file_state);
                    draw(&mut c, r, view, &full, &hits, None);
                }
                draw(&mut c, view, view, &empty, &[], None);
                let d = devices::DevicesModel {
                    devices: vec![("Galaxy".into(), "AB12-CD34".into(), true)],
                    default: Some(0),
                    relay: false,
                    ..Default::default()
                };
                devices::draw(&mut c, view, view, &d);
                devices::draw(&mut c, view, view, &devices::DevicesModel::default());
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    #[test]
    fn a_new_entry_at_the_top_keeps_each_rows_action() {
        let now = DAY + 8 * H;
        let mut entries = vec![
            file(now - 60, "C:\\x\\a.pdf"),
            file(now - 120, "C:\\x\\b.pdf"),
        ];
        let m = build(&entries, true, now, 0);
        let (r, view) = page();
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Present);
        // b.pdf's Open, as focused or pressed before the insert.
        let b_open = hits
            .iter()
            .find(|h| click(h, &m) == Some(Action::OpenFile("C:\\x\\b.pdf".into())))
            .copied()
            .unwrap();
        entries.insert(0, file(now - 10, "C:\\x\\new.pdf"));
        let m = build(&entries, true, now, 0);
        let hits = layout_with(r, view, 1.0, &m, &|_| FileState::Present);
        // The same id (focus follows it) still names b.pdf.
        let same = hits.iter().find(|h| h.id == b_open.id).unwrap();
        assert_eq!(
            click(same, &m),
            Some(Action::OpenFile("C:\\x\\b.pdf".into()))
        );
        assert_eq!(
            click(&b_open, &m),
            Some(Action::OpenFile("C:\\x\\b.pdf".into()))
        );
    }

    #[test]
    fn visible_at_the_edges() {
        let now = DAY + 8 * H;
        let entries: Vec<Entry> = (0..40).map(|k| text(now - k * 60)).collect();
        let m = build(&entries, true, now, 0);
        // Items: day header (top 0), then rows at 32, 88, 144, ...
        let list = list_off(false);
        let s = 1.0;
        // The view's top exactly on row 3's top (item 3, at 32 + 2 * 56):
        // item 3 is the first in view, plus one overscan above.
        let y = list + 32.0 + 2.0 * 56.0;
        let r = rectf(0.0, -y, 800.0, 10_000.0);
        let v = rectf(0.0, 0.0, 800.0, 112.0);
        let range = visible(r, v, s, &m);
        assert_eq!(range.start, 2);
        // Rows 3 and 4 fill the view exactly; row 5 starts at its bottom
        // and is the overscan below.
        assert_eq!(range.end, 6);
        // The view entirely below the list: nothing past the end.
        let r = rectf(0.0, -100_000.0, 800.0, 0.0);
        let range = visible(r, v, s, &m);
        assert!(range.end <= m.items.len());
        assert!(range.len() <= 1, "{range:?}");
        // The view above the list (on the title): the first item or two.
        let r = rectf(0.0, 0.0, 800.0, 10_000.0);
        let v = rectf(0.0, 0.0, 800.0, 30.0);
        assert_eq!(visible(r, v, s, &m), 0..1);
        // A new entry at the top: the range covers the same pixels, and
        // the rows under it shift down by one.
        let mut more = entries.clone();
        more.insert(0, text(now - 1));
        let m2 = build(&more, true, now, 0);
        let r = rectf(0.0, -y, 800.0, 10_000.0);
        let v = rectf(0.0, 0.0, 800.0, 112.0);
        assert_eq!(visible(r, v, s, &m2), 2..6);
        assert_eq!(m2.items.len(), m.items.len() + 1);
    }

    #[test]
    fn file_checks_never_block_and_report_changes() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let dir = std::env::temp_dir().join(format!("pb-tl-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("later.pdf");
        let _ = std::fs::remove_file(&path);
        let p = path.to_string_lossy().into_owned();
        let told = Arc::new(AtomicUsize::new(0));
        let t = told.clone();
        files::set_notify(move || {
            t.fetch_add(1, Ordering::SeqCst);
        });
        // Not checked yet: present (buttons on) at once, checked on a worker.
        assert_eq!(files::lookup(&p), FileState::Present);
        let t0 = std::time::Instant::now();
        while files::lookup(&p) == FileState::Present {
            assert!(t0.elapsed().as_secs() < 5, "the worker reports");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(told.load(Ordering::SeqCst), 1, "the window is told");
        // The same result again changes nothing on screen.
        files::record(&p, FileState::Missing);
        assert_eq!(told.load(Ordering::SeqCst), 1);
        // The click's re-check found it back.
        std::fs::write(&path, b"x").unwrap();
        files::record(&p, file_state(&p));
        assert_eq!(told.load(Ordering::SeqCst), 2);
        assert_eq!(files::lookup(&p), FileState::Present);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
