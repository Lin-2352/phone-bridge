//! The combined Home of the Relay look: the device bar, the two devices with the wire between them, the start tiles,
//! the send buttons, and what passed between the devices as a conversation. One `parts` places what is painted and
//! what is clicked. The Native look keeps the page in `home.rs`.

use super::home::{contact, resume_label, status_text, HomeModel, Quick, SessionKind};
use super::{devices::DevicesModel, Action, Desc, Hit, Page, Role};
use crate::{
    fluent::{self, rectf, round_rect, text, Align, ButtonKind, Canvas, Font, RectF},
    flyout, timeline,
    tokens::SPACE,
    widgets,
};

/// A full conversation, for the layout tests.
#[cfg(test)]
pub const LINE_ROWS: usize = 12;

/// Whether Home is the combined screen: the Relay look. With no phone paired it shows the same stage with the
/// wire open and Pair a phone where Pause is.
pub fn applies(m: &HomeModel) -> bool {
    m.relay
}

/// The card the head draws while nothing is paired.
fn unpaired() -> super::home::PhoneCard {
    super::home::PhoneCard {
        name: "No phone yet".to_owned(),
        fingerprint: String::new(),
        connected: false,
        last_seen: None,
        path: super::home::Path::Network,
        changed: false,
        link: None,
        here: false,
        own_vpn: false,
        id: None,
        battery: None,
    }
}

const PAIR: u32 = 1;

const RESUME: u32 = 2;
const SEND: u32 = 10;
const CLIP: u32 = 11;
const MESSAGE: u32 = 12;
const MORE: u32 = 13;
const DOCK: u32 = 70;
/// Open and Show in folder are keyed by the entry, so a row that arrives between press and release cannot
/// change which file a click means.
const OPEN: u32 = 0x4000_0000;
const FOLDER: u32 = 0x5000_0000;
const COPY: u32 = 0x6000_0000;
const KEY: u32 = 0x0FFF_FFFF;

/// The start actions, in the dock's order.
const DOCKED: [Quick; 5] = [
    Quick::Screen,
    Quick::Camera,
    Quick::PhoneAudio,
    Quick::PcAudio,
    Quick::Control,
];

/// The device bar, the start bar and the send box are one height, so what stands side by side lines up (logical px).
const BAR: f32 = 64.0;
const GAP: f32 = SPACE[2];
/// From the edge of a pane to what is in it.
const INSET: f32 = SPACE[3];
pub(crate) const BUTTON_H: f32 = 32.0;
/// Start tiles grow with their bar up to this width, then stay together in its middle.
const TILE_MAX: f32 = 96.0;

/// Recent's heading, above its rows.
const HEADING: f32 = 48.0;
/// The narrowest page that holds the conversation beside the stage (logical px).
pub const TWO_FROM: f32 = 752.0;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Day(String),
    Entry(usize),
}

struct Parts {
    head: RectF,
    /// Empty while there is nothing to do.
    act: RectF,
    /// The phone's details, at the head's end.
    more: RectF,
    stage: RectF,
    dock: RectF,
    cells: [RectF; 5],
    composer: RectF,
    /// In the composer, left to right: files, the message being typed, the clipboard, send.
    attach: RectF,
    field: RectF,
    clip: RectF,
    send: RectF,
    /// The conversation's card; none in a narrow window (History holds it all).
    line: Option<RectF>,
    /// Its rows, top to bottom, with the Open and Show in folder buttons of the ones that have a file.
    rows: Vec<(RectF, Row, Option<[RectF; 2]>)>,
}

/// Whether a page `w` pixels wide holds Recent beside the drawing.
pub fn two_columns(w: f32, s: f32) -> bool {
    w >= TWO_FROM * s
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
    let top = (bar.top + bar.bottom - BUTTON_H * s) / 2.0;
    rectf(
        bar.left + INSET * s,
        top,
        bar.right - INSET * s,
        top + BUTTON_H * s,
    )
}

fn parts(r: RectF, s: f32, m: &HomeModel) -> Parts {
    let (gap, bar) = (GAP * s, BAR * s);
    let head = rectf(r.left, r.top, r.right, r.top + bar);
    let top = head.bottom + gap;
    let two = two_columns(r.right - r.left, s);
    let (stage, dock, composer, line) = if two {
        let a = ((r.left + r.right - gap) / 2.0).round();
        let (b, foot) = (a + gap, r.bottom - bar);
        (
            rectf(r.left, top, a, foot - gap),
            rectf(r.left, foot, a, r.bottom),
            rectf(b, foot, r.right, r.bottom),
            Some(rectf(b, top, r.right, foot - gap)),
        )
    } else {
        let composer = rectf(r.left, r.bottom - bar, r.right, r.bottom);
        let foot = composer.top - gap;
        let dock = rectf(r.left, foot - bar, r.right, foot);
        let stage = rectf(r.left, top, r.right, (dock.top - gap).max(top));
        (stage, dock, composer, None)
    };
    // The head carries a word only where there is something to do: pair a phone, or start again.
    let act_w = if m.phone.is_none() {
        136.0
    } else if m.paused || m.error.is_some() {
        88.0
    } else {
        0.0
    } * s;
    let mut act = button_strip(head, s);
    act.left = act.right - act_w;
    let mut more = button_strip(head, s);
    if act_w > 0.0 {
        more.right = act.left - SPACE[1] * s;
    }
    more.left = more.right - BUTTON_H * s;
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
        act,
        more,
        stage,
        dock,
        cells: row_of(grow(dock, SPACE[0] * s), SPACE[0] * s, TILE_MAX * s),
        composer,
        attach,
        field,
        clip,
        send,
        line,
        rows: line.map_or_else(Vec::new, |l| conversation(l, s, m)),
    }
}

fn grow(r: RectF, d: f32) -> RectF {
    rectf(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

/// The rows that fit in the conversation's card, newest at the bottom.
fn conversation(card: RectF, s: f32, m: &HomeModel) -> Vec<(RectF, Row, Option<[RectF; 2]>)> {
    use super::timeline::{day_label, local_day};
    let inner = rectf(
        card.left + INSET * s,
        card.top + HEADING * s,
        card.right - INSET * s,
        card.bottom - INSET * s,
    );
    let today = local_day(m.now, m.tz);
    // Newest first, as they are placed from the bottom up.
    let mut list: Vec<Row> = Vec::new();
    for (k, e) in m.recent.iter().enumerate() {
        list.push(Row::Entry(k));
        let day = local_day(e.at, m.tz);
        if m.recent
            .get(k + 1)
            .is_none_or(|n| local_day(n.at, m.tz) != day)
        {
            list.push(Row::Day(day_label(day, today)));
        }
    }
    let width = ((inner.right - inner.left) * 0.82).min(420.0 * s).floor();
    let mut out = Vec::new();
    let mut bottom = inner.bottom;
    for row in list {
        let (h, left, right, file) = match &row {
            Row::Day(_) => (16.0, inner.left, inner.right, false),
            Row::Entry(k) => {
                let e = &m.recent[*k];
                let (left, right) = if e.dir == timeline::Dir::ToPhone {
                    (inner.right - width, inner.right)
                } else {
                    (inner.left, inner.left + width)
                };
                let buttons = e.path.is_some() || e.said.is_some();
                (if buttons { 100.0 } else { 60.0 }, left, right, buttons)
            }
        };
        let top = bottom - h * s;
        if top < inner.top {
            break;
        }
        let r = rectf(left, top, right, bottom);
        let acts = file.then(|| {
            let (x, y) = (r.left + SPACE[2] * s, r.bottom - (SPACE[2] + BUTTON_H) * s);
            let open = rectf(x, y, x + 72.0 * s, y + BUTTON_H * s);
            let x = open.right + SPACE[1] * s;
            [open, rectf(x, y, x + 120.0 * s, open.bottom)]
        });
        out.push((r, row, acts));
        bottom = top - SPACE[1] * s;
    }
    out.reverse();
    // While it does not fill the card it reads from the top.
    let lift = out.first().map_or(0.0, |(r, _, _)| r.top - inner.top);
    for (r, _, acts) in &mut out {
        *r = rectf(r.left, r.top - lift, r.right, r.bottom - lift);
        for a in acts.iter_mut().flatten() {
            *a = rectf(a.left, a.top - lift, a.right, a.bottom - lift);
        }
    }
    out
}

/// What a dock cell does now: a running session stops, anything else starts or cancels its request.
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

/// Where the message is typed; nowhere while no phone is paired.
pub fn field(r: RectF, s: f32, m: &HomeModel) -> Option<RectF> {
    m.phone.as_ref().map(|_| parts(r, s, m).field)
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
pub fn over_field(c: &Canvas, r: RectF, m: &HomeModel) {
    if m.phone.is_some() {
        clip_mark(c, parts(r, c.s, m).clip, m);
    }
}

pub fn layout(r: RectF, s: f32, m: &HomeModel) -> Vec<Hit> {
    let p = parts(r, s, m);
    let mut hits = Vec::new();
    if m.phone.is_none() {
        hits.push(Hit { id: PAIR, r: p.act });
    } else if m.paused || m.error.is_some() {
        hits.push(Hit {
            id: RESUME,
            r: p.act,
        });
    }
    if m.phone.is_some() {
        hits.push(Hit {
            id: MORE,
            r: p.more,
        });
    }
    for (k, r) in p.cells.iter().enumerate() {
        hits.push(Hit {
            id: DOCK + k as u32,
            r: *r,
        });
    }
    for (id, r) in [(SEND, p.attach), (CLIP, p.clip), (MESSAGE, p.send)] {
        hits.push(Hit { id, r });
    }
    for (_, row, acts) in &p.rows {
        if let (Row::Entry(k), Some([open, folder])) = (row, acts) {
            let e = &m.recent[*k];
            let key = super::timeline::entry_key(e) & KEY;
            if e.path.is_none() {
                hits.push(Hit {
                    id: COPY | key,
                    r: *open,
                });
                continue;
            }
            hits.push(Hit {
                id: OPEN | key,
                r: *open,
            });
            hits.push(Hit {
                id: FOLDER | key,
                r: *folder,
            });
        }
    }
    hits
}

/// The entry an Open or Show in folder hit means.
fn entry(m: &HomeModel, id: u32) -> Option<&timeline::Entry> {
    m.recent
        .iter()
        .find(|e| super::timeline::entry_key(e) & KEY == id & KEY)
}

fn control(id: u32, m: &HomeModel) -> Option<(Desc, Action)> {
    let d = |name: &str| Desc::new(name, Role::Button);
    let (desc, action) = match id {
        PAIR => (
            d(crate::strings::PAIR_DEVICE).hint("Shows a code to scan with the phone"),
            Action::Flyout(flyout::Action::Pair),
        ),
        RESUME => {
            let (title, action) = if m.error.is_some() {
                ("Restart", Action::Restart)
            } else {
                ("Resume", Action::Resume)
            };
            (
                d(&format!("{} Relay", resume_label(m)))
                    .title(title)
                    .hint("Turns connections back on, or restarts Relay after an error"),
                action,
            )
        }
        SEND => (
            d("Send files")
                .hint("Pick files to send to the phone")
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
                .hint("Opens the Devices page")
                .icon_only(),
            Action::Go(Page::Devices),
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
            let (title, hint, keys) = match q {
                Quick::Screen => (
                    Quick::Screen.label(),
                    "Shows or closes the phone screen; cancels a pending request",
                    "",
                ),
                Quick::Camera => (
                    Quick::Camera.label(),
                    "Starts or stops using the phone as a webcam",
                    "",
                ),
                Quick::PhoneAudio => (
                    Quick::PhoneAudio.label(),
                    "Plays the phone's sound on this PC, or stops it",
                    "",
                ),
                Quick::PcAudio => (
                    Quick::PcAudio.label(),
                    "Plays this PC's sound on the phone, or stops it",
                    "",
                ),
                _ => (
                    Quick::Control.label(),
                    "Drive the phone with this mouse and keyboard, or stop",
                    "Ctrl+Alt+P",
                ),
            };
            let desc = d(&format!("{} {}", state_word(q, m), q.label()))
                .title(title)
                .hint(hint)
                .keys(keys);
            // Nothing to stop and nothing to start: the cell stays, off, and says why.
            match start_action(q, m) {
                Some(a) => (desc, a),
                None => (desc.off(q.why_off(m)), q.action()),
            }
        }
        id if id & !KEY == COPY => {
            let said = entry(m, id)?.said.as_deref()?;
            (
                d("Copy the text")
                    .title("Copy")
                    .hint("Puts this text on this PC's clipboard"),
                Action::CopyText(said.to_owned()),
            )
        }
        id => {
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
    let first = m.default.filter(|&i| i < m.devices.len()).unwrap_or(0);
    let mut order: Vec<usize> = (0..m.devices.len()).collect();
    order.sort_by_key(|&i| i != first);
    let at = |k: usize| r.top + k as f32 * (SIDE_PHONE + SPACE[0]) * s;
    let rows: Vec<(RectF, usize)> = order
        .into_iter()
        .take(SIDE_PHONES)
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
        // Only the phone Home describes has a known state here.
        let state = match &m.home.phone {
            Some(p) if p.name == *name && p.connected => "Connected",
            Some(p) if p.name == *name => "Not connected",
            _ => "Paired",
        };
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
            text(c, Font::Caption, state, line, pal.text2, Align::Left);
        });
    }
    crate::widgets::draw_nav_item(c, pair, fluent::glyph::ADD, "Pair a phone", false);
    let rule = rectf(
        r.left + 8.0 * s,
        r.bottom - 1.0 * s,
        r.right - 8.0 * s,
        r.bottom,
    );
    round_rect(c, &rule, Some((pal.stroke, 1.0)), None, 0.0, false);
}

/// What the drawn phone says: a title, a line under it (broken where it wraps best) and the progress of what is passing.
fn screen_words(m: &HomeModel) -> (String, &'static str, Option<f32>) {
    let say = |title: &str, line| (title.to_owned(), line, None);
    if m.error.is_some() {
        return say("Stopped", "Restart Relay to go on");
    }
    if m.paused {
        return say("Paused", "Nothing moves\nuntil you resume");
    }
    let Some(phone) = &m.phone else {
        return say("No phone yet", "Pair one to begin");
    };
    if !phone.connected {
        return say("Out of reach", "Files wait for it");
    }
    if let Some(p) = m.passing {
        let word = if p.way == crate::contact_line::Way::Sending {
            "Sending"
        } else {
            "Receiving"
        };
        let percent = (p.progress * 100.0).round() as i32;
        return (format!("{word} {percent}%"), "", Some(p.progress));
    }
    if DOCKED.iter().any(|q| q.waiting(m)) {
        return say("Asking", "Answer on your phone");
    }
    if let Some((_, name)) = m.elsewhere.first() {
        return (
            format!("On {name}"),
            "A share is running\nwith that phone",
            None,
        );
    }
    if m.sessions
        .iter()
        .any(|x| x.kind == SessionKind::PhoneAudio && x.live)
    {
        return say("Playing", "Its sound comes\nout of this PC");
    }
    say("Ready", "Drop files here,\nor press Ctrl+V")
}

pub fn draw(c: &mut Canvas, r: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let placeholder = unpaired();
    let card = m.phone.as_ref().unwrap_or(&placeholder);
    let p = parts(r, s, m);
    for pane in [p.head, p.dock, p.composer].iter().chain(&p.line) {
        round_rect(
            c,
            pane,
            Some((pal.card, 1.0)),
            Some(pal.stroke),
            fluent::pane_radius(c),
            false,
        );
    }

    // The device: its name, then its state with a filled or hollow dot.
    let (x, top) = (p.head.left + INSET * s, p.head.top);
    let icon = rectf(x, top + 16.0 * s, x + 32.0 * s, top + 48.0 * s);
    let radius = if pal.relay {
        fluent::pill(&icon)
    } else {
        fluent::row_radius(c)
    };
    round_rect(c, &icon, Some((pal.primary, 0.10)), None, radius, false);
    fluent::icon_sized(c, Font::IconLarge, fluent::glyph::PHONE, icon, pal.primary);
    let end = if m.phone.is_some() {
        p.more.left
    } else {
        p.act.left
    };
    let (x, end) = (icon.right + SPACE[2] * s, end - SPACE[2] * s);
    let name = rectf(x, top + 8.0 * s, end, top + 36.0 * s);
    text(c, Font::Title, &card.name, name, pal.text, Align::Left);
    let dot = rectf(x + 1.0 * s, top + 42.0 * s, x + 9.0 * s, top + 50.0 * s);
    let live = card.connected && !m.paused;
    round_rect(
        c,
        &dot,
        live.then_some((pal.primary, 1.0)),
        Some(if live { pal.primary } else { pal.text2 }),
        fluent::pill(&dot),
        false,
    );
    let status = match &m.error {
        Some(e) => format!("Relay stopped: {e}"),
        None if m.phone.is_none() => "Pair it to begin".to_owned(),
        None => status_text(card, m.now, m.paused),
    };
    let line = rectf(x + 16.0 * s, top + 36.0 * s, end, top + 56.0 * s);
    text(c, Font::Body, &status, line, pal.text2, Align::Left);
    if m.phone.is_none() {
        fluent::button(c, p.act, crate::strings::PAIR_DEVICE, true);
    } else if m.paused || m.error.is_some() {
        fluent::button(c, p.act, resume_label(m), true);
    }
    if m.phone.is_some() {
        fluent::button_of(c, p.more, Some(fluent::glyph::MORE), "", ButtonKind::Plain);
    }

    stage(c, p.stage, m);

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

    // The conversation.
    if let Some(card) = p.line {
        let (l, r) = (card.left + INSET * s, card.right - INSET * s);
        let title = rectf(l, card.top + 13.0 * s, r, card.top + 35.0 * s);
        text(c, Font::Subtitle, "Recent", title, pal.text, Align::Left);
        if p.rows.is_empty() {
            widgets::empty_pane(
                c,
                rectf(l, card.top + HEADING * s, r, card.bottom - INSET * s),
                fluent::glyph::CLOCK,
                "Nothing has moved yet",
                "What you send or receive shows up here.",
            );
        }
        for (r, row, acts) in &p.rows {
            bubble(c, *r, row, *acts, m);
        }
    }

    let kind = if Quick::SendFile.enabled(m) {
        ButtonKind::Plain
    } else {
        ButtonKind::Off
    };
    fluent::button_of(c, p.attach, Some(fluent::glyph::ADD), "", kind);
    if m.phone.is_some() {
        crate::search_box::draw_resting(c, p.field, &format!("Message {}", card.name));
    }
    clip_mark(c, p.clip, m);
    let kind = if can_send_text(m) {
        ButtonKind::Accent
    } else {
        ButtonKind::Off
    };
    fluent::button_of(c, p.send, Some(fluent::glyph::SEND), "", kind);
}

/// The two devices on the stage, the wire between them, and where their words go.
#[derive(Clone, Copy, Debug)]
struct Drawing {
    /// The phone stands above this PC with the words on its screen; else both lie side by side over the words.
    tall: bool,
    phone: RectF,
    pc: RectF,
    wire: RectF,
    title: RectF,
    line: RectF,
    /// The progress bar while a file passes (there is no line then).
    bar: RectF,
}

/// The shortest stage whose standing phone is wide enough for its words (logical px).
const TALL_FROM: f32 = 400.0;
/// The drawn phone's corners.
const PHONE_ROUND: f32 = 28.0;

/// The drawing in the middle of the stage, on whole pixels.
fn drawing(stage: RectF, s: f32) -> Drawing {
    let gap = SPACE[1] * s;
    let (w, h) = (stage.right - stage.left, stage.bottom - stage.top);
    let cx = ((stage.left + stage.right) / 2.0).round();
    let from = |high: f32| ((stage.top + stage.bottom - high) / 2.0).round();
    let thin = (3.0 * s).round();
    let bar = |y: f32| rectf(cx - 60.0 * s, y, cx + 60.0 * s, y + 4.0 * s);
    if h >= TALL_FROM * s {
        let (pc, wire) = (48.0 * s, 32.0 * s);
        let ph = (h - 24.0 * s - pc - wire - 2.0 * gap)
            .min(360.0 * s)
            .round();
        let half = (ph * 0.27).round();
        let y = from(ph + wire + pc + 2.0 * gap);
        let phone = rectf(cx - half, y, cx + half, y + ph);
        let mid = y + ph / 2.0;
        let (x, y) = (cx - (thin / 2.0).floor(), phone.bottom + gap);
        let wire = rectf(x, y, x + thin, y + wire);
        let y = wire.bottom + gap;
        let words = |pad: f32, a: f32, b: f32| {
            rectf(
                phone.left + pad * s,
                mid + a * s,
                phone.right - pad * s,
                mid + b * s,
            )
        };
        return Drawing {
            tall: true,
            phone,
            pc: rectf(cx - pc / 2.0, y, cx + pc / 2.0, y + pc),
            wire,
            title: words(12.0, -30.0, -8.0),
            line: words(12.0, -4.0, 30.0),
            bar: bar(mid + 2.0 * s),
        };
    }
    let (d, wire) = (if h < 160.0 * s { 56.0 } else { 72.0 } * s, 72.0 * s);
    let y = from(d + 58.0 * s);
    let half = (d + gap + wire / 2.0).min(w / 2.0);
    let pc = rectf(cx - half, y, cx - half + d, y + d);
    let phone = rectf(cx + half - d, y, cx + half, y + d);
    let thread = (y + d / 2.0 - thin / 2.0).round();
    let words = |a: f32, b: f32| rectf(stage.left, y + d + a * s, stage.right, y + d + b * s);
    Drawing {
        tall: false,
        phone,
        pc,
        wire: rectf(pc.right + gap, thread, phone.left - gap, thread + thin),
        title: words(16.0, 38.0),
        line: words(42.0, 58.0),
        bar: bar(y + d + 48.0 * s),
    }
}

/// This PC, the wire and the phone, with what is happening in words.
fn stage(c: &mut Canvas, area: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let d = drawing(area, s);
    // A page this small does not happen in a window (`MIN_H`), only while it is being made.
    if area.bottom - area.top < 120.0 * s {
        return;
    }
    let device = |c: &Canvas, r: RectF, glyph: char| {
        let fill = Some((pal.card, 1.0));
        let radius = if pal.relay {
            fluent::pill(&r)
        } else {
            fluent::row_radius(c)
        };
        round_rect(c, &r, fill, Some(pal.stroke), radius, false);
        fluent::icon_sized(c, Font::IconLarge, glyph, r, pal.primary);
    };
    device(c, d.pc, '\u{E7F8}');
    if d.tall {
        // Glass like every pane; without it an outline, so the drawing never outweighs the actions.
        if pal.frost.is_some() {
            fluent::pane(c, &d.phone, PHONE_ROUND * s);
        } else {
            fluent::outline(c, &d.phone, PHONE_ROUND * s, pal.text, 0.35, 1.5 * s);
        }
    } else {
        device(c, d.phone, fluent::glyph::PHONE);
    }
    wire(
        c,
        d.wire,
        contact(m).wire == crate::contact_line::Wire::Closed,
    );
    let (title, line, progress) = screen_words(m);
    // "Sending 42%" counts up: tabular figures keep it still.
    fluent::text_figures(c, Font::Subtitle, &title, d.title, pal.text, Align::Center);
    let line = if d.tall {
        line.to_owned()
    } else {
        line.replace('\n', " ")
    };
    fluent::text_wrapped(c, Font::Caption, &line, d.line, pal.text2, Align::Center);
    if let Some(at) = progress {
        let done = d.bar.left + (d.bar.right - d.bar.left) * at.clamp(0.0, 1.0);
        for (right, ink) in [(d.bar.right, pal.stroke), (done, pal.primary)] {
            let r = rectf(d.bar.left, d.bar.top, right, d.bar.bottom);
            round_rect(c, &r, Some((ink, 1.0)), None, fluent::pill(&d.bar), false);
        }
    }
}

/// The wire along the longer side of `r`: whole while the devices are connected, else cut into 6 px pieces.
fn wire(c: &Canvas, r: RectF, whole: bool) {
    let (s, pal) = (c.s, c.p);
    let round = fluent::pill(&r);
    if whole {
        return round_rect(c, &r, Some((pal.primary, 1.0)), None, round, false);
    }
    let (w, h, bit) = (r.right - r.left, r.bottom - r.top, 6.0 * s);
    let n = ((w.max(h) + bit) / (2.0 * bit)).floor();
    let start = (w.max(h) - (2.0 * n - 1.0) * bit) / 2.0;
    for k in 0..n as i32 {
        let a = start + k as f32 * 2.0 * bit;
        let piece = if w > h {
            rectf(r.left + a, r.top, r.left + a + bit, r.bottom)
        } else {
            rectf(r.left, r.top + a, r.right, r.top + a + bit)
        };
        round_rect(c, &piece, Some((pal.text2, 1.0)), None, round, false);
    }
}

/// A kept text is its own title, on one line; else what passed, in words.
fn bubble_title(e: &timeline::Entry) -> String {
    e.said.as_deref().map_or_else(
        || timeline::summary(e),
        |t| {
            let words: Vec<&str> = t.split_whitespace().take(40).collect();
            words.join(" ")
        },
    )
}

/// The title of the bubble a button stands in, if the bubble cuts it off.
pub fn bubble_cut(hit: &Hit, r: RectF, s: f32, m: &HomeModel) -> Option<String> {
    parts(r, s, m).rows.iter().find_map(|(bubble, row, acts)| {
        let (Row::Entry(k), Some(acts)) = (row, acts) else {
            return None;
        };
        if !acts.contains(&hit.r) {
            return None;
        }
        // A kept text is the message itself, not a name: no card spreads it out.
        let e = &m.recent[*k];
        e.path.as_ref()?;
        let name = bubble_title(e);
        let width = fluent::line_layout(Font::BodyStrong, s, &name)?.width();
        (width > bubble.right - bubble.left - 2.0 * SPACE[2] * s + 0.5).then_some(name)
    })
}

/// One row of the conversation: a day, or a message (theirs left, yours right).
fn bubble(c: &mut Canvas, r: RectF, row: &Row, acts: Option<[RectF; 2]>, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let k = match row {
        Row::Day(label) => return text(c, Font::Caption, label, r, pal.text2, Align::Center),
        Row::Entry(k) => *k,
    };
    let e = &m.recent[k];
    let mine = e.dir == timeline::Dir::ToPhone;
    let (fill, stroke) = if mine {
        (Some((pal.primary, 0.12)), None)
    } else {
        (None, Some(pal.stroke))
    };
    round_rect(c, &r, fill, stroke, fluent::row_radius(c), false);
    let (left, right) = (r.left + SPACE[2] * s, r.right - SPACE[2] * s);
    let title = rectf(left, r.top + 12.0 * s, right, r.top + 32.0 * s);
    let name = bubble_title(e);
    text(c, Font::BodyStrong, &name, title, pal.text, Align::Left);
    let word = if mine { "Sent" } else { "Received" };
    let meta = format!("{word}, {}", super::timeline::clock(e.at, m.tz));
    let below = rectf(left, title.bottom, right, title.bottom + 16.0 * s);
    text(c, Font::Caption, &meta, below, pal.text2, Align::Left);
    if let Some([open, folder]) = acts {
        // On a sent bubble's tint the usual fill vanishes in the dark: a button is lighter than what it sits on.
        if mine {
            c.p.control = fluent::mix(pal.control, 0xFFFFFF, 0.10);
        }
        if e.path.is_none() {
            fluent::button(c, open, "Copy", false);
        } else {
            fluent::button(c, open, "Open", false);
            fluent::button(c, folder, "Show in folder", false);
        }
        c.p = pal;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &RectF, b: &RectF) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    /// Home's page in a window `w` by `h` (logical) at scale `s`, from the window's own frame.
    fn content(w: f32, h: f32, s: f32) -> RectF {
        crate::main_window::relay_page(w, h, s)
    }

    /// The states Home can be in, by name. The model for tests has every action available.
    fn states() -> Vec<(&'static str, HomeModel)> {
        let mut on = crate::review_samples::main_model().home;
        on.relay = true;
        let (mut fresh, mut empty, mut files, mut paused, mut away) =
            (on.clone(), on.clone(), on.clone(), on.clone(), on.clone());
        fresh.phone = None;
        fresh.recent.clear();
        empty.recent.clear();
        files.recent = files
            .recent
            .iter()
            .cloned()
            .cycle()
            .take(LINE_ROWS)
            .collect();
        for e in &mut files.recent {
            e.path = e.name.clone();
        }
        paused.paused = true;
        if let Some(p) = away.phone.as_mut() {
            p.connected = false;
        }
        vec![
            ("on", on),
            ("no phone", fresh),
            ("empty", empty),
            ("files", files),
            ("paused", paused),
            ("away", away),
        ]
    }

    const WINDOWS: [(f32, f32); 7] = [
        (640.0, 480.0),
        (867.0, 700.0),
        (868.0, 700.0),
        (980.0, 480.0),
        (998.0, 700.0),
        (1000.0, 1000.0),
        (1920.0, 1040.0),
    ];

    /// `f` for every state in every window at every scale, with the case's name.
    fn everywhere(f: impl Fn(&str, &HomeModel, RectF, f32)) {
        for (name, m) in states() {
            for (w, h) in WINDOWS {
                for s in [1.0, 1.25, 1.5] {
                    f(&format!("{name}, {w}x{h}@{s}"), &m, content(w, h, s), s);
                }
            }
        }
    }

    /// Two lengths in pixels are the same but for rounding to a whole one.
    fn near(got: f32, want: f32) -> bool {
        (got - want).abs() <= 1.01
    }

    #[test]
    fn home_is_an_even_grid() {
        let m = &states()[0].1;
        let p = parts(content(1000.0, 700.0, 1.0), 1.0, m);
        assert_eq!(p.head, rectf(216.0, 40.0, 988.0, 104.0));
        assert_eq!(p.stage, rectf(216.0, 116.0, 596.0, 612.0));
        assert_eq!(p.line, Some(rectf(608.0, 116.0, 988.0, 612.0)));
        assert_eq!(p.dock, rectf(216.0, 624.0, 596.0, 688.0));
        assert_eq!(p.composer, rectf(608.0, 624.0, 988.0, 688.0));
        everywhere(|at, m, r, s| {
            let p = parts(r, s, m);
            let gap = 12.0 * s;
            assert_eq!(
                (p.head.left, p.head.top, p.head.right),
                (r.left, r.top, r.right),
                "{at}"
            );
            for bar in [p.head, p.dock, p.composer] {
                assert!(
                    near(bar.bottom - bar.top, 64.0 * s),
                    "{at}: a bar of another height"
                );
            }
            assert!(near(p.stage.top - p.head.bottom, gap), "{at}");
            assert!(near(p.dock.top - p.stage.bottom, gap), "{at}");
            assert_eq!(
                (p.stage.left, p.stage.right),
                (p.dock.left, p.dock.right),
                "{at}"
            );
            assert_eq!(
                (p.composer.bottom, p.composer.right),
                (r.bottom, r.right),
                "{at}"
            );
            match p.line {
                Some(line) => {
                    assert_eq!(
                        (line.top, line.bottom),
                        (p.stage.top, p.stage.bottom),
                        "{at}"
                    );
                    assert_eq!(
                        (line.left, line.right),
                        (p.composer.left, p.composer.right),
                        "{at}"
                    );
                    assert_eq!(
                        (p.dock.top, p.dock.bottom),
                        (p.composer.top, p.composer.bottom),
                        "{at}"
                    );
                    let wide = |r: RectF| r.right - r.left;
                    assert!(near(wide(p.stage), wide(line)), "{at}: uneven columns");
                    assert!(near(line.left - p.stage.right, gap), "{at}");
                }
                None => {
                    assert_eq!(
                        (p.composer.left, p.dock.left, p.dock.right),
                        (r.left, r.left, r.right),
                        "{at}"
                    );
                    assert!(near(p.composer.top - p.dock.bottom, gap), "{at}");
                }
            }
        });
    }

    /// Owner, 2026-12-24: the head carries a word only where there is something to do; Pause is in the tray menu and
    /// Settings.
    #[test]
    fn home_has_no_pause_button_and_the_menu_ends_the_head() {
        everywhere(|at, m, r, s| {
            let p = parts(r, s, m);
            let hits = layout(r, s, m);
            let on_head = |h: &&Hit| h.r.top >= p.head.top && h.r.bottom <= p.head.bottom;
            if m.phone.is_some() && !m.paused && m.error.is_none() {
                assert!(near(p.head.right - p.more.right, 16.0 * s), "{at}");
                assert_eq!(
                    hits.iter()
                        .filter(on_head)
                        .map(|h| h.id)
                        .collect::<Vec<_>>(),
                    [MORE],
                    "{at}"
                );
            }
        });
    }

    #[test]
    fn every_button_on_home_is_a_standard_one_and_sits_even_in_its_bar() {
        everywhere(|at, m, r, s| {
            let p = parts(r, s, m);
            let folders = p.rows.iter().filter_map(|(_, _, acts)| *acts).flatten();
            let act = (p.act.right > p.act.left).then_some(p.act);
            for b in [p.attach, p.clip, p.send]
                .into_iter()
                .chain(act)
                .chain(folders)
            {
                assert!(near(b.bottom - b.top, 32.0 * s), "{at}: {b:?}");
            }
            let end = act.unwrap_or(p.more);
            assert!(
                m.phone.is_none() && act.is_none() || near(p.head.right - end.right, 16.0 * s),
                "{at}"
            );
            for (bar, b) in [
                (p.head, end),
                (p.composer, p.attach),
                (p.composer, p.field),
                (p.composer, p.clip),
                (p.composer, p.send),
            ] {
                assert!(
                    near(b.top - bar.top, bar.bottom - b.bottom),
                    "{at}: off the middle"
                );
            }
            for b in [p.attach, p.clip, p.send] {
                assert!(near(b.right - b.left, 32.0 * s), "{at}: a square button");
            }
            // `+`, the message with the clipboard at its end, send: one button each side, equal gaps.
            for (a, b) in [(p.attach, p.field), (p.clip, p.send)] {
                assert!(near(b.left - a.right, 8.0 * s), "{at}: {a:?} {b:?}");
            }
            assert!(
                near(p.clip.left, p.field.right),
                "{at}: the clipboard is apart from the message"
            );
            assert!(
                near(
                    p.attach.left - p.composer.left,
                    p.composer.right - p.send.right
                ),
                "{at}: the composer is off centre"
            );
            assert!(
                p.field.right - p.field.left >= 160.0 * s,
                "{at}: room to type"
            );
        });
    }

    #[test]
    fn a_message_is_typed_only_with_a_phone_to_get_it() {
        let states = states();
        let (on, fresh) = (&states[0].1, &states[1].1);
        let r = content(1000.0, 700.0, 1.0);
        assert_eq!(field(r, 1.0, on), Some(parts(r, 1.0, on).field));
        assert_eq!(field(r, 1.0, fresh), None);
        let send = |m: &HomeModel| {
            layout(r, 1.0, m)
                .iter()
                .find(|h| h.id == MESSAGE)
                .and_then(|h| click(h, m))
        };
        assert_eq!(send(on), Some(Action::SendDraft));
        assert_eq!(send(fresh), None);
        let mut paused = on.clone();
        paused.paused = true;
        assert_eq!(send(&paused), None, "nothing leaves while paused");
    }

    #[test]
    fn the_start_tiles_are_even() {
        everywhere(|at, m, r, s| {
            let p = parts(r, s, m);
            let wide = p.cells[0].right - p.cells[0].left;
            assert!(wide <= 96.0 * s, "{at}: {wide}");
            for c in &p.cells {
                assert_eq!(c.right - c.left, wide, "{at}");
                assert!(
                    near(c.top - p.dock.top, 4.0 * s) && near(p.dock.bottom - c.bottom, 4.0 * s),
                    "{at}"
                );
            }
            for two in p.cells.windows(2) {
                assert!(near(two[1].left - two[0].right, 4.0 * s), "{at}");
            }
            let (l, r) = (
                p.cells[0].left - p.dock.left,
                p.dock.right - p.cells[4].right,
            );
            assert!(
                near(l, r) && l >= 4.0 * s - 0.05,
                "{at}: {l} and {r} beside the tiles"
            );
        });
    }

    #[test]
    fn recent_has_one_inset_and_shows_the_newest() {
        everywhere(|at, m, r, s| {
            let p = parts(r, s, m);
            let Some(line) = p.line else {
                return assert!(p.rows.is_empty(), "{at}");
            };
            let inset = 16.0 * s;
            for (r, row, acts) in &p.rows {
                assert!(
                    r.top >= line.top + 48.0 * s - 0.05 && r.bottom <= line.bottom - inset + 0.05,
                    "{at}: a row leaves the pane"
                );
                if let Row::Entry(k) = row {
                    let mine = m.recent[*k].dir == timeline::Dir::ToPhone;
                    let side = if mine {
                        line.right - r.right
                    } else {
                        r.left - line.left
                    };
                    assert!(near(side, inset), "{at}: {side}");
                }
                for b in acts.iter().flatten() {
                    assert!(
                        near(r.bottom - b.bottom, 12.0 * s) && b.right <= r.right - 12.0 * s + 0.05,
                        "{at}"
                    );
                }
            }
            for two in p.rows.windows(2) {
                assert!(
                    near(two[1].0.top - two[0].0.bottom, 8.0 * s),
                    "{at}: uneven rows"
                );
            }
            if !m.recent.is_empty() {
                assert!(
                    matches!(p.rows.last(), Some((_, Row::Entry(0), _))),
                    "{at}: the newest entry is not at the end"
                );
            }
        });
    }

    #[test]
    fn with_no_phone_the_one_thing_to_do_is_pair() {
        let mut m = crate::review_samples::main_model().home;
        m.relay = true;
        m.phone = None;
        m.recent.clear();
        for (w, h) in [(640.0, 480.0), (1000.0, 700.0)] {
            let r = content(w, h, 1.0);
            let mut hits = layout(r, 1.0, &m);
            // The dock and Send stay, off, to say why.
            let off =
                |h: &Hit| describe(h, &m).is_some_and(|d| d.off == Some("Pair a phone first"));
            assert_eq!(hits.iter().filter(|h| off(h)).count(), 8, "{w}x{h}");
            assert!(hits
                .iter()
                .filter(|h| off(h))
                .all(|h| click(h, &m).is_none()));
            hits.retain(|h| !off(h));
            assert_eq!(
                hits.len(),
                1,
                "{w}x{h}: only Pair is live, not the dock or Send"
            );
            assert_eq!(
                click(&hits[0], &m),
                Some(Action::Flyout(flyout::Action::Pair))
            );
            assert_eq!(
                describe(&hits[0], &m).map(|d| d.name),
                Some(crate::strings::PAIR_DEVICE.to_owned())
            );
        }
    }

    #[test]
    fn a_phone_in_the_side_bar_opens_its_conversation_and_the_bar_its_details() {
        let m = &states()[0].1;
        let r = content(1000.0, 700.0, 1.0);
        let more = layout(r, 1.0, m)
            .iter()
            .find(|h| h.id == MORE)
            .and_then(|h| click(h, m));
        assert_eq!(more, Some(Action::Go(Page::Devices)));
        let devices = crate::review_samples::main_model().devices;
        let side = side_layout(rectf(0.0, 0.0, 224.0, 200.0), 1.0, &devices);
        assert!(matches!(
            side_click(&side[0], &devices),
            Some(Action::OpenPhone(_))
        ));
    }

    #[test]
    fn a_kept_text_shows_itself_with_a_copy_button() {
        let mut m = states()[0].1.clone();
        m.recent = vec![crate::timeline::clip_text_entry(
            "Pixel 8",
            timeline::Dir::ToPhone,
            "meet at five",
            false,
        )
        .saying("meet at five")];
        let r = content(1000.0, 700.0, 1.0);
        let done: Vec<Action> = layout(r, 1.0, &m)
            .iter()
            .filter(|h| h.id >= OPEN)
            .filter_map(|h| click(h, &m))
            .collect();
        assert_eq!(done, [Action::CopyText("meet at five".into())]);
    }

    #[test]
    fn every_hit_is_inside_the_page_and_none_overlap() {
        let mut m = crate::review_samples::main_model().home;
        m.relay = true;
        for e in &mut m.recent {
            e.path = e.name.clone();
        }
        for (w, h) in [(640.0, 480.0), (1000.0, 700.0), (1600.0, 1000.0)] {
            for s in [1.0, 1.25] {
                let r = content(w, h, s);
                let hits = layout(r, s, &m);
                assert!(hits.len() >= 8, "{w}x{h}@{s}: {} hits", hits.len());
                for (k, a) in hits.iter().enumerate() {
                    let a_r = a.r;
                    assert!(
                        a_r.left >= r.left
                            && a_r.right <= r.right
                            && a_r.top >= r.top
                            && a_r.bottom <= r.bottom,
                        "{w}x{h}@{s}: hit {} leaves the page",
                        a.id
                    );
                    for b in &hits[k + 1..] {
                        assert!(!overlap(&a.r, &b.r), "{w}x{h}@{s}: {} over {}", a.id, b.id);
                    }
                }
                let p = parts(r, s, &m);
                assert!(
                    !overlap(&p.head, &p.dock)
                        && p.stage.bottom <= p.dock.top
                        && p.dock.bottom <= r.bottom
                );
                assert_eq!(
                    p.line.is_some(),
                    w >= 1000.0,
                    "the conversation needs room: {w}"
                );
                assert!(
                    p.stage.bottom - p.stage.top >= 150.0 * s,
                    "{w}x{h}@{s}: no room for the drawing"
                );
            }
        }
    }
}
