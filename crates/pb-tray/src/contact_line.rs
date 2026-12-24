//! The contact (redesign 5.3, `docs/v2/design/REDESIGN-2026-12.md` section 5): the wire between this device (always
//! on the left) and the other one. One pure model decides what is drawn; one painter draws it. Nothing here reads a
//! clock or the link, so every state can be tested and rendered offscreen.
// On Home (Relay look); the flyout takes it later.
#![allow(dead_code, unsafe_code)]

use pb_transport::presence::Link;

/// How the line is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// The arm stands up at 30 degrees: no link.
    Open,
    /// The arm stands at 15 degrees: connecting. It does not move or loop.
    Half,
    /// One unbroken line in the accent colour.
    Closed,
    /// Open, with two small bars under the gap.
    Paused,
    /// Open, and the right icon is a dashed outline.
    NothingPaired,
}

/// Which way something passes: sending goes left to right, receiving right to left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Sending,
    Receiving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassState {
    /// Waiting for the other side to accept: the dot sits at the start, still.
    Waiting,
    Moving,
    Done,
    Failed,
}

/// One thing passing over the wire; `progress` is 0.0 to 1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passing {
    pub way: Way,
    pub progress: f32,
    pub state: PassState,
}

/// The dot: `at` is 0.0 at the left end of the wire and 1.0 at the right end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub at: f32,
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactDraw {
    pub wire: Wire,
    pub arm_deg: f32,
    pub dot: Option<Dot>,
}

/// The wire for the PC's state, first row that applies (design 5.3): nothing paired, the core stopped, paused,
/// then the link.
pub fn wire_for(paired: bool, stopped: bool, paused: bool, link: Option<Link>) -> Wire {
    if !paired {
        Wire::NothingPaired
    } else if stopped {
        Wire::Open
    } else if paused {
        Wire::Paused
    } else {
        match link {
            Some(Link::Connected) => Wire::Closed,
            Some(Link::Connecting) => Wire::Half,
            _ => Wire::Open,
        }
    }
}

/// What to draw for a wire and whatever is passing over it. Only a closed line carries a dot; a pass that failed
/// opens the wire where the dot stopped.
pub fn model(wire: Wire, passing: Option<Passing>) -> ContactDraw {
    let arm_deg = |w: Wire| match w {
        Wire::Closed => 0.0,
        Wire::Half => 15.0,
        _ => 30.0,
    };
    let plain = ContactDraw {
        wire,
        arm_deg: arm_deg(wire),
        dot: None,
    };
    let Some(p) = passing.filter(|_| wire == Wire::Closed) else {
        return plain;
    };
    let progress = if p.progress.is_finite() {
        p.progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Position along the wire for a fraction of the way from this pass's start to its end.
    let along = |f: f32| match p.way {
        Way::Sending => f,
        Way::Receiving => 1.0 - f,
    };
    let (at, done, wire) = match p.state {
        PassState::Waiting => (along(0.0), false, wire),
        PassState::Moving => (along(progress), false, wire),
        PassState::Done => (along(1.0), true, wire),
        PassState::Failed => (along(progress), false, Wire::Open),
    };
    ContactDraw {
        wire,
        arm_deg: arm_deg(wire),
        dot: Some(Dot { at, done }),
    }
}

#[cfg(windows)]
pub mod draw {
    use super::{ContactDraw, Wire};

    // Drawing sizes in logical px (design 5.1, flyout sizes are smaller and come with the flyout in 5.6).
    const ICON_BOX: f32 = 24.0;
    const WIRE_OPEN: f32 = 2.0;
    const WIRE_CLOSED: f32 = 3.0;
    const GAP: f32 = 28.0;
    const TERMINAL: f32 = 8.0;
    const DOT: f32 = 12.0;
    const DOT_RING: f32 = 2.0;
    const ICON_PAD: f32 = 8.0;
    /// Segoe Fluent Icons: a PC (a tower) for "this device".
    const THIS_PC: char = '\u{E7F4}';

    /// A filled circle through the one rounded-rectangle call the kit has.
    fn disc(c: &crate::fluent::Canvas, cx: f32, cy: f32, d: f32, rgb: u32) {
        let r = d / 2.0;
        crate::fluent::round_rect(
            c,
            &crate::fluent::rectf(cx - r, cy - r, cx + r, cy + r),
            Some((rgb, 1.0)),
            None,
            r,
            false,
        );
    }

    fn segment(c: &crate::fluent::Canvas, x0: f32, x1: f32, cy: f32, w: f32, rgb: u32) {
        crate::fluent::round_rect(
            c,
            &crate::fluent::rectf(x0, cy - w / 2.0, x1, cy + w / 2.0),
            Some((rgb, 1.0)),
            None,
            0.0,
            false,
        );
    }

    /// Draws the contact in `area`, centred vertically: this device's icon, the wire, the other device's icon.
    pub fn paint(c: &crate::fluent::Canvas, area: crate::fluent::RectF, d: &ContactDraw) {
        use crate::fluent::{glyph, icon_sized, rectf, round_rect, Font};
        let (s, p) = (c.s, c.p);
        let cy = (area.top + area.bottom) / 2.0;
        let icon_box = ICON_BOX * s;
        let (left_end, right_start) = (
            area.left + icon_box + ICON_PAD * s,
            area.right - icon_box - ICON_PAD * s,
        );
        icon_sized(
            c,
            Font::IconLarge,
            THIS_PC,
            rectf(
                area.left,
                cy - icon_box / 2.0,
                area.left + icon_box,
                cy + icon_box / 2.0,
            ),
            p.text2,
        );
        let right = rectf(
            area.right - icon_box,
            cy - icon_box / 2.0,
            area.right,
            cy + icon_box / 2.0,
        );
        if d.wire == Wire::NothingPaired {
            let inset = 2.0 * s;
            round_rect(
                c,
                &rectf(
                    right.left + inset,
                    right.top + inset,
                    right.right - inset,
                    right.bottom - inset,
                ),
                None,
                Some(p.outline_strong),
                if p.relay {
                    crate::fluent::row_radius(c)
                } else {
                    crate::tokens::RADIUS[0] * s
                },
                true,
            );
        } else {
            icon_sized(c, Font::IconLarge, glyph::PHONE, right, p.text2);
        }
        paint_wire(c, left_end, right_start, cy, d);
    }

    /// The wire alone, from `left_end` to `right_start`: for a stage that draws its own two devices.
    pub fn paint_wire(
        c: &crate::fluent::Canvas,
        left_end: f32,
        right_start: f32,
        cy: f32,
        d: &ContactDraw,
    ) {
        let (s, p) = (c.s, c.p);
        let ink = if d.wire == Wire::Closed {
            p.primary
        } else {
            p.outline_strong
        };
        if right_start <= left_end {
            return;
        }
        let mid = (left_end + right_start) / 2.0;
        if d.wire == Wire::Closed {
            segment(c, left_end, right_start, cy, WIRE_CLOSED * s, ink);
        } else {
            let (gap_l, gap_r) = (mid - GAP * s / 2.0, mid + GAP * s / 2.0);
            segment(c, left_end, gap_l.max(left_end), cy, WIRE_OPEN * s, ink);
            segment(
                c,
                gap_r.min(right_start),
                right_start,
                cy,
                WIRE_OPEN * s,
                ink,
            );
            disc(c, gap_l, cy, TERMINAL * s, ink);
            disc(c, gap_r, cy, TERMINAL * s, ink);
            arm(c, gap_l, cy, GAP * s * 1.15, d.arm_deg, WIRE_OPEN * s, ink);
            if d.wire == Wire::Paused {
                for dx in [-3.0, 3.0] {
                    segment(
                        c,
                        mid + (dx - 1.0) * s,
                        mid + (dx + 1.0) * s,
                        cy + 12.0 * s,
                        8.0 * s,
                        ink,
                    );
                }
            }
        }
        if let Some(dot) = d.dot {
            let x = left_end + dot.at * (right_start - left_end);
            let colour = if dot.done { p.success } else { p.primary };
            disc(c, x, cy, (DOT + 2.0 * DOT_RING) * s, p.card);
            disc(c, x, cy, DOT * s, colour);
        }
    }

    /// The arm: a line from its pivot, `deg` degrees above the wire, pointing at the other terminal.
    fn arm(c: &crate::fluent::Canvas, x: f32, y: f32, len: f32, deg: f32, w: f32, rgb: u32) {
        use windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle;
        use windows_numerics::Vector2;
        let a = deg.to_radians();
        let end = Vector2 {
            X: x + len * a.cos(),
            Y: y - len * a.sin(),
        };
        // SAFETY: a drawing call inside the surface's BeginDraw/EndDraw, on a brush made here.
        unsafe {
            if let Ok(brush) =
                c.dc.CreateSolidColorBrush(&crate::d2d::color(rgb, 1.0), None)
            {
                c.dc.DrawLine(
                    Vector2 { X: x, Y: y },
                    end,
                    &brush,
                    w,
                    None::<&ID2D1StrokeStyle>,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(way: Way, progress: f32, state: PassState) -> Option<Passing> {
        Some(Passing {
            way,
            progress,
            state,
        })
    }

    #[test]
    fn open_when_not_connected_and_closed_when_connected() {
        assert_eq!(model(Wire::Open, None).arm_deg, 30.0);
        assert_eq!(model(Wire::Half, None).arm_deg, 15.0);
        let closed = model(Wire::Closed, None);
        assert_eq!(closed.wire, Wire::Closed);
        assert_eq!(closed.arm_deg, 0.0);
        for w in [Wire::Paused, Wire::NothingPaired] {
            assert_eq!(model(w, None).arm_deg, 30.0, "{w:?}");
        }
    }

    #[test]
    fn the_dot_sits_at_the_progress_and_points_the_way_it_goes() {
        let sending = model(Wire::Closed, pass(Way::Sending, 0.25, PassState::Moving));
        assert_eq!(
            sending.dot,
            Some(Dot {
                at: 0.25,
                done: false
            })
        );
        let receiving = model(Wire::Closed, pass(Way::Receiving, 0.25, PassState::Moving));
        assert_eq!(
            receiving.dot,
            Some(Dot {
                at: 0.75,
                done: false
            })
        );
        // Out-of-range progress never puts the dot off the wire.
        let over = model(Wire::Closed, pass(Way::Sending, 1.7, PassState::Moving));
        assert_eq!(over.dot.map(|d| d.at), Some(1.0));
        let under = model(
            Wire::Closed,
            pass(Way::Sending, f32::NAN, PassState::Moving),
        );
        assert_eq!(under.dot.map(|d| d.at), Some(0.0));
    }

    #[test]
    fn waiting_parks_the_dot_at_the_start_and_done_at_the_end() {
        let waiting = model(Wire::Closed, pass(Way::Sending, 0.0, PassState::Waiting));
        assert_eq!(
            waiting.dot,
            Some(Dot {
                at: 0.0,
                done: false
            })
        );
        let waiting_in = model(Wire::Closed, pass(Way::Receiving, 0.0, PassState::Waiting));
        assert_eq!(
            waiting_in.dot,
            Some(Dot {
                at: 1.0,
                done: false
            })
        );
        let done = model(Wire::Closed, pass(Way::Sending, 1.0, PassState::Done));
        assert_eq!(
            done.dot,
            Some(Dot {
                at: 1.0,
                done: true
            })
        );
        let done_in = model(Wire::Closed, pass(Way::Receiving, 1.0, PassState::Done));
        assert_eq!(
            done_in.dot,
            Some(Dot {
                at: 0.0,
                done: true
            })
        );
    }

    #[test]
    fn a_failed_pass_opens_the_wire_at_the_dot() {
        let failed = model(Wire::Closed, pass(Way::Sending, 0.4, PassState::Failed));
        assert_eq!(failed.wire, Wire::Open);
        assert_eq!(failed.arm_deg, 30.0);
        assert_eq!(
            failed.dot,
            Some(Dot {
                at: 0.4,
                done: false
            })
        );
    }

    #[test]
    fn nothing_passes_over_a_line_that_is_not_closed() {
        for w in [Wire::Open, Wire::Half, Wire::Paused, Wire::NothingPaired] {
            let d = model(w, pass(Way::Sending, 0.5, PassState::Moving));
            assert_eq!(d.dot, None, "{w:?}");
            assert_eq!(d.wire, w);
        }
    }

    #[test]
    fn every_link_state_has_one_drawing() {
        let all = [
            Link::Unknown,
            Link::Connecting,
            Link::Connected,
            Link::Ready,
            Link::Away,
            Link::CantReach,
        ];
        for l in all {
            let w = wire_for(true, false, false, Some(l));
            let want = match l {
                Link::Connected => Wire::Closed,
                Link::Connecting => Wire::Half,
                _ => Wire::Open,
            };
            assert_eq!(w, want, "{l:?}");
        }
        assert_eq!(wire_for(true, false, false, None), Wire::Open);
    }

    /// Each state is a different picture, and a render is the same every time.
    #[cfg(windows)]
    #[test]
    fn every_drawing_differs_and_is_stable() {
        use crate::{
            d2d::{render_surface, Shot},
            fluent::rectf,
            look::{Look, SurfaceKind},
        };
        let draw = |d: ContactDraw| {
            let shot = Shot {
                look: Look::Relay,
                dark: false,
                high_contrast: false,
                s: 1.0,
            };
            render_surface(SurfaceKind::Dialog, shot, 240, 40, |c, _| {
                draw::paint(c, rectf(8.0, 0.0, 232.0, 40.0), &d)
            })
        };
        let moving = pass(Way::Sending, 0.5, PassState::Moving);
        let states = [
            model(Wire::Open, None),
            model(Wire::Half, None),
            model(Wire::Closed, None),
            model(Wire::Paused, None),
            model(Wire::NothingPaired, None),
            model(Wire::Closed, moving),
            model(Wire::Closed, pass(Way::Receiving, 0.25, PassState::Moving)),
            model(Wire::Closed, pass(Way::Sending, 1.0, PassState::Done)),
            model(Wire::Closed, pass(Way::Sending, 0.5, PassState::Failed)),
        ];
        let pics: Vec<Vec<u8>> = states.iter().map(|d| draw(*d)).collect();
        for (i, a) in pics.iter().enumerate() {
            assert!(a == &draw(states[i]), "state {i} is not stable");
            for (j, b) in pics.iter().enumerate().skip(i + 1) {
                assert!(a != b, "states {i} and {j} draw the same");
            }
        }
    }

    /// For eyes: one picture per state, both looks and themes, in `local/test-pc/out/eyes`.
    #[cfg(windows)]
    #[test]
    #[ignore = "writes review pictures"]
    fn write_the_contact_pictures() {
        use crate::{d2d::write_review, fluent::rectf, look::SurfaceKind};
        let cases: [(&str, ContactDraw); 7] = [
            ("open", model(Wire::Open, None)),
            ("half", model(Wire::Half, None)),
            ("closed", model(Wire::Closed, None)),
            ("paused", model(Wire::Paused, None)),
            ("nothing-paired", model(Wire::NothingPaired, None)),
            (
                "sending-half-way",
                model(Wire::Closed, pass(Way::Sending, 0.5, PassState::Moving)),
            ),
            (
                "failed",
                model(Wire::Closed, pass(Way::Receiving, 0.3, PassState::Failed)),
            ),
        ];
        for (name, d) in cases {
            write_review(
                SurfaceKind::Dialog,
                &format!("contact-{name}"),
                |s| ((240.0 * s) as u32, (40.0 * s) as u32),
                |c, area, _| {
                    draw::paint(
                        c,
                        rectf(
                            area.left + 8.0 * c.s,
                            area.top,
                            area.right - 8.0 * c.s,
                            area.bottom,
                        ),
                        &d,
                    )
                },
            );
        }
    }

    #[test]
    fn the_first_row_that_applies_wins() {
        let up = Some(Link::Connected);
        assert_eq!(wire_for(false, true, true, up), Wire::NothingPaired);
        assert_eq!(wire_for(true, true, true, up), Wire::Open);
        assert_eq!(wire_for(true, false, true, up), Wire::Paused);
        assert_eq!(wire_for(true, false, false, up), Wire::Closed);
    }
}
