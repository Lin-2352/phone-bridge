//! Devices: the paired devices, each with its fingerprint (or the
//! "Reinstalled or reset" note) and Remove, and "Pair a phone". Remove and
//! Pair take the same paths as the tray (Remove asks first).

use pb_identity::PeerId;
use pb_protocol::control::DeviceState;

use crate::{
    fluent::{self, rectf, text, Align, Canvas, Font, RectF},
    flyout,
    pages::{Action, Hit},
    settings_rows,
    tokens::SPACE,
    widgets,
};

/// What one paired phone is doing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceLive {
    pub id: PeerId,
    pub connected: bool,
    /// Percent and whether it is charging, while the phone says.
    pub battery: Option<(u8, bool)>,
}

/// The battery as a phone reports it; a level over 100 reads as none.
pub fn battery(state: Option<&DeviceState>) -> Option<(u8, bool)> {
    let s = state?;
    let level = s.battery.filter(|&b| b <= 100)?;
    Some((level as u8, s.charging))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevicesModel {
    /// (name, short fingerprint, answers as a different device now), in
    /// the tray's peer order (Remove names a device by its index).
    pub devices: Vec<(String, String, bool)>,
    /// Each phone's state, in the order of `devices`.
    pub live: Vec<DeviceLive>,
    /// Index of the default device (sends go there when none is chosen), if any.
    pub default: Option<usize>,
    /// The Relay look is on.
    pub relay: bool,
    /// Share clipboard is on.
    pub share: bool,
    /// Each paired phone's own clipboard switch, in the order of `devices`.
    pub phones: Vec<settings_rows::PhoneShare>,
}

impl DevicesModel {
    /// Whether row `k` offers "Make default": there is a choice, and it is not the default already.
    fn can_make_default(&self, k: usize) -> bool {
        self.devices.len() > 1 && self.default != Some(k)
    }
}

/// The line under a device's name, and whether it is a warning (drawn in
/// the danger colour).
pub fn note(d: &(String, String, bool)) -> (String, bool) {
    (settings_rows::device_note(&d.1, d.2), d.2)
}

/// Hit ids.
const PAIR: u32 = 1;
/// The same on Relay's head, once a phone is paired.
pub const PAIR_HEAD: u32 = 2;
const REMOVE: u32 = 10;
const MAKE_DEFAULT: u32 = 1000;
const RENAME: u32 = 500;
const SHARE: u32 = 2000;

/// Sizes in logical px.
const EMPTY_H: f32 = 184.0;
const ROW_H: f32 = 64.0;
const REMOVE_W: f32 = 88.0;
/// An icon button: a third worded one would squeeze the words on a narrow window.
const RENAME_W: f32 = 32.0;
const DEFAULT_W: f32 = 120.0;
const PAIR_W: f32 = 128.0;
const BUTTON_H: f32 = 32.0;
/// The line under a device's row with its clipboard switch.
const SHARE_H: f32 = 40.0;

/// How far the switch row's hit reaches past its words and switch. Relay's light stands 4 px inside the hit.
const SHARE_PAD: f32 = SPACE[2];

/// Inside the switch row's hit and highlight: where its words start and its switch ends.
fn share_content(hit: RectF, s: f32) -> RectF {
    let pad = SHARE_PAD * s;
    rectf(hit.left + pad, hit.top, hit.right - pad, hit.bottom)
}

/// A row whose warning takes two lines.
const TALL_ROW_H: f32 = 80.0;
const EMPTY_BODY: &str = "Pair your phone to send files, share the clipboard and more.";

struct DeviceRow {
    row: RectF,
    /// The glyph's 20 px box.
    icon: RectF,
    name: RectF,
    note: RectF,
    remove: RectF,
    make_default: RectF,
    rename: RectF,
    share: Option<RectF>,
}

/// Where everything goes, in pixels.
struct Parts {
    title: RectF,
    /// The card: the device rows, or Native's empty state.
    card: RectF,
    rows: Vec<DeviceRow>,
    pair: RectF,
    /// The Relay look's empty page.
    empty: Option<widgets::EmptyPage>,
    bottom: f32,
}

/// Row `k`'s line under the name, as drawn.
fn note_line(m: &DevicesModel, k: usize) -> String {
    let (line, _) = note(&m.devices[k]);
    if m.default == Some(k) && m.devices.len() > 1 {
        format!("Default \u{b7} {line}")
    } else {
        line
    }
}

fn parts(r: RectF, view: RectF, s: f32, m: &DevicesModel) -> Parts {
    let g = widgets::grid(m.relay);
    let left = r.left + g.side * s;
    let right = (r.right - g.side * s).max(left);
    let title = widgets::title_line(r, view, s, m.relay);
    let first = r.top + g.first * s;
    if m.devices.is_empty() {
        let card = rectf(left, first, right, first + EMPTY_H * s);
        if m.relay {
            let area = rectf(left, first, right, (r.bottom - g.foot * s).max(card.bottom));
            let e = widgets::empty_page(area, s, EMPTY_BODY, PAIR_W);
            return Parts {
                title,
                card,
                rows: Vec::new(),
                pair: e.button,
                bottom: card.bottom.max(e.button.bottom) + g.foot * s,
                empty: Some(e),
            };
        }
        let cx = (left + right) / 2.0;
        let pair = rectf(
            cx - PAIR_W * s / 2.0,
            card.bottom - (SPACE[4] + BUTTON_H) * s,
            cx + PAIR_W * s / 2.0,
            card.bottom - SPACE[4] * s,
        );
        return Parts {
            title,
            card,
            rows: Vec::new(),
            pair,
            empty: None,
            bottom: card.bottom + g.foot * s,
        };
    }
    let mut y = first;
    let rows: Vec<DeviceRow> = (0..m.devices.len())
        .map(|k| {
            let end = (right - g.end * s).max(left);
            let remove_l = (end - REMOVE_W * s).max(left);
            let default_r = (remove_l - g.buttons * s).max(left);
            let default_l = (default_r - DEFAULT_W * s).max(left);
            let icon_l = left + g.icon * s;
            let words = icon_l + (20.0 + g.words) * s;
            let rename_r = if m.can_make_default(k) {
                (default_l - g.buttons * s).max(left)
            } else {
                default_r
            };
            let rename_l = (rename_r - RENAME_W * s).max(left);
            let first_button = rename_l;
            let words_r = (first_button.max(words + 1.0) - SPACE[2] * s).max(words);
            // A warning that does not fit one line gets a second one instead of being cut.
            let (high, line) =
                fluent::wrapped_height(Font::Caption, s, &note_line(m, k), words_r - words);
            let (h, lines) = if high > 1.5 * line {
                // A narrow window, with three buttons beside the words, can need a third line.
                let n = (high / line).round().max(2.0);
                (
                    TALL_ROW_H * s + (n - 2.0) * 16.0 * s,
                    n * line.max(16.0 * s),
                )
            } else {
                (ROW_H * s, 18.0 * s)
            };
            let row = rectf(left, y, right, y + h);
            y = row.bottom;
            // The highlight reaches a little past the words and the switch, and clears the card's edge below.
            let pad = SHARE_PAD * s;
            let share =
                (k < m.phones.len()).then(|| rectf(words - pad, y, end + pad, y + SHARE_H * s));
            y = share.map_or(y, |r| r.bottom + SPACE[1] * s);
            let cy = (row.top + row.bottom) / 2.0;
            // The words are centred as one block, whichever height they have.
            let mid = cy - (lines - 18.0 * s) / 2.0;
            let button =
                |l: f32, r: f32| rectf(l, cy - BUTTON_H * s / 2.0, r, cy + BUTTON_H * s / 2.0);
            DeviceRow {
                row,
                icon: rectf(icon_l, cy - 10.0 * s, icon_l + 20.0 * s, cy + 10.0 * s),
                name: rectf(words, mid - 20.0 * s, words_r, mid),
                note: rectf(words, mid, words_r, mid + lines),
                remove: button(remove_l, end),
                make_default: button(default_l, default_r),
                rename: button(rename_l, rename_r),
                share,
            }
        })
        .collect();
    let card = rectf(left, first, right, y);
    let pt = card.bottom + SPACE[3] * s;
    let pair = if m.relay {
        head_pair(title, s)
    } else {
        rectf(left, pt, left + PAIR_W * s, pt + BUTTON_H * s)
    };
    Parts {
        title,
        card,
        rows,
        pair,
        empty: None,
        bottom: if m.relay { card } else { pair }.bottom + g.foot * s,
    }
}

/// Pair a phone at the end of the title's line.
fn head_pair(line: RectF, s: f32) -> RectF {
    rectf(
        (line.right - PAIR_W * s).max(line.left),
        line.top,
        line.right,
        line.bottom,
    )
}

pub fn layout(r: RectF, view: RectF, s: f32, m: &DevicesModel) -> Vec<Hit> {
    let p = parts(r, view, s, m);
    let mut hits: Vec<Hit> = Vec::new();
    for (k, row) in p.rows.iter().enumerate() {
        hits.push(Hit {
            id: REMOVE + k as u32,
            r: row.remove,
        });
        if m.can_make_default(k) {
            hits.push(Hit {
                id: MAKE_DEFAULT + k as u32,
                r: row.make_default,
            });
        }
    }
    for (k, row) in p.rows.iter().enumerate() {
        hits.push(Hit {
            id: RENAME + k as u32,
            r: row.rename,
        });
    }
    for (k, row) in p.rows.iter().enumerate() {
        hits.extend(row.share.map(|r| Hit {
            id: SHARE + k as u32,
            r,
        }));
    }
    hits.push(Hit {
        id: if m.relay && !m.devices.is_empty() {
            PAIR_HEAD
        } else {
            PAIR
        },
        r: p.pair,
    });
    hits
}

/// The phone a row's control belongs to.
pub fn phone_of_hit(id: u32) -> Option<usize> {
    if id == PAIR || id == PAIR_HEAD {
        return None;
    }
    let base = [REMOVE, RENAME, MAKE_DEFAULT, SHARE]
        .into_iter()
        .filter(|&b| id >= b)
        .max()?;
    Some((id - base) as usize)
}

/// A phone's row under a point, as the id of its Rename button.
pub fn row_at(r: RectF, view: RectF, s: f32, m: &DevicesModel, (x, y): (f32, f32)) -> Option<u32> {
    let p = parts(r, view, s, m);
    let k = p.rows.iter().position(|row| {
        x >= row.row.left && x <= row.row.right && y >= row.row.top && y < row.row.bottom
    })?;
    Some(RENAME + k as u32)
}

/// Where row `k`'s name is typed: over its two lines.
pub fn field(r: RectF, s: f32, m: &DevicesModel, k: usize) -> Option<RectF> {
    let p = parts(r, r, s, m);
    let row = p.rows.get(k)?;
    let mid = (row.row.top + row.row.bottom) / 2.0;
    let half = crate::search_box::HEIGHT * s / 2.0;
    Some(rectf(row.name.left, mid - half, row.name.right, mid + half))
}

/// `width` in pixels; the height in logical px.
pub fn content_height(width: f32, s: f32, m: &DevicesModel) -> f32 {
    let page = rectf(0.0, 0.0, width, 0.0);
    parts(page, page, s, m).bottom / s
}

/// The title, and on Relay's head Pair a phone once there is one.
pub fn draw_head(c: &mut Canvas, line: RectF, m: &DevicesModel) {
    text(c, Font::Title, "Devices", line, c.p.text, Align::Left);
    if m.relay && !m.devices.is_empty() {
        let pair = head_pair(line, c.s);
        fluent::button(c, pair, crate::strings::PAIR_DEVICE, true);
    }
}

pub fn draw(c: &mut Canvas, r: RectF, view: RectF, m: &DevicesModel) {
    let (s, pal) = (c.s, c.p);
    let p = parts(r, view, s, m);
    if !m.relay {
        draw_head(c, p.title, m);
    }
    let (glyph, none) = (fluent::glyph::PHONE, "No phone paired");
    if let Some(e) = &p.empty {
        widgets::draw_empty_page(c, e, glyph, none, EMPTY_BODY);
    } else {
        widgets::card(c, p.card);
        if m.devices.is_empty() {
            let mut words = p.card;
            words.bottom -= (SPACE[4] + BUTTON_H) * s;
            widgets::empty_state(c, words, glyph, none, EMPTY_BODY);
        }
    }
    for (k, (d, row)) in m.devices.iter().zip(&p.rows).enumerate() {
        let (tone, plain) = if d.2 {
            (pal.danger, pal.danger)
        } else {
            (pal.primary, pal.text2)
        };
        if k > 0 {
            widgets::row_divider(c, p.card, row.row.top);
        }
        widgets::lead_icon(c, fluent::glyph::PHONE, row.icon, tone, plain);
        text(c, Font::Body, &d.0, row.name, pal.text, Align::Left);
        let rgb = if d.2 { pal.danger } else { pal.text2 };
        let line = note_line(m, k);
        if row.note.bottom - row.note.top > 20.0 * s {
            fluent::text_wrapped(c, Font::Caption, &line, row.note, rgb, Align::Left);
        } else {
            text(c, Font::Caption, &line, row.note, rgb, Align::Left);
        }
        if m.can_make_default(k) {
            fluent::button(c, row.make_default, "Make default", false);
        }
        fluent::button(c, row.rename, "", false);
        fluent::icon(c, fluent::glyph::RENAME, row.rename, pal.text);
        fluent::button(c, row.remove, "Remove", false);
        if let (Some(hit), Some(phone)) = (row.share, m.phones.get(k)) {
            let r = share_content(hit, s);
            let words = rectf(r.left, r.top, (r.right - 48.0 * s).max(r.left), r.bottom);
            let rgb = if m.share { pal.text } else { pal.text2 };
            let label = "Share clipboard with this phone";
            text(c, Font::Body, label, words, rgb, Align::Left);
            let cy = (r.top + r.bottom) / 2.0;
            fluent::toggle(c, r.right, cy, phone.on, m.share);
        }
    }
    if !m.relay || m.devices.is_empty() {
        fluent::button(c, p.pair, crate::strings::PAIR_DEVICE, true);
    }
}

/// The phone's name, if the row of the button with this hit id cuts it off.
pub fn name_cut(id: u32, r: RectF, view: RectF, s: f32, m: &DevicesModel) -> Option<String> {
    let k = match id {
        REMOVE..RENAME => id - REMOVE,
        RENAME..MAKE_DEFAULT => id - RENAME,
        MAKE_DEFAULT..SHARE => id - MAKE_DEFAULT,
        _ => return None,
    } as usize;
    let name = &m.devices.get(k)?.0;
    let at = parts(r, view, s, m).rows.get(k)?.name;
    let width = fluent::line_layout(Font::Body, s, name)?.width();
    (width > at.right - at.left + 0.5).then(|| name.clone())
}

fn control(id: u32, m: &DevicesModel) -> Option<(super::Desc, Action)> {
    let at = |base: u32| (id - base) as usize;
    let name = |i: usize| Some(&m.devices.get(i)?.0);
    let d = |name: String| super::Desc::new(name, super::Role::Button);
    let (desc, action) = match id {
        PAIR | PAIR_HEAD => (
            d(crate::strings::PAIR_DEVICE.to_owned()).hint("Shows a code to scan with the phone"),
            Action::Flyout(flyout::Action::Pair),
        ),
        REMOVE..RENAME => (
            d(format!("Remove {}", name(at(REMOVE))?))
                .title("Remove")
                .hint("Asks first, then unpairs this phone"),
            Action::Unpair(at(REMOVE)),
        ),
        RENAME..MAKE_DEFAULT => (
            d(format!("Rename {}", name(at(RENAME))?))
                .title("Rename")
                .hint("Edit this phone's name")
                .keys("F2")
                .icon_only(),
            Action::StartRename(at(RENAME)),
        ),
        MAKE_DEFAULT..SHARE => (
            d(format!(
                "Make {} the default device",
                name(at(MAKE_DEFAULT))?
            ))
            .title("Make default")
            .hint("Sends go to this phone unless you pick another"),
            Action::MakeDefault(at(MAKE_DEFAULT)),
        ),
        SHARE.. => {
            let phone = m.phones.get(at(SHARE))?;
            let name = format!("Share clipboard with {}", name(at(SHARE))?);
            let mut desc = super::Desc::new(name, super::Role::Toggle)
                .title("Share clipboard")
                .hint("What you copy goes to this phone, and what it copies comes here")
                .off((!m.share).then_some("Turn on Share clipboard first"));
            desc.toggled = Some(phone.on);
            let flip = settings_rows::Action::PhoneClipboard(phone.id.clone(), !phone.on);
            (desc, Action::Settings(flip))
        }
        _ => return None,
    };
    Some((desc, action))
}

pub fn describe(hit: &Hit, m: &DevicesModel) -> Option<super::Desc> {
    control(hit.id, m).map(|c| c.0)
}

pub fn click(hit: &Hit, m: &DevicesModel) -> Option<Action> {
    control(hit.id, m).map(|c| c.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fluent::rectf, flyout, settings_rows};

    #[test]
    fn every_hit_has_a_name() {
        for m in [model(), DevicesModel::default()] {
            for h in layout(page(), page(), 1.0, &m) {
                let d = describe(&h, &m).expect("described");
                assert!(!d.name.is_empty());
            }
        }
    }

    fn model() -> DevicesModel {
        DevicesModel {
            devices: vec![
                ("Pixel 8".into(), "18CF-F6D8".into(), false),
                ("Galaxy".into(), "AB12-CD34".into(), true),
            ],
            default: Some(0),
            relay: false,
            ..Default::default()
        }
    }

    #[test]
    fn a_battery_is_shown_only_when_it_makes_sense() {
        let state = |battery| DeviceState {
            network: None,
            battery,
            charging: true,
            notifications: None,
        };
        assert_eq!(battery(Some(&state(Some(80)))), Some((80, true)));
        assert_eq!(battery(Some(&state(Some(101)))), None);
        assert_eq!(battery(Some(&state(None))), None);
        assert_eq!(battery(None), None);
    }

    #[test]
    fn a_long_note_gets_a_second_line_instead_of_being_cut() {
        for relay in [false, true] {
            let m = DevicesModel { relay, ..model() };
            for s in [1.0, 1.25, 1.5] {
                let high = |w: f32| {
                    let p = parts(rectf(0.0, 0.0, w * s, 0.0), page(), s, &m);
                    for (d, row) in m.devices.iter().zip(&p.rows) {
                        let room = row.note.right - row.note.left;
                        let (need, _) = fluent::wrapped_height(Font::Caption, s, &note(d).0, room);
                        assert!(
                            need <= row.note.bottom - row.note.top + 0.5,
                            "{w}@{s}: the note needs {need} px"
                        );
                    }
                    p.rows
                        .iter()
                        .map(|x| ((x.row.bottom - x.row.top) / s).round())
                        .collect::<Vec<_>>()
                };
                assert_eq!(high(772.0), [64.0, 64.0], "wide enough for one line");
                assert_eq!(high(524.0), [64.0, 80.0], "no line of the warning is cut");
            }
        }
    }

    #[test]
    fn an_empty_page_centres_its_words_and_its_button_as_one() {
        let m = DevicesModel {
            relay: true,
            ..Default::default()
        };
        for (w, h) in [(640.0, 480.0), (1000.0, 700.0), (1920.0, 1040.0)] {
            let (_, r, view) = crate::main_window::relay_list(w, h, 1.0);
            let (first, p) = (r.top + 12.0, parts(r, view, 1.0, &m));
            let block = p.empty.expect("the empty page");
            assert_eq!(block.button, p.pair);
            assert!(((p.pair.left + p.pair.right) - (r.left + r.right)).abs() <= 1.0);
            let (above, below) = (block.square.top - first, r.bottom - 12.0 - p.pair.bottom);
            assert!(
                (above - below).abs() <= 1.0,
                "{w}x{h}: {above} above, {below} below"
            );
            // The whole block lies on one pane, with the same room on every side.
            let (pane, words) = (block.pane, block.words);
            assert_eq!(block.square.top - pane.top, 24.0, "{w}x{h}");
            assert_eq!(pane.bottom - p.pair.bottom, 24.0, "{w}x{h}");
            assert_eq!(
                (words.left - pane.left, pane.right - words.right),
                (24.0, 24.0),
                "{w}x{h}"
            );
            assert!(pane.left >= r.left + 12.0 && pane.right <= r.right - 12.0);
        }
    }

    fn page() -> RectF {
        rectf(0.0, 0.0, 800.0, 2000.0)
    }

    #[test]
    fn device_row_uses_the_reinstalled_note() {
        let m = model();
        assert_eq!(
            note(&m.devices[0]),
            (settings_rows::device_note("18CF-F6D8", false), false)
        );
        let (n, warn) = note(&m.devices[1]);
        assert_eq!(n, settings_rows::device_note("AB12-CD34", true));
        assert!(warn, "drawn in the danger colour");
        assert!(!n.contains("AB12"));
    }

    #[test]
    fn remove_and_pair_use_the_tray_actions() {
        let m = model();
        let hits = layout(page(), page(), 1.0, &m);
        // Remove per device, Make default for the one that is not the default, Rename per device, then Pair a phone.
        assert_eq!(hits.len(), 6);
        assert_eq!(click(&hits[0], &m), Some(Action::Unpair(0)));
        assert_eq!(click(&hits[1], &m), Some(Action::Unpair(1)));
        assert_eq!(click(&hits[2], &m), Some(Action::MakeDefault(1)));
        assert_eq!(click(&hits[3], &m), Some(Action::StartRename(0)));
        assert_eq!(click(&hits[4], &m), Some(Action::StartRename(1)));
        assert_eq!(
            click(&hits[5], &m),
            Some(Action::Flyout(flyout::Action::Pair))
        );
        let h = content_height(800.0, 1.5, &m);
        for x in layout(rectf(0.0, 0.0, 800.0, 10.0), page(), 1.5, &m) {
            assert!(x.r.bottom <= h * 1.5 + 0.5);
        }
    }

    #[test]
    fn the_default_device_offers_no_make_default() {
        let mut m = model();
        m.default = Some(1);
        let ids: Vec<Action> = layout(page(), page(), 1.0, &m)
            .iter()
            .filter_map(|h| click(h, &m))
            .collect();
        assert!(ids.contains(&Action::MakeDefault(0)));
        assert!(!ids.contains(&Action::MakeDefault(1)));
        let one = DevicesModel {
            devices: vec![("Pixel 8".into(), "18CF-F6D8".into(), false)],
            default: Some(0),
            relay: false,
            ..Default::default()
        };
        assert!(!layout(page(), page(), 1.0, &one)
            .iter()
            .any(|h| h.id >= MAKE_DEFAULT));
    }

    #[test]
    fn the_switch_rows_highlight_has_room_around_it_and_inside_the_card() {
        for s in [1.0, 1.5] {
            for relay in [false, true] {
                let phone = |id: &str| settings_rows::PhoneShare {
                    id: id.into(),
                    on: false,
                };
                let m = DevicesModel {
                    relay,
                    share: true,
                    phones: vec![phone("a"), phone("b")],
                    ..model()
                };
                let p = parts(
                    rectf(0.0, 0.0, 900.0, 700.0),
                    rectf(0.0, 0.0, 900.0, 700.0),
                    s,
                    &m,
                );
                for row in &p.rows {
                    let hit = row.share.expect("a switch");
                    let inside = share_content(hit, s);
                    assert!(
                        inside.left - hit.left >= 8.0 * s,
                        "text touches the highlight"
                    );
                    assert!(hit.right - inside.right >= 8.0 * s, "the switch touches it");
                    assert!(
                        p.card.bottom - hit.bottom >= 8.0 * s
                            || hit.bottom < p.rows.last().unwrap().row.bottom
                    );
                    assert!(p.card.right - hit.right >= 4.0 * s);
                }
                let last = p.rows.last().unwrap().share.unwrap();
                assert!(
                    p.card.bottom - last.bottom >= 8.0 * s,
                    "flush with the card's edge"
                );
            }
        }
    }

    #[test]
    fn each_phone_has_its_own_clipboard_switch() {
        let phone = |id: &str, on| settings_rows::PhoneShare { id: id.into(), on };
        let m = DevicesModel {
            share: true,
            phones: vec![phone("a", true), phone("b", false)],
            ..model()
        };
        let switches = |m: &DevicesModel| -> Vec<(super::super::Desc, Action, RectF)> {
            layout(page(), page(), 1.0, m)
                .iter()
                .filter_map(|h| Some((describe(h, m)?, click(h, m)?, h.r)))
                .filter(|(d, ..)| d.name.starts_with("Share clipboard with"))
                .collect()
        };
        let got = switches(&m);
        let act =
            |id: &str, on| Action::Settings(settings_rows::Action::PhoneClipboard(id.into(), on));
        // The same action as the switch in Settings: Hello is asked for on, not for off.
        assert_eq!(
            got.iter().map(|g| g.1.clone()).collect::<Vec<_>>(),
            [act("a", false), act("b", true)]
        );
        assert_eq!(got[1].0.name, "Share clipboard with Galaxy");
        assert_eq!(
            (got[0].0.toggled, got[1].0.toggled),
            (Some(true), Some(false))
        );
        assert!(got.iter().all(|g| g.0.off.is_none()));
        let bottom = content_height(800.0, 1.0, &m);
        assert!(got[0].2.bottom <= got[1].2.top && got[1].2.bottom <= bottom);
        // Dimmed while the global switch is off, as in Settings.
        let off = DevicesModel { share: false, ..m };
        assert!(switches(&off).iter().all(|g| g.0.off.is_some()));
    }

    #[test]
    fn nothing_paired_offers_pair() {
        let m = DevicesModel::default();
        let hits = layout(page(), page(), 1.0, &m);
        assert_eq!(hits.len(), 1);
        assert_eq!(
            click(&hits[0], &m),
            Some(Action::Flyout(flyout::Action::Pair))
        );
    }
}
