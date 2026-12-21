//! The combined Home of the Relay look (spike, round five): the head bar, the two devices with the contact
//! between them, the start dock, the composer, and what passed as a conversation. One `parts` places what is
//! painted and what is clicked. The Native look keeps the page in `home.rs`.

use super::home::{contact, resume_label, status_text, HomeModel, Quick, SessionKind};
use super::{devices::DevicesModel, Action, Desc, Hit, Role};
use crate::{
    fluent::{self, rectf, round_rect, text, Align, Canvas, Font, RectF},
    flyout, timeline,
    tokens::{RADIUS, SPACE},
};

/// How many history entries the conversation may take.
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
    }
}

const PAIR: u32 = 1;

const PAUSE: u32 = 3;
const RESUME: u32 = 2;
const SEND: u32 = 10;
const CLIP: u32 = 11;
const DOCK: u32 = 70;
/// Open and Show in folder are keyed by the entry, so a row that arrives between press and release cannot
/// change which file a click means.
const OPEN: u32 = 0x4000_0000;
const FOLDER: u32 = 0x5000_0000;
const KEY: u32 = 0x0FFF_FFFF;

/// The start actions, in the dock's order.
const STARTS: [(Quick, &str); 5] = [
    (Quick::Screen, "Screen"),
    (Quick::Camera, "Camera"),
    (Quick::PhoneAudio, "Phone audio"),
    (Quick::PcAudio, "PC audio"),
    (Quick::Control, "Control"),
];

const GAP: f32 = SPACE[2];
/// The narrowest content that holds the conversation beside the stage (logical px).
const TWO_FROM: f32 = 640.0;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Day(String),
    Entry(usize),
    Event(&'static str),
}

struct Parts {
    head: RectF,
    pause: RectF,
    stage: RectF,
    dock: RectF,
    cells: [RectF; 5],
    composer: RectF,
    hint: Option<RectF>,
    send: RectF,
    clip: RectF,
    /// The conversation's card; none in a narrow window (History holds it all).
    line: Option<RectF>,
    /// Its rows, top to bottom, with the Open and Show in folder buttons of the ones that have a file.
    rows: Vec<(RectF, Row, Option<[RectF; 2]>)>,
}

fn grow(r: RectF, d: f32) -> RectF {
    rectf(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

fn parts(r: RectF, s: f32, m: &HomeModel) -> Parts {
    let w = r.right - r.left;
    let wide = w >= TWO_FROM * s;
    let gap = GAP * s;
    let line_w = if wide {
        (w * 0.43).clamp(280.0 * s, 400.0 * s)
    } else {
        0.0
    };
    let mid_r = if wide {
        r.right - line_w - gap
    } else {
        r.right
    };

    let head_h = if wide { 84.0 } else { 68.0 } * s;
    let head = rectf(r.left, r.top, mid_r, r.top + head_h);
    let pause_h = 40.0 * s;
    let cy = (head.top + head.bottom) / 2.0;
    let pause_w = if m.phone.is_some() { 108.0 } else { 160.0 };
    let pause = rectf(
        head.right - pause_w * s,
        cy - pause_h / 2.0,
        head.right - 12.0 * s,
        cy + pause_h / 2.0,
    );

    // The composer sits under the conversation when wide, else under the dock.
    let (hint_h, send_h, pad) = if wide {
        (24.0 * s, 68.0 * s, 8.0 * s)
    } else {
        (0.0, 56.0 * s, 4.0 * s)
    };
    let composer_h = hint_h + send_h + 2.0 * pad;
    let (c_left, c_right) = if wide {
        (r.right - line_w, r.right)
    } else {
        (r.left, mid_r)
    };
    let composer = rectf(c_left, r.bottom - composer_h, c_right, r.bottom);
    let hint = wide.then(|| {
        rectf(
            composer.left,
            composer.top + pad,
            composer.right,
            composer.top + pad + hint_h,
        )
    });
    let top = composer.top + pad + hint_h;
    let half = (composer.right - composer.left - 2.0 * pad - gap) / 2.0;
    let send = rectf(
        composer.left + pad,
        top,
        composer.left + pad + half,
        top + send_h,
    );
    let clip = rectf(send.right + gap, top, composer.right - pad, top + send_h);

    let dock_h = if wide { 100.0 } else { 92.0 } * s;
    let dock_bottom = if wide { r.bottom } else { composer.top - gap };
    let dock = rectf(r.left, dock_bottom - dock_h, mid_r, dock_bottom);
    let inner = grow(dock, 6.0 * s);
    let cell = (inner.right - inner.left) / 5.0;
    let cells = std::array::from_fn(|k| {
        let at = |k: usize| inner.left + k as f32 * cell;
        rectf(at(k), inner.top, at(k + 1), inner.bottom)
    });
    let stage = rectf(
        r.left,
        head.bottom + gap,
        mid_r,
        (dock.top - gap).max(head.bottom + gap),
    );

    let line = wide.then(|| rectf(r.right - line_w, r.top, r.right, composer.top - gap));
    let rows = line.map_or_else(Vec::new, |l| conversation(l, s, m));
    Parts {
        head,
        pause,
        stage,
        dock,
        cells,
        composer,
        hint,
        send,
        clip,
        line,
        rows,
    }
}

/// The rows that fit in the conversation's card, newest at the bottom.
fn conversation(card: RectF, s: f32, m: &HomeModel) -> Vec<(RectF, Row, Option<[RectF; 2]>)> {
    use super::timeline::{day_label, local_day};
    let inner = grow(card, 8.0 * s);
    let head = inner.top + 36.0 * s;
    let today = local_day(m.now, m.tz);
    // Newest first, as they are placed from the bottom up.
    let mut list: Vec<Row> = Vec::new();
    if m.phone.as_ref().is_some_and(|p| !p.connected) {
        list.push(Row::Event("The phone is out of reach"));
    }
    if m.sessions
        .iter()
        .any(|x| x.kind == SessionKind::PhoneAudio && x.live)
    {
        list.push(Row::Event("Phone audio is playing here"));
    }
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
    let mut out = Vec::new();
    let mut bottom = inner.bottom;
    for row in list {
        let (h, mine, file) = match &row {
            Row::Day(_) => (24.0, false, false),
            Row::Event(_) => (32.0, false, false),
            Row::Entry(k) => {
                let e = &m.recent[*k];
                let file = e.path.is_some();
                (
                    if file { 94.0 } else { 54.0 },
                    e.dir == timeline::Dir::ToPhone,
                    file,
                )
            }
        };
        let top = bottom - h * s;
        if top < head {
            break;
        }
        let full = inner.right - inner.left;
        let width = if matches!(row, Row::Entry(_)) {
            full * 0.82
        } else {
            full
        };
        let left = if mine {
            inner.right - width
        } else {
            inner.left
        };
        let r = rectf(left, top, left + width, bottom);
        let acts = file.then(|| {
            let y = r.bottom - 40.0 * s;
            let split = r.left + (r.right - r.left) * 0.36;
            [
                rectf(r.left + 8.0 * s, y, split - 3.0 * s, y + 32.0 * s),
                rectf(split + 3.0 * s, y, r.right - 8.0 * s, y + 32.0 * s),
            ]
        });
        out.push((r, row, acts));
        bottom = top - 6.0 * s;
    }
    out.reverse();
    // While it does not fill the card it reads from the top.
    let lift = out.first().map_or(0.0, |(r, _, _)| r.top - head);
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

pub fn layout(r: RectF, s: f32, m: &HomeModel) -> Vec<Hit> {
    let p = parts(r, s, m);
    let mut hits = Vec::new();
    if m.phone.is_none() {
        hits.push(Hit {
            id: PAIR,
            r: p.pause,
        });
    } else if m.paused || m.error.is_some() {
        hits.push(Hit {
            id: RESUME,
            r: p.pause,
        });
    } else {
        hits.push(Hit {
            id: PAUSE,
            r: p.pause,
        });
    }
    for (k, ((q, _), r)) in STARTS.iter().zip(&p.cells).enumerate() {
        if start_action(*q, m).is_some() {
            hits.push(Hit {
                id: DOCK + k as u32,
                r: *r,
            });
        }
    }
    for (id, q, r) in [
        (SEND, Quick::SendFile, p.send),
        (CLIP, Quick::Clipboard, p.clip),
    ] {
        if q.enabled(m) {
            hits.push(Hit { id, r });
        }
    }
    for (_, row, acts) in &p.rows {
        if let (Row::Entry(k), Some([open, folder])) = (row, acts) {
            let key = super::timeline::entry_key(&m.recent[*k]) & KEY;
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

pub fn click(hit: &Hit, m: &HomeModel) -> Option<Action> {
    let path = |id: u32| entry(m, id).and_then(|e| e.path.clone());
    match hit.id {
        PAIR => Some(Action::Flyout(flyout::Action::Pair)),
        PAUSE => Some(Action::Pause),
        RESUME if m.error.is_some() => Some(Action::Restart),
        RESUME => Some(Action::Resume),
        SEND if Quick::SendFile.enabled(m) => Some(Action::Flyout(flyout::Action::SendFiles)),
        CLIP if Quick::Clipboard.enabled(m) => Some(Action::SendClipboard),
        id if (DOCK..DOCK + 5).contains(&id) => start_action(STARTS[(id - DOCK) as usize].0, m),
        id if id & !KEY == OPEN => path(id).map(Action::OpenFile),
        id if id & !KEY == FOLDER => path(id).map(Action::ShowInFolder),
        _ => None,
    }
}

pub fn describe(hit: &Hit, m: &HomeModel) -> Option<Desc> {
    let file = |id: u32| entry(m, id).map(timeline::summary);
    let name = match hit.id {
        PAIR => crate::strings::PAIR_DEVICE.to_owned(),
        PAUSE => "Pause Relay".to_owned(),
        RESUME => format!("{} Relay", resume_label(m)),
        SEND => "Send files".to_owned(),
        CLIP => "Send clipboard".to_owned(),
        id if (DOCK..DOCK + 5).contains(&id) => {
            let (q, label) = STARTS[(id - DOCK) as usize];
            format!("{} {label}", state_word(q, m))
        }
        id if id & !KEY == OPEN => format!("Open {}", file(id)?),
        id if id & !KEY == FOLDER => format!("Show {} in folder", file(id)?),
        _ => return None,
    };
    Some(Desc::new(name, Role::Button))
}

/// The side bar's devices block: two devices and Pair a phone (logical px).
pub const SIDE_H: f32 = 2.0 * SIDE_ROW + SIDE_PAIR + 16.0;
const SIDE_ROW: f32 = 52.0;
const SIDE_PAIR: f32 = 40.0;
const SIDE: u32 = 0x3000_0000;
const PAIR_AT: u32 = SIDE + 0xFF;

/// The devices listed (the one sends go to first) with their rows, and Pair a phone under them.
fn side_parts(r: RectF, s: f32, m: &DevicesModel) -> (Vec<(RectF, usize)>, RectF) {
    let first = m.default.filter(|&i| i < m.devices.len()).unwrap_or(0);
    let mut order: Vec<usize> = (0..m.devices.len()).collect();
    order.sort_by_key(|&i| i != first);
    let rows: Vec<(RectF, usize)> = order
        .into_iter()
        .take(2)
        .enumerate()
        .map(|(k, i)| {
            let top = r.top + k as f32 * SIDE_ROW * s;
            (rectf(r.left, top, r.right, top + (SIDE_ROW - 6.0) * s), i)
        })
        .collect();
    let top = r.top + rows.len() as f32 * SIDE_ROW * s;
    (
        rows,
        rectf(r.left, top, r.right, top + (SIDE_PAIR - 6.0) * s),
    )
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

pub fn side_click(hit: &Hit, m: &DevicesModel) -> Option<Action> {
    if hit.id == PAIR_AT {
        return Some(Action::Flyout(flyout::Action::Pair));
    }
    let i = (hit.id - SIDE) as usize;
    (i < m.devices.len()).then_some(Action::MakeDefault(i))
}

pub fn side_describe(hit: &Hit, m: &DevicesModel) -> Option<Desc> {
    if hit.id == PAIR_AT {
        return Some(Desc::new("Pair a phone", Role::Button));
    }
    let i = (hit.id - SIDE) as usize;
    let mut d = Desc::new(format!("Send to {}", m.devices.get(i)?.0), Role::Radio);
    d.selected = m.default == Some(i);
    Some(d)
}

pub fn side_draw(c: &Canvas, r: RectF, m: &super::Model) {
    let (s, pal) = (c.s, c.p);
    let (rows, pair) = side_parts(r, s, &m.devices);
    for (row, i) in rows {
        let chosen = m.devices.default == Some(i);
        // Not the page colour: it is a black hole in dark.
        let fill = if chosen {
            crate::widgets::selected_style(&pal).0
        } else {
            quiet_fill(c)
        };
        round_rect(c, &row, Some(fill), Some(pal.stroke), RADIUS[3] * s, false);
        let name = &m.devices.devices[i].0;
        // Only the phone Home describes has a known state here.
        let state = match &m.home.phone {
            Some(p) if p.name == *name && p.connected => "Connected",
            Some(p) if p.name == *name => "Not connected",
            _ => "Paired",
        };
        let g = rectf(row.left + 8.0 * s, row.top, row.left + 34.0 * s, row.bottom);
        fluent::icon_sized(c, Font::IconLarge, fluent::glyph::PHONE, g, pal.text);
        let mid = (row.top + row.bottom) / 2.0;
        let l = g.right + 8.0 * s;
        text(
            c,
            Font::BodyStrong,
            name,
            rectf(l, mid - 19.0 * s, row.right - 6.0 * s, mid),
            pal.text,
            Align::Left,
        );
        text(
            c,
            Font::Caption,
            state,
            rectf(l, mid, row.right - 6.0 * s, mid + 17.0 * s),
            pal.text2,
            Align::Left,
        );
    }
    button(c, pair, "Pair a phone", false);
    let y = pair.bottom + 10.0 * s;
    let rule = rectf(r.left + 12.0 * s, y, r.right - 12.0 * s, y + 1.0 * s);
    round_rect(c, &rule, Some((pal.stroke, 1.0)), None, 0.0, false);
}

/// What the drawn phone says: a title, a line under it and the progress of what is passing.
fn screen_words(m: &HomeModel) -> (String, &'static str, Option<f32>) {
    let connected = m.phone.as_ref().is_some_and(|p| p.connected);
    if m.paused {
        return ("Paused".into(), "Nothing moves until you resume", None);
    }
    if m.phone.is_none() {
        return ("No phone yet".into(), "Pair one to begin", None);
    }
    if !connected {
        return ("Out of reach".into(), "Files wait for it", None);
    }
    if let Some(p) = m.passing {
        let word = if p.way == crate::contact_line::Way::Sending {
            "Sending"
        } else {
            "Receiving"
        };
        return (
            format!("{word} {}%", (p.progress * 100.0).round() as i32),
            "",
            Some(p.progress),
        );
    }
    if m.sessions
        .iter()
        .any(|x| x.kind == SessionKind::PhoneAudio && x.live)
    {
        return (
            "Playing its sound here".into(),
            "Drop a file to send it",
            None,
        );
    }
    ("Ready".into(), "Drop a file to send it", None)
}

pub fn draw(c: &mut Canvas, r: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let placeholder = unpaired();
    let card = m.phone.as_ref().unwrap_or(&placeholder);
    let p = parts(r, s, m);
    let pane = |c: &mut Canvas, r: RectF, radius: f32| {
        round_rect(
            c,
            &r,
            Some((pal.card, 1.0)),
            Some(pal.stroke),
            radius * s,
            false,
        );
    };
    let disc = |c: &Canvas, r: RectF, glyph: char, fill: u32, ink: u32| {
        round_rect(c, &r, Some((fill, 1.0)), None, fluent::pill(&r), false);
        fluent::icon_sized(c, Font::IconLarge, glyph, r, ink);
    };

    // Head: the device's name is the biggest text, then its state with a filled or hollow dot.
    pane(c, p.head, 24.0);
    let cy = (p.head.top + p.head.bottom) / 2.0;
    let av = rectf(
        p.head.left + 14.0 * s,
        cy - 22.0 * s,
        p.head.left + 58.0 * s,
        cy + 22.0 * s,
    );
    disc(c, av, fluent::glyph::PHONE, pal.primary, pal.on_primary);
    let tx = av.right + SPACE[2] * s;
    let name = rectf(tx, cy - 32.0 * s, p.pause.left - SPACE[1] * s, cy + 4.0 * s);
    text(
        c,
        if p.head.bottom - p.head.top > 80.0 * s {
            Font::Display
        } else {
            Font::Title
        },
        &card.name,
        name,
        pal.text,
        Align::Left,
    );
    let dot = rectf(tx, cy + 9.0 * s, tx + 8.0 * s, cy + 17.0 * s);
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
    let line = rectf(
        dot.right + 6.0 * s,
        cy + 2.0 * s,
        p.pause.left - SPACE[1] * s,
        cy + 24.0 * s,
    );
    text(c, Font::Body, &status, line, pal.text2, Align::Left);
    let resume = m.paused || m.error.is_some();
    if m.phone.is_none() {
        button(c, p.pause, crate::strings::PAIR_DEVICE, true);
    } else {
        button(
            c,
            p.pause,
            if resume { resume_label(m) } else { "Pause" },
            resume,
        );
    }

    stage(c, p.stage, m);

    // Dock: round start buttons with their state word; a running one fills solid, Control sits apart.
    // The dock is the one floating layer on Home: it casts the one soft shadow.
    let glass = crate::lens::floating(c, p.dock, 32.0, crate::lens::TINT_BUTTONS);
    if !glass {
        pane(c, p.dock, 32.0);
    }
    for (k, ((q, label), cell)) in STARTS.iter().zip(&p.cells).enumerate() {
        let on = q.on(m);
        let ink = if start_action(*q, m).is_some() {
            pal.text
        } else {
            pal.text2
        };
        let mid = (cell.left + cell.right) / 2.0;
        let tile = grow(*cell, 2.0 * s);
        let edge = if on { pal.primary } else { pal.stroke };
        if glass {
            // A frosted tile would repaint the light over the lens: this one only lays its colour on it.
            let frost = c.p.frost.take();
            round_rect(
                c,
                &tile,
                Some((pal.card, 0.55)),
                Some(edge),
                RADIUS[3] * s,
                false,
            );
            c.p.frost = frost;
        } else {
            round_rect(
                c,
                &tile,
                Some((pal.card, 1.0)),
                Some(edge),
                RADIUS[3] * s,
                false,
            );
        }
        let (d, drop) = if cell.bottom - cell.top > 82.0 * s {
            (42.0, 8.0)
        } else {
            (34.0, 6.0)
        };
        let (d, drop) = (d * s, drop * s);
        let circle = rectf(
            mid - d / 2.0,
            cell.top + drop,
            mid + d / 2.0,
            cell.top + drop + d,
        );
        // The same tonal mark as a list row's icon; solid only while the action runs.
        let (fill, glyph_ink) = if on {
            ((pal.primary, 1.0), pal.on_primary)
        } else if start_action(*q, m).is_some() {
            ((pal.primary, 0.10), pal.primary)
        } else {
            ((pal.primary, 0.06), pal.text2)
        };
        round_rect(c, &circle, Some(fill), None, fluent::pill(&circle), false);
        fluent::icon_sized(c, Font::IconLarge, q.glyph(), circle, glyph_ink);
        let word = rectf(
            cell.left,
            circle.bottom + 2.0 * s,
            cell.right,
            circle.bottom + 20.0 * s,
        );
        text(c, Font::Caption, label, word, ink, Align::Center);
        let state = rectf(
            cell.left,
            word.bottom - 2.0 * s,
            cell.right,
            word.bottom + 14.0 * s,
        );
        text(
            c,
            Font::Caption,
            state_word(*q, m),
            state,
            pal.text2,
            Align::Center,
        );
        if k == 4 {
            let x = cell.left;
            // The emphasised action sits behind a separator.
            let rule = rectf(x, cell.top + 8.0 * s, x + 1.0 * s, cell.bottom - 8.0 * s);
            round_rect(c, &rule, Some((pal.outline_strong, 1.0)), None, 0.0, false);
        }
    }

    // The conversation.
    if let Some(card_r) = p.line {
        pane(c, card_r, 24.0);
        let title = rectf(
            card_r.left,
            card_r.top + 8.0 * s,
            card_r.right,
            card_r.top + 36.0 * s,
        );
        text(c, Font::Subtitle, "Recent", title, pal.text, Align::Center);
        if p.rows.is_empty() {
            let t = rectf(
                card_r.left,
                title.bottom,
                card_r.right,
                title.bottom + 40.0 * s,
            );
            text(
                c,
                Font::Body,
                "Nothing has moved yet",
                t,
                pal.text2,
                Align::Center,
            );
        }
        for (r, row, acts) in &p.rows {
            bubble(c, *r, row, *acts, m);
        }
    }

    // Composer.
    pane(c, p.composer, 24.0);
    if let Some(h) = p.hint {
        text(
            c,
            Font::Caption,
            "Drop files anywhere here, or press Ctrl+V",
            h,
            pal.text2,
            Align::Center,
        );
    }
    for (r, glyph, label, sub, solid, q) in [
        (
            p.send,
            fluent::glyph::SEND,
            "Send files",
            "Choose or drop",
            true,
            Quick::SendFile,
        ),
        (
            p.clip,
            fluent::glyph::CLIPBOARD,
            "Send clipboard",
            "Ctrl+V works too",
            false,
            Quick::Clipboard,
        ),
    ] {
        let on = q.enabled(m);
        let (fill, ink) = match (solid, on) {
            (true, true) => (pal.primary, pal.on_primary),
            (_, true) => (pal.card, pal.text),
            _ => (pal.card, pal.text2),
        };
        round_rect(
            c,
            &r,
            Some((fill, 1.0)),
            Some(pal.stroke),
            RADIUS[3] * s,
            false,
        );
        let tall = r.bottom - r.top > 60.0 * s;
        let mut y = r.top + 4.0 * s;
        if tall {
            let g = rectf(r.left, y + 2.0 * s, r.right, y + 24.0 * s);
            fluent::icon_sized(c, Font::IconLarge, glyph, g, ink);
            y = g.bottom;
        } else {
            y += 4.0 * s;
        }
        let t = rectf(r.left + 4.0 * s, y, r.right - 4.0 * s, y + 20.0 * s);
        text(c, Font::BodyStrong, label, t, ink, Align::Center);
        let u = rectf(t.left, t.bottom, t.right, t.bottom + 16.0 * s);
        text(c, Font::Caption, sub, u, ink, Align::Center);
    }
}

/// The fill every quiet chip and button shares over glass: Fluent's control fill, a white veil (0.70 in light, 0.06 in
/// dark) that always sits a step lighter than what is under it, never the page colour (a black hole in dark). The
/// card colour without glass.
fn quiet_fill(c: &Canvas) -> (u32, f32) {
    match c.p.frost {
        Some(dark) => (0xFFFFFF, if dark { 0.06 } else { 0.70 }),
        None => (c.p.card, 1.0),
    }
}

/// A pill button.
fn button(c: &Canvas, r: RectF, label: &str, solid: bool) {
    let p = c.p;
    let (fill, ink) = if solid {
        ((p.primary, 1.0), p.on_primary)
    } else {
        (quiet_fill(c), p.text)
    };
    round_rect(
        c,
        &r,
        Some(fill),
        Some(if solid { p.primary } else { p.stroke }),
        fluent::pill(&r),
        false,
    );
    text(c, Font::Body, label, r, ink, Align::Center);
}

/// The part of the stage the two devices use: on a wide window they stay together in the middle.
fn fit_stage(area: RectF, s: f32) -> RectF {
    let spare = (area.right - area.left - 760.0 * s).max(0.0) / 2.0;
    rectf(area.left + spare, area.top, area.right - spare, area.bottom)
}

/// Where the drawn phone sits on the stage, and whether it lies on its side (a short stage).
fn drawn_phone(area: RectF, s: f32) -> (RectF, bool) {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    let cy = (area.top + area.bottom) / 2.0;
    // A short stage lays the phone on its side, so its words stay whole.
    let flat = h < 230.0 * s;
    // Capped so a tall window does not turn the drawing into the page: the actions are what Home is for.
    let ph = h.min(520.0 * s);
    let pw = (ph * 204.0 / 380.0).min(w * 0.56);
    let ph = pw * 380.0 / 204.0;
    let (pw, ph) = if flat {
        ((w * 0.52).min(260.0 * s), h.min(112.0 * s))
    } else {
        (pw, ph)
    };
    let right = area.right - 8.0 * s;
    (rectf(right - pw, cy - ph / 2.0, right, cy + ph / 2.0), flat)
}

/// This PC, the contact, and the phone drawn large with what is happening on it.
fn stage(c: &mut Canvas, area: RectF, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    let area = fit_stage(area, s);
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if h < 60.0 * s || w < 160.0 * s {
        return;
    }
    let cy = (area.top + area.bottom) / 2.0;
    let (phone, flat) = drawn_phone(area, s);
    let pw = phone.right - phone.left;
    let d = 56.0 * s;
    let pc = rectf(
        area.left + 4.0 * s,
        cy - d / 2.0,
        area.left + 4.0 * s + d,
        cy + d / 2.0,
    );
    round_rect(
        c,
        &pc,
        Some((pal.card, 1.0)),
        Some(pal.stroke),
        RADIUS[3] * s,
        false,
    );
    fluent::icon_sized(c, Font::IconLarge, '\u{E7F8}', pc, pal.text);
    crate::contact_line::draw::paint_wire(
        c,
        pc.right + 8.0 * s,
        phone.left - 8.0 * s,
        cy,
        &contact(m),
    );

    let round = (pw * 0.2).min(40.0 * s);
    // Outline only, so the drawing never outweighs the actions.
    fluent::outline(c, &phone, round, pal.text, 0.35, 1.5 * s);
    let words = grow(phone, 7.0 * s);
    let (title, sub, progress) = screen_words(m);
    let inset = rectf(
        words.left + 7.0 * s,
        (words.top + words.bottom) / 2.0 - 36.0 * s,
        words.right - 7.0 * s,
        (words.top + words.bottom) / 2.0 + 34.0 * s,
    );
    if !flat {
        round_rect(
            c,
            &inset,
            Some((pal.card, 1.0)),
            Some(pal.stroke),
            RADIUS[3] * s,
            false,
        );
    }
    let mid = (words.top + words.bottom) / 2.0;
    let side = 8.0 * s;
    let inset = if flat { grow(words, 6.0 * s) } else { inset };
    if flat {
        round_rect(
            c,
            &inset,
            Some((pal.card, 1.0)),
            Some(pal.stroke),
            RADIUS[2] * s,
            false,
        );
    }
    let t = rectf(
        words.left + side,
        mid - 20.0 * s,
        words.right - side,
        mid + 2.0 * s,
    );
    let font = if pw < 150.0 * s {
        Font::Caption
    } else {
        Font::BodyStrong
    };
    // "Sending 42%" counts up: tabular figures keep it still.
    fluent::text_figures(c, font, &title, t, pal.text, Align::Center);
    let u = rectf(t.left, t.bottom + 2.0 * s, t.right, t.bottom + 20.0 * s);
    text(c, Font::Caption, sub, u, pal.text2, Align::Center);
    if let Some(at) = progress.filter(|_| !flat) {
        // The ring above the card, filled clockwise from the top.
        const DOTS: i32 = 48;
        let (cx, cy) = ((words.left + words.right) / 2.0, inset.top - 38.0 * s);
        for k in 0..DOTS {
            let a = std::f32::consts::TAU * k as f32 / DOTS as f32;
            let (x, y) = (cx + 26.0 * s * a.sin(), cy - 26.0 * s * a.cos());
            let dot = rectf(x - 2.5 * s, y - 2.5 * s, x + 2.5 * s, y + 2.5 * s);
            let rgb = if (k as f32) < at * DOTS as f32 {
                pal.primary
            } else {
                pal.stroke
            };
            round_rect(c, &dot, Some((rgb, 1.0)), None, fluent::pill(&dot), false);
        }
    }
    // On its side the phone has no room for the ring: a bar under the words.
    if let Some(at) = progress.filter(|_| flat) {
        let track = rectf(
            t.left + 8.0 * s,
            mid + 12.0 * s,
            t.right - 8.0 * s,
            mid + 18.0 * s,
        );
        round_rect(
            c,
            &track,
            Some((pal.stroke, 1.0)),
            None,
            fluent::pill(&track),
            false,
        );
        let done = rectf(
            track.left,
            track.top,
            track.left + (track.right - track.left) * at,
            track.bottom,
        );
        round_rect(
            c,
            &done,
            Some((pal.primary, 1.0)),
            None,
            fluent::pill(&done),
            false,
        );
    }
}

/// One row of the conversation: a day, a system event, or a message (theirs left, yours right).
fn bubble(c: &mut Canvas, r: RectF, row: &Row, acts: Option<[RectF; 2]>, m: &HomeModel) {
    let (s, pal) = (c.s, c.p);
    match row {
        Row::Day(label) => text(c, Font::Caption, label, r, pal.text2, Align::Center),
        Row::Event(label) => {
            let chip = grow(r, 3.0 * s);
            round_rect(
                c,
                &chip,
                Some((pal.card, 1.0)),
                Some(pal.stroke),
                fluent::pill(&chip),
                false,
            );
            text(c, Font::Caption, label, chip, pal.text, Align::Center);
        }
        Row::Entry(k) => {
            let e = &m.recent[*k];
            let mine = e.dir == timeline::Dir::ToPhone;
            let (fill, ink, soft) = if mine {
                (pal.primary, pal.on_primary, pal.on_primary)
            } else {
                (pal.card, pal.text, pal.text2)
            };
            round_rect(
                c,
                &r,
                Some((fill, 1.0)),
                Some(pal.stroke),
                RADIUS[3] * s,
                false,
            );
            let left = r.left + 12.0 * s;
            let title = rectf(left, r.top + 7.0 * s, r.right - 10.0 * s, r.top + 27.0 * s);
            text(
                c,
                Font::BodyStrong,
                &timeline::summary(e),
                title,
                ink,
                Align::Left,
            );
            let meta = format!(
                "{}, {}",
                if mine { "Sent" } else { "Received" },
                super::timeline::clock(e.at, m.tz)
            );
            let below = rectf(left, title.bottom, title.right, title.bottom + 18.0 * s);
            text(c, Font::Caption, &meta, below, soft, Align::Left);
            if let Some([open, folder]) = acts {
                button(c, open, "Open", false);
                button(c, folder, "Show in folder", false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_window_keeps_the_two_devices_together() {
        // Maximised, the wire used to run more than a thousand pixels between this PC and the phone.
        assert_eq!(
            fit_stage(rectf(0.0, 100.0, 1330.0, 700.0), 1.0),
            rectf(285.0, 100.0, 1045.0, 700.0)
        );
        assert_eq!(
            fit_stage(rectf(0.0, 100.0, 1330.0, 700.0), 1.25),
            rectf(190.0, 100.0, 1140.0, 700.0)
        );
        let narrow = rectf(200.0, 100.0, 640.0, 500.0);
        assert_eq!(fit_stage(narrow, 1.0), narrow);
    }

    #[test]
    fn the_drawn_phone_stays_on_its_stage_and_keeps_a_modest_size() {
        // The actions are the point of Home: the drawing never runs under the dock and never fills a tall window.
        for (h, s) in [(400.0, 1.0), (760.0, 1.0), (520.0, 1.25), (180.0, 1.0)] {
            let area = rectf(300.0, 100.0, 900.0, 100.0 + h);
            let (body, flat) = drawn_phone(area, s);
            assert!(
                body.top >= area.top && body.bottom <= area.bottom,
                "h={h} s={s}: {body:?}"
            );
            assert!(
                body.bottom - body.top <= 520.0 * s + 0.5,
                "h={h} s={s}: {}",
                body.bottom - body.top
            );
            assert_eq!(flat, h < 230.0 * s, "h={h} s={s}");
        }
    }

    fn overlap(a: &RectF, b: &RectF) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    /// The content rect of a window `w` by `h` (logical) at scale `s`: the side bar or rail, title bar and
    /// padding taken off.
    fn content(w: f32, h: f32, s: f32) -> RectF {
        let side = if w >= 900.0 { 200.0 } else { 80.0 };
        rectf((side + 16.0) * s, 48.0 * s, (w - 16.0) * s, (h - 16.0) * s)
    }

    #[test]
    fn with_no_phone_the_one_thing_to_do_is_pair() {
        let mut m = crate::review_samples::main_model().home;
        m.relay = true;
        m.phone = None;
        m.recent.clear();
        for (w, h) in [(640.0, 480.0), (1000.0, 700.0)] {
            let r = content(w, h, 1.0);
            let hits = layout(r, 1.0, &m);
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
                    p.stage.bottom - p.stage.top >= 100.0 * s,
                    "{w}x{h}@{s}: no room for the phone"
                );
            }
        }
    }
}
