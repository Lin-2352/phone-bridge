//! Settings: the pages of `settings_groups` in a second column, the search
//! box at the top and the option rows of `settings_rows` to the right. The
//! title, the page links and the search box stay put; only the rows scroll.
//! While the query is not empty the matches from every page replace the
//! page. Below `NARROW` the list of pages and a page take turns, the page
//! with a way back to the list. Controls report `settings_rows::Action`s, which the tray applies as
//! the old settings window's were.
#![allow(unsafe_code)]

use crate::{
    app_name::APP_NAME,
    camera_status::{CameraButton, Mark},
    fluent::{self, rectf, round_rect, text, text_width, text_wrapped, Align, Canvas, Font, RectF},
    pages::{Action, Hit},
    settings_groups::{label_of, page_of, page_title_of, pages, search},
    settings_rows::{self, rows, Action as SAction, CameraAct, ChoiceKey, Key, Model, Row},
    tokens::SPACE,
    widgets,
};

pub use crate::settings_groups::Page;

/// Longest query kept (characters).
pub const QUERY_MAX: usize = 64;

/// The query as kept: at most `QUERY_MAX` characters (never half of one).
pub fn clamp_query(q: &str) -> String {
    q.chars().take(QUERY_MAX).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsModel {
    pub rows: Model,
    /// The page picked in the second column.
    pub sub: Page,
    /// The search box text.
    pub query: String,
    /// What is on its way on this page, for one frame.
    pub motion: Moving,
    /// Below `NARROW` the list of pages and a page are not side by side: a page is open over the list.
    pub open: bool,
}

/// How far each moving thing of the Settings page has come (0 to 1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moving {
    /// Switches that just changed, by their setting.
    pub knobs: Vec<(Key, f32)>,
    /// Switches of the app list that just changed, by place.
    pub apps: Vec<(usize, f32)>,
    /// A new page coming in: where the mark set off from (a place in the list, which may lie between two
    /// entries) and how far it has come. The mark glides and the new rows rise into view.
    pub from: Option<(f32, f32)>,
}

impl Default for SettingsModel {
    fn default() -> Self {
        Self {
            rows: Model::default(),
            sub: Page::Devices,
            query: String::new(),
            motion: Moving::default(),
            open: true,
        }
    }
}

/// Below this content width (logical px) the list of pages and a page take turns.
const NARROW: f32 = 752.0;

/// Whether the content `width` (pixels) is too narrow for the list and a page side by side.
pub fn narrow(width: f32, s: f32) -> bool {
    width / s < NARROW
}

/// Which of the two panes show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panes {
    Both,
    List,
    Page,
}

fn panes(width: f32, s: f32, m: &SettingsModel) -> Panes {
    if !narrow(width, s) {
        Panes::Both
    } else if m.open || !m.query.trim().is_empty() {
        Panes::Page
    } else {
        Panes::List
    }
}

/// What the list shows: the page title and the option rows on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// The way back to the list of pages, over a page that stands alone.
    Back,
    /// Small page name above the search results that sit on that page.
    PageName(&'static str),
    /// Nothing to show.
    Message(&'static str),
    Row(Row),
}

/// The rows of one page. It has no title and no section header: the marked
/// page link already names it. While `query` is not empty the
/// matches from every page replace the page, each under its page name.
pub fn items(m: &Model, page: Page, query: &str) -> Vec<Item> {
    if !query.trim().is_empty() {
        let all = rows(m);
        let hits = search(&all, m, query);
        if hits.is_empty() {
            return vec![Item::Message("No settings match")];
        }
        let mut out = Vec::new();
        let mut last = "";
        for i in hits {
            let r = &all[i];
            let t = page_title_of(r);
            if t != last {
                out.push(Item::PageName(t));
                last = t;
            }
            out.push(Item::Row(r.clone()));
        }
        return out;
    }
    let on_page: Vec<Item> = rows(m)
        .into_iter()
        .filter(|r| label_of(r).map(page_of) == Some(page))
        .map(Item::Row)
        .collect();
    // Only the app list can be empty: it fills as the phone's notifications arrive.
    if on_page.is_empty() {
        return vec![Item::Message(
            "Apps show here once your phone sends a notification",
        )];
    }
    on_page
}

/// `path` as it fits (`fits` measures): whole, or with folders from the
/// middle replaced by "…" so the drive (or `\\server\share`) and the last
/// folders stay; at worst "…\" and the last folder alone.
pub fn shorten_path(path: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(path) || !path.contains('\\') {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.split('\\').collect();
    let head_n = if path.starts_with(r"\\") {
        4.min(parts.len() - 1)
    } else {
        1
    };
    let (head, body) = parts.split_at(head_n);
    let head = head.join("\\");
    let last = body.last().copied().unwrap_or_default();
    for keep in (1..body.len()).rev() {
        let t = format!("{head}\\\u{2026}\\{}", body[body.len() - keep..].join("\\"));
        if fits(&t) {
            return t;
        }
    }
    format!("\u{2026}\\{last}")
}

/// Sizes in logical px.
const PAD: f32 = 24.0;
const COL_W: f32 = 168.0;
const LINK_GAP: f32 = 4.0;
const SEARCH_H: f32 = crate::search_box::HEIGHT;
/// The search box in the Relay look, at the end of the title's line.
const SEARCH_W: f32 = 320.0;
/// From the search box to the first row.
const LIST_GAP: f32 = 12.0;
/// Native's page links and first row start here under the title's top, and its search box sits a little down in the title's line.
const LINKS_TOP: f32 = widgets::grid(false).first - PAD;
const SEARCH_TOP: f32 = 2.0;
/// Around the page links in Relay's panel.
const PANEL_PAD: f32 = SPACE[1];

/// A page link is as high as a row of the side bar beside it.
const fn link_h(relay: bool) -> f32 {
    if relay {
        super::combined::SIDE_ROW
    } else {
        40.0
    }
}

/// From the page's top to the first row.
const fn first_row(relay: bool) -> f32 {
    if relay {
        widgets::grid(true).first
    } else {
        widgets::grid(false).first
    }
}

const ITEM_GAP: f32 = 4.0;
const INSET: f32 = 16.0;
const BUTTON_H: f32 = 32.0;

fn item_height(i: &Item) -> f32 {
    match i {
        // 32 px of button and, with the gap, 8 px under it.
        Item::Back => 36.0,
        Item::PageName(..) => 32.0,
        Item::Message(..) => 56.0,
        Item::Row(r) => match r {
            Row::Header(_) => 40.0,
            Row::Theme | Row::Look | Row::Toggle(..) => 68.0,
            Row::Choice(..) => 100.0,
            Row::App(_) | Row::Folder | Row::About => 68.0,
            Row::CameraStatus => 120.0,
            Row::CameraWindow | Row::Note(..) => 68.0,
            Row::ClearHistory => 68.0,
            Row::LogFolder | Row::ClearLogs | Row::Updates | Row::Extra(_) => 68.0,
        },
    }
}

/// Hit ids: the page links by position; every other control by a hash of what it does.
const LINK: u32 = 1;
const APP_BIT: u32 = 0x1000_0000;
// Clear of the side bar's ids, which start at 0x3000_0000.
const BACK: u32 = 0x4000_0000;
const BACK_W: f32 = 128.0;
const KEY_MASK: u32 = 0x0FFF_FFFF;

fn hash28(v: impl std::hash::Hash) -> u32 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    (h.finish() as u32) & KEY_MASK
}

/// An app goes by its name (and which of the same it is), so focus or a
/// click in flight stays on it when the list changes around it.
fn id_of(a: &SAction, m: &Model) -> u32 {
    match *a {
        SAction::Mute(i) => {
            let name = &m.apps[i].0;
            let nth = m.apps[..i].iter().filter(|a| a.0 == *name).count();
            APP_BIT | hash28((name, nth))
        }
        _ => hash28(a),
    }
}

/// Whether a toggle can be flipped now (sub-options wait for their switch).
fn toggle_enabled(m: &Model, k: Key) -> bool {
    why_off(m, k).is_none()
}

const SHARE_OFF: &str = "Turn on Share clipboard first";
const NOTIFY_OFF: &str = "Turn on Show phone notifications first";

/// Why a switch cannot be flipped now; none when it can.
fn why_off(m: &Model, k: Key) -> Option<&'static str> {
    match k {
        // Turning the gate off must work even when Windows Hello does not answer (`unlock::step_for`).
        Key::UnlockGate => (!m.unlock_available && !m.unlock_gate).then_some(m.unlock_reason),
        Key::GateFiles | Key::GateAudio | Key::GateControl => {
            (!m.unlock_gate).then_some("Turn on Ask for Windows Hello first")
        }
        Key::Passwords | Key::ShareImages => (!m.share).then_some(SHARE_OFF),
        Key::NotifyLock
        | Key::NotifyClear
        | Key::NotifyOpen
        | Key::NotifyOtp
        | Key::NotifyQuietMirror => (!m.notify).then_some(NOTIFY_OFF),
        _ => None,
    }
}

/// Where the fixed parts begin: the content rect's unscrolled top plus the
/// page padding, from the pane (`view`) so scrolling never moves them. The
/// window pads the content alike at the top and the left, and only the top
/// scrolls.
fn fixed_top(r: RectF, view: RectF, s: f32) -> f32 {
    view.top + (r.left - view.left) + PAD * s
}

/// (links left, links right, rows left, rows right) in pixels.
fn columns(r: RectF, s: f32, relay: bool) -> (f32, f32, f32, f32) {
    let side = widgets::grid(relay).side;
    let (pad, gap) = if relay {
        (PANEL_PAD, PANEL_PAD + widgets::grid(true).first)
    } else {
        (side, SPACE[3])
    };
    let col_l = r.left + pad * s;
    let col_r = col_l + COL_W * s;
    let list_l = col_r + gap * s;
    (col_l, col_r, list_l, (r.right - side * s).max(list_l))
}

/// A pane that stands alone: (left, right) between the page's sides.
fn alone(r: RectF, s: f32, relay: bool) -> (f32, f32) {
    let side = widgets::grid(relay).side * s;
    (r.left + side, (r.right - side).max(r.left + side))
}

/// The search box's frame in client pixels, in the title's line. `r` is the content rect (scrolled or not: only its
/// sides count).
pub fn search_rect(r: RectF, view: RectF, s: f32, relay: bool) -> RectF {
    let (_, _, l, rr) = columns(r, s, relay);
    if relay {
        let line = widgets::title_line(r, view, s, true);
        let left = l.max(line.right - SEARCH_W * s).min(line.right);
        return rectf(left, line.top, line.right, line.bottom);
    }
    let top = fixed_top(r, view, s) + SEARCH_TOP * s;
    rectf(l, top, rr, top + SEARCH_H * s)
}

/// What the rows show through: below the search box, or in the Relay look all the page beside the links' panel, so a
/// card's shadow is not cut; to the pane's bottom.
fn list_area(r: RectF, view: RectF, s: f32, relay: bool) -> RectF {
    if relay {
        let beside = if narrow(r.right - r.left, s) {
            view.left
        } else {
            columns(r, s, true).2 - widgets::grid(true).first * s
        };
        return rectf(beside, view.top, view.right, view.bottom);
    }
    let sb = search_rect(r, view, s, relay);
    let (l, rr) = if narrow(r.right - r.left, s) {
        alone(r, s, relay)
    } else {
        (sb.left, sb.right)
    };
    rectf(l, sb.bottom + LIST_GAP * s, rr, view.bottom)
}

fn link_rect(r: RectF, view: RectF, s: f32, k: usize, relay: bool) -> RectF {
    let (mut l, mut rr, _, _) = columns(r, s, relay);
    if narrow(r.right - r.left, s) {
        let pad = if relay { PANEL_PAD * s } else { 0.0 };
        let (a, b) = alone(r, s, relay);
        (l, rr) = (a + pad, b - pad);
    }
    let first = if relay {
        view.top + (widgets::grid(true).first + PANEL_PAD) * s
    } else {
        fixed_top(r, view, s) + LINKS_TOP * s
    };
    let top = first + k as f32 * (link_h(relay) + LINK_GAP) * s;
    rectf(l, top, rr, top + link_h(relay) * s)
}

/// The items a pane of this shape shows.
fn shown_items(shown: Panes, m: &SettingsModel) -> Vec<Item> {
    if shown == Panes::List {
        return Vec::new();
    }
    let back = shown == Panes::Page && m.query.trim().is_empty();
    let rows = items(&m.rows, m.sub, &m.query);
    back.then_some(Item::Back).into_iter().chain(rows).collect()
}

/// The list's items with their cards, scrolled with `r`.
fn placed(r: RectF, s: f32, m: &SettingsModel) -> Vec<(Item, RectF)> {
    let (_, _, mut l, mut rr) = columns(r, s, m.rows.relay);
    let shown = panes(r.right - r.left, s, m);
    if shown != Panes::Both {
        (l, rr) = alone(r, s, m.rows.relay);
    }
    let mut y = r.top + first_row(m.rows.relay) * s;
    shown_items(shown, m)
        .into_iter()
        .map(|i| {
            let h = item_height(&i) * s;
            let card = rectf(l, y, rr, y + h);
            y += h + ITEM_GAP * s;
            (i, card)
        })
        .collect()
}

/// `width` in pixels; the height of the scrolling rows in logical px.
pub fn content_height(width: f32, s: f32, m: &SettingsModel) -> f32 {
    let list: f32 = shown_items(panes(width, s, m), m)
        .iter()
        .map(|i| item_height(i) + ITEM_GAP)
        .sum();
    first_row(m.rows.relay) + list + widgets::grid(m.rows.relay).foot
}

/// Inside a card: (left, right) of its contents.
fn inner(card: RectF, s: f32) -> (f32, f32) {
    let l = card.left + INSET * s;
    (l, (card.right - INSET * s).max(l))
}

/// A `w` x 32 button at the right of the card, `top` px down.
fn right_button(card: RectF, s: f32, w: f32, top: f32) -> RectF {
    let (l, rr) = inner(card, s);
    let t = card.top + top * s;
    rectf((rr - w * s).max(l), t, rr, t + BUTTON_H * s)
}

/// `N` equal buttons ending at the card's inset, in its middle, each at most `w` wide.
fn right_segments<const N: usize>(card: RectF, s: f32, w: f32, relay: bool) -> [RectF; N] {
    let (l, rr) = inner(card, s);
    let gap = if relay { SPACE[1] } else { SPACE[0] } * s;
    let end = rr + gap;
    let seg = (w * s).min((rr - l) * 0.66 / N as f32);
    let cy = (card.top + card.bottom) / 2.0;
    std::array::from_fn(|k| {
        let x = end - seg * (N - k) as f32;
        rectf(x, cy - 16.0 * s, x + seg - gap, cy + 16.0 * s)
    })
}

/// The three theme buttons.
fn theme_buttons(card: RectF, s: f32, relay: bool) -> [RectF; 3] {
    right_segments(card, s, 88.0, relay)
}

/// The two look buttons (native glass, Relay glass).
fn look_buttons(card: RectF, s: f32, relay: bool) -> [RectF; 2] {
    right_segments(card, s, 128.0, relay)
}

/// The `n` choice buttons across the card's lower half.
fn choice_buttons(card: RectF, s: f32, relay: bool, n: usize) -> Vec<RectF> {
    let (l, rr) = inner(card, s);
    let (gap, h) = if relay {
        (SPACE[1], BUTTON_H)
    } else {
        (6.0, 34.0)
    };
    let end = rr + gap * s;
    let seg = (end - l) / n as f32;
    let t = card.top + 50.0 * s;
    (0..n)
        .map(|k| {
            let x = l + seg * k as f32;
            rectf(x, t, (x + seg - gap * s).max(x), t + h * s)
        })
        .collect()
}

/// Include, left of the Share clipboard switch.
fn include_button(card: RectF, s: f32) -> RectF {
    let mut b = right_button(card, s, 80.0, 18.0);
    let shift = (40.0 + SPACE[2]) * s;
    b.left -= shift;
    b.right -= shift;
    b
}

/// A switch's line as shown: Share clipboard says who is left out.
fn toggle_line<'a>(m: &'a Model, k: Key, line: &'a str) -> &'a str {
    match (k, &m.share_line) {
        (Key::Share, Some(said)) => said,
        _ => line,
    }
}

/// (Open, Change) of the folder row.
fn folder_buttons(card: RectF, s: f32) -> (RectF, RectF) {
    let change = right_button(card, s, 76.0, 18.0);
    let (l, _) = inner(card, s);
    let open = rectf(
        (change.left - 84.0 * s).max(l),
        change.top,
        (change.left - 8.0 * s).max(l),
        change.bottom,
    );
    (open, change)
}

/// (Start / Cancel / Stop, Repair) of the camera status card.
fn camera_buttons(card: RectF, s: f32, repair: bool) -> (RectF, Option<RectF>) {
    let top = if repair { 18.0 } else { 44.0 };
    let b = right_button(card, s, 132.0, top);
    let r = repair.then(|| rectf(b.left, card.top + 66.0 * s, b.right, card.top + 98.0 * s));
    (b, r)
}

fn camera_repair(m: &Model) -> bool {
    m.camera.as_ref().is_some_and(|c| c.repair)
}

/// The clickable parts of a row in `card`: what each does and where.
fn controls(row: &Row, card: RectF, s: f32, m: &Model) -> Vec<(SAction, RectF)> {
    let button = |a, w, top| vec![(a, right_button(card, s, w, top))];
    let one_of = |of: &dyn Fn(u8) -> SAction, buttons: &[RectF]| {
        (0u8..).map(of).zip(buttons.iter().copied()).collect()
    };
    match row {
        Row::Header(_) | Row::About => Vec::new(),
        Row::Theme => one_of(&SAction::Theme, &theme_buttons(card, s, m.relay)),
        Row::Look => one_of(&SAction::Look, &look_buttons(card, s, m.relay)),
        // Include comes first: the first hit under the pointer wins, and the switch's hit is the whole card.
        Row::Toggle(k, ..) => {
            let include = (*k == Key::Share)
                .then(|| m.include_target())
                .flatten()
                .map(|id| (SAction::Include(id.to_owned()), include_button(card, s)));
            include
                .into_iter()
                .chain([(SAction::Toggle(*k), card)])
                .collect()
        }
        Row::Choice(k, _, labels) => one_of(
            &|i| SAction::Choice(*k, i),
            &choice_buttons(card, s, m.relay, labels.len()),
        ),
        Row::App(i) if *i < m.apps.len() => vec![(SAction::Mute(*i), card)],
        Row::App(_) => Vec::new(),
        Row::Folder => {
            let (open, change) = folder_buttons(card, s);
            vec![(SAction::OpenFolder, open), (SAction::ChangeFolder, change)]
        }
        Row::CameraStatus => {
            let (b, r) = camera_buttons(card, s, camera_repair(m));
            let mut v = vec![(SAction::Camera(CameraAct::Toggle), b)];
            v.extend(r.map(|r| (SAction::Camera(CameraAct::Repair), r)));
            v
        }
        Row::CameraWindow => button(SAction::Camera(CameraAct::OpenWindow), 100.0, 18.0),
        Row::Note(..) => Vec::new(),
        Row::ClearHistory => button(SAction::ClearHistory, 100.0, 18.0),
        Row::LogFolder => button(SAction::OpenLogs, 100.0, 18.0),
        Row::ClearLogs => button(SAction::ClearLogs, 100.0, 18.0),
        Row::Updates => button(SAction::CheckUpdates, 100.0, 18.0),
        Row::Extra(item) => button(SAction::About(*item), 100.0, 18.0),
    }
}

/// The controls of one item in `card`: each hit id and where.
fn item_controls(item: &Item, card: RectF, s: f32, m: &Model) -> Vec<(u32, RectF)> {
    match item {
        Item::Back => {
            let right = (card.left + BACK_W * s).min(card.right);
            vec![(
                BACK,
                rectf(card.left, card.top, right, card.top + BUTTON_H * s),
            )]
        }
        Item::Row(row) => controls(row, card, s, m)
            .into_iter()
            .map(|(a, b)| (id_of(&a, m), b))
            .collect(),
        Item::PageName(_) | Item::Message(_) => Vec::new(),
    }
}

/// The page links, then the controls of the rows in view (cut to the part
/// below the search box).
pub fn layout(r: RectF, view: RectF, s: f32, m: &SettingsModel) -> Vec<Hit> {
    let links = match panes(r.right - r.left, s, m) {
        Panes::Page => 0,
        Panes::Both | Panes::List => pages().len(),
    };
    let mut hits: Vec<Hit> = (0..links)
        .map(|k| Hit {
            id: LINK + k as u32,
            r: link_rect(r, view, s, k, m.rows.relay),
        })
        .collect();
    let area = list_area(r, view, s, m.rows.relay);
    for (item, card) in placed(r, s, m) {
        let off = card.bottom <= area.top || card.top >= area.bottom;
        for (id, b) in item_controls(&item, card, s, &m.rows) {
            let cut = rectf(
                b.left,
                b.top.max(area.top),
                b.right,
                b.bottom.min(area.bottom),
            );
            // Every control has a hit so Tab reaches rows below the fold (the
            // window scrolls the focused one into view); one out of view
            // keeps its real rect only when it is outside the pane, else it
            // is empty and takes no clicks.
            if !off && cut.bottom > cut.top {
                hits.push(Hit { id, r: cut });
            } else {
                let y = if b.top >= area.bottom {
                    b.top
                } else {
                    area.top
                };
                hits.push(Hit {
                    id,
                    r: rectf(b.left, y, b.right, y),
                });
            }
        }
    }
    hits
}

/// Where control `id` really is, scrolled with `r` and not clipped (its
/// hit is empty while it is out of view).
pub fn full_rect(id: u32, r: RectF, s: f32, m: &SettingsModel) -> Option<RectF> {
    placed(r, s, m).into_iter().find_map(|(item, card)| {
        item_controls(&item, card, s, &m.rows)
            .into_iter()
            .find(|c| c.0 == id)
            .map(|c| c.1)
    })
}

/// What a row cuts off where it is drawn (measured as `draw_row` lays it): the name of the switch, app or
/// phone with this hit id, and whether a switch's line is cut.
pub fn cuts(id: u32, r: RectF, s: f32, m: &SettingsModel) -> (Option<String>, bool) {
    let wider = |font, t: &str, room: f32| {
        fluent::line_layout(font, s, t).is_some_and(|l| l.width() > room + 0.5)
    };
    for (item, card) in placed(r, s, m) {
        let Item::Row(row) = item else { continue };
        let (il, ir) = inner(card, s);
        let room = left_of(il, ir - 40.0 * s, s) - il;
        let named = |name: &str, room: f32| wider(Font::Body, name, room).then(|| name.to_owned());
        match row {
            Row::Toggle(k, title, line) if id_of(&SAction::Toggle(k), &m.rows) == id => {
                let line = toggle_line(&m.rows, k, line);
                return (named(title, room), wider(Font::Caption, line, room));
            }
            Row::App(i) if id_of(&SAction::Mute(i), &m.rows) == id => {
                return (m.rows.apps.get(i).and_then(|a| named(&a.0, room)), false);
            }
            _ => {}
        }
    }
    (None, false)
}

fn control(id: u32, m: &SettingsModel) -> Option<(super::Desc, Action)> {
    use super::{Desc, Role};
    if let Some((page, label)) = id
        .checked_sub(LINK)
        .and_then(|k| pages().get(k as usize).copied())
    {
        let mut d = Desc::new(label, Role::Radio).hint(page_hint(page));
        d.selected = m.sub == page;
        return Some((d, Action::SettingsPage(page)));
    }
    if id == BACK {
        let d = Desc::new("All settings", Role::Button).hint("Back to the list of pages");
        return Some((d, Action::Go(crate::main_window::Page::Settings)));
    }
    let rm = &m.rows;
    let card = rectf(0.0, 0.0, 800.0, 120.0);
    let (row, a) = items(rm, m.sub, &m.query).into_iter().find_map(|item| {
        let Item::Row(row) = item else { return None };
        let mut all = controls(&row, card, 1.0, rm).into_iter();
        let a = all.find(|(a, _)| id_of(a, rm) == id)?.0;
        Some((row, a))
    })?;
    let button = |name: &str, hint: &'static str| Desc::new(name, Role::Button).hint(hint);
    let toggle = |name: String, on| {
        let mut d = Desc::new(name, Role::Toggle);
        d.toggled = Some(on);
        d
    };
    let one_of = |group: &str, name: &'static str, on, hint: &'static str| {
        let mut d = Desc::new(format!("{group}: {name}"), Role::Radio)
            .title(name)
            .hint(hint);
        d.selected = on;
        d
    };
    let d = match (&row, &a) {
        (_, SAction::Theme(k)) => {
            let k = usize::from(*k);
            let n = ["System", "Light", "Dark"][k];
            let hint = [
                "Follows Windows' light or dark mode",
                "Always light",
                "Always dark",
            ][k];
            one_of("Theme", n, usize::from(rm.theme) == k, hint)
        }
        (_, SAction::Look(k)) => {
            let n = ["Native glass", "Relay glass"][usize::from(*k)];
            one_of(
                "Look",
                n,
                rm.look.min(1) == *k,
                "Changes the window's design",
            )
        }
        (Row::Choice(key, title, labels), SAction::Choice(_, k)) => {
            let hint = match key {
                ChoiceKey::Content => "How much of each notification this PC shows",
                ChoiceKey::Sound => "How phone notifications alert you",
                ChoiceKey::NoteTime => "How long Relay's own notifications stay",
                ChoiceKey::KeepText => "How long a message's text is saved on this PC",
            };
            let off = (!rm.choice_on(*key)).then_some(match key {
                ChoiceKey::NoteTime => "Turn on Remove automatically first",
                ChoiceKey::KeepText => "Without Windows Hello it is never saved",
                _ => NOTIFY_OFF,
            });
            one_of(title, labels[usize::from(*k)], rm.choice(*key) == *k, hint).off(off)
        }
        (_, SAction::Include(_)) => {
            let i = rm.phones.iter().position(|p| !p.on)?;
            let name = &rm.devices.get(i)?.0;
            button(
                &format!("Include {name} in Share clipboard"),
                "Shares the clipboard with this phone",
            )
            .title("Include")
        }
        (Row::Toggle(key, title, line), _) => {
            let mut d = toggle((*title).to_owned(), rm.get(*key));
            d.title = short_title(*key);
            d.off = why_off(rm, *key);
            // Three switches say something the row does not; the rest read the line the row shows.
            match key {
                Key::Auto => d.hint("Turning on asks for Windows Hello"),
                Key::Control => d.hint("Off means Relay asks each time"),
                Key::KeepHistory => d.hint("Turning off asks first, then deletes history"),
                _ => d.hint(toggle_line(rm, *key, line).to_owned()).on_screen(),
            }
        }
        (_, SAction::Toggle(_) | SAction::Choice(..)) => return None,
        (_, SAction::PhoneClipboard(..)) => return None,
        (_, SAction::Mute(i)) => {
            let (name, shown) = &rm.apps[*i];
            toggle(format!("Show notifications from {name}"), *shown)
                .hint("Shows or mutes this app's notifications on this PC")
                .off((!rm.notify).then_some(NOTIFY_OFF))
        }
        (_, SAction::OpenFolder) => button(
            "Open received files folder",
            "Opens the folder where files are saved",
        )
        .title("Open"),
        (_, SAction::ChangeFolder) => button(
            "Change received files folder",
            "Pick where received files are saved",
        )
        .title("Change"),
        (_, SAction::Camera(CameraAct::Toggle)) => button(
            "Camera: start or stop",
            "Uses the phone as a webcam, or stops",
        )
        .title(camera_label(
            rm.camera.as_ref().map_or(CameraButton::Start, |x| x.button),
        )),
        (_, SAction::Camera(CameraAct::Repair)) => {
            button("Repair camera", "Stops the camera and installs it again")
        }
        (_, SAction::Camera(CameraAct::OpenWindow)) => {
            button("Open camera window", "Shows the preview and checklist").title("Open")
        }
        (_, SAction::ClearHistory) => {
            button("Clear history", "Asks first, then deletes all history").title("Clear")
        }
        (_, SAction::OpenLogs) => button("Open log folder", "Opens the log folder").title("Open"),
        (_, SAction::ClearLogs) => {
            button("Clear all logs", "Asks first, then deletes all logs").title("Clear")
        }
        (_, SAction::CheckUpdates) => button(
            "Check for updates",
            "Looks for a new version, or opens its download page",
        )
        .title(update_label(rm.update_open)),
        (_, SAction::About(item)) => {
            let (_, line, label, name) = item.words();
            button(name, line).title(label)
        }
    };
    Some((d, Action::Settings(a)))
}

/// What the link to a Settings page says it holds.
fn page_hint(page: Page) -> &'static str {
    match page {
        Page::Devices => "Pause, Windows Hello for a phone, and removed phones",
        Page::Clipboard => "What is shared when you copy",
        Page::Notifications => "Which phone notifications appear here, and how",
        Page::Camera => "Your phone as a webcam",
        Page::Apps => "Which apps' notifications you see",
        Page::Files => "Where received files go",
        Page::Appearance => "Theme, look and hints",
        Page::General => "Start with Windows, control, Windows Hello, history and logs",
        Page::About => "Version, what's new, updates, help and licences",
    }
}

/// A shorter card title for a switch with a long name.
fn short_title(k: Key) -> Option<&'static str> {
    Some(match k {
        Key::Keep => "Keep in history",
        Key::AutoCopyText => "Copy shared text",
        Key::OpenLinks => "Open links right away",
        Key::ToastShowText => "Show shared text",
        Key::NotifyClear => "Clear on phone too",
        Key::NotifyOpen => "Open on phone",
        Key::NotifyOtp => "Copy one-time codes",
        Key::NotifyQuietMirror => "Quiet while mirroring",
        Key::NoteExpire => "Remove automatically",
        Key::Auto => "Accept files",
        Key::SendTo => "Explorer \u{201c}Send to\u{201d}",
        Key::Control => "Let phone control PC",
        Key::Lock => "Let phone lock PC",
        Key::UnlockGate => "Ask for Windows Hello",
        Key::AudioSkipConfirm => "Play PC audio unasked",
        _ => return None,
    })
}

pub fn describe(hit: &Hit, m: &SettingsModel) -> Option<super::Desc> {
    control(hit.id, m).map(|c| c.0)
}

pub fn click(hit: &Hit, m: &SettingsModel) -> Option<Action> {
    control(hit.id, m)
        .filter(|c| c.0.off.is_none())
        .map(|c| c.1)
}

/// Title over a caption line, in the card's upper part between `l` and `r`.
fn two_lines(c: &Canvas, card: RectF, l: f32, r: f32, title: &str, sub: &str, rgb: u32) {
    let s = c.s;
    let t = rectf(l, card.top + 13.0 * s, r, card.top + 35.0 * s);
    text(c, Font::Body, title, t, rgb, Align::Left);
    let b = rectf(l, card.top + 35.0 * s, r, card.top + 55.0 * s);
    text(c, Font::Caption, sub, b, c.p.text2, Align::Left);
}

/// The text column left of a right-hand control at `x`.
const fn camera_label(b: CameraButton) -> &'static str {
    match b {
        CameraButton::Start => "Start camera",
        CameraButton::Cancel => "Cancel",
        CameraButton::Stop => "Stop camera",
    }
}

const fn update_label(open: bool) -> &'static str {
    if open {
        "Open page"
    } else {
        "Check now"
    }
}

fn left_of(il: f32, x: f32, s: f32) -> f32 {
    (x - SPACE[2] * s).max(il)
}

/// Where a switch's knob stands (0 off, 1 on), `t` of the way through a change if it just changed.
fn knob(on: bool, t: Option<f32>) -> f32 {
    let t = t.unwrap_or(1.0);
    if on {
        t
    } else {
        1.0 - t
    }
}

/// Where `page` stands in the list of pages.
pub(crate) fn place_of(page: Page) -> Option<usize> {
    pages().iter().position(|(p, _)| *p == page)
}

/// The rectangle `t` of the way from `a` to `b`.
pub(crate) fn between(a: RectF, b: RectF, t: f32) -> RectF {
    let at = |a: f32, b: f32| a + (b - a) * t;
    rectf(
        at(a.left, b.left),
        at(a.top, b.top),
        at(a.right, b.right),
        at(a.bottom, b.bottom),
    )
}

fn draw_row(c: &Canvas, row: &Row, card: RectF, m: &Model, motion: &Moving, grouped: bool) {
    let (s, p) = (c.s, c.p);
    let (il, ir) = inner(card, s);
    let cy = (card.top + card.bottom) / 2.0;
    if !grouped && !matches!(row, Row::Header(_)) {
        widgets::card(c, card);
    }
    match row {
        Row::Header(t) => {
            let tr = rectf(card.left, card.top + 14.0 * s, card.right, card.bottom);
            text(c, Font::BodyStrong, t, tr, p.text, Align::Left);
        }
        Row::Theme => {
            let b = theme_buttons(card, s, m.relay);
            let tr = rectf(il, card.top, left_of(il, b[0].left, s), card.bottom);
            text(c, Font::Body, "Theme", tr, p.text, Align::Left);
            for (k, label) in ["System", "Light", "Dark"].iter().enumerate() {
                fluent::button(c, b[k], label, m.theme == k as u8);
            }
        }
        Row::Look => {
            let b = look_buttons(card, s, m.relay);
            let tr = rectf(il, card.top, left_of(il, b[0].left, s), card.bottom);
            text(c, Font::Body, "Look", tr, p.text, Align::Left);
            for (k, label) in ["Native glass", "Relay glass"].iter().enumerate() {
                fluent::button(c, b[k], label, m.look.min(1) == k as u8);
            }
        }
        Row::Toggle(k, title, sub) => {
            let enabled = toggle_enabled(m, *k);
            let rgb = if enabled { p.text } else { p.text2 };
            let include =
                (*k == Key::Share && m.include_target().is_some()).then(|| include_button(card, s));
            let right = left_of(il, include.map_or(ir - 40.0 * s, |b| b.left), s);
            two_lines(c, card, il, right, title, toggle_line(m, *k, sub), rgb);
            if let Some(b) = include {
                fluent::button(c, b, "Include", false);
            }
            let t = motion.knobs.iter().find(|n| n.0 == *k).map(|n| n.1);
            fluent::toggle_at(c, ir, cy, knob(m.get(*k), t), enabled);
        }
        Row::Choice(k, title, labels) => {
            let t = rectf(il, card.top + 12.0 * s, ir, card.top + 38.0 * s);
            let on = m.choice_on(*k);
            let rgb = if on { p.text } else { p.text2 };
            text(c, Font::Body, title, t, rgb, Align::Left);
            for (i, b) in choice_buttons(card, s, m.relay, labels.len())
                .iter()
                .enumerate()
            {
                if on {
                    fluent::button(c, *b, labels[i], m.choice(*k) == i as u8);
                } else {
                    fluent::button_of(c, *b, None, labels[i], fluent::ButtonKind::Off);
                }
            }
        }
        Row::App(i) => {
            let Some((name, shown)) = m.apps.get(*i) else {
                return;
            };
            let tr = rectf(il, card.top, left_of(il, ir - 40.0 * s, s), card.bottom);
            let rgb = if m.notify { p.text } else { p.text2 };
            text(c, Font::Body, name, tr, rgb, Align::Left);
            let t = motion.apps.iter().find(|n| n.0 == *i).map(|n| n.1);
            fluent::toggle_at(c, ir, cy, knob(*shown, t), m.notify);
        }
        Row::Folder => {
            let (open, change) = folder_buttons(card, s);
            let right = left_of(il, open.left, s);
            let t = rectf(il, card.top + 13.0 * s, right, card.top + 35.0 * s);
            text(
                c,
                Font::Body,
                "Save received files to",
                t,
                p.text,
                Align::Left,
            );
            let pr = rectf(il, card.top + 35.0 * s, right, card.top + 55.0 * s);
            let w = pr.right - pr.left;
            let shown = shorten_path(&m.save_dir, |t| text_width(c, Font::Caption, t) <= w);
            text(c, Font::Caption, &shown, pr, p.text2, Align::Left);
            fluent::button(c, open, "Open", false);
            fluent::button(c, change, "Change", true);
        }
        Row::About => {
            let version = format!("{} {}", APP_NAME, env!("CARGO_PKG_VERSION"));
            let fp = format!("This PC's fingerprint {}", m.my_fingerprint);
            two_lines(c, card, il, ir, &version, &fp, p.text);
        }
        Row::CameraStatus => {
            let (mark, title, detail, button, repair) = match &m.camera {
                Some(x) => (
                    x.mark,
                    x.title.as_str(),
                    x.detail.as_str(),
                    x.button,
                    x.repair,
                ),
                None => (
                    Mark::Idle,
                    "Camera is off",
                    "Use your phone as a webcam in any app",
                    CameraButton::Start,
                    false,
                ),
            };
            let (b, rb) = camera_buttons(card, s, repair);
            let dot = rectf(il, card.top + 19.0 * s, il + 10.0 * s, card.top + 29.0 * s);
            let colour = match mark {
                Mark::Ok => p.primary,
                Mark::Bad => p.danger,
                Mark::Wait | Mark::Idle => p.text2,
            };
            round_rect(
                c,
                &dot,
                Some((colour, 1.0)),
                None,
                fluent::pill(&dot),
                false,
            );
            let l = il + 22.0 * s;
            let right = left_of(l, b.left, s);
            let t = rectf(l, card.top + 12.0 * s, right, card.top + 36.0 * s);
            text(c, Font::Body, title, t, p.text, Align::Left);
            let d = rectf(l, card.top + 40.0 * s, right, card.bottom - 10.0 * s);
            text_wrapped(c, Font::Caption, detail, d, p.text2, Align::Left);
            fluent::button(c, b, camera_label(button), true);
            if let Some(rb) = rb {
                fluent::button(c, rb, "Repair camera", false);
            }
        }
        Row::CameraWindow => {
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            let sub = "Preview and the full checklist";
            two_lines(c, card, il, right, "Camera window", sub, p.text);
            fluent::button(c, b, "Open", false);
        }
        Row::Note(title, sub) => {
            let right = card.right - (il - card.left);
            two_lines(c, card, il, right, title, sub, p.text);
        }
        Row::ClearHistory => {
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            let sub = "Delete everything in History";
            two_lines(c, card, il, right, "Clear history", sub, p.text);
            fluent::button(c, b, "Clear", false);
        }
        Row::LogFolder => {
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            let w = right - il;
            let shown = shorten_path(&m.log_folder_text(), |t| {
                text_width(c, Font::Caption, t) <= w
            });
            two_lines(c, card, il, right, "Log folder", &shown, p.text);
            fluent::button(c, b, "Open", false);
        }
        Row::ClearLogs => {
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            let sub = format!(
                "Delete every log file ({})",
                settings_rows::log_size_text(m.log_bytes)
            );
            two_lines(c, card, il, right, "Clear all logs", &sub, p.text);
            fluent::button(c, b, "Clear", false);
        }
        Row::Updates => {
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            two_lines(
                c,
                card,
                il,
                right,
                "Check for updates",
                &m.update_note,
                p.text,
            );
            fluent::button(c, b, update_label(m.update_open), false);
        }
        Row::Extra(item) => {
            let (title, sub, label, _) = item.words();
            let b = right_button(card, s, 100.0, 18.0);
            let right = left_of(il, b.left, s);
            two_lines(c, card, il, right, title, sub, p.text);
            let copied = *item == crate::about::Item::Details && crate::copied::is("");
            let label = if copied { crate::copied::WORD } else { label };
            crate::copied::button(c, b, label);
        }
    }
}

/// A row that sits inside a section card (a header does not).
fn is_card_row(i: &Item) -> bool {
    matches!(i, Item::Row(r) if !matches!(r, Row::Header(_)))
}

/// First and last index of each run of neighbouring rows that share one section card in the Relay look.
fn card_runs(items: &[(Item, RectF)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < items.len() {
        if !is_card_row(&items[k].0) {
            k += 1;
            continue;
        }
        let mut e = k;
        while e + 1 < items.len() && is_card_row(&items[e + 1].0) {
            e += 1;
        }
        out.push((k, e));
        k = e + 1;
    }
    out
}

pub fn draw_head(c: &Canvas, line: RectF) {
    text(c, Font::Title, "Settings", line, c.p.text, Align::Left);
}

/// The title, the page links and the rows in view. The window draws the
/// search box's frame (it knows the focus) and owns the edit inside it.
pub fn draw(c: &mut Canvas, r: RectF, view: RectF, m: &SettingsModel, _hits: &[Hit]) {
    let (s, p) = (c.s, c.p);
    let link = |k| link_rect(r, view, s, k, m.rows.relay);
    let shown = panes(r.right - r.left, s, m);
    let listed = shown != Panes::Page;
    if m.rows.relay && listed {
        let (first, last) = (link(0), link(pages().len() - 1));
        let pad = PANEL_PAD * s;
        let panel = rectf(
            first.left - pad,
            first.top - pad,
            first.right + pad,
            last.bottom + pad,
        );
        widgets::card(c, panel);
    } else if !m.rows.relay {
        let (l, rr, _, _) = columns(r, s, false);
        let top = fixed_top(r, view, s);
        draw_head(c, rectf(l, top, rr, top + 40.0 * s));
    }
    let searching = !m.query.trim().is_empty();
    // The mark: under the page shown, or on its way there from the one just left.
    let moving = m.motion.from.filter(|_| !searching);
    let mark = place_of(m.sub).filter(|_| shown == Panes::Both && !searching);
    let mark = mark.map(|to| {
        let at = moving.map_or(to as f32, |(from, t)| from + (to as f32 - from) * t);
        let (lo, hi) = (at.floor(), at.ceil());
        between(link(lo as usize), link(hi as usize), at - lo)
    });
    if let Some(mark) = mark {
        crate::widgets::draw_selection(c, mark);
    }
    for (k, (page, name)) in pages().iter().enumerate().filter(|_| listed) {
        let lr = link(k);
        let on = *page == m.sub && !searching && shown == Panes::Both;
        let (_, ink) = crate::widgets::selected_style(&p);
        let t = rectf(lr.left + 16.0 * s, lr.top, lr.right, lr.bottom);
        let rgb = if on { ink } else { p.text2 };
        text(c, Font::Body, name, t, rgb, Align::Left);
    }
    let area = list_area(r, view, s, m.rows.relay);
    if area.bottom <= area.top {
        return;
    }
    // SAFETY: clip push/pop pair inside the surface's BeginDraw/EndDraw.
    unsafe {
        c.dc.PushAxisAlignedClip(
            &area,
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
        )
    };
    let fading = moving.is_some_and(|(_, t)| t < 1.0);
    if let Some((_, t)) = moving.filter(|_| fading) {
        crate::fluent::push_faded(c, area, t);
    }
    // The new page's rows rise the last few pixels into place.
    let mut body = r;
    let rise = moving.map_or(0.0, |(_, t)| (1.0 - t) * 8.0 * s);
    body.top += rise;
    body.bottom += rise;
    let items = placed(body, s, m);
    // The Relay look groups a run of rows into one section card split by hairlines; the row rects stay the same.
    let grouped = p.frost.is_some();
    if grouped {
        for (k, e) in card_runs(&items) {
            widgets::card(
                c,
                rectf(
                    items[k].1.left,
                    items[k].1.top,
                    items[e].1.right,
                    items[e].1.bottom,
                ),
            );
        }
    }
    let mut prev_row = false;
    for (n, (item, card)) in items.into_iter().enumerate() {
        let was_row = std::mem::replace(&mut prev_row, is_card_row(&item));
        if card.bottom <= area.top || card.top >= area.bottom {
            continue;
        }
        match item {
            Item::Back => {
                if let Some((_, b)) = item_controls(&Item::Back, card, s, &m.rows).first() {
                    fluent::button(c, *b, "All settings", false);
                }
            }
            Item::PageName(t) => {
                let tr = rectf(card.left, card.top + SPACE[1] * s, card.right, card.bottom);
                text(c, Font::Caption, t, tr, p.text2, Align::Left);
            }
            Item::Message(t) => text(c, Font::Body, t, card, p.text2, Align::Left),
            Item::Row(row) => {
                draw_row(c, &row, card, &m.rows, &m.motion, grouped);
                if grouped && n > 0 && !matches!(row, Row::Header(_)) && was_row {
                    let y = card.top - ITEM_GAP * s / 2.0;
                    widgets::row_divider(c, card, y);
                }
            }
        }
    }
    if fading {
        crate::fluent::pop_faded(c);
    }
    // SAFETY: pops the clip pushed above.
    unsafe { c.dc.PopAxisAlignedClip() };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fluent::rectf,
        settings_groups::{label_of, pages, OPTIONS},
        settings_rows::{rows, Action as SAction, CameraAct, Key, Model, Row},
    };

    #[test]
    fn rows_share_one_card_until_a_header_or_message_splits_them() {
        let r = rectf(0.0, 0.0, 10.0, 10.0);
        let row = || Item::Row(Row::Theme);
        let items = vec![
            (Item::PageName("Settings"), r),
            (row(), r),
            (row(), r),
            (Item::Row(Row::Header("More")), r),
            (row(), r),
            (Item::Message("none"), r),
            (row(), r),
        ];
        assert_eq!(card_runs(&items), vec![(1, 2), (4, 4), (6, 6)]);
        assert!(card_runs(&[]).is_empty());
    }

    #[test]
    fn every_hit_on_every_page_has_a_unique_name_and_role() {
        use std::collections::HashSet;
        for (p, _) in pages() {
            let m = on(p, model());
            let r = rectf(104.0, 56.0, 976.0, 3000.0);
            let view = rectf(80.0, 32.0, 1000.0, 532.0);
            let hits = layout(r, view, 1.0, &m);
            assert!(!hits.is_empty());
            let mut names = HashSet::new();
            let mut ids = HashSet::new();
            for h in hits {
                assert!(ids.insert(h.id), "duplicate hit id {}", h.id);
                let d =
                    describe(&h, &m).unwrap_or_else(|| panic!("hit {} of {p:?} undescribed", h.id));
                assert!(!d.name.is_empty());
                assert!(
                    names.insert(d.name.clone()),
                    "two controls named {:?}",
                    d.name
                );
            }
        }
    }

    #[test]
    fn rows_below_the_fold_have_hits_and_a_real_rect() {
        let m = on(Page::Notifications, model());
        let r = rectf(104.0, 56.0, 976.0, 3000.0);
        let view = rectf(80.0, 32.0, 1000.0, 300.0);
        let hits = layout(r, view, 1.0, &m);
        let below: Vec<_> = hits.iter().filter(|h| h.r.bottom <= h.r.top).collect();
        assert!(!below.is_empty());
        for h in below {
            let full = full_rect(h.id, r, 1.0, &m).expect("real rect");
            assert!(full.bottom > full.top);
        }
    }

    fn model() -> Model {
        Model {
            share: true,
            notify: true,
            // On, so the time choice under it is a control too.
            note_expire: true,
            // Windows Hello can run: the switch is a control, not a greyed row.
            unlock_available: true,
            unlock_reason: "Ask for Windows Hello before sensitive actions",
            apps: vec![("WhatsApp".into(), true), ("Gmail".into(), false)],
            devices: vec![
                ("Pixel 8".into(), "18CF-F6D8".into(), false),
                ("Galaxy".into(), "AB12-CD34".into(), true),
            ],
            phones: vec![
                settings_rows::PhoneShare {
                    id: "a".into(),
                    on: true,
                },
                settings_rows::PhoneShare {
                    id: "b".into(),
                    on: false,
                },
            ],
            share_line: Some("On, but not for Galaxy".into()),
            ..Default::default()
        }
    }

    fn on(sub: Page, rows: Model) -> SettingsModel {
        SettingsModel {
            rows,
            sub,
            query: String::new(),
            motion: Moving::default(),
            open: true,
        }
    }

    /// A tall pane, so every row is in view.
    fn pane() -> RectF {
        rectf(80.0, 32.0, 1000.0, 3032.0)
    }

    /// The content rect the window passes (pane minus its padding), unscrolled.
    fn content() -> RectF {
        let p = pane();
        rectf(p.left + 24.0, p.top + 24.0, p.right - 24.0, p.bottom - 24.0)
    }

    fn actions(m: &SettingsModel) -> Vec<Action> {
        layout(content(), pane(), 1.0, m)
            .iter()
            .filter_map(|h| click(h, m))
            .collect()
    }

    fn set(a: SAction) -> Action {
        Action::Settings(a)
    }

    fn labels(it: &[Item]) -> Vec<&'static str> {
        it.iter()
            .filter_map(|i| match i {
                Item::Row(r) => label_of(r),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn general_page_has_keep_history_and_clear() {
        let it = items(&model(), Page::General, "");
        let l = labels(&it);
        assert!(l.contains(&"Keep history"), "{l:?}");
        assert!(l.contains(&"Clear history"), "{l:?}");
        assert!(it
            .iter()
            .any(|i| matches!(i, Item::Row(Row::Toggle(Key::KeepHistory, ..)))));
        let rows_model = Model {
            keep_history: true,
            ..model()
        };
        assert!(rows_model.get(Key::KeepHistory));
        let a = actions(&on(Page::General, rows_model));
        assert!(a.contains(&set(SAction::Toggle(Key::KeepHistory))), "{a:?}");
        assert!(a.contains(&set(SAction::ClearHistory)), "{a:?}");
        // Search finds them too.
        assert!(labels(&items(&model(), Page::Devices, "history")).contains(&"Clear history"));
    }

    #[test]
    fn the_hello_area_switches_work_only_while_the_gate_is_on() {
        for (k, name) in [
            (Key::GateFiles, Page::Files),
            (Key::GateAudio, Page::Devices),
            (Key::GateControl, Page::Devices),
        ] {
            let gated = Model {
                unlock_gate: true,
                unlock_available: true,
                ..model()
            };
            assert!(actions(&on(name, gated)).contains(&set(SAction::Toggle(k))));
        }
        assert!(!toggle_enabled(
            &Model {
                unlock_gate: false,
                unlock_available: true,
                ..model()
            },
            Key::GateFiles
        ));
    }

    #[test]
    fn the_gate_can_be_turned_off_while_windows_hello_does_not_answer() {
        let broken = |gate| Model {
            unlock_gate: gate,
            unlock_available: false,
            ..model()
        };
        assert!(toggle_enabled(&broken(true), Key::UnlockGate));
        assert!(toggle_enabled(&broken(true), Key::GateFiles));
        // Turning it on still needs Hello.
        assert!(!toggle_enabled(&broken(false), Key::UnlockGate));
        assert!(!toggle_enabled(&broken(false), Key::GateFiles));
    }

    #[test]
    fn every_option_is_still_reachable() {
        // Every labelled row is on exactly one page, and every option the
        // old window offered is on some page.
        let m = model();
        let mut shown: Vec<&str> = Vec::new();
        for (p, _) in pages() {
            shown.extend(labels(&items(&m, p, "")));
        }
        let mut all: Vec<&str> = rows(&m).iter().filter_map(label_of).collect();
        shown.sort();
        all.sort();
        assert_eq!(shown, all, "each row drawn exactly once");
        for o in OPTIONS {
            assert!(shown.contains(o), "unreachable option {o}");
        }
    }

    #[test]
    fn every_control_maps_to_the_old_action() {
        let mut got = Vec::new();
        for (p, _) in pages() {
            got.extend(actions(&on(p, model())));
        }
        let mut want = vec![
            set(SAction::Theme(0)),
            set(SAction::Theme(1)),
            set(SAction::Theme(2)),
            set(SAction::Look(0)),
            set(SAction::Look(1)),
            set(SAction::ChangeFolder),
            set(SAction::OpenFolder),
            set(SAction::Include("b".into())),
            set(SAction::Mute(0)),
            set(SAction::Mute(1)),
            set(SAction::Camera(CameraAct::Toggle)),
            set(SAction::Camera(CameraAct::OpenWindow)),
            set(SAction::ClearHistory),
            set(SAction::OpenLogs),
            set(SAction::ClearLogs),
            set(SAction::CheckUpdates),
        ];
        use crate::settings_rows::ChoiceKey;
        for (k, n) in [
            (ChoiceKey::Content, 3),
            (ChoiceKey::Sound, 3),
            (ChoiceKey::NoteTime, 3),
            (ChoiceKey::KeepText, 4),
        ] {
            want.extend((0..n).map(|i| set(SAction::Choice(k, i))));
        }
        for k in [
            Key::Share,
            Key::ShareImages,
            Key::Passwords,
            Key::Keep,
            Key::AutoCopyText,
            Key::ToastShowText,
            Key::AnnounceReceived,
            Key::NoteExpire,
            Key::OpenLinks,
            Key::FollowRemoval,
            Key::ScreenSharp,
            Key::Auto,
            Key::SendTo,
            Key::Pause,
            Key::Startup,
            Key::Control,
            Key::UnlockGate,
            Key::Notify,
            Key::NotifyLock,
            Key::NotifyClear,
            Key::NotifyOpen,
            Key::NotifyOtp,
            Key::NotifyQuietMirror,
            Key::KeepHistory,
            Key::KeepLogs,
            Key::AudioSkipConfirm,
        ] {
            want.push(set(SAction::Toggle(k)));
        }
        for w in &want {
            assert!(got.contains(w), "missing {w:?}");
        }
        // Plus a link to every page on every page.
        let links = got
            .iter()
            .filter(|a| matches!(a, Action::SettingsPage(_)))
            .count();
        assert_eq!(links, pages().len() * pages().len());
    }

    #[test]
    fn repair_shows_only_when_the_camera_offers_it() {
        use crate::camera_status::{CameraButton, Mark, Summary};
        let mut m = model();
        m.camera = Some(Summary {
            mark: Mark::Bad,
            title: "Camera needs repair".into(),
            detail: "Something broke".into(),
            button: CameraButton::Start,
            repair: true,
        });
        let a = actions(&on(Page::Camera, m));
        assert!(a.contains(&set(SAction::Camera(CameraAct::Repair))));
        let a = actions(&on(Page::Camera, model()));
        assert!(!a.contains(&set(SAction::Camera(CameraAct::Repair))));
    }

    #[test]
    fn disabled_rows_take_no_clicks() {
        let m = Model {
            share: false,
            notify: false,
            note_expire: false,
            ..model()
        };
        let clip = actions(&on(Page::Clipboard, m.clone()));
        assert!(clip.contains(&set(SAction::Toggle(Key::Share))));
        assert!(!clip.contains(&set(SAction::Toggle(Key::Passwords))));
        assert!(!clip.contains(&set(SAction::Toggle(Key::ShareImages))));
        let n = actions(&on(Page::Notifications, m.clone()));
        let set_only: Vec<_> = n
            .iter()
            .filter(|a| matches!(a, Action::Settings(_)))
            .collect();
        // Only the two switches: nothing under a switch that is off takes a click.
        assert_eq!(
            set_only,
            [
                &set(SAction::Toggle(Key::Notify)),
                &set(SAction::Toggle(Key::NoteExpire))
            ]
        );
        let apps = actions(&on(Page::Apps, m));
        assert!(apps.iter().all(|a| matches!(a, Action::SettingsPage(_))));
    }

    #[test]
    fn page_links_open_each_page_and_stay_during_a_search() {
        let mut m = on(Page::Devices, model());
        m.query = "camera".into();
        let a = actions(&m);
        for (p, _) in pages() {
            assert!(a.contains(&Action::SettingsPage(p)), "{p:?}");
        }
    }

    #[test]
    fn a_page_opens_on_its_first_row_level_with_the_links() {
        let r = rectf(0.0, 0.0, 1100.0, 800.0);
        let mut m = model();
        m.relay = true;
        for (page, name) in pages() {
            let m = on(page, m.clone());
            let (first, card) = placed(r, 1.0, &m).remove(0);
            assert!(
                matches!(first, Item::Row(_)),
                "{name} starts with {first:?}"
            );
            assert_eq!(
                card.top,
                link_rect(r, r, 1.0, 0, true).top - PANEL_PAD,
                "{name}"
            );
        }
    }

    #[test]
    fn both_settings_panes_start_level() {
        for relay in [false, true] {
            // Relay's content is its pane; Native's is padded alike at the top and the left.
            let view = pane();
            let r = if relay { view } else { content() };
            let rows = Model { relay, ..model() };
            for (page, name) in pages() {
                let m = on(page, rows.clone());
                let pad = if relay { PANEL_PAD } else { 0.0 };
                let list = link_rect(r, view, 1.0, 0, relay).top - pad;
                assert_eq!(placed(r, 1.0, &m)[0].1.top, list, "{name}, relay {relay}");
            }
        }
    }

    /// Buttons in a row of choices end where the switches and other buttons do.
    #[test]
    fn choices_end_on_the_rows_inset_in_both_looks() {
        for relay in [false, true] {
            let card = rectf(0.0, 0.0, 600.0, 100.0);
            let rows_of = Model { relay, ..model() };
            for (page, name) in pages() {
                for item in items(&rows_of, page, "") {
                    let Item::Row(row @ (Row::Theme | Row::Look | Row::Choice(..))) = item else {
                        continue;
                    };
                    let end = controls(&row, card, 1.0, &rows_of)
                        .iter()
                        .map(|c| c.1.right)
                        .fold(0.0, f32::max);
                    assert!((end - 584.0).abs() < 0.05, "{name} {relay}: {end}");
                }
            }
        }
    }

    /// One phone list is enough: the Devices page has it, and Pair a phone is in the side bar.
    #[test]
    fn settings_rows_are_one_height_and_no_phone_is_listed_again() {
        for (page, name) in pages() {
            for item in items(&model(), page, "") {
                let Item::Row(row) = &item else { continue };
                if !matches!(row, Row::Choice(..) | Row::CameraStatus) {
                    assert_eq!(item_height(&item), 68.0, "{name}: {row:?}");
                }
            }
            assert!(
                !actions(&on(page, model()))
                    .iter()
                    .any(|a| matches!(a, Action::Settings(SAction::PhoneClipboard(..)))),
                "{name}"
            );
        }
    }

    #[test]
    fn below_752_the_list_opens_a_page_with_a_way_back() {
        use crate::main_window::Page as Nav;
        for relay in [false, true] {
            let r = rectf(0.0, 0.0, 512.0, 2000.0);
            let mut m = on(Page::Files, Model { relay, ..model() });
            let got = |m: &SettingsModel| -> Vec<Action> {
                layout(r, r, 1.0, m)
                    .iter()
                    .filter_map(|h| click(h, m))
                    .collect()
            };
            let links = |a: &[Action]| {
                a.iter()
                    .filter(|a| matches!(a, Action::SettingsPage(_)))
                    .count()
            };
            let back = Action::Go(Nav::Settings);
            // The list alone.
            m.open = false;
            let a = got(&m);
            assert_eq!((links(&a), a.len()), (9, 9), "relay {relay}");
            assert!(content_height(512.0, 1.0, &m) <= 480.0 - 40.0 - 64.0);
            // A page alone, with the way back first.
            m.open = true;
            let a = got(&m);
            assert_eq!(links(&a), 0, "relay {relay}");
            assert_eq!(a[0], back);
            assert!(a.contains(&set(SAction::ChangeFolder)));
            let h = content_height(512.0, 1.0, &m);
            for x in layout(r, r, 1.0, &m) {
                assert!(x.r.left >= r.left && x.r.right <= r.right && x.r.bottom <= h);
            }
            // A search shows its rows whether or not a page was open.
            m.open = false;
            m.query = "camera".into();
            let a = got(&m);
            assert_eq!(links(&a), 0);
            assert!(!a.contains(&back) && !a.is_empty());
            // From 752 they stand side by side.
            let wide = rectf(0.0, 0.0, 752.0, 2000.0);
            m.query.clear();
            let a: Vec<_> = layout(wide, wide, 1.0, &m)
                .iter()
                .filter_map(|h| click(h, &m))
                .collect();
            assert_eq!(links(&a), 9);
            assert!(!a.contains(&back) && a.contains(&set(SAction::ChangeFolder)));
        }
    }

    #[test]
    fn a_page_with_nothing_to_list_says_why_and_sizes_read_the_one_way() {
        for (page, name) in pages() {
            assert!(!items(&Model::default(), page, "").is_empty(), "{name}");
        }
        assert_eq!(settings_rows::log_size_text(12_000_000), "12 MB");
    }

    #[test]
    fn search_lists_matches_from_every_page() {
        let it = items(&model(), Page::Devices, "camera");
        assert!(it.iter().any(|i| matches!(i, Item::PageName("Camera"))));
        assert!(labels(&it).contains(&"Camera status"));
        assert!(labels(&it).contains(&"Camera window"));
        let none = items(&model(), Page::Devices, "zzzz");
        assert!(matches!(none[..], [Item::Message(_)]));
        // A blank query shows the page itself.
        let page = items(&model(), Page::Files, "   ");
        assert!(matches!(page[0], Item::Row(_)));
        // The search result rows take clicks.
        let mut m = on(Page::Devices, model());
        m.query = "camera".into();
        assert!(actions(&m).contains(&set(SAction::Camera(CameraAct::OpenWindow))));
    }

    #[test]
    fn hit_ids_follow_their_app() {
        let m = on(Page::Apps, model());
        let gmail = layout(content(), pane(), 1.0, &m)
            .into_iter()
            .find(|h| click(h, &m) == Some(set(SAction::Mute(1))))
            .expect("Gmail");
        // A new app sorts in before it: the same id still means Gmail.
        let mut rows = model();
        rows.apps.insert(0, ("Calendar".into(), true));
        let m2 = on(Page::Apps, rows);
        assert_eq!(click(&gmail, &m2), Some(set(SAction::Mute(2))));
    }

    #[test]
    fn two_apps_with_one_name_get_distinct_ids() {
        let mut rows = model();
        rows.apps = vec![("Mail".into(), true), ("Mail".into(), true)];
        let m = on(Page::Apps, rows);
        let hits = layout(content(), pane(), 1.0, &m);
        let mut ids: Vec<u32> = hits.iter().map(|h| h.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "hit ids are unique");
        let a = actions(&m);
        assert!(a.contains(&set(SAction::Mute(0))) && a.contains(&set(SAction::Mute(1))));
    }

    #[test]
    fn search_box_and_page_links_stay_put_while_the_rows_scroll() {
        let m = on(Page::Notifications, model());
        let view = rectf(80.0, 32.0, 1000.0, 532.0);
        let c = rectf(104.0, 56.0, 976.0, 508.0);
        let off = 200.0;
        let scrolled = rectf(c.left, c.top - off, c.right, c.top - off + 2000.0);
        assert_eq!(
            search_rect(c, view, 1.0, false),
            search_rect(scrolled, view, 1.0, false)
        );
        let sb = search_rect(c, view, 1.0, false);
        assert!(sb.top >= view.top && sb.bottom < view.bottom && sb.right <= c.right);
        let links = |r| -> Vec<Hit> {
            layout(r, view, 1.0, &m)
                .into_iter()
                .filter(|h| matches!(click(h, &m), Some(Action::SettingsPage(_))))
                .collect()
        };
        assert_eq!(links(c), links(scrolled));
        // A row scrolled up under the search box takes no clicks there.
        for h in layout(scrolled, view, 1.0, &m) {
            // (A control out of view has an empty hit: it takes no clicks.)
            if h.r.bottom > h.r.top && matches!(click(&h, &m), Some(Action::Settings(_))) {
                assert!(h.r.top > sb.bottom, "{h:?} under the search box");
                assert!(h.r.bottom <= view.bottom + 0.5);
                assert!(h.r.left >= sb.left - 0.5, "rows sit right of the links");
            }
        }
    }

    #[test]
    fn content_height_covers_every_row() {
        for (p, _) in pages() {
            let m = on(p, model());
            for s in [1.0, 1.5] {
                let r = rectf(0.0, 0.0, 900.0, 10.0);
                let h = content_height(900.0, s, &m);
                let tall = rectf(-24.0, -24.0, 924.0, 10_000.0);
                // The rows scroll; the page links are fixed in the pane.
                for x in layout(r, tall, s, &m) {
                    if matches!(click(&x, &m), Some(Action::Settings(_))) {
                        assert!(x.r.bottom <= h * s + 0.5, "{p:?} at {s}");
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_rows_keep_their_controls_inside() {
        // The narrowest window: 640 px minus the rail and padding.
        let view = rectf(80.0, 32.0, 640.0, 3032.0);
        let c = rectf(104.0, 56.0, 616.0, 3008.0);
        for (p, _) in pages() {
            let m = on(p, model());
            for h in layout(c, view, 1.0, &m) {
                assert!(h.r.left >= c.left && h.r.right <= c.right, "{p:?} {h:?}");
                assert!(h.r.right > h.r.left);
            }
        }
    }

    #[test]
    fn every_page_and_a_search_draw_in_a_hidden_window() {
        use crate::d2d::{Backdrop, Surface};
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
                .expect("surface");
        let mut rows = model();
        rows.camera = Some(crate::camera_status::Summary {
            mark: crate::camera_status::Mark::Bad,
            title: "Camera needs repair".into(),
            detail: "A long explanation that wraps onto more than one line ".repeat(4),
            button: crate::camera_status::CameraButton::Stop,
            repair: true,
        });
        let mut models: Vec<SettingsModel> =
            pages().iter().map(|(p, _)| on(*p, rows.clone())).collect();
        let mut q = on(Page::Devices, rows);
        q.query = "camera".into();
        models.push(q);
        surface
            .draw(|dc| {
                let mut c = Canvas {
                    dc,
                    s: 1.5,
                    p: fluent::palette(),
                };
                let (view, r) = (
                    rectf(80.0, 32.0, 900.0, 600.0),
                    rectf(104.0, -100.0, 876.0, 2000.0),
                );
                for m in &models {
                    let hits = layout(r, view, 1.5, m);
                    draw(&mut c, r, view, m, &hits);
                }
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    #[test]
    fn long_save_paths_keep_the_folder_name() {
        let fits = |n: usize| move |t: &str| t.chars().count() <= n;
        let p = r"C:\Users\Alex Kim\Documents\Relay\Received";
        assert_eq!(shorten_path(p, fits(100)), p);
        assert_eq!(shorten_path(p, fits(28)), "C:\\\u{2026}\\Relay\\Received");
        assert_eq!(shorten_path(p, fits(18)), "C:\\\u{2026}\\Received");
        // Not even that fits: the folder name alone, after the ellipsis.
        assert_eq!(shorten_path(p, fits(5)), "\u{2026}\\Received");
        // A UNC share keeps its server and share.
        let u = r"\\server\share\a\b\Folder";
        assert_eq!(
            shorten_path(u, fits(24)),
            "\\\\server\\share\\\u{2026}\\Folder"
        );
        assert_eq!(shorten_path("Folder", fits(3)), "Folder");
    }

    #[test]
    fn the_query_is_capped() {
        let q = "x".repeat(QUERY_MAX + 10);
        assert_eq!(clamp_query(&q).chars().count(), QUERY_MAX);
        assert_eq!(clamp_query("cam"), "cam");
    }

    #[test]
    fn a_character_outside_the_bmp_is_never_split() {
        let q = format!("{}\u{1f4f7}x", "a".repeat(QUERY_MAX - 1));
        let c = clamp_query(&q);
        assert_eq!(c.chars().count(), QUERY_MAX);
        assert!(c.ends_with('\u{1f4f7}'));
    }
}
