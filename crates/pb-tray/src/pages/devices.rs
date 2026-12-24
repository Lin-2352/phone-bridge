//! Devices: the paired devices, each with its fingerprint (or the
//! "Reinstalled or reset" note) and Remove, and "Pair a phone". Remove and
//! Pair take the same paths as the tray (Remove asks first).

use crate::{
    fluent::{self, rectf, text, Align, Canvas, Font, RectF},
    flyout,
    pages::{Action, Hit},
    settings_rows,
    tokens::SPACE,
    widgets,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevicesModel {
    /// (name, short fingerprint, answers as a different device now), in
    /// the tray's peer order (Remove names a device by its index).
    pub devices: Vec<(String, String, bool)>,
    /// Index of the default device (sends go there when none is chosen), if any.
    pub default: Option<usize>,
    /// The Relay look is on.
    pub relay: bool,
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
const REMOVE: u32 = 10;
const MAKE_DEFAULT: u32 = 1000;
const RENAME: u32 = 500;

/// Sizes in logical px.
const PAD: f32 = 24.0;
const EMPTY_H: f32 = 184.0;
const ROW_H: f32 = 64.0;
const REMOVE_W: f32 = 88.0;
/// An icon button: a third worded one would squeeze the words on a narrow window.
const RENAME_W: f32 = 32.0;
const DEFAULT_W: f32 = 120.0;
const PAIR_W: f32 = 136.0;
const BUTTON_H: f32 = 32.0;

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

fn parts(r: RectF, s: f32, m: &DevicesModel) -> Parts {
    let g = widgets::grid(m.relay);
    let (left, right) = (r.left + PAD * s, (r.right - PAD * s).max(r.left + PAD * s));
    let top = r.top + PAD * s;
    let title = rectf(left, top, right, top + g.title_h * s);
    let first = top + g.list * s;
    if m.devices.is_empty() {
        let card = rectf(left, first, right, first + EMPTY_H * s);
        if m.relay {
            let area = rectf(left, first, right, (r.bottom - PAD * s).max(card.bottom));
            let e = widgets::empty_page(area, s, EMPTY_BODY, PAIR_W);
            return Parts {
                title,
                card,
                rows: Vec::new(),
                pair: e.button,
                bottom: card.bottom.max(e.button.bottom) + PAD * s,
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
            bottom: card.bottom + PAD * s,
        };
    }
    let mut y = first;
    let rows: Vec<DeviceRow> = (0..m.devices.len())
        .map(|k| {
            let end = (right - SPACE[3] * s).max(left);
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
            }
        })
        .collect();
    let card = rectf(left, first, right, y);
    let pt = card.bottom + SPACE[3] * s;
    let pair = rectf(left, pt, left + PAIR_W * s, pt + BUTTON_H * s);
    Parts {
        title,
        card,
        rows,
        pair,
        empty: None,
        bottom: pair.bottom + PAD * s,
    }
}

pub fn layout(r: RectF, s: f32, m: &DevicesModel) -> Vec<Hit> {
    let p = parts(r, s, m);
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
    hits.push(Hit {
        id: PAIR,
        r: p.pair,
    });
    hits
}

/// Where row `k`'s name is typed: over its two lines.
pub fn field(r: RectF, s: f32, m: &DevicesModel, k: usize) -> Option<RectF> {
    let p = parts(r, s, m);
    let row = p.rows.get(k)?;
    let mid = (row.row.top + row.row.bottom) / 2.0;
    let half = crate::search_box::HEIGHT * s / 2.0;
    Some(rectf(row.name.left, mid - half, row.name.right, mid + half))
}

/// `width` in pixels; the height in logical px.
pub fn content_height(width: f32, s: f32, m: &DevicesModel) -> f32 {
    parts(rectf(0.0, 0.0, width, 0.0), s, m).bottom / s
}

pub fn draw(c: &mut Canvas, r: RectF, m: &DevicesModel) {
    let (s, pal) = (c.s, c.p);
    let p = parts(r, s, m);
    text(c, Font::Title, "Devices", p.title, pal.text, Align::Left);
    let words = match &p.empty {
        Some(e) => e.words,
        None => {
            widgets::card(c, p.card);
            rectf(
                p.card.left,
                p.card.top,
                p.card.right,
                p.card.bottom - (SPACE[4] + BUTTON_H) * s,
            )
        }
    };
    if m.devices.is_empty() {
        let glyph = fluent::glyph::PHONE;
        widgets::empty_state(c, words, glyph, "No phone paired", EMPTY_BODY);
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
    }
    fluent::button(c, p.pair, crate::strings::PAIR_DEVICE, true);
}

fn control(id: u32, m: &DevicesModel) -> Option<(super::Desc, Action)> {
    let at = |base: u32| (id - base) as usize;
    let name = |i: usize| Some(&m.devices.get(i)?.0);
    let (name, action) = match id {
        PAIR => (
            crate::strings::PAIR_DEVICE.to_owned(),
            Action::Flyout(flyout::Action::Pair),
        ),
        REMOVE..RENAME => (
            format!("Remove {}", name(at(REMOVE))?),
            Action::Unpair(at(REMOVE)),
        ),
        RENAME..MAKE_DEFAULT => (
            format!("Rename {}", name(at(RENAME))?),
            Action::StartRename(at(RENAME)),
        ),
        MAKE_DEFAULT.. => (
            format!("Make {} the default device", name(at(MAKE_DEFAULT))?),
            Action::MakeDefault(at(MAKE_DEFAULT)),
        ),
        _ => return None,
    };
    Some((super::Desc::new(name, super::Role::Button), action))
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
            for h in layout(page(), 1.0, &m) {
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
        }
    }

    #[test]
    fn a_long_note_gets_a_second_line_instead_of_being_cut() {
        for relay in [false, true] {
            let m = DevicesModel { relay, ..model() };
            for s in [1.0, 1.25, 1.5] {
                let high = |w: f32| {
                    let p = parts(rectf(0.0, 0.0, w * s, 0.0), s, &m);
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
                // Three since Rename joined the buttons.
                assert_eq!(
                    high(524.0),
                    [64.0, 96.0],
                    "the warning takes three, none cut"
                );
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
            let r = crate::main_window::relay_page(w, h, 1.0);
            let (first, p) = (r.top + 68.0, parts(r, 1.0, &m));
            let block = p.empty.expect("the empty page");
            assert_eq!(block.button, p.pair);
            assert!(((p.pair.left + p.pair.right) - (r.left + r.right)).abs() <= 1.0);
            let (above, below) = (block.square.top - first, r.bottom - 24.0 - p.pair.bottom);
            assert!(
                (above - below).abs() <= 1.0,
                "{w}x{h}: {above} above, {below} below"
            );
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
        let hits = layout(page(), 1.0, &m);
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
        for x in layout(rectf(0.0, 0.0, 800.0, 10.0), 1.5, &m) {
            assert!(x.r.bottom <= h * 1.5 + 0.5);
        }
    }

    #[test]
    fn the_default_device_offers_no_make_default() {
        let mut m = model();
        m.default = Some(1);
        let ids: Vec<Action> = layout(page(), 1.0, &m)
            .iter()
            .filter_map(|h| click(h, &m))
            .collect();
        assert!(ids.contains(&Action::MakeDefault(0)));
        assert!(!ids.contains(&Action::MakeDefault(1)));
        let one = DevicesModel {
            devices: vec![("Pixel 8".into(), "18CF-F6D8".into(), false)],
            default: Some(0),
            relay: false,
        };
        assert!(!layout(page(), 1.0, &one)
            .iter()
            .any(|h| h.id >= MAKE_DEFAULT));
    }

    #[test]
    fn nothing_paired_offers_pair() {
        let m = DevicesModel::default();
        let hits = layout(page(), 1.0, &m);
        assert_eq!(hits.len(), 1);
        assert_eq!(
            click(&hits[0], &m),
            Some(Action::Flyout(flyout::Action::Pair))
        );
    }
}
