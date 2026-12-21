//! The Relay look's light and frost (docs/v2/design/REDESIGN-COMBINED.md): every window paints a soft light whose
//! colour is the connection's state, and panes are a translucent tint over it. Nothing is blurred: only this light
//! sits behind a pane, and the light is soft already. Native and high contrast paint none of it.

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

/// One drop of light: its colour and where it is, in fractions of the window. `r` is a fraction of the longer side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blob {
    pub rgb: u32,
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub base: u32,
    pub blobs: [Blob; 4],
    /// The drops of light behind the glass: `x`, `y` the centre and `r` the radius, as fractions of the
    /// window (the radius of its width).
    pub orbs: [Blob; 4],
}

/// The base and the three colours of the approved mockup, per state: (base, c1, c2, c3).
const fn colours(mood: Mood, dark: bool) -> (u32, u32, u32, u32) {
    match (mood, dark) {
        (Mood::On, false) => (0xDCE3F8, 0x6F8DFF, 0x43CFD0, 0xA78BFA),
        (Mood::On, true) => (0x090D22, 0x2A46C6, 0x0D6A74, 0x4A2F9C),
        (Mood::Sending, false) => (0xF1E2D8, 0xFFAE4D, 0x7F9CFF, 0xFF8F8F),
        (Mood::Sending, true) => (0x160F0B, 0x8A5210, 0x2440B0, 0x7C2F3D),
        (Mood::Connecting, false) => (0xDCE1F4, 0x7F9CFF, 0x9AB4D8, 0xB0A4EC),
        (Mood::Connecting, true) => (0x090C1E, 0x263C9C, 0x1F3A56, 0x392C78),
        (Mood::Paused, false) => (0xDDE0EA, 0x8F9AC4, 0x8BBCC4, 0xA79FC4),
        (Mood::Paused, true) => (0x0B0D18, 0x333D68, 0x1D4048, 0x3A3358),
        (Mood::Off, false) => (0xE1E3EA, 0xAAB2C6, 0xC3C8D4, 0xB6BCCB),
        (Mood::Off, true) => (0x0B0C12, 0x2C3142, 0x1D212C, 0x262A38),
    }
}

pub fn light(mood: Mood, dark: bool) -> Light {
    let (base, c1, c2, c3) = colours(mood, dark);
    // Calm: each drop keeps its hue but only 25 % of its distance from the base, so a page never turns from
    // violet to cyan under its rows (the colour says the state, it does not recolour the page).
    let (c1, c2, c3) = (calm(base, c1), calm(base, c2), calm(base, c3));
    // Away and paused: the drops sink and shrink, as in the mockup.
    let (sink, size) = match mood {
        Mood::Off | Mood::Paused => (0.07, 0.86),
        _ => (0.0, 1.0),
    };
    let shift = match mood {
        Mood::Sending => 0.07,
        Mood::Connecting => -0.04,
        _ => 0.0,
    };
    let blob = |rgb, x: f32, y: f32, r: f32| Blob {
        rgb,
        x: x + shift,
        y: y + sink,
        r: r * size,
    };
    Light {
        base,
        orbs: orbs(mood, (c1, c2, c3)),
        blobs: [
            blob(c1, 0.10, 0.04, 0.52),
            blob(c2, 0.94, 0.94, 0.50),
            blob(c3, 0.70, 0.12, 0.34),
            blob(c1, 0.34, 0.84, 0.28),
        ],
    }
}

/// `rgb` pulled 75 % back toward `base`.
const fn calm(base: u32, rgb: u32) -> u32 {
    const fn ch(base: u32, rgb: u32, sh: u32) -> u32 {
        let (b, c) = ((base >> sh) & 0xFF, (rgb >> sh) & 0xFF);
        (b * 75 + c * 25 + 50) / 100
    }
    ch(base, rgb, 16) << 16 | ch(base, rgb, 8) << 8 | ch(base, rgb, 0)
}

/// The two tiers of the calm glass that a surface can be: content (groups, rows, bubbles) is a near-opaque
/// tonal fill with a hairline and casts no shadow; a floating layer casts the one shadow token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Content,
    Floating,
}

/// The shadow a tier casts: offset y, blur (logical px), colour and alpha. Content casts none.
pub fn tier_shadow(t: Tier, dark: bool) -> Option<(f32, f32, u32, f32)> {
    use crate::tokens::surface::{SHADOW_ALPHA, SHADOW_BLUR, SHADOW_DY, SHADOW_RGB};
    let d = usize::from(dark);
    match t {
        Tier::Content => None,
        Tier::Floating => Some((SHADOW_DY, SHADOW_BLUR, SHADOW_RGB[d], SHADOW_ALPHA[d])),
    }
}

/// The rings of one soft shadow, outermost first: (distance beyond the pane, alpha of that ring). Stacked in order
/// they build a cosine falloff from the token's alpha at the pane's edge to nothing at `blur`, in steps of under two
/// 8-bit levels, so the shadow has no bands and no edge of its own.
pub fn shadow_rings(blur: f32, alpha: f32) -> Vec<(f32, f32)> {
    // Enough rings that the steepest step is under 1.5 levels of 8 bits.
    let n = ((alpha * std::f32::consts::FRAC_PI_2 / (1.5 / 255.0)).ceil() as usize).max(8);
    let target = |x: f32| alpha * 0.5 * (1.0 + (std::f32::consts::PI * x / blur).cos());
    let mut out = Vec::with_capacity(n);
    let mut outer = 0.0f32; // opacity already built by the rings further out
    for k in (0..n).rev() {
        let grow = blur * k as f32 / n as f32;
        let want = target(grow);
        out.push((grow, (1.0 - (1.0 - want) / (1.0 - outer)).max(0.0)));
        outer = want.max(outer);
    }
    out
}

/// The fill of a content surface: colour and alpha.
pub const fn content_fill(dark: bool) -> (u32, f32) {
    if dark {
        (0x171B2E, 0.92)
    } else {
        (0xFFFFFF, 0.88)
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

/// The mockup's four orbs on its 1000 by 700 page: where each rests, and how it moves with the state.
fn orbs(mood: Mood, (c1, c2, c3): (u32, u32, u32)) -> [Blob; 4] {
    let rest = [
        (c1, 285.0, 75.0, 165.0),
        (c3, 490.0, 452.0, 130.0),
        (c2, 900.0, 630.0, 180.0),
        (c1, 35.0, 549.0, 95.0),
    ];
    std::array::from_fn(|k| {
        let (rgb, x, y, r): (u32, f32, f32, f32) = rest[k];
        let (dx, dy, size) = match (mood, k) {
            (Mood::Off | Mood::Paused, _) => (0.0, 46.0, 0.86),
            (Mood::Sending, 0) => (70.0, 40.0, 1.08),
            (Mood::Sending, 1) => (60.0, -50.0, 1.0),
            (Mood::Sending, 2) => (-80.0, -30.0, 1.1),
            (Mood::Connecting, 0) => (-40.0, 30.0, 1.0),
            (Mood::Connecting, 1) => (-30.0, 30.0, 0.9),
            _ => (0.0, 0.0, 1.0),
        };
        Blob {
            rgb,
            x: (x + dx) / 1000.0,
            y: (y + dy) / 700.0,
            r: r * size / 1000.0,
        }
    })
}

/// A white (light theme) or black (dark theme) wash over the light, so text that sits straight on it stays readable.
pub const fn wash(dark: bool) -> (u32, f32) {
    if dark {
        (0x000000, 0.14)
    } else {
        (0xFFFFFF, 0.26)
    }
}

/// How much of a pane's own colour covers the light behind it.
pub const fn pane_alpha(dark: bool) -> f32 {
    if dark {
        0.72
    } else {
        0.62
    }
}

/// The lit rim of a frosted pane: colour and alpha.
pub const fn rim(dark: bool) -> (u32, f32) {
    if dark {
        (0xC4D8FF, 0.24)
    } else {
        (0xFFFFFF, 0.90)
    }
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

    #[test]
    fn text_and_icons_stay_readable_on_the_light_and_on_the_frost() {
        for dark in [false, true] {
            let p = palette_for(Look::Relay, dark);
            let (wc, wa) = wash(dark);
            for m in MOODS {
                let l = light(m, dark);
                for rgb in l.blobs.iter().map(|b| b.rgb).chain([l.base]) {
                    let bare = over(wc, wa, rgb);
                    let pane = over(p.card, pane_alpha(dark), bare);
                    for (what, bg) in [("light", bare), ("pane", pane)] {
                        let say = format!("{m:?} dark {dark} on the {what} {bg:06X}");
                        assert!(ratio(p.text, bg) >= 4.5, "text {say}");
                        assert!(
                            ratio(p.text2, bg) >= 4.5,
                            "muted text {say}: {}",
                            ratio(p.text2, bg)
                        );
                        assert!(
                            ratio(p.primary, bg) >= 3.0,
                            "accent {say}: {}",
                            ratio(p.primary, bg)
                        );
                    }
                }
            }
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
    fn content_casts_no_shadow_and_only_floating_things_cast_the_token() {
        for dark in [false, true] {
            assert_eq!(tier_shadow(Tier::Content, dark), None);
            let (dy, blur, _, a) = tier_shadow(Tier::Floating, dark).unwrap();
            assert_eq!((dy, blur), (4.0, 24.0));
            assert!(a > 0.0 && a <= 0.35);
        }
    }

    #[test]
    fn a_shadow_falls_off_without_steps() {
        for dark in [false, true] {
            let (_, blur, _, a) = tier_shadow(Tier::Floating, dark).unwrap();
            let rings = shadow_rings(blur, a);
            // Stack the rings outermost first, as the painter does, and read the opacity at each ring's edge.
            let mut seen = 1.0f32;
            let mut profile = Vec::new();
            for &(grow, ra) in &rings {
                seen *= 1.0 - ra;
                profile.push((grow, 1.0 - seen));
            }
            // It rises toward the pane, never falls, and no step is more than two 8-bit levels.
            for w in profile.windows(2) {
                assert!(w[1].1 >= w[0].1 - 1e-6, "not monotonic: {w:?}");
                assert!(w[1].1 - w[0].1 <= 2.0 / 255.0, "a visible step: {w:?}");
            }
            // The edge of the pane holds the whole token alpha, and the outer end fades to nothing.
            assert!((profile.last().unwrap().1 - a).abs() < 1.0 / 255.0);
            assert!(profile[0].1 <= 2.0 / 255.0);
        }
    }

    #[test]
    fn text_on_a_content_row_holds_4_5_to_1_over_the_worst_light() {
        for dark in [false, true] {
            let p = palette_for(Look::Relay, dark);
            let (wc, wa) = wash(dark);
            let (fc, fa) = content_fill(dark);
            for m in MOODS {
                let l = light(m, dark);
                for rgb in l.blobs.iter().map(|b| b.rgb).chain([l.base]) {
                    let row = over(fc, fa, over(wc, wa, rgb));
                    assert!(
                        ratio(p.text, row) >= 4.5,
                        "text {m:?} dark {dark} {row:06X}"
                    );
                    assert!(
                        ratio(p.text2, row) >= 4.5,
                        "muted {m:?} dark {dark} {row:06X}: {}",
                        ratio(p.text2, row)
                    );
                }
            }
        }
    }

    #[test]
    fn the_calm_light_keeps_each_states_hue_but_not_its_full_saturation() {
        let sat = |rgb: u32| {
            let ch = |s: u32| ((rgb >> s) & 0xFF) as f32;
            ch(16).max(ch(8)).max(ch(0)) - ch(16).min(ch(8)).min(ch(0))
        };
        for dark in [false, true] {
            for m in MOODS {
                let (base, c1, _, _) = colours(m, dark);
                let b = light(m, dark).blobs[0].rgb;
                assert!(sat(b) < sat(c1) || sat(c1) == 0.0, "{m:?} dark {dark}");
                assert!(sat(b) >= sat(base), "{m:?} dark {dark} lost its colour");
            }
        }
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
