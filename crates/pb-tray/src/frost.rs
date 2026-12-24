//! The Relay look's wallpaper and glass (docs/v2/design/THEME-FINAL-2026-12.md, "Glass"): behind every window two ripples,
//! one from the PC and one from the phone, whose colours are the connection's state. Panes are frosted glass: the
//! wallpaper blurred (`still.rs`) under a tint that keeps every word readable. Native and high contrast paint none.

use crate::look::Look;
use pb_transport::presence::Link;
use std::sync::atomic::{AtomicU8, Ordering};

/// What the light says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    On,
    Sending,
    Connecting,
    Paused,
    Off,
}

pub const MOODS: [Mood; 5] = [
    Mood::On,
    Mood::Sending,
    Mood::Connecting,
    Mood::Paused,
    Mood::Off,
];

/// One round sheet of the wallpaper: its colour and where it lies, in fractions of the window (`r` of the longer
/// side).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Disc {
    pub rgb: u32,
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

/// Sheets in one ripple.
const RINGS: usize = 5;

/// The wallpaper of one state: the ground, and the sheets lying on it from the lowest to the highest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub base: u32,
    pub discs: [Disc; 2 * RINGS + 1],
}

/// The ground, the PC's ripple, the phone's ripple and the ball between them, per state.
const fn colours(mood: Mood, dark: bool) -> (u32, u32, u32, u32) {
    match (mood, dark) {
        (Mood::On, false) => (0xF1F4FF, 0x7E98FF, 0x1FB3C1, 0xFF9072),
        (Mood::On, true) => (0x080B1A, 0x2A46C6, 0x0C6975, 0x863823),
        // While something moves only the phone's ripple turns warm: the window must not change colour for a file.
        (Mood::Sending, false) => (0xF1F4FF, 0x7E98FF, 0xFFB25A, 0xFF9072),
        (Mood::Sending, true) => (0x080B1A, 0x2A46C6, 0x7E4A10, 0x863823),
        (Mood::Connecting, false) => (0xEEF1FB, 0x8FA6F5, 0x9DB4D6, 0xB9AEEC),
        (Mood::Connecting, true) => (0x080B1A, 0x263C9C, 0x23405F, 0x3E3182),
        (Mood::Paused, false) => (0xEDEFF5, 0xA3ACCB, 0x9CC2C9, 0xB4AECB),
        (Mood::Paused, true) => (0x0A0C16, 0x333D68, 0x1F444C, 0x3D365C),
        (Mood::Off, false) => (0xEFF0F4, 0xB4BBCB, 0xC3C8D4, 0xC0C5D2),
        (Mood::Off, true) => (0x0B0C12, 0x2E3344, 0x20242F, 0x2A2E3D),
    }
}

pub fn light(mood: Mood, dark: bool) -> Light {
    let (base, pc, phone, ball) = colours(mood, dark);
    // From the outer sheet to the inner one each has more of the ripple's colour.
    let strength = if dark {
        [0.16, 0.33, 0.50, 0.66, 0.80]
    } else {
        [0.16, 0.34, 0.54, 0.72, 0.88]
    };
    // Each sheet lies a little off its neighbour, as if thrown.
    let ring = |rgb, k: usize, at: (f32, f32), off: (f32, f32), r: [f32; RINGS]| Disc {
        rgb: crate::fluent::mix(base, rgb, strength[k]),
        x: at.0 + off.0 * k as f32,
        y: at.1 + off.1 * k as f32,
        r: r[k],
    };
    let from_pc = |k| {
        let r = [0.60, 0.48, 0.365, 0.255, 0.155];
        ring(pc, k, (0.12, -0.10), (0.010, 0.008), r)
    };
    let from_phone = |k| {
        let r = [0.56, 0.445, 0.335, 0.23, 0.135];
        ring(phone, k, (0.93, 1.05), (-0.012, -0.005), r)
    };
    // The ball lies behind the header bar of every page, half under a sheet: sharp beside the glass, soft under it.
    let ball = Disc {
        rgb: ball,
        x: 0.625,
        y: 0.125,
        r: 0.072,
    };
    let mut discs = [ball; 2 * RINGS + 1];
    let order = (0..RINGS).flat_map(|k| [from_phone(k), from_pc(k)]);
    for (k, disc) in order.enumerate() {
        discs[if k < 2 { k } else { k + 1 }] = disc;
    }
    Light { base, discs }
}

/// The light a sheet's edge catches: white at this strength at the rim, none from `RIM_FROM` of the radius inward.
pub const fn rim_light(dark: bool) -> f32 {
    if dark {
        0.10
    } else {
        0.34
    }
}

pub const RIM_FROM: f32 = 0.78;

/// The shadow a sheet throws on the one below: colour, and alpha at its edge.
pub const fn sheet_shadow(dark: bool) -> (u32, f32) {
    if dark {
        (0x000000, 0.50)
    } else {
        (0x3A50B0, 0.16)
    }
}

/// How much more colour the blurred wallpaper under a pane has: glass gathers it.
pub const GATHER: f32 = 1.7;

/// The tint over the blurred wallpaper of a pane that holds text: colour and alpha.
pub const fn glass_tint(dark: bool) -> (u32, f32) {
    if dark {
        (0x161C38, 0.58)
    } else {
        (0xFFFFFF, 0.70)
    }
}

/// The tint of the bars that stand still (the side bar, the message bar): clearer than a pane, their words are few.
pub const fn bar_tint(dark: bool) -> (u32, f32) {
    if dark {
        (0x161C38, 0.52)
    } else {
        (0xFFFFFF, 0.63)
    }
}

/// White on the edge of a pane, at its two lit corners and between them.
pub const fn edge_light(dark: bool) -> (f32, f32) {
    if dark {
        (0.34, 0.08)
    } else {
        (0.95, 0.40)
    }
}

/// White along the top of a pane, gone a little further down.
pub const fn gloss(dark: bool) -> f32 {
    if dark {
        0.07
    } else {
        0.16
    }
}

/// The opaque tonal fill of a secondary control (Remove, Make default, a chip): one look for every such button.
pub const fn control_fill(dark: bool) -> u32 {
    if dark {
        0x262D4A
    } else {
        0xEBEEF8
    }
}

/// The 1 px edge of a content surface: colour and alpha.
pub const fn hairline(dark: bool) -> (u32, f32) {
    use crate::tokens::surface::{HAIRLINE_ALPHA, HAIRLINE_RGB};
    let d = if dark { 1 } else { 0 };
    (HAIRLINE_RGB[d], HAIRLINE_ALPHA[d])
}

/// Whether a frame paints the light at all: Relay's own look only, never over the system's high-contrast colours.
pub fn lit(look: Look, high_contrast: bool) -> bool {
    look == Look::Relay && !high_contrast
}

/// The light for what is true now. Pause and a dead core win over everything; a file moving over a live link is
/// "sending"; otherwise the link decides.
pub fn mood_for(
    paused: bool,
    failed: bool,
    connected: bool,
    link: Option<Link>,
    passing: bool,
) -> Mood {
    if paused {
        Mood::Paused
    } else if failed {
        Mood::Off
    } else if connected || matches!(link, Some(Link::Connected | Link::Ready)) {
        if passing {
            Mood::Sending
        } else {
            Mood::On
        }
    } else if link == Some(Link::Connecting) {
        Mood::Connecting
    } else {
        Mood::Off
    }
}

static MOOD: AtomicU8 = AtomicU8::new(0);

/// The state every window's light shows now.
pub fn mood() -> Mood {
    MOODS[usize::from(MOOD.load(Ordering::Relaxed)).min(MOODS.len() - 1)]
}

/// Sets the state; true when it changed (the windows then need a repaint).
pub fn set_mood(m: Mood) -> bool {
    let i = MOODS.iter().position(|x| *x == m).unwrap_or(0) as u8;
    MOOD.swap(i, Ordering::Relaxed) != i
}

/// `top` at `alpha` over `under`, per channel: how the contrast tests work out what a pane really shows.
#[cfg(test)]
pub fn over(top: u32, alpha: f32, under: u32) -> u32 {
    let ch = |shift: u32| {
        let (t, u) = ((top >> shift) & 0xFF, (under >> shift) & 0xFF);
        (t as f32 * alpha + u as f32 * (1.0 - alpha)).round() as u32
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluent::palette_for;

    fn lum(rgb: u32) -> f32 {
        let lin = |c: u32| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin((rgb >> 16) & 0xFF)
            + 0.7152 * lin((rgb >> 8) & 0xFF)
            + 0.0722 * lin(rgb & 0xFF)
    }

    fn ratio(a: u32, b: u32) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn every_state_has_its_own_light_in_each_theme() {
        let mut seen: Vec<Light> = Vec::new();
        for dark in [false, true] {
            for m in MOODS {
                let l = light(m, dark);
                assert!(!seen.contains(&l), "{m:?} dark {dark} looks like another");
                seen.push(l);
            }
        }
    }

    /// Every colour the wallpaper can show: the ground and the sheets, each also at its lit rim and in a shadow.
    fn shown(l: &Light, dark: bool) -> Vec<u32> {
        let (shade, a) = sheet_shadow(dark);
        let rim = l
            .discs
            .iter()
            .map(|d| over(0xFFFFFF, rim_light(dark), d.rgb));
        let flat: Vec<u32> = l.discs.iter().map(|d| d.rgb).chain([l.base]).collect();
        let shaded = flat.iter().map(|&c| over(shade, a, c));
        flat.iter().copied().chain(rim).chain(shaded).collect()
    }

    /// `rgb` with its colour gathered as the blurred picture has it (the same weights as `still.rs`).
    fn gathered(rgb: u32) -> u32 {
        let ch = |s: u32| ((rgb >> s) & 0xFF) as f32;
        let grey = 0.213 * ch(16) + 0.715 * ch(8) + 0.072 * ch(0);
        let one = |s: u32| ((grey + (ch(s) - grey) * GATHER).round().clamp(0.0, 255.0) as u32) << s;
        one(16) | one(8) | one(0)
    }

    #[test]
    fn words_stay_readable_on_the_wallpaper_and_on_glass() {
        for dark in [false, true] {
            let p = palette_for(Look::Relay, dark);
            let on_glass = [
                ("text", p.text),
                ("muted", p.text2),
                ("accent", p.primary),
                ("danger", p.danger),
                ("warning", p.warning),
                ("success", p.success),
                ("attention", p.attention),
            ];
            for m in MOODS {
                for rgb in shown(&light(m, dark), dark) {
                    for (what, ink) in &on_glass[..2] {
                        let r = ratio(*ink, rgb);
                        assert!(r >= 4.5, "{what} {m:?} dark {dark} on {rgb:06X}: {r}");
                    }
                    for (name, (tint, a)) in [("pane", glass_tint(dark)), ("bar", bar_tint(dark))] {
                        let glass = over(tint, a, gathered(rgb));
                        for (what, ink) in on_glass {
                            let r = ratio(ink, glass);
                            assert!(
                                r >= 4.5,
                                "{what} {m:?} dark {dark} on a {name} {glass:06X}: {r}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_wallpaper_is_a_pattern_not_a_wash() {
        let apart = |a: u32, b: u32| {
            [16, 8, 0]
                .iter()
                .map(|s| ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF))
                .max()
                .unwrap()
        };
        for dark in [false, true] {
            let l = light(Mood::On, dark);
            // The two innermost sheets of each ripple and the ball stand far off the ground, and no two steps are one.
            for d in l.discs[7..].iter().chain(&l.discs[2..3]) {
                assert!(apart(d.rgb, l.base) >= 60, "dark {dark}: {:06X}", d.rgb);
            }
            let rings: Vec<u32> = l.discs.iter().map(|d| d.rgb).collect();
            for (k, a) in rings.iter().enumerate() {
                for b in &rings[k + 1..] {
                    assert!(apart(*a, *b) >= 8, "dark {dark}: {a:06X} {b:06X}");
                }
            }
        }
    }

    #[test]
    fn a_file_on_its_way_warms_one_ripple_only() {
        for dark in [false, true] {
            let (on, sending) = (light(Mood::On, dark), light(Mood::Sending, dark));
            let same = on
                .discs
                .iter()
                .zip(&sending.discs)
                .filter(|(a, b)| a == b)
                .count();
            assert_eq!((on.base == sending.base, same), (true, RINGS + 1));
        }
    }

    #[test]
    fn native_and_high_contrast_paint_no_light() {
        assert!(lit(Look::Relay, false));
        assert!(!lit(Look::Relay, true));
        assert!(!lit(Look::Native, false));
    }

    #[test]
    fn the_light_follows_what_is_true() {
        let up = Some(Link::Connected);
        assert_eq!(mood_for(false, false, true, up, false), Mood::On);
        assert_eq!(mood_for(false, false, true, up, true), Mood::Sending);
        assert_eq!(mood_for(true, false, true, up, true), Mood::Paused);
        assert_eq!(mood_for(false, true, true, up, true), Mood::Off);
        assert_eq!(
            mood_for(false, false, false, Some(Link::Connecting), false),
            Mood::Connecting
        );
        // A queued file for an absent phone is not "sending".
        assert_eq!(
            mood_for(false, false, false, Some(Link::Away), true),
            Mood::Off
        );
        assert_eq!(mood_for(false, false, false, None, false), Mood::Off);
    }

    #[test]
    fn mixing_keeps_the_ends() {
        assert_eq!(over(0x102030, 1.0, 0xFFFFFF), 0x102030);
        assert_eq!(over(0x102030, 0.0, 0xFFFFFF), 0xFFFFFF);
    }

    #[test]
    fn a_new_state_asks_for_a_repaint_once() {
        set_mood(Mood::On);
        assert!(set_mood(Mood::Paused));
        assert!(!set_mood(Mood::Paused));
        assert_eq!(mood(), Mood::Paused);
        set_mood(Mood::On);
    }

    #[test]
    fn a_secondary_control_is_opaque_tonal_and_its_text_holds_4_5_to_1() {
        for dark in [false, true] {
            let p = palette_for(Look::Relay, dark);
            let c = control_fill(dark);
            assert!(ratio(p.text, c) >= 4.5, "text dark {dark}");
            assert!(
                ratio(p.danger, c) >= 4.5,
                "danger text dark {dark}: {}",
                ratio(p.danger, c)
            );
        }
    }
}
