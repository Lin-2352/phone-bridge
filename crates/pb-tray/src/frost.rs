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
}

/// The base and the three colours of the approved mockup, per state: (base, c1, c2, c3).
const fn colours(mood: Mood, dark: bool) -> (u32, u32, u32, u32) {
    match (mood, dark) {
        (Mood::On, false) => (0xBFCDFB, 0x6F8DFF, 0x43CFD0, 0xA78BFA),
        (Mood::On, true) => (0x090D22, 0x2A46C6, 0x0D6A74, 0x4A2F9C),
        (Mood::Sending, false) => (0xF1D6C6, 0xFFAE4D, 0x7F9CFF, 0xFF8F8F),
        (Mood::Sending, true) => (0x160F0B, 0x8A5210, 0x2440B0, 0x7C2F3D),
        (Mood::Connecting, false) => (0xC8D2F4, 0x7F9CFF, 0x9AB4D8, 0xB0A4EC),
        (Mood::Connecting, true) => (0x090C1E, 0x263C9C, 0x1F3A56, 0x392C78),
        (Mood::Paused, false) => (0xC6CBDC, 0x8F9AC4, 0x8BBCC4, 0xA79FC4),
        (Mood::Paused, true) => (0x0B0D18, 0x333D68, 0x1D4048, 0x3A3358),
        (Mood::Off, false) => (0xCDD1DC, 0xAAB2C6, 0xC3C8D4, 0xB6BCCB),
        (Mood::Off, true) => (0x0B0C12, 0x2C3142, 0x1D212C, 0x262A38),
    }
}

pub fn light(mood: Mood, dark: bool) -> Light {
    let (base, c1, c2, c3) = colours(mood, dark);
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
        blobs: [
            blob(c1, 0.10, 0.04, 0.52),
            blob(c2, 0.94, 0.94, 0.50),
            blob(c3, 0.70, 0.12, 0.34),
            blob(c1, 0.34, 0.84, 0.28),
        ],
    }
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
}
