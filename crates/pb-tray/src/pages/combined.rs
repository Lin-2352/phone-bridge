//! Home, in both looks: under each other the phone's head, the five starts, what passed with the phone and the
//! message box, and in a wide window (or over the page) a panel with what runs and the phone's notifications. One
//! `parts` places what is painted and what is clicked. The looks differ only in their corners and colours.

use super::home::{status_text, warning, HomeModel, PhoneCard, Quick, SessionKind};
use super::{devices::DevicesModel, Action, Desc, Hit, Page, Role};
use crate::{
    fluent::{self, rectf, round_rect, text, Align, ButtonKind, Canvas, Font, RectF},
    flyout, timeline,
    tokens::SPACE,
    widgets,
};

const PAIR: u32 = 1;
const RESUME: u32 = 2;
const REMOVE: u32 = 3;
const PANEL: u32 = 4;
const SEE_ALL: u32 = 5;
const NEWEST: u32 = 8;
const CHOOSE: u32 = 6;
const WHY: u32 = 7;
/// Cancel on a waiting start's row, by its place in the dock: two can wait at once.
const ASK_CANCEL: u32 = 60;
const SEND: u32 = 10;
const CLIP: u32 = 11;
const MESSAGE: u32 = 12;
pub const MORE: u32 = 13;
const DOCK: u32 = 70;
/// Stop in the panel, by kind: a share that ends cannot hand its button to the next one.
const STOP: u32 = 80;
/// A row's buttons are keyed by the entry or the transfer, so a row that arrives between press and release cannot
/// change which file a click means.
const OPEN: u32 = 0x4000_0000;
const FOLDER: u32 = 0x5000_0000;
const COPY: u32 = 0x6000_0000;
const CANCEL: u32 = 0x7000_0000;
const RETRY: u32 = 0x1000_0000;
const DEQUEUE: u32 = 0x2000_0000;
const MORE_TEXT: u32 = 0x8000_0000;
const KEY: u32 = 0x0FFF_FFFF;

/// The start actions, in the dock's order.
const DOCKED: [Quick; 5] = [
    Quick::Screen,
    Quick::Camera,
    Quick::PhoneAudio,
    Quick::PcAudio,
    Quick::Control,
];

/// The head, the starts and the message box are one height (logical px).
const BAR: f32 = 64.0;
const GAP: f32 = SPACE[2];
/// From the edge of a pane to what is in it.
const INSET: f32 = SPACE[3];
pub(crate) const BUTTON_H: f32 = 32.0;
/// Start tiles grow with their bar up to this width, then stay together in its middle.
const TILE_MAX: f32 = 96.0;
/// The panel beside (or over) the page.
pub const PANEL_W: f32 = 300.0;
/// The window width from which the panel stands beside the page (logical px).
pub const BESIDE_FROM: f32 = 1180.0;
/// A picture's box in the conversation (logical px).
pub const PICTURE: (f32, f32) = (240.0, 160.0);
/// Pair a phone is this wide everywhere.
const PAIR_W: f32 = 128.0;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    SeeAll,
    Day(String),
    Entry(usize),
    Queued(usize),
    Moving(usize),
    Failed(usize),
    Asking(Quick),
    Declined(SessionKind),
    Warning(String),
    Why(crate::diagnose::Cause),
}

/// One row of the conversation and its buttons (id, place, word).
struct Placed {
    r: RectF,
    row: Row,
    buttons: Vec<(u32, RectF, &'static str)>,
}

struct Parts {
    head: RectF,
    /// Resume, Restart Relay, Remove or Pair a phone; empty while there is nothing to do.
    act: RectF,
    /// Opens the panel over the page; empty while it stands beside.
    toggle: RectF,
    /// The phone's details, at the head's end.
    more: RectF,
    dock: RectF,
    cells: [RectF; 5],
    /// The conversation's pane, and the part its rows move in.
    line: RectF,
    inner: RectF,
    composer: RectF,
    /// In the composer, left to right: files, the message being typed, the clipboard, send.
    attach: RectF,
    field: RectF,
    clip: RectF,
    send: RectF,
    panel: Option<RectF>,
    /// The panel lies over the page: what is under it takes nothing.
    over: bool,
}

/// `N` equal boxes side by side in `r`, `gap` apart and at most `max` wide, in its middle. On whole pixels, so their
/// edges stay sharp.
fn row_of<const N: usize>(r: RectF, gap: f32, max: f32) -> [RectF; N] {
    let gaps = (N as f32 - 1.0) * gap;
    let w = ((r.right - r.left - gaps) / N as f32).min(max).floor();
    let left = ((r.left + r.right - N as f32 * w - gaps) / 2.0).round();
    std::array::from_fn(|k| {
        let x = left + k as f32 * (w + gap);
        rectf(x, r.top, x + w, r.bottom)
    })
}

/// The strip in the middle of a bar that a button takes, inside the bar's inset.
fn button_strip(bar: RectF, s: f32) -> RectF {
    let top = ((bar.top + bar.bottom - BUTTON_H * s) / 2.0).round();
    rectf(
        bar.left + INSET * s,
        top,
        bar.right - INSET * s,
        top + BUTTON_H * s,
    )
}

fn grow(r: RectF, d: f32) -> RectF {
    rectf(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

/// What the head's button does, if it has one.
fn act(m: &HomeModel) -> Option<(u32, &'static str)> {
    if m.error.is_some() {
        Some((RESUME, "Restart Relay"))
    } else if m.paused {
        Some((RESUME, "Resume"))
    } else if m.phone.as_ref().is_none() {
        Some((PAIR, crate::strings::PAIR_DEVICE))
    } else if m.phone.as_ref().is_some_and(|p| p.changed) {
        Some((REMOVE, "Remove"))
    } else {
        None
    }
}

/// `view`: the page as the window frames it, which does not scroll.
fn parts(view: RectF, s: f32, m: &HomeModel) -> Parts {
    let (gap, bar) = (GAP * s, BAR * s);
    let empty = rectf(view.left, view.top, view.left, view.top);
    if m.phone.is_none() {
        // One pane: a sentence and the one thing to do.
        let (cx, cy) = (
            ((view.left + view.right) / 2.0).round(),
            ((view.top + view.bottom) / 2.0).round(),
        );
        let w = PAIR_W * s;
        return Parts {
            head: view,
            act: rectf(cx - w / 2.0, cy, cx + w / 2.0, cy + BUTTON_H * s),
            toggle: empty,
            more: empty,
            dock: empty,
            cells: [empty; 5],
            line: empty,
            inner: empty,
            composer: empty,
            attach: empty,
            field: empty,
            clip: empty,
            send: empty,
            panel: None,
            over: false,
        };
    }
    let mut main = view;
    let mut panel = None;
    if m.beside {
        let left = view.right - PANEL_W * s;
        main.right = (left - gap).max(main.left);
        panel = Some(rectf(left, view.top, view.right, view.bottom));
    }
    let head = rectf(main.left, main.top, main.right, main.top + bar);
    let dock = rectf(
        main.left,
        head.bottom + gap,
        main.right,
        head.bottom + gap + bar,
    );
    let composer = rectf(main.left, main.bottom - bar, main.right, main.bottom);
    let line = rectf(
        main.left,
        dock.bottom + gap,
        main.right,
        (composer.top - gap).max(dock.bottom + gap),
    );
    let inner = grow(line, INSET * s);
    let over = !m.beside && m.panel_open;
    if over {
        let left = (view.right - PANEL_W * s).max(view.left);
        panel = Some(rectf(left, dock.top, view.right, view.bottom));
    }
    let strip = button_strip(head, s);
    let square = |right: f32| rectf(right - BUTTON_H * s, strip.top, right, strip.bottom);
    let more = square(strip.right);
    let toggle = if m.beside {
        empty
    } else {
        square(more.left - SPACE[1] * s)
    };
    let mut end = if m.beside { more.left } else { toggle.left };
    let mut act_r = empty;
    if let Some((id, _)) = act(m) {
        let w = if id == RESUME && m.error.is_some() {
            PAIR_W
        } else {
            88.0
        } * s;
        end -= SPACE[1] * s;
        act_r = rectf(end - w, strip.top, end, strip.bottom);
    }
    let strip = button_strip(composer, s);
    let (side, between) = (BUTTON_H * s, SPACE[1] * s);
    let square = |left: f32| rectf(left, strip.top, left + side, strip.bottom);
    let (attach, send) = (square(strip.left), square(strip.right - side));
    // The clipboard sits in the message's end, so the bar has one button on each side. `field` is the text's part:
    // the frame runs on over the clipboard (`search_box::draw_field`).
    let clip = square(send.left - between - side);
    let field = rectf(attach.right + between, strip.top, clip.left, strip.bottom);
    Parts {
        head,
        act: act_r,
        toggle,
        more,
        dock,
        // A tight dock gives the gaps to the tiles, so their words keep their room.
        cells: {
            let tight = dock.right - dock.left < 440.0 * s;
            let between = if tight { 0.0 } else { SPACE[0] * s };
            row_of(grow(dock, SPACE[0] * s), between, TILE_MAX * s)
        },
        line,
        inner,
        composer,
        attach,
        field,
        clip,
        send,
        panel,
        over,
    }
}

/// Whether a kept file is shown as a picture.
pub fn is_picture(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic"
    )
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or_else(String::new, |(_, e)| e.to_ascii_lowercase())
}

/// The mark of a file that is not shown as a picture.
fn file_mark(name: &str) -> char {
    match extension(name).as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" => '\u{EB9F}',
        "mp4" | "mkv" | "mov" | "avi" | "webm" => '\u{E714}',
        "mp3" | "m4a" | "wav" | "flac" | "ogg" | "opus" => '\u{E8D6}',
        "zip" | "7z" | "rar" | "gz" | "tar" => '\u{F012}',
        "pdf" | "doc" | "docx" | "txt" | "md" | "xlsx" | "pptx" => '\u{E8A5}',
        _ => '\u{E7C3}',
    }
}

fn picture_of(e: &timeline::Entry) -> Option<&str> {
    let path = e.path.as_deref()?;
    (e.kind == timeline::Kind::File && is_picture(path)).then_some(path)
}

/// The lines of a shown message a folded bubble holds.
const LINES: f32 = 4.0;
/// A folded message is measured by its start only, so a huge one is not laid out for four lines.
const HEAD_CHARS: usize = 2_000;

/// A shown message in `width` px: what is drawn, its height (logical px) and whether it is longer than [`LINES`].
fn message(t: &str, open: bool, width: f32, s: f32) -> (&str, f32, bool) {
    let t = t.trim();
    let head = t.char_indices().nth(HEAD_CHARS).map_or(t, |(i, _)| &t[..i]);
    let drawn = if open { t } else { head };
    let (h, line) = fluent::wrapped_height(Font::BodyStrong, s, drawn, width);
    let long = head.len() < t.len() || h > (LINES + 0.5) * line;
    let h = if long && !open { LINES * line } else { h };
    (drawn, h / s, long)
}

/// A bubble's width and the room for text in it (px).
fn bubble_width(p: &Parts, s: f32) -> (f32, f32) {
    let width = ((p.inner.right - p.inner.left) * 0.82)
        .min(420.0 * s)
        .floor();
    (width, width - 2.0 * SPACE[2] * s)
}

/// The eye's name.
const EYE: &str = "Show text";

/// The conversation's rows, oldest first, each with its height (logical px).
fn rows(m: &HomeModel, room: f32, s: f32) -> Vec<(f32, Row)> {
    use super::timeline::{day_label, local_day};
    let mut list = Vec::new();
    if m.phone.is_none() {
        return list;
    }
    if !m.recent.is_empty() {
        list.push((BUTTON_H, Row::SeeAll));
    }
    let today = local_day(m.now, m.tz);
    let mut last_day = None;
    for (k, e) in m.recent.iter().enumerate().rev() {
        let day = local_day(e.at, m.tz);
        if last_day != Some(day) {
            list.push((16.0, Row::Day(day_label(day, today))));
            last_day = Some(day);
        }
        let buttons = e.path.is_some() || e.said.is_some() || e.kept.is_some();
        let mut h = if buttons { 100.0 } else { 60.0 };
        if picture_of(e).is_some() {
            h += PICTURE.1 + SPACE[1];
        }
        if let Some(t) = &e.said {
            // One line is in the row's height already.
            h += (message(t, m.open_texts.contains(&e.id), room, s).1 - 20.0).max(0.0);
        }
        list.push((h, Row::Entry(k)));
    }
    list.extend((0..m.queued.len()).map(|k| (56.0, Row::Queued(k))));
    list.extend((0..m.moving.len()).map(|k| (56.0, Row::Moving(k))));
    list.extend((0..m.failed.len()).map(|k| (56.0, Row::Failed(k))));
    // One explanation: the cause, else (a reset phone) its own note. Paused is said by the head.
    match m.why {
        Some(c) if c != crate::diagnose::Cause::Paused => list.push((72.0, Row::Why(c))),
        _ => {
            if let Some(w) = m.phone.as_ref().and_then(reason) {
                list.push((48.0, Row::Warning(w)));
            }
        }
    }
    for q in DOCKED.iter().filter(|q| q.waiting(m)) {
        list.push((48.0, Row::Asking(*q)));
    }
    if let Some((kind, _)) = m.declined {
        let q = quick_of(kind);
        if !q.waiting(m) && !q.on(m) {
            list.push((48.0, Row::Declined(kind)));
        }
    }
    list
}

/// Why the phone is out of reach and what helps, in one sentence.
fn reason(card: &PhoneCard) -> Option<String> {
    if card.changed {
        return Some("This phone was reset. Remove it and pair again".to_owned());
    }
    let remedy = warning(card)?;
    // The head says only "Not connected" then, so a VPN's sentence names the cause too.
    Some(if card.own_vpn {
        format!("A VPN on this PC routes the phone's address away. {remedy}")
    } else {
        remedy
    })
}

pub(crate) fn quick_of(kind: SessionKind) -> Quick {
    match kind {
        SessionKind::Screen => Quick::Screen,
        SessionKind::Camera => Quick::Camera,
        SessionKind::Control => Quick::Control,
        SessionKind::PhoneAudio => Quick::PhoneAudio,
        SessionKind::PcAudio => Quick::PcAudio,
    }
}

/// The rows' whole height (logical px) on a page `width` px wide: what the page's `Scroll` moves through.
pub fn content_height(width: f32, s: f32, m: &HomeModel) -> f32 {
    let p = parts(rectf(0.0, 0.0, width, 0.0), s, m);
    height(&rows(m, bubble_width(&p, s).1, s))
}

fn height(list: &[(f32, Row)]) -> f32 {
    let gaps = list.len().saturating_sub(1) as f32 * SPACE[1];
    list.iter().map(|r| r.0).sum::<f32>() + gaps
}

/// "Go to the newest", over the conversation's foot while it is scrolled `off` pixels, short of its end.
fn newest_button(p: &Parts, off: f32, s: f32, m: &HomeModel) -> Option<RectF> {
    if m.phone.is_none() || p.over {
        return None;
    }
    let width = p.inner.right - p.inner.left;
    let list = rows(m, bubble_width(p, s).1, s);
    let end = height(&list) * s - (p.inner.bottom - p.inner.top);
    let (cx, w) = (((p.inner.left + p.inner.right) / 2.0).round(), 80.0 * s);
    let (top, w) = (p.inner.bottom - BUTTON_H * s, w.min(width / 2.0));
    (off < end - 0.5 * s).then(|| rectf(cx - w, top, cx + w, p.inner.bottom))
}

/// Where the rows show: all of [`scroll_area`], or down to just above "Go to the newest".
pub fn rows_area(r: RectF, view: RectF, s: f32, m: &HomeModel) -> RectF {
    let p = parts(view, s, m);
    let mut area = p.inner;
    if let Some(b) = newest_button(&p, view.top - r.top, s, m) {
        area.bottom = (b.top - SPACE[1] * s).max(area.top);
    }
    area
}

/// The part of the page the conversation moves in.
pub fn scroll_area(view: RectF, s: f32, m: &HomeModel) -> RectF {
    parts(view, s, m).inner
}

/// The rows where they are with the conversation scrolled `off` pixels; a short one reads from the top.
fn place(p: &Parts, off: f32, s: f32, m: &HomeModel) -> Vec<Placed> {
    let inner = p.inner;
    let (width, room) = bubble_width(p, s);
    let mut y = inner.top - off;
    let mut out = Vec::new();
    for (h, row) in rows(m, room, s) {
        let (mut left, mut right) = (inner.left, inner.right);
        if let Row::Entry(k) = row {
            if m.recent[k].dir == timeline::Dir::ToPhone {
                left = inner.right - width;
            } else {
                right = inner.left + width;
            }
        }
        let r = rectf(left, y.round(), right, (y + h * s).round());
        y += (h + SPACE[1]) * s;
        let mut buttons = Vec::new();
        // A button at the row's end, `w` wide.
        let end = |w: f32| {
            let top = ((r.top + r.bottom - BUTTON_H * s) / 2.0).round();
            rectf(
                r.right - (SPACE[2] + w) * s,
                top,
                r.right - SPACE[2] * s,
                top + BUTTON_H * s,
            )
        };
        match &row {
            Row::SeeAll => {
                let cx = ((r.left + r.right) / 2.0).round();
                let half = 80.0 * s;
                buttons.push((
                    SEE_ALL,
                    rectf(cx - half, r.top, cx + half, r.bottom),
                    "See all in History",
                ));
            }
            Row::Entry(k) => {
                let e = &m.recent[*k];
                if e.path.is_some() || e.said.is_some() || e.kept.is_some() {
                    let key = super::timeline::entry_key(e) & KEY;
                    let (x, y) = (r.left + SPACE[2] * s, r.bottom - (SPACE[2] + BUTTON_H) * s);
                    let first = rectf(x, y, x + 72.0 * s, y + BUTTON_H * s);
                    if e.path.is_none() {
                        match &e.said {
                            // The eye: a square button, its words for screen readers only.
                            None => {
                                let eye = rectf(x, y, x + BUTTON_H * s, first.bottom);
                                buttons.push((COPY | key, eye, EYE));
                            }
                            Some(t) if crate::copied::is(t) => {
                                let wide = rectf(x, y, x + 96.0 * s, first.bottom);
                                buttons.push((COPY | key, wide, crate::copied::WORD));
                            }
                            Some(_) => buttons.push((COPY | key, first, "Copy")),
                        }
                        let open = m.open_texts.contains(&e.id);
                        if e.said.as_ref().is_some_and(|t| message(t, open, room, s).2) {
                            // Past the widest Copy ("Copied"), so it does not move under the pointer.
                            let left = x + (96.0 + SPACE[1]) * s;
                            let more = rectf(left, y, left + 96.0 * s, first.bottom);
                            let word = if open { "Show less" } else { "Show more" };
                            buttons.push((MORE_TEXT | key, more, word));
                        }
                    } else {
                        let x = first.right + SPACE[1] * s;
                        buttons.push((OPEN | key, first, "Open"));
                        buttons.push((
                            FOLDER | key,
                            rectf(x, y, x + 120.0 * s, first.bottom),
                            "Show in folder",
                        ));
                    }
                }
            }
            Row::Queued(k) => {
                buttons.push((DEQUEUE | m.queued[*k].0 as u32 & KEY, end(72.0), "Cancel"))
            }
            Row::Moving(k) => {
                buttons.push((CANCEL | m.moving[*k].id as u32 & KEY, end(72.0), "Cancel"))
            }
            Row::Failed(k) if m.failed[*k].can_retry => {
                buttons.push((RETRY | m.failed[*k].id as u32 & KEY, end(72.0), "Retry"));
            }
            Row::Why(c) => buttons.push((WHY, end(136.0), crate::diagnose::say(*c).1)),
            Row::Asking(q) => {
                let k = DOCKED.iter().position(|d| d == q).unwrap_or(0) as u32;
                buttons.push((ASK_CANCEL + k, end(72.0), "Cancel"));
            }
            _ => {}
        }
        out.push(Placed { r, row, buttons });
    }
    out
}

/// `r` cut to `to`; nothing of it left is a hit of no height, which keyboard focus still finds.
fn cut(r: RectF, to: RectF) -> RectF {
    let top = r.top.max(to.top).min(to.bottom);
    rectf(r.left, top, r.right, r.bottom.min(to.bottom).max(top))
}

fn start_action(q: Quick, m: &HomeModel) -> Option<Action> {
    if q.on(m) && !q.waiting(m) {
        let kind = match q {
            Quick::Screen => SessionKind::Screen,
            Quick::Camera => SessionKind::Camera,
            Quick::Control => SessionKind::Control,
            Quick::PhoneAudio => SessionKind::PhoneAudio,
            _ => SessionKind::PcAudio,
        };
        return Some(Action::Stop(kind));
    }
    q.enabled(m).then(|| q.action())
}

fn state_word(q: Quick, m: &HomeModel) -> &'static str {
    if q.waiting(m) {
        "Cancel"
    } else if q.on(m) {
        "Stop"
    } else {
        "Start"
    }
}

/// Whether a typed message can leave now.
pub fn can_send_text(m: &HomeModel) -> bool {
    why_no_text(m).is_none()
}

fn why_no_text(m: &HomeModel) -> Option<&'static str> {
    if m.phone.is_none() {
        Some("Pair a phone first")
    } else if m.error.is_some() {
        Some("Restart Relay first")
    } else if m.paused {
        Some("Resume Relay first")
    } else {
        None
    }
}

/// Where the message is typed; nowhere while no phone is paired or the panel lies over it.
pub fn field(view: RectF, s: f32, m: &HomeModel) -> Option<RectF> {
    let p = parts(view, s, m);
    (m.phone.is_some() && !p.over).then_some(p.field)
}

/// The clipboard at the message's end: a mark, the frame around it is the button's edge.
fn clip_mark(c: &Canvas, r: RectF, m: &HomeModel) {
    let ink = if Quick::Clipboard.enabled(m) {
        c.p.text
    } else {
        c.p.off()
    };
    fluent::icon(c, fluent::glyph::CLIPBOARD, r, ink);
}

/// What lies on the live message field, which is drawn over the page.
pub fn over_field(c: &Canvas, view: RectF, m: &HomeModel) {
    if field(view, c.s, m).is_some() {
        clip_mark(c, parts(view, c.s, m).clip, m);
    }
}

/// A share's row in the panel, and its Stop.
struct Share {
    row: RectF,
    stop: RectF,
    at: usize,
}

struct Panel {
    running: Option<RectF>,
    shares: Vec<Share>,
    notes_head: RectF,
    notes: Vec<RectF>,
    /// Where the words go when no notification is listed.
    empty: RectF,
}

/// What is in the panel: what runs (left out when nothing does), then the phone's notifications, as many as fit.
fn panel_parts(r: RectF, s: f32, m: &HomeModel) -> Panel {
    let (left, right) = (r.left + INSET * s, r.right - INSET * s);
    let mut y = r.top + SPACE[2] * s;
    let mut take = |h: f32| {
        let b = rectf(left, y, right, y + h * s);
        y += h * s;
        b
    };
    let running = (!m.sessions.is_empty()).then(|| take(32.0));
    let shares = (0..m.sessions.len())
        .map(|at| {
            let row = take(56.0);
            let top = row.top + 12.0 * s;
            let stop = rectf(row.right - 64.0 * s, top, row.right, top + BUTTON_H * s);
            Share { row, stop, at }
        })
        .collect();
    let notes_head = take(32.0);
    let empty = take(64.0);
    let mut notes = Vec::new();
    let mut top = empty.top;
    for _ in 0..m.notes.len() {
        if top + 56.0 * s > r.bottom - SPACE[2] * s {
            break;
        }
        notes.push(rectf(left, top, right, top + 56.0 * s));
        top += 56.0 * s;
    }
    Panel {
        running,
        shares,
        notes_head,
        notes,
        empty,
    }
}

/// `r`: the page moved up by its scroll; `view`: the page as the window frames it.
pub fn layout(r: RectF, view: RectF, s: f32, m: &HomeModel) -> Vec<Hit> {
    let p = parts(view, s, m);
    let mut hits = Vec::new();
    if let Some((id, _)) = act(m) {
        hits.push(Hit { id, r: p.act });
    }
    if m.phone.is_none() {
        return hits;
    }
    if !m.beside {
        hits.push(Hit {
            id: PANEL,
            r: p.toggle,
        });
    }
    hits.push(Hit {
        id: MORE,
        r: p.more,
    });
    if !p.over {
        for (k, r) in p.cells.iter().enumerate() {
            hits.push(Hit {
                id: DOCK + k as u32,
                r: *r,
            });
        }
        let area = rows_area(r, view, s, m);
        for row in place(&p, view.top - r.top, s, m) {
            for (id, b, _) in row.buttons {
                hits.push(Hit {
                    id,
                    r: cut(b, area),
                });
            }
        }
        if let Some(r) = newest_button(&p, view.top - r.top, s, m) {
            hits.push(Hit { id: NEWEST, r });
        }
        if nothing_sent(m) {
            hits.push(Hit {
                id: CHOOSE,
                r: choose_button(&p, s),
            });
        }
        for (id, r) in [(SEND, p.attach), (CLIP, p.clip), (MESSAGE, p.send)] {
            hits.push(Hit { id, r });
        }
    }
    if let Some(panel) = p.panel {
        for share in panel_parts(panel, s, m).shares {
            hits.push(Hit {
                id: STOP + m.sessions[share.at].kind as u32,
                r: share.stop,
            });
        }
    }
    hits
}

/// A row button's place whether or not it is in view, for scrolling keyboard focus to it.
pub fn full_rect(id: u32, r: RectF, view: RectF, s: f32, m: &HomeModel) -> Option<RectF> {
    let p = parts(view, s, m);
    place(&p, view.top - r.top, s, m)
        .into_iter()
        .flat_map(|row| row.buttons)
        .find(|b| b.0 == id)
        .map(|b| b.1)
}

fn nothing_sent(m: &HomeModel) -> bool {
    m.recent.is_empty() && m.moving.is_empty() && m.failed.is_empty() && m.queued.is_empty()
}

fn choose_button(p: &Parts, s: f32) -> RectF {
    let cx = ((p.inner.left + p.inner.right) / 2.0).round();
    let cy = ((p.inner.top + p.inner.bottom) / 2.0).round();
    let w = PAIR_W * s / 2.0;
    cut(rectf(cx - w, cy, cx + w, cy + BUTTON_H * s), p.inner)
}

/// The entry an Open, Show in folder or Copy hit means.
fn entry(m: &HomeModel, id: u32) -> Option<&timeline::Entry> {
    m.recent
        .iter()
        .find(|e| super::timeline::entry_key(e) & KEY == id & KEY)
}

fn control(id: u32, m: &HomeModel) -> Option<(Desc, Action)> {
    let d = |name: &str| Desc::new(name, Role::Button);
    let same = |x: u64| x as u32 & KEY == id & KEY;
    let (desc, action) = match id {
        PAIR => (
            d(crate::strings::PAIR_DEVICE).hint("Shows a code to scan with the phone"),
            Action::Flyout(flyout::Action::Pair),
        ),
        WHY => {
            let cause = m.why?;
            let (sentence, button) = crate::diagnose::say(cause);
            (
                d(&format!("{sentence}. {button}"))
                    .title(button)
                    .hint("Why am I not connected?"),
                Action::Fix(cause),
            )
        }
        NEWEST => (
            d("Go to the newest").hint("Scrolls to the latest in this conversation"),
            Action::Newest,
        ),
        RESUME => {
            let (name, title, action) = if m.error.is_some() {
                ("Restart Relay", "Restart", Action::Restart)
            } else {
                ("Resume Relay", "Resume", Action::Resume)
            };
            (
                d(name)
                    .title(title)
                    .hint("Turns connections back on, or restarts Relay after an error"),
                action,
            )
        }
        REMOVE => (
            d("Remove this phone")
                .title("Remove")
                .hint("Forgets this phone, so it can be paired again"),
            Action::Unpair(m.slot?),
        ),
        PANEL => (
            d("Running and notifications")
                .hint("Shows what runs and the phone's notifications")
                .icon_only(),
            // Home going to Home: the window opens or closes the panel, which is its own.
            Action::Go(Page::Home),
        ),
        SEE_ALL => (
            d("See all in History").hint("Opens History"),
            Action::Go(Page::Timeline),
        ),
        CHOOSE => (
            d("Choose files")
                .hint("Pick files to send to the phone")
                .off(Quick::SendFile.why_off(m)),
            Action::Flyout(flyout::Action::SendFiles),
        ),
        id if (ASK_CANCEL..ASK_CANCEL + 5).contains(&id) => {
            let q = *DOCKED
                .get((id - ASK_CANCEL) as usize)
                .filter(|q| q.waiting(m))?;
            (
                d(&format!("Cancel {}", q.label()))
                    .title("Cancel")
                    .hint("Takes the question back from the phone"),
                q.action(),
            )
        }
        SEND => (
            d("Send files")
                .hint("Pick files to send to the phone")
                .keys("Ctrl+O")
                .icon_only()
                .off(Quick::SendFile.why_off(m)),
            Action::Flyout(flyout::Action::SendFiles),
        ),
        CLIP => (
            d("Send clipboard")
                .hint("Sends this PC's copied text or picture once")
                .keys("Ctrl+V")
                .icon_only()
                .off(Quick::Clipboard.why_off(m)),
            Action::SendClipboard,
        ),
        MORE => (
            d("Phone details")
                .hint("Opens the phone's menu")
                .icon_only(),
            // The window opens the shown phone's menu under the button.
            Action::PhoneMenu,
        ),
        MESSAGE => (
            d("Send message")
                .hint("Sends what you typed to the phone")
                .keys("Enter")
                .icon_only()
                .off(why_no_text(m)),
            Action::SendDraft,
        ),
        id if (DOCK..DOCK + 5).contains(&id) => {
            let q = DOCKED[(id - DOCK) as usize];
            let (hint, keys) = match q {
                Quick::Screen => (
                    "Shows or closes the phone screen; cancels a pending request",
                    "",
                ),
                Quick::Camera => ("Starts or stops using the phone as a webcam", ""),
                Quick::PhoneAudio => ("Plays the phone's sound on this PC, or stops it", ""),
                Quick::PcAudio => ("Plays this PC's sound on the phone, or stops it", ""),
                _ => (
                    "Drive the phone with this mouse and keyboard, or stop",
                    "Ctrl+Alt+P",
                ),
            };
            let desc = d(&format!("{} {}", state_word(q, m), q.label()))
                .title(q.label())
                .hint(hint)
                .keys(keys);
            // Nothing to stop and nothing to start: the cell stays, off, and says why.
            match start_action(q, m) {
                Some(a) => (desc, a),
                None => (desc.off(q.why_off(m)), q.action()),
            }
        }
        id if (STOP..STOP + 5).contains(&id) => {
            let s = m.sessions.iter().find(|s| s.kind as u32 == id - STOP)?;
            (
                d(&format!("Stop {}", s.text().1))
                    .title("Stop")
                    .hint("Ends this session"),
                s.stop.clone(),
            )
        }
        id => match id & !KEY {
            MORE_TEXT => {
                let e = entry(m, id)?;
                e.said.as_ref()?;
                let (word, hint) = if m.open_texts.contains(&e.id) {
                    ("Show less", "Folds this message to a few lines")
                } else {
                    ("Show more", "Shows the whole message")
                };
                (d(word).title(word).hint(hint), Action::ShowMore(e.id))
            }
            COPY => {
                let e = entry(m, id)?;
                match &e.said {
                    Some(t) => (
                        d("Copy the text")
                            .title("Copy")
                            .hint("Puts this text on this PC's clipboard"),
                        Action::CopyText(t.to_string()),
                    ),
                    None => (
                        d(EYE)
                            .title(EYE)
                            .hint("Shows this message for 60 seconds")
                            .icon_only(),
                        Action::Reveal(e.id),
                    ),
                }
            }
            CANCEL => {
                let f = m.moving.iter().find(|f| same(f.id))?;
                (
                    d(&format!("Cancel {}", f.name))
                        .title("Cancel")
                        .hint("Stops this transfer"),
                    Action::TransferCancel(f.id),
                )
            }
            RETRY => {
                let f = m.failed.iter().find(|f| same(f.id))?;
                (
                    d(&format!("Retry {}", f.name))
                        .title("Retry")
                        .hint("Sends this file again"),
                    Action::TransferRetry(f.id),
                )
            }
            DEQUEUE => {
                let q = m.queued.iter().find(|q| same(q.0))?;
                let peer = m.phone.as_ref()?.id?.to_string();
                (
                    d(&format!("Cancel {}", q.1))
                        .title("Cancel")
                        .hint("Takes this file out of the queue"),
                    Action::QueueRemove(peer, q.0),
                )
            }
            _ => {
                let e = entry(m, id)?;
                let (file, path) = (timeline::summary(e), e.path.clone()?);
                match id & !KEY {
                    OPEN => (
                        d(&format!("Open {file}"))
                            .title("Open")
                            .hint("Opens the file"),
                        Action::OpenFile(path),
                    ),
                    FOLDER => (
                        d(&format!("Show {file} in folder"))
                            .title("Show in folder")
                            .hint("Opens the folder with this file selected"),
                        Action::ShowInFolder(path),
                    ),
                    _ => return None,
                }
            }
        },
    };
    Some((desc, action))
}

pub fn describe(hit: &Hit, m: &HomeModel) -> Option<Desc> {
    control(hit.id, m).map(|c| c.0)
}

pub fn click(hit: &Hit, m: &HomeModel) -> Option<Action> {
    control(hit.id, m)
        .filter(|c| c.0.off.is_none())
        .map(|c| c.1)
}

/// The side bar's rows: a phone has two lines, Pair a phone and the pages have one (logical px).
const SIDE_PHONE: f32 = 48.0;
pub const SIDE_ROW: f32 = 36.0;
/// The phones the side bar lists at most (the Devices page has them all).
const SIDE_PHONES: usize = 2;
const SIDE: u32 = 0x3000_0000;
const PAIR_AT: u32 = SIDE + 0xFF;

/// The devices block of the side bar with `phones` paired (logical px): their rows, Pair a phone, 8 px and the rule.
pub fn side_height(phones: usize) -> f32 {
    phones.min(SIDE_PHONES) as f32 * (SIDE_PHONE + SPACE[0]) + SIDE_ROW + SPACE[1] + 1.0
}

/// The devices listed (the one sends go to first) with their rows, and Pair a phone under them.
fn side_parts(r: RectF, s: f32, m: &DevicesModel) -> (Vec<(RectF, usize)>, RectF) {
    // Each phone keeps its place; the chosen one takes the last row only when it would not be listed.
    let mut order: Vec<usize> = (0..m.devices.len().min(SIDE_PHONES)).collect();
    if let Some(i) = m
        .default
        .filter(|&i| (SIDE_PHONES..m.devices.len()).contains(&i))
    {
        order[SIDE_PHONES - 1] = i;
    }
    let at = |k: usize| r.top + k as f32 * (SIDE_PHONE + SPACE[0]) * s;
    let rows: Vec<(RectF, usize)> = order
        .into_iter()
        .enumerate()
        .map(|(k, i)| (rectf(r.left, at(k), r.right, at(k) + SIDE_PHONE * s), i))
        .collect();
    let top = at(rows.len());
    (rows, rectf(r.left, top, r.right, top + SIDE_ROW * s))
}

pub fn side_layout(r: RectF, s: f32, m: &DevicesModel) -> Vec<Hit> {
    let (rows, pair) = side_parts(r, s, m);
    let mut hits: Vec<Hit> = rows
        .into_iter()
        .map(|(r, i)| Hit {
            id: SIDE + i as u32,
            r,
        })
        .collect();
    hits.push(Hit {
        id: PAIR_AT,
        r: pair,
    });
    hits
}

pub fn is_side(hit: &Hit) -> bool {
    (SIDE..=PAIR_AT).contains(&hit.id)
}

/// What the side bar's control with this id is and what a click on it does.
fn side_control(id: u32, m: &DevicesModel) -> Option<(Desc, Action)> {
    if id == PAIR_AT {
        let pair = Action::Flyout(flyout::Action::Pair);
        let d = Desc::new("Pair a phone", Role::Button).hint("Shows a code to scan with the phone");
        return Some((d, pair));
    }
    let i = (id - SIDE) as usize;
    let mut d = Desc::new(m.devices.get(i)?.0.clone(), Role::Radio)
        .hint("Opens its conversation and makes it the default phone");
    d.selected = m.default == Some(i);
    Some((d, Action::OpenPhone(i)))
}

/// The conversation entry this control belongs to.
pub fn entry_of_hit(id: u32, m: &HomeModel) -> Option<&timeline::Entry> {
    matches!(id & !KEY, OPEN | FOLDER | COPY | MORE_TEXT)
        .then(|| entry(m, id))
        .flatten()
}

/// The entry whose bubble is under a point, as the id of one of its controls.
pub fn bubble_at(r: RectF, view: RectF, s: f32, m: &HomeModel, (x, y): (f32, f32)) -> Option<u32> {
    let p = parts(view, s, m);
    if m.phone.is_none() || p.over || y < p.inner.top || y > p.inner.bottom {
        return None;
    }
    place(&p, view.top - r.top, s, m).iter().find_map(|b| {
        let Row::Entry(k) = b.row else { return None };
        let in_it = x >= b.r.left && x <= b.r.right && y >= b.r.top && y <= b.r.bottom;
        in_it.then(|| OPEN | (super::timeline::entry_key(&m.recent[k]) & KEY))
    })
}

/// The phone whose menu this control opens: its side bar row, or Home's "..." for the phone shown there.
pub fn menu_phone(page: Page, id: u32, m: &DevicesModel) -> Option<usize> {
    let i = if page == Page::Home && id == MORE {
        m.default.unwrap_or(0)
    } else {
        id.checked_sub(SIDE)? as usize
    };
    (i < m.devices.len()).then_some(i)
}

/// An entry of a phone's menu: its icon, its words, why it is off now, and what it does.
pub type PhoneEntry = (char, &'static str, Option<&'static str>, Vec<Action>);

/// A phone's menu, from its side bar row or Home's "...". Every entry is about this phone; only
/// "Send here first" makes it the default.
pub fn phone_menu(m: &super::Model, i: usize) -> Vec<PhoneEntry> {
    let id = m.devices.live.get(i).map(|d| d.id.to_string());
    let mut menu = plain_menu(m, i);
    // Only a phone that can be rung has the entry.
    if let Some(id) = id {
        if let Some((words, on)) = ring_entry(crate::core::ring_state(&id)) {
            let ring = vec![Action::OnPhone(id, super::PhoneDo::Ring(on))];
            menu.insert(3.min(menu.len()), ('\u{EA8F}', words, None, ring));
        }
    }
    menu
}

/// The menu's ring entry: its words and what it asks for. `ringing` is `None` for a phone that cannot be rung.
fn ring_entry(ringing: Option<bool>) -> Option<(&'static str, bool)> {
    ringing.map(|on| {
        if on {
            ("Stop ringing", false)
        } else {
            ("Ring", true)
        }
    })
}

fn plain_menu(m: &super::Model, i: usize) -> Vec<PhoneEntry> {
    use super::PhoneDo;
    let shown = m.devices.default.unwrap_or(0) == i;
    let off = |q: Quick| if shown { q.why_off(&m.home) } else { None };
    let id = m.devices.live.get(i).map(|d| d.id.to_string());
    let on = |what: PhoneDo| vec![Action::OnPhone(id.clone().unwrap_or_default(), what)];
    let page = Action::Go(Page::Devices);
    vec![
        (
            '\u{E724}',
            "Send files",
            off(Quick::SendFile),
            on(PhoneDo::SendFiles),
        ),
        (
            '\u{E8B7}',
            "Send a folder",
            off(Quick::SendFile),
            on(PhoneDo::SendFolder),
        ),
        (
            '\u{E77F}',
            "Send clipboard",
            off(Quick::Clipboard),
            on(PhoneDo::SendClipboard),
        ),
        ('\u{E7F4}', "Screen", None, on(PhoneDo::Screen)),
        (
            '\u{E8AC}',
            "Rename",
            None,
            vec![page.clone(), Action::StartRename(i)],
        ),
        (
            '\u{E734}',
            "Send here first",
            None,
            vec![Action::MakeDefault(i)],
        ),
        ('\u{E8EA}', "Phone's page", None, vec![page]),
    ]
}

pub fn side_click(hit: &Hit, m: &DevicesModel) -> Option<Action> {
    side_control(hit.id, m).map(|c| c.1)
}

pub fn side_describe(hit: &Hit, m: &DevicesModel) -> Option<Desc> {
    side_control(hit.id, m).map(|c| c.0)
}

/// The mark of the chosen phone's row: where "you are here" sits on its conversation.
pub fn here_mark(r: RectF, s: f32, m: &DevicesModel) -> Option<RectF> {
    let at = m.default.unwrap_or(0);
    let (rows, _) = side_parts(r, s, m);
    rows.into_iter()
        .find(|(_, i)| *i == at)
        .map(|(row, _)| mark_of(row, s))
}

/// How far open a side bar row is: 0 folded to its icon, 1 with its words.
fn unfolded(row: RectF, s: f32) -> f32 {
    let narrow = row.right - row.left - 48.0 * s;
    (narrow / ((widgets::SIDE_OPEN - 48.0) * s)).clamp(0.0, 1.0)
}

/// What lights up on a side bar row (where you are, the pointer, the keyboard). Folded, every mark is as tall as a
/// page's; open, a phone's takes its whole two-line row. In between it follows the bar.
pub fn mark_of(row: RectF, s: f32) -> RectF {
    let folded = SIDE_ROW.min((row.bottom - row.top) / s) * s;
    let tall = folded + (row.bottom - row.top - folded) * unfolded(row, s);
    let mid = (row.top + row.bottom) / 2.0;
    rectf(row.left, mid - tall / 2.0, row.right, mid + tall / 2.0)
}

/// A side bar phone's name, when the open row cuts it.
pub fn side_name_cut(hit: &Hit, s: f32, m: &DevicesModel) -> Option<String> {
    let i = hit.id.checked_sub(SIDE)? as usize;
    let name = &m.devices.get(i)?.0;
    let chosen = m.devices.len() > 1 && m.default == Some(i);
    let end = hit.r.right - if chosen { 36.0 } else { 8.0 } * s;
    let room = end - (hit.r.left + 48.0 * s);
    let width = fluent::line_layout(Font::BodyStrong, s, name)?.width();
    (width > room + 0.5).then(|| name.clone())
}

/// A side bar phone's second line. Told by id, so two phones with one name keep their own.
fn side_state(m: &super::Model, i: usize) -> String {
    let Some(live) = m.devices.live.get(i) else {
        return "Paired".to_owned();
    };
    if m.home.error.is_some() || m.home.paused {
        return "Not connected".to_owned();
    }
    // Home knows more about the phone it describes: whether a session proves contact, and when it was last seen.
    match m.home.phone.as_ref().filter(|p| p.id == Some(live.id)) {
        Some(p) if p.connected => "Connected".to_owned(),
        Some(p) if p.link == Some(pb_transport::presence::Link::Connecting) => {
            "Connecting\u{2026}".to_owned()
        }
        Some(p) => match p.last_seen {
            Some(at) => format!("Seen {}", super::home::ago(at, m.home.now)),
            None => "Not connected".to_owned(),
        },
        None if live.connected => "Connected".to_owned(),
        None => "Not connected".to_owned(),
    }
}

/// `home`: whether the page shown is a phone's conversation, so its row is marked as where you are.
pub fn side_draw(c: &Canvas, r: RectF, m: &super::Model, home: bool) {
    let (s, pal) = (c.s, c.p);
    let (rows, pair) = side_parts(r, s, &m.devices);
    for (row, i) in rows {
        // With one phone there is nothing to choose, so nothing marks it.
        let chosen = m.devices.devices.len() > 1 && m.devices.default == Some(i);
        let here = home && m.devices.default.unwrap_or(0) == i;
        let mark = mark_of(row, s);
        // One thing is filled: where you are. Folded on another page, the chosen phone is its icon in the accent.
        if here {
            widgets::draw_selection(c, mark);
        }
        let open = unfolded(row, s);
        let name = &m.devices.devices[i].0;
        let state = side_state(m, i);
        // The icon and the words start where the pages' do (`widgets::draw_nav_item`).
        let g = rectf(
            row.left + 12.0 * s,
            row.top,
            row.left + 36.0 * s,
            row.bottom,
        );
        let ink = if chosen && open < 0.5 {
            pal.primary
        } else {
            pal.text
        };
        fluent::icon_sized(c, Font::IconLarge, fluent::glyph::PHONE, g, ink);
        // Folding, the word "Connected" gives way to a dot on the icon.
        if open < 1.0 && state == "Connected" {
            let x = (g.left + g.right) / 2.0 + 8.0 * s;
            let y = (row.top + row.bottom) / 2.0 + 8.0 * s;
            let dot = rectf(x - 4.0 * s, y - 4.0 * s, x + 4.0 * s, y + 4.0 * s);
            let fill = Some((pal.primary, 1.0 - open));
            round_rect(c, &dot, fill, None, fluent::pill(&dot), false);
        }
        // While the bar slides, the words and the mark stay where they will rest and are cut at the row's end.
        let right = row.right.max(row.left + widgets::SIDE_OPEN * s);
        let check = rectf(right - 28.0 * s, row.top, right - 12.0 * s, row.bottom);
        let l = row.left + 48.0 * s;
        let end = if chosen { check.left } else { right } - 8.0 * s;
        let title = rectf(l, row.top + 6.0 * s, end, row.top + 26.0 * s);
        let line = rectf(l, title.bottom, end, title.bottom + 16.0 * s);
        fluent::clipped(c, row, || {
            if chosen {
                fluent::icon(c, fluent::glyph::CHECK, check, pal.primary);
            }
            text(c, Font::BodyStrong, name, title, pal.text, Align::Left);
            text(c, Font::Caption, &state, line, pal.text2, Align::Left);
        });
    }
    crate::widgets::draw_nav_item(c, pair, fluent::glyph::ADD, "Pair a phone", false);
    let rule = rectf(
        r.left + 8.0 * s,
        r.bottom - 1.0 * s,
        r.right - 8.0 * s,
        r.bottom,
    );
    let fill = (crate::widgets::line_of(pal.outline_strong), 1.0);
    round_rect(c, &rule, Some(fill), None, 0.0, false);
}

fn pane(c: &Canvas, r: RectF) {
    let radius = fluent::pane_radius(c);
    round_rect(
        c,
        &r,
        Some((c.p.card, 1.0)),
        Some(c.p.stroke),
        radius,
        false,
    );
}

/// The head's second line: the state, and the battery while the phone says it.
fn head_line(card: &PhoneCard, m: &HomeModel) -> String {
    if let Some(e) = &m.error {
        return format!("Relay stopped: {e}");
    }
    // Out of reach with a sentence of its own in the conversation: the head does not say the cause a second time.
    let state = if !m.paused && !card.connected && reason(card).is_some() {
        "Not connected".to_owned()
    } else {
        status_text(card, m.now, m.paused)
    };
    match card.battery.filter(|_| card.connected && !m.paused) {
        Some((percent, _)) => format!("{state} \u{b7} {percent} %"),
        None => state,
    }
}

fn head(c: &mut Canvas, p: &Parts, card: &PhoneCard, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let (x, top) = (p.head.left + INSET * s, p.head.top);
    let icon = rectf(x, top + 16.0 * s, x + 32.0 * s, top + 48.0 * s);
    fluent::icon_sized(c, Font::IconLarge, fluent::glyph::PHONE, icon, pal.primary);
    let end = match act(m) {
        Some(_) => p.act.left,
        None if m.beside => p.more.left,
        None => p.toggle.left,
    };
    let (x, end) = (icon.right + SPACE[2] * s, end - SPACE[2] * s);
    let name = rectf(x, top + 8.0 * s, end, top + 36.0 * s);
    text(c, Font::Title, &card.name, name, pal.text, Align::Left);
    let dot = rectf(x + 1.0 * s, top + 42.0 * s, x + 9.0 * s, top + 50.0 * s);
    let live = card.connected && !m.paused && m.error.is_none();
    round_rect(
        c,
        &dot,
        live.then_some((pal.primary, 1.0)),
        Some(if live { pal.primary } else { pal.text2 }),
        fluent::pill(&dot),
        false,
    );
    let line = rectf(x + 16.0 * s, top + 36.0 * s, end, top + 56.0 * s);
    text(
        c,
        Font::Body,
        &head_line(card, m),
        line,
        pal.text2,
        Align::Left,
    );
    if let Some((_, word)) = act(m) {
        fluent::button(c, p.act, word, true);
    }
    if !m.beside {
        let kind = if m.panel_open {
            ButtonKind::Accent
        } else {
            ButtonKind::Plain
        };
        fluent::button_of(c, p.toggle, Some('\u{E90D}'), "", kind);
    }
    fluent::button_of(c, p.more, Some(fluent::glyph::MORE), "", ButtonKind::Plain);
}

pub fn draw(c: &mut Canvas, r: RectF, view: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let p = parts(view, s, m);
    let Some(card) = m.phone.as_ref() else {
        pane(c, p.head);
        let line = rectf(
            p.head.left + INSET * s,
            p.act.top - (SPACE[3] + 24.0) * s,
            p.head.right - INSET * s,
            p.act.top - SPACE[3] * s,
        );
        let words = match &m.error {
            Some(e) => format!("Relay stopped: {e}"),
            None if m.paused => "Relay is paused".to_owned(),
            None => "Pair a phone to send files and share its screen".to_owned(),
        };
        text(c, Font::Body, &words, line, pal.text, Align::Center);
        if let Some((_, word)) = act(m) {
            fluent::button(c, p.act, word, true);
        }
        return;
    };
    for r in [p.head, p.dock, p.line, p.composer] {
        pane(c, r);
    }
    head(c, &p, card, m);

    // The start tiles: an icon over a word. A running one is solid and says Stop.
    for (q, tile) in DOCKED.iter().zip(&p.cells) {
        let label = &q.label();
        let (waiting, on) = (q.waiting(m), q.on(m));
        let (fill, icon, ink, word) = if waiting {
            (Some(0.12), pal.primary, pal.text, "Cancel")
        } else if on {
            (Some(1.0), pal.on_primary, pal.on_primary, "Stop")
        } else if q.enabled(m) {
            (None, pal.primary, pal.text, *label)
        } else {
            (None, pal.off(), pal.off(), *label)
        };
        if let Some(alpha) = fill {
            let fill = Some((pal.primary, alpha));
            round_rect(c, tile, fill, None, fluent::row_radius(c), false);
        }
        let line =
            |a: f32, b: f32| rectf(tile.left, tile.top + a * s, tile.right, tile.top + b * s);
        fluent::icon_sized(c, Font::IconLarge, q.glyph(), line(8.0, 28.0), icon);
        text(c, Font::Caption, word, line(32.0, 48.0), ink, Align::Center);
    }

    // What passed, moving under the pane's edges.
    if nothing_sent(m) {
        let b = choose_button(&p, s);
        let words = rectf(
            p.inner.left,
            b.top - 40.0 * s,
            p.inner.right,
            b.top - 8.0 * s,
        );
        fluent::clipped(c, p.inner, || {
            text(
                c,
                Font::Body,
                "Nothing sent yet",
                words,
                pal.text2,
                Align::Center,
            );
        });
        fluent::button(c, b, "Choose files", false);
    }
    let placed = place(&p, view.top - r.top, s, m);
    fluent::clipped(c, rows_area(r, view, s, m), || {
        for row in placed
            .iter()
            .filter(|x| x.r.bottom > p.inner.top && x.r.top < p.inner.bottom)
        {
            conversation_row(c, row, m);
        }
    });
    if let Some(b) = newest_button(&p, view.top - r.top, s, m) {
        fluent::button(c, b, "Go to the newest", false);
    }

    for (b, ok, glyph, kind) in [
        (
            p.attach,
            Quick::SendFile.enabled(m),
            fluent::glyph::ADD,
            ButtonKind::Plain,
        ),
        (
            p.send,
            can_send_text(m),
            fluent::glyph::SEND,
            ButtonKind::Accent,
        ),
    ] {
        let kind = if ok { kind } else { ButtonKind::Off };
        fluent::button_of(c, b, Some(glyph), "", kind);
    }
    crate::search_box::draw_resting(c, p.field, &format!("Message {}", card.name));
    clip_mark(c, p.clip, m);

    if let Some(r) = p.panel {
        panel(c, r, m);
    }
}

/// How long a share has run.
fn running_for(since: u64, now: u64) -> String {
    let d = now.saturating_sub(since);
    match d {
        0..60 => "under 1 min".to_owned(),
        60..3600 => format!("{} min", d / 60),
        _ => format!("{} h {} min", d / 3600, d % 3600 / 60),
    }
}

/// A share's second line: whose it is when it is not the shown phone's, else how long it has run.
pub(super) fn share_meta(m: &HomeModel, x: &super::home::Session) -> String {
    match m.elsewhere.iter().find(|(k, _)| *k == x.kind) {
        Some((_, name)) => format!("On {name}"),
        None if !x.live => "Reconnecting\u{2026}".to_owned(),
        None => running_for(x.since, m.now),
    }
}

/// What the panel says instead of notifications; nothing while it lists them.
pub(super) fn notes_text(m: &HomeModel) -> &'static str {
    if m.notes_off {
        "Off on the phone. Turn on notification sharing in Relay there"
    } else if m.notes_hidden {
        "Hidden while this PC is locked"
    } else if m.notes.is_empty() {
        "No notifications"
    } else {
        ""
    }
}

fn panel(c: &mut Canvas, r: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let p = panel_parts(r, s, m);
    pane(c, r);
    if let Some(h) = p.running {
        text(c, Font::BodyStrong, "Running", h, pal.text, Align::Left);
    }
    for share in &p.shares {
        let x = &m.sessions[share.at];
        let (glyph, title, _) = x.text();
        let row = share.row;
        let g = rectf(
            row.left,
            row.top + 12.0 * s,
            row.left + 24.0 * s,
            row.top + 44.0 * s,
        );
        fluent::icon(c, glyph, g, pal.primary);
        let (l, end) = (g.right + SPACE[1] * s, share.stop.left - SPACE[1] * s);
        let name = rectf(l, row.top + 8.0 * s, end, row.top + 28.0 * s);
        text(c, Font::BodyStrong, title, name, pal.text, Align::Left);
        let meta = share_meta(m, x);
        let line = rectf(l, name.bottom, end, name.bottom + 16.0 * s);
        text(c, Font::Caption, &meta, line, pal.text2, Align::Left);
        fluent::button(c, share.stop, "Stop", false);
    }
    text(
        c,
        Font::BodyStrong,
        "Notifications",
        p.notes_head,
        pal.text,
        Align::Left,
    );
    fluent::text_wrapped(
        c,
        Font::Body,
        notes_text(m),
        p.empty,
        pal.text2,
        Align::Left,
    );
    if m.notes_off {
        return;
    }
    for (row, n) in p.notes.iter().zip(&m.notes) {
        let name = rectf(row.left, row.top + 8.0 * s, row.right, row.top + 28.0 * s);
        text(c, Font::BodyStrong, &n.title, name, pal.text, Align::Left);
        let meta = if n.line.is_empty() {
            n.app.clone()
        } else {
            format!("{} \u{b7} {}", n.app, n.line)
        };
        let line = rectf(row.left, name.bottom, row.right, name.bottom + 16.0 * s);
        text(c, Font::Caption, &meta, line, pal.text2, Align::Left);
    }
}

/// A kept text is its own title, on one line; else what passed, in words.
fn bubble_title(e: &timeline::Entry) -> String {
    e.said
        .as_deref()
        .map_or_else(|| timeline::summary(e), super::timeline::one_line)
}

/// The title of the bubble a button stands in, if the bubble cuts it off.
pub fn bubble_cut(hit: &Hit, s: f32, m: &HomeModel, width: f32) -> Option<String> {
    // A kept text is the message itself, not a name: no card spreads it out.
    if !matches!(hit.id & !KEY, OPEN | FOLDER) {
        return None;
    }
    let e = entry(m, hit.id)?;
    let name = bubble_title(e);
    let room = (width * 0.82).min(420.0 * s) - 2.0 * SPACE[2] * s;
    let drawn = fluent::line_layout(Font::BodyStrong, s, &name)?.width();
    (drawn > room + 0.5).then_some(name)
}

/// The pictures in view: each one's box and file. The window paints them over the mark, inside [`scroll_area`].
pub fn pictures(r: RectF, view: RectF, s: f32, m: &HomeModel) -> Vec<(RectF, String)> {
    let p = parts(view, s, m);
    if m.phone.is_none() {
        return Vec::new();
    }
    place(&p, view.top - r.top, s, m)
        .iter()
        .filter(|x| x.r.bottom > p.inner.top && x.r.top < p.inner.bottom)
        .filter_map(|x| {
            let Row::Entry(k) = x.row else { return None };
            let path = picture_of(&m.recent[k])?;
            Some((picture_box(x.r, s), path.to_owned()))
        })
        // The panel over the page hides what is under it.
        .filter(|(b, _)| !(p.over && p.panel.is_some_and(|q| b.right > q.left)))
        .collect()
}

fn picture_box(row: RectF, s: f32) -> RectF {
    let (x, y) = (row.left + SPACE[2] * s, row.top + 52.0 * s);
    let w = (PICTURE.0 * s).min(row.right - row.left - 2.0 * SPACE[2] * s);
    rectf(x, y, x + w, y + PICTURE.1 * s)
}

/// One row of the conversation.
fn conversation_row(c: &Canvas, x: &Placed, m: &HomeModel) {
    let (s, pal, r) = (c.s, c.p, x.r);
    let line = |top: f32, h: f32, right: f32| {
        rectf(
            r.left + SPACE[2] * s,
            r.top + top * s,
            right,
            r.top + (top + h) * s,
        )
    };
    // Two lines and a button at the end: a file on its way, waiting or failed.
    let end = x.buttons.first().map_or(r.right, |b| b.1.left) - SPACE[2] * s;
    let transfer = |c: &Canvas, name: &str, state: &str| {
        round_rect(c, &r, None, Some(pal.stroke), fluent::row_radius(c), false);
        text(
            c,
            Font::BodyStrong,
            name,
            line(8.0, 20.0, end),
            pal.text,
            Align::Left,
        );
        fluent::text_figures(
            c,
            Font::Caption,
            state,
            line(30.0, 16.0, end),
            pal.text2,
            Align::Left,
        );
    };
    match &x.row {
        Row::SeeAll => {
            if let Some((_, b, word)) = x.buttons.first() {
                // A set says how many it would send again.
                let again = match &x.row {
                    Row::Failed(k) => m.failed[*k].retry_files,
                    _ => 0,
                };
                let counted = (again > 0).then(|| format!("Retry {again}"));
                let word = counted.as_deref().unwrap_or(word);
                text(c, Font::Body, word, *b, pal.primary, Align::Center);
            }
            return;
        }
        Row::Day(label) => return text(c, Font::Caption, label, r, pal.text2, Align::Center),
        Row::Queued(k) => transfer(c, &m.queued[*k].1, &m.queued[*k].2),
        Row::Moving(k) => {
            let f = &m.moving[*k];
            let name = m.phone.as_ref().map_or("", |p| p.name.as_str());
            let state = match f.percent {
                None => format!("Waiting for {name}"),
                Some(p) if f.way == super::home::Way::Sending => format!("Sending, {p} %"),
                Some(p) => format!("Receiving, {p} %"),
            };
            transfer(c, &f.name, &state);
        }
        Row::Failed(k) => transfer(c, &m.failed[*k].name, &m.failed[*k].reason),
        Row::Asking(_) | Row::Declined(_) | Row::Warning(_) | Row::Why(_) => {
            let words = match &x.row {
                Row::Asking(_) => "Asking your phone\u{2026}",
                Row::Warning(w) => w,
                Row::Why(c) => crate::diagnose::say(*c).0,
                _ => "Declined on the phone",
            };
            round_rect(c, &r, None, Some(pal.stroke), fluent::row_radius(c), false);
            let mut t = rectf(
                r.left + SPACE[2] * s,
                r.top + 4.0 * s,
                end,
                r.bottom - 4.0 * s,
            );
            if matches!(x.row, Row::Why(_)) {
                let head = rectf(t.left, t.top, t.right, t.top + 20.0 * s);
                let asked = "Why am I not connected?";
                text(c, Font::Caption, asked, head, pal.text2, Align::Left);
                t.top = head.bottom;
            }
            let fits = fluent::line_layout(Font::Body, s, words)
                .is_some_and(|l| l.width() <= t.right - t.left);
            // One line stands in the middle of its row; a long one takes two from the top.
            if fits {
                text(c, Font::Body, words, t, pal.text, Align::Left);
            } else {
                fluent::text_wrapped(c, Font::Body, words, t, pal.text, Align::Left);
            }
        }
        Row::Entry(k) => {
            let e = &m.recent[*k];
            let mine = e.dir == timeline::Dir::ToPhone;
            let (fill, stroke) = if mine {
                (Some((pal.primary, 0.12)), None)
            } else {
                (None, Some(pal.stroke))
            };
            round_rect(c, &r, fill, stroke, fluent::row_radius(c), false);
            let right = r.right - SPACE[2] * s;
            let mut title = line(12.0, 20.0, right);
            let picture = picture_of(e);
            if let Some(name) = e.name.as_deref().filter(|_| picture.is_none()) {
                let mark = rectf(title.left, title.top, title.left + 20.0 * s, title.bottom);
                fluent::icon(c, file_mark(name), mark, pal.primary);
                title.left = mark.right + SPACE[1] * s;
            }
            // A shown message takes its lines; what is under it moves down by the same.
            let mut under = 0.0;
            if let Some(t) = &e.said {
                let open = m.open_texts.contains(&e.id);
                let (drawn, h, _) = message(t, open, title.right - title.left, s);
                under = (h - 20.0).max(0.0);
                title.bottom += under * s;
                fluent::text_wrapped(c, Font::BodyStrong, drawn, title, pal.text, Align::Left);
            } else {
                let name = timeline::summary(e);
                text(c, Font::BodyStrong, &name, title, pal.text, Align::Left);
            }
            let word = if mine { "Sent" } else { "Received" };
            let meta = format!("{word}, {}", super::timeline::clock(e.at, m.tz));
            text(
                c,
                Font::Caption,
                &meta,
                line(32.0 + under, 16.0, right),
                pal.text2,
                Align::Left,
            );
            if picture.is_some() {
                let b = picture_box(r, s);
                fluent::icon_sized(c, Font::IconLarge, '\u{EB9F}', b, pal.text2);
            }
        }
    }
    if !matches!(x.row, Row::SeeAll) {
        for (_, b, word) in &x.buttons {
            if *word == EYE {
                fluent::button_of(c, *b, Some('\u{E7B3}'), "", fluent::ButtonKind::Plain);
            } else {
                crate::copied::button(c, *b, word);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Look;
    use crate::pages::home::{Failed, Moving, Session, Way};

    fn overlap(a: &RectF, b: &RectF) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    fn near(got: f32, want: f32) -> bool {
        (got - want).abs() <= 1.01
    }

    /// Home's page in a window `w` by `h` (logical) at scale `s`, from the window's own frame.
    fn content(look: Look, w: f32, h: f32, s: f32) -> RectF {
        crate::main_window::home_page(look, w, h, s)
    }

    fn relay(w: f32, h: f32) -> RectF {
        content(Look::Relay, w, h, 1.0)
    }

    fn base() -> HomeModel {
        let mut m = crate::review_samples::main_model();
        m.fill_home();
        m.home
    }

    fn states() -> Vec<(&'static str, HomeModel)> {
        let on = base();
        let with = |name, f: fn(&mut HomeModel)| {
            let mut m = base();
            f(&mut m);
            (name, m)
        };
        vec![
            ("on", on),
            with("no phone", |m| m.phone = None),
            with("empty", |m| m.recent.clear()),
            with("files", |m| {
                for e in &mut m.recent {
                    e.path = e.name.clone();
                }
                m.recent = m.recent.iter().cloned().cycle().take(12).collect();
            }),
            with("paused", |m| m.paused = true),
            with("running", |m| {
                m.sessions = vec![Session {
                    kind: SessionKind::Screen,
                    stop: Action::Stop(SessionKind::Screen),
                    live: true,
                    since: m.now - 240,
                }];
            }),
            with("panel open", |m| m.panel_open = true),
            with("why not", |m| {
                m.why = Some(crate::diagnose::Cause::KeepsApart)
            }),
        ]
    }

    fn everywhere(f: impl Fn(&str, &HomeModel, RectF, f32)) {
        for (name, m) in states() {
            for look in [Look::Relay, Look::Native] {
                for w in [640.0, 752.0, 1000.0, 1180.0, 1600.0] {
                    for s in [1.0, 1.25, 2.0] {
                        let mut m = m.clone();
                        m.beside = w >= BESIDE_FROM;
                        m.panel_open &= !m.beside;
                        let at = format!("{name}, {look:?}, {w}@{s}");
                        f(&at, &m, content(look, w, 700.0, s), s);
                    }
                }
            }
        }
    }

    /// The row buttons' hits cut to the conversation, at the newest entry.
    fn at_end(view: RectF, s: f32, m: &HomeModel) -> Vec<Hit> {
        let area = scroll_area(view, s, m);
        let off =
            (content_height(view.right - view.left, s, m) * s - (area.bottom - area.top)).max(0.0);
        let r = rectf(view.left, view.top - off, view.right, view.bottom - off);
        layout(r, view, s, m)
    }

    #[test]
    fn home_has_the_same_order_in_both_looks() {
        everywhere(|at, m, view, s| {
            let p = parts(view, s, m);
            if m.phone.is_none() {
                return;
            }
            let panes = [p.head, p.dock, p.line, p.composer];
            for (a, b) in panes.iter().zip(&panes[1..]) {
                assert!(near(b.top - a.bottom, 12.0 * s), "{at}: an uneven gap");
                assert_eq!((a.left, a.right), (b.left, b.right), "{at}: uneven widths");
            }
            for bar in [p.head, p.dock, p.composer] {
                assert!(near(bar.bottom - bar.top, 64.0 * s), "{at}");
            }
            assert_eq!((p.head.left, p.head.top), (view.left, view.top), "{at}");
            assert_eq!(p.composer.bottom, view.bottom, "{at}");
            let wide = |r: &RectF| r.right - r.left;
            assert!(p.cells.iter().all(|c| wide(c) == wide(&p.cells[0])), "{at}");
            let hits = at_end(view, s, m);
            let shown: Vec<&Hit> = hits.iter().filter(|h| h.r.bottom > h.r.top).collect();
            for (k, a) in shown.iter().enumerate() {
                assert!(
                    a.r.left >= view.left - 0.5 && a.r.right <= view.right + 0.5,
                    "{at}: hit {} leaves the page",
                    a.id
                );
                // Under an open panel the page takes nothing, so nothing is listed twice.
                for b in &shown[k + 1..] {
                    assert!(!overlap(&a.r, &b.r), "{at}: {} over {}", a.id, b.id);
                }
            }
            for h in &hits {
                let d = describe(h, m).unwrap_or_else(|| panic!("{at}: {} says nothing", h.id));
                assert!(!d.name.is_empty(), "{at}");
            }
        });
    }

    #[test]
    fn the_panel_is_beside_from_1180_and_over_the_page_below() {
        let mut m = base();
        m.beside = true;
        let view = relay(1180.0, 700.0);
        let p = parts(view, 1.0, &m);
        let panel = p.panel.expect("a panel");
        assert_eq!(panel.right - panel.left, 300.0);
        assert!(near(panel.left - p.head.right, 12.0));
        assert!(!layout(view, view, 1.0, &m).iter().any(|h| h.id == PANEL));
        m.beside = false;
        let view = relay(1179.0, 700.0);
        assert_eq!(parts(view, 1.0, &m).panel, None);
        assert!(layout(view, view, 1.0, &m).iter().any(|h| h.id == PANEL));
        m.panel_open = true;
        let p = parts(view, 1.0, &m);
        let panel = p.panel.expect("opened");
        assert_eq!((panel.right, panel.top), (view.right, p.head.bottom + 12.0));
        // What it covers takes nothing, and the message being typed goes under it.
        assert!(layout(view, view, 1.0, &m)
            .iter()
            .all(|h| matches!(h.id, PANEL | MORE)));
        assert_eq!(field(view, 1.0, &m), None);
    }

    #[test]
    fn the_conversation_opens_at_the_newest() {
        let mut m = base();
        m.recent = m.recent.iter().cloned().cycle().take(12).collect();
        let view = relay(1000.0, 700.0);
        let area = scroll_area(view, 1.0, &m);
        let off = content_height(view.right - view.left, 1.0, &m) - (area.bottom - area.top);
        assert!(off > 0.0, "more than fits");
        let placed = place(&parts(view, 1.0, &m), off, 1.0, &m);
        let last = placed.last().expect("rows");
        assert!(near(last.r.bottom, area.bottom));
        assert_eq!(last.row, Row::Entry(0), "the newest entry is last");
        assert_eq!(placed[0].row, Row::SeeAll);
        // A short conversation reads from the top.
        m.recent.truncate(1);
        let placed = place(&parts(view, 1.0, &m), 0.0, 1.0, &m);
        assert_eq!(placed[0].r.top, area.top);
    }

    /// A message sent on purpose, as long as `words` words; `shown` as the eye leaves it.
    fn message_model(words: usize, shown: bool) -> HomeModel {
        let mut m = base();
        let text = "word ".repeat(words);
        let mut e = timeline::clip_text_entry("Pixel 8", timeline::Dir::ToPc, &text, false);
        e.kept = Some(vec![1].into());
        e.said = shown.then(|| text.as_str().into());
        m.recent = vec![e];
        m
    }

    fn names(view: RectF, m: &HomeModel) -> Vec<String> {
        layout(view, view, 1.0, m)
            .iter()
            .filter_map(|h| describe(h, m).map(|d| d.name.to_string()))
            .collect()
    }

    #[test]
    fn a_long_shown_message_folds_with_show_more() {
        let view = relay(1000.0, 700.0);
        let has = |m: &HomeModel, n: &str| names(view, m).iter().any(|x| x == n);
        assert!(has(&message_model(200, true), "Show more"));
        assert!(!has(&message_model(3, true), "Show more"), "a short one");
        assert!(
            !has(&message_model(200, false), "Show more"),
            "a hidden one"
        );

        let tall = |m: &HomeModel| content_height(view.right - view.left, 1.0, m);
        let mut m = message_model(200, true);
        let folded = tall(&m);
        assert!(folded > tall(&message_model(3, true)) + 40.0, "a few lines");
        m.open_texts = vec![m.recent[0].id];
        assert!(has(&m, "Show less"));
        assert!(tall(&m) > folded + 40.0, "the whole message");
    }

    #[test]
    fn scrolled_up_the_conversation_offers_the_newest() {
        let mut m = base();
        m.recent = m.recent.iter().cloned().cycle().take(12).collect();
        for e in &mut m.recent {
            e.path = e.name.clone();
        }
        let view = relay(1000.0, 700.0);
        let newest = |hits: &[Hit]| {
            hits.iter()
                .find(|h| describe(h, &m).is_some_and(|d| d.name == "Go to the newest"))
                .map(|h| (h.id, h.r))
        };
        assert_eq!(newest(&at_end(view, 1.0, &m)), None, "already there");
        let up = layout(view, view, 1.0, &m);
        let (id, b) = newest(&up).expect("scrolled up");
        let area = scroll_area(view, 1.0, &m);
        assert!(b.bottom <= area.bottom && b.bottom > b.top);
        assert!(up.iter().all(|h| h.id == id || !overlap(&h.r, &b)));
        let hit = Hit { id, r: b };
        assert_eq!(click(&hit, &m), Some(Action::Newest));
    }

    #[test]
    fn two_phones_with_one_name_keep_their_own_state() {
        let mut m = crate::review_samples::main_model();
        m.devices.devices[1].0 = "Pixel 8".into();
        m.devices.live[1].connected = false;
        m.fill_home();
        assert_eq!(side_state(&m, 0), "Connected");
        assert_eq!(side_state(&m, 1), "Not connected");
        // The chosen one keeps its place.
        m.devices.default = Some(1);
        let (rows, _) = side_parts(rectf(0.0, 0.0, 192.0, 200.0), 1.0, &m.devices);
        assert_eq!(rows.iter().map(|r| r.1).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn the_side_bar_says_what_the_head_says() {
        let mut m = crate::review_samples::main_model();
        m.fill_home();
        m.home.paused = true;
        assert_eq!(side_state(&m, 0), "Not connected");
        m.home.paused = false;
        let card = m.home.phone.as_mut().expect("phone");
        card.connected = false;
        card.link = Some(pb_transport::presence::Link::Connecting);
        assert_eq!(side_state(&m, 0), "Connecting\u{2026}");
    }

    #[test]
    fn a_vpn_on_this_pc_is_named_with_its_remedy() {
        let mut m = base();
        let card = m.phone.as_mut().expect("phone");
        card.connected = false;
        card.link = Some(pb_transport::presence::Link::CantReach);
        card.own_vpn = true;
        let said = reason(card).expect("a sentence");
        assert!(said.starts_with("A VPN on this PC routes") && said.contains("Allow LAN"));
    }

    #[test]
    fn times_and_numbers_read_the_same_way() {
        assert_eq!(running_for(100, 130), "under 1 min");
        assert_eq!(running_for(100, 340), "4 min");
        assert_eq!(running_for(0, 3_900), "1 h 5 min");
        let mut m = base();
        let card = m.phone.as_mut().expect("phone");
        card.battery = Some((64, false));
        let card = card.clone();
        assert!(head_line(&card, &m).ends_with("64 %"));
        let mut all = crate::review_samples::main_model();
        all.fill_home();
        let card = all.home.phone.as_mut().expect("phone");
        card.connected = false;
        card.last_seen = Some(all.home.now - 7_200);
        assert_eq!(side_state(&all, 0), "Seen 2 h ago");
    }

    #[test]
    fn a_reset_phone_says_so() {
        let mut m = base();
        let card = m.phone.as_mut().expect("phone");
        card.changed = true;
        card.connected = false;
        let said = "This phone was reset. Remove it and pair again";
        assert!(rows(&m, 396.0, 1.0)
            .iter()
            .any(|r| r.1 == Row::Warning(said.into())));
        let view = relay(1000.0, 700.0);
        let remove = layout(view, view, 1.0, &m)
            .into_iter()
            .find(|h| h.id == REMOVE)
            .expect("Remove");
        assert_eq!(click(&remove, &m), Some(Action::Unpair(0)));
    }

    #[test]
    fn a_press_stays_with_its_file() {
        let mut m = base();
        for e in &mut m.recent {
            e.path = e.name.clone();
        }
        m.moving = vec![Moving {
            id: 7,
            name: "a.mp4".into(),
            way: Way::Sending,
            percent: Some(10),
        }];
        let view = relay(1000.0, 700.0);
        let pressed: Vec<(u32, Action)> = at_end(view, 1.0, &m)
            .iter()
            .filter(|h| h.id >= RETRY)
            .filter_map(|h| Some((h.id, click(h, &m)?)))
            .collect();
        assert!(pressed.iter().any(|p| p.1 == Action::TransferCancel(7)));
        // A file arrives and another transfer starts: the rows move, the meaning of each button does not.
        let mut newer = m.recent[0].clone();
        newer.id = timeline::next_id();
        newer.at += 60;
        newer.name = Some("new.jpg".into());
        newer.path = newer.name.clone();
        m.recent.insert(0, newer);
        m.moving.insert(
            0,
            Moving {
                id: 8,
                name: "b.mp4".into(),
                way: Way::Receiving,
                percent: None,
            },
        );
        for (id, what) in pressed {
            assert_eq!(control(id, &m).map(|c| c.1), Some(what));
        }
    }

    #[test]
    fn files_on_their_way_and_failed_have_their_button() {
        let mut m = base();
        m.recent.clear();
        m.queued = vec![(9, "q.zip".into(), "Waiting for Pixel 8".into())];
        m.failed = vec![Failed {
            id: 3,
            name: "c.mp4".into(),
            reason: "Pixel 8 isn't reachable".into(),
            can_retry: true,
            retry_files: 0,
        }];
        let view = relay(1000.0, 700.0);
        let done: Vec<Action> = at_end(view, 1.0, &m)
            .iter()
            .filter(|h| h.id >= RETRY)
            .filter_map(|h| click(h, &m))
            .collect();
        let peer = m.phone.as_ref().and_then(|p| p.id).expect("id").to_string();
        assert_eq!(
            done,
            [Action::QueueRemove(peer, 9), Action::TransferRetry(3)]
        );
        // Nothing at all: the one thing to do is choose files.
        m.queued.clear();
        m.failed.clear();
        let hits = layout(view, view, 1.0, &m);
        let choose = hits.iter().find(|h| h.id == CHOOSE).expect("Choose files");
        assert_eq!(
            click(choose, &m),
            Some(Action::Flyout(flyout::Action::SendFiles))
        );
    }

    #[test]
    fn with_no_phone_the_one_thing_to_do_is_pair() {
        let mut m = base();
        m.phone = None;
        let view = relay(1000.0, 700.0);
        let hits = layout(view, view, 1.0, &m);
        assert_eq!(hits.len(), 1);
        assert_eq!(
            click(&hits[0], &m),
            Some(Action::Flyout(flyout::Action::Pair))
        );
        assert_eq!(hits[0].r.right - hits[0].r.left, 128.0);
        assert_eq!(field(view, 1.0, &m), None);
        assert_eq!(content_height(1000.0, 1.0, &m), 0.0);
        m.paused = true;
        let hits = layout(view, view, 1.0, &m);
        assert_eq!(click(&hits[0], &m), Some(Action::Resume));
    }

    #[test]
    fn paused_and_stopped_turn_the_starts_off_and_offer_the_way_back() {
        let view = relay(1000.0, 700.0);
        for (stopped, why, back) in [
            (false, "Resume Relay first", Action::Resume),
            (true, "Restart Relay first", Action::Restart),
        ] {
            let mut m = base();
            if stopped {
                m.error = Some("no network".into());
            } else {
                m.paused = true;
            }
            let hits = layout(view, view, 1.0, &m);
            for h in hits.iter().filter(|h| (DOCK..DOCK + 5).contains(&h.id)) {
                assert_eq!(describe(h, &m).and_then(|d| d.off), Some(why));
                assert_eq!(click(h, &m), None);
            }
            let act = hits.iter().find(|h| h.id == RESUME).expect("the way back");
            assert_eq!(click(act, &m), Some(back));
        }
    }

    /// A share with another phone: this phone's tile neither says Stop nor runs the command that would end it.
    #[test]
    fn another_phones_share_leaves_this_phones_tile_off() {
        let (_, mut m) = states().swap_remove(5);
        m.paused = false;
        m.elsewhere = vec![(SessionKind::Screen, "Galaxy".into())];
        assert_eq!(state_word(Quick::Screen, &m), "Start");
        assert_eq!(start_action(Quick::Screen, &m), None);
        assert_eq!(
            Quick::Screen.why_off(&m),
            Some("Another phone is using this")
        );
    }

    #[test]
    fn a_running_share_stops_from_the_panel_and_its_tile() {
        let (_, mut m) = states().swap_remove(5);
        m.beside = true;
        m.paused = true;
        let view = relay(1180.0, 700.0);
        let stop = layout(view, view, 1.0, &m)
            .into_iter()
            .find(|h| h.id >= STOP && h.id < STOP + 5)
            .expect("Stop");
        assert_eq!(click(&stop, &m), Some(Action::Stop(SessionKind::Screen)));
        assert_eq!(
            start_action(Quick::Screen, &m),
            Some(Action::Stop(SessionKind::Screen))
        );
    }

    #[test]
    fn a_waiting_start_says_so_and_cancels_even_while_paused() {
        let mut m = base();
        m.screen_pending = true;
        m.paused = true;
        assert!(rows(&m, 396.0, 1.0)
            .iter()
            .any(|r| r.1 == Row::Asking(Quick::Screen)));
        assert_eq!(state_word(Quick::Screen, &m), "Cancel");
        let cancel = control(ASK_CANCEL, &m).expect("Cancel");
        assert!(control(ASK_CANCEL + 1, &m).is_none(), "nothing else waits");
        assert_eq!(cancel.1, Quick::Screen.action());
        m.screen_pending = false;
        m.declined = Some((SessionKind::Screen, m.now + 5));
        assert!(rows(&m, 396.0, 1.0)
            .iter()
            .any(|r| matches!(r.1, Row::Declined(_))));
        m.screen_pending = true;
        assert!(!rows(&m, 396.0, 1.0)
            .iter()
            .any(|r| matches!(r.1, Row::Declined(_))));
    }

    /// Owner, 2026-12-24: buttons are the standard height and stand in the middle of their bar.
    #[test]
    fn every_button_on_home_is_a_standard_one_and_sits_even_in_its_bar() {
        everywhere(|at, m, view, s| {
            let p = parts(view, s, m);
            if m.phone.is_none() {
                return;
            }
            let pairs = [
                (p.more, p.head),
                (p.attach, p.composer),
                (p.clip, p.composer),
                (p.send, p.composer),
                (p.field, p.composer),
            ];
            for (b, bar) in pairs {
                assert!(near(b.bottom - b.top, 32.0 * s), "{at}");
                assert!(near(b.top - bar.top, bar.bottom - b.bottom), "{at}");
            }
        });
    }

    #[test]
    fn a_message_is_typed_only_with_a_phone_to_get_it() {
        let mut m = base();
        assert!(can_send_text(&m));
        m.paused = true;
        assert!(!can_send_text(&m));
        m.phone = None;
        assert!(!can_send_text(&m));
    }

    /// A menu acts on its own phone; only "Send here first" moves the default.
    #[test]
    fn a_phone_menu_acts_on_its_phone_and_keeps_the_default() {
        use crate::pages::PhoneDo;
        let m = crate::review_samples::main_model();
        for (i, phone) in m.devices.live.iter().enumerate() {
            let menu = phone_menu(&m, i);
            let does = |label: &str| {
                let entry = menu.iter().find(|e| e.1 == label);
                entry.unwrap_or_else(|| panic!("no {label}")).3.clone()
            };
            for (label, what) in [
                ("Send files", PhoneDo::SendFiles),
                ("Send clipboard", PhoneDo::SendClipboard),
                ("Screen", PhoneDo::Screen),
            ] {
                assert_eq!(
                    does(label),
                    vec![Action::OnPhone(phone.id.to_string(), what)]
                );
            }
            let moves: Vec<_> = menu
                .iter()
                .filter(|e| e.3.contains(&Action::MakeDefault(i)))
                .map(|e| e.1)
                .collect();
            assert_eq!(moves, ["Send here first"]);
        }
    }

    #[test]
    fn a_phone_in_the_side_bar_opens_its_conversation_and_the_bar_its_details() {
        let m = base();
        let view = relay(1000.0, 700.0);
        let more = layout(view, view, 1.0, &m)
            .iter()
            .find(|h| h.id == MORE)
            .and_then(|h| click(h, &m));
        assert_eq!(more, Some(Action::PhoneMenu));
        let devices = crate::review_samples::main_model().devices;
        let side = side_layout(rectf(0.0, 0.0, 224.0, 200.0), 1.0, &devices);
        assert!(matches!(
            side_click(&side[0], &devices),
            Some(Action::OpenPhone(_))
        ));
    }

    #[test]
    fn a_kept_text_shows_itself_with_a_copy_button() {
        let mut m = base();
        m.recent = vec![crate::timeline::clip_text_entry(
            "Pixel 8",
            timeline::Dir::ToPhone,
            "meet at five",
            false,
        )
        .saying("meet at five")];
        let view = relay(1000.0, 700.0);
        let done: Vec<Action> = at_end(view, 1.0, &m)
            .iter()
            .filter(|h| h.id >= COPY && h.id < CANCEL)
            .filter_map(|h| click(h, &m))
            .collect();
        assert_eq!(done, [Action::CopyText("meet at five".into())]);
    }
}

#[cfg(test)]
mod why_tests {
    use super::*;
    use crate::diagnose::Cause;

    #[test]
    fn home_says_why_the_phone_is_not_connected_with_one_button() {
        let mut m = crate::review_samples::main_model().home;
        m.why = Some(Cause::PublicNetwork);
        let shown = rows(&m, 396.0, 1.0);
        assert_eq!(
            shown
                .iter()
                .filter(|r| matches!(r.1, Row::Why(_) | Row::Warning(_)))
                .count(),
            1,
            "one explanation, not two"
        );
        // Paused: the head already says so, with Resume.
        m.why = Some(Cause::Paused);
        assert!(!rows(&m, 396.0, 1.0)
            .iter()
            .any(|r| matches!(r.1, Row::Why(_))));
    }

    #[test]
    fn ring_reads_stop_while_it_rings_and_is_absent_for_an_older_phone() {
        assert_eq!(ring_entry(None), None);
        assert_eq!(ring_entry(Some(false)), Some(("Ring", true)));
        assert_eq!(ring_entry(Some(true)), Some(("Stop ringing", false)));
    }
}
