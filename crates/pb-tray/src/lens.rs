//! The lens under a floating bar (spike, round five): what is already drawn under the bar is copied off the
//! target, blurred, bent near the rim and drawn back inside the bar's rounded shape. The target itself is never
//! sampled (the swap chain's back buffer cannot be an effect's input), only copied.

#![allow(unsafe_code)] // Direct2D calls only; each block says why it is sound

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_RECT_U, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Matrix3x2;

/// The displacement map of a `w` by `h` rounded rectangle, BGRA. Red moves a pixel's source across, green down;
/// 128 leaves it. Inside the `band` next to the rim the source is taken from further in, so what passes under
/// the edge bends the way it does under a lens.
fn bend_map(w: u32, h: u32, shape: D2D_RECT_F, radius: f32, band: f32) -> Vec<u8> {
    // `shape` is the rounded rectangle inside the `w` by `h` map; the margin around it is left alone.
    let (fw, fh) = (shape.right - shape.left, shape.bottom - shape.top);
    let (cx, cy) = (shape.left + fw / 2.0, shape.top + fh / 2.0);
    let radius = radius.min(fw / 2.0).min(fh / 2.0);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            // Signed distance to the rounded rectangle, and the outward normal.
            let (qx, qy) = (
                px.abs() - (fw / 2.0 - radius),
                py.abs() - (fh / 2.0 - radius),
            );
            let (d, nx, ny) = if qx > 0.0 && qy > 0.0 {
                let l = qx.hypot(qy);
                (l - radius, qx / l, qy / l)
            } else if qx > qy {
                (qx - radius, 1.0, 0.0)
            } else {
                (qy - radius, 0.0, 1.0)
            };
            let t = if d > 0.0 {
                0.0
            } else {
                (1.0 + d / band).clamp(0.0, 1.0)
            };
            let f = t * t;
            let byte = |v: f32| (128.0 + 127.0 * v).round().clamp(0.0, 255.0) as u8;
            let across = -nx * px.signum() * f;
            let down = -ny * py.signum() * f;
            out.extend_from_slice(&[128, byte(down), byte(across), 255]);
        }
    }
    out
}

/// How a lens bends and blurs, in pixels.
#[derive(Clone, Copy)]
pub(crate) struct Glass {
    pub radius: f32,
    pub sigma: f32,
    pub band: f32,
    pub bend: f32,
    /// Laid over the bent picture and under the rim: 0xRRGGBB and how much of it.
    pub tint: (u32, f32),
}

/// How much of the card colour a bar lays on its lens: bare words need more than words on their own buttons.
pub(crate) const fn tint_bare(dark: bool) -> f32 {
    // A dark tint needs more: a bright thing behind it would wash the light words out.
    if dark {
        0.72
    } else {
        0.55
    }
}
pub(crate) const TINT_BUTTONS: f32 = 0.45;

/// A floating bar in glass over what is painted so far. False where there is no glass (Native, high contrast,
/// transparency off) or the effect failed: the caller then paints its frost. No clip may be pushed.
pub(crate) fn bar(c: &mut crate::fluent::Canvas, r: D2D_RECT_F, radius: f32, tint: f32) -> bool {
    let Some(dark) = c.p.frost else {
        return false;
    };
    let s = c.s;
    let glass = Glass {
        radius: radius * s,
        sigma: 8.0 * s,
        band: 24.0 * s,
        bend: 26.0 * s,
        tint: (c.p.card, tint),
    };
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw, after the lens.
    match draw(c.dc, r, glass).and_then(|()| unsafe { edge(c.dc, r, radius * s, dark) }) {
        Ok(()) => true,
        Err(e) => {
            // Once: this runs on every frame.
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| eprintln!("lens: no glass, the frost is painted instead: {e}"));
            false
        }
    }
}

/// A floating bar: the glass and the one soft shadow a floating layer casts. The glass copies what is under the bar
/// first; the shadow comes after, around the bar only. False where there is no glass; the caller then paints its
/// frost. No clip may be pushed.
pub(crate) fn floating(
    c: &mut crate::fluent::Canvas,
    r: D2D_RECT_F,
    radius: f32,
    tint: f32,
) -> bool {
    let glass = bar(c, r, radius, tint);
    if let Some(dark) = c.p.frost {
        crate::fluent::paint_elevation(c, &r, radius * c.s, crate::frost::Tier::Floating, dark);
    }
    glass
}

/// The edge of a floating bar: the hairline all round and a faint highlight along the top that is gone by 45 % of
/// the height. Nothing brighter (`tokens::surface`).
///
/// # Safety
/// Drawing calls inside the surface's BeginDraw/EndDraw.
unsafe fn edge(dc: &ID2D1DeviceContext, r: D2D_RECT_F, radius: f32, dark: bool) -> Result<()> {
    use crate::tokens::surface::{HAIRLINE_ALPHA, HAIRLINE_RGB, HIGHLIGHT_ALPHA};
    let d = usize::from(dark);
    let line = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: r.left + 0.5,
            top: r.top + 0.5,
            right: r.right - 0.5,
            bottom: r.bottom - 0.5,
        },
        radiusX: radius - 0.5,
        radiusY: radius - 0.5,
    };
    // SAFETY: as the caller's.
    unsafe {
        let hair =
            dc.CreateSolidColorBrush(&crate::d2d::color(HAIRLINE_RGB[d], HAIRLINE_ALPHA[d]), None)?;
        dc.DrawRoundedRectangle(&line, &hair, 1.0, None);
        let white = |position: f32, a: f32| D2D1_GRADIENT_STOP {
            position,
            color: crate::d2d::color(0xFFFFFF, a),
        };
        let stops = dc.CreateGradientStopCollection(
            &[white(0.0, HIGHLIGHT_ALPHA[d]), white(0.45, 0.0)],
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: windows_numerics::Vector2 {
                X: r.left,
                Y: r.top,
            },
            endPoint: windows_numerics::Vector2 {
                X: r.left,
                Y: r.bottom,
            },
        };
        let lit = dc.CreateLinearGradientBrush(&ends, None, &stops)?;
        dc.DrawRoundedRectangle(&line, &lit, 1.0, None);
    }
    Ok(())
}

/// Draws the lens over `r` of what the target holds now. No clip or layer may be pushed when this is called.
/// An error means the caller keeps its painted frost.
pub(crate) fn draw(dc: &ID2D1DeviceContext, r: D2D_RECT_F, g: Glass) -> Result<()> {
    // SAFETY: resources are created, used and dropped here; the map's bytes outlive the call that copies them,
    // and every source rectangle is clamped to the target.
    unsafe {
        let full = dc.GetPixelSize();
        // The copy reaches past the bar, so the blur and the bend can pull in what sits just outside it.
        let reach = 3.0 * g.sigma + g.bend;
        let left = (r.left - reach).floor().max(0.0) as u32;
        let top = (r.top - reach).floor().max(0.0) as u32;
        let right = ((r.right + reach).ceil().max(0.0) as u32).min(full.width);
        let bottom = ((r.bottom + reach).ceil().max(0.0) as u32).min(full.height);
        if right <= left || bottom <= top {
            return Ok(());
        }
        let size = D2D_SIZE_U {
            width: right - left,
            height: bottom - top,
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let under = dc.CreateBitmap(size, None, 0, &props)?;
        let from = D2D_RECT_U {
            left,
            top,
            right,
            bottom,
        };
        under.CopyFromRenderTarget(None, dc, Some(&from))?;
        let (ox, oy) = (left as f32, top as f32);
        let shape = D2D_RECT_F {
            left: r.left - ox,
            top: r.top - oy,
            right: r.right - ox,
            bottom: r.bottom - oy,
        };
        let map = bend_map(size.width, size.height, shape, g.radius, g.band);
        let map = dc.CreateBitmap(size, Some(map.as_ptr().cast()), size.width * 4, &props)?;

        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        blur.SetInput(0, &under, true);
        let set = |e: &ID2D1Effect, index: i32, kind: D2D1_PROPERTY_TYPE, bytes: [u8; 4]| {
            e.cast::<ID2D1Properties>()?
                .SetValue(index as u32, kind, &bytes)
        };
        set(
            &blur,
            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0,
            D2D1_PROPERTY_TYPE_FLOAT,
            g.sigma.to_le_bytes(),
        )?;
        set(
            &blur,
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0,
            D2D1_PROPERTY_TYPE_ENUM,
            D2D1_BORDER_MODE_HARD.0.to_le_bytes(),
        )?;

        let bend = dc.CreateEffect(&CLSID_D2D1DisplacementMap)?;
        bend.SetInput(0, &blur.GetOutput()?, true);
        bend.SetInput(1, &map, true);
        set(
            &bend,
            D2D1_DISPLACEMENTMAP_PROP_SCALE.0,
            D2D1_PROPERTY_TYPE_FLOAT,
            (2.0 * g.bend).to_le_bytes(),
        )?;
        set(
            &bend,
            D2D1_DISPLACEMENTMAP_PROP_X_CHANNEL_SELECT.0,
            D2D1_PROPERTY_TYPE_ENUM,
            D2D1_CHANNEL_SELECTOR_R.0.to_le_bytes(),
        )?;
        set(
            &bend,
            D2D1_DISPLACEMENTMAP_PROP_Y_CHANNEL_SELECT.0,
            D2D1_PROPERTY_TYPE_ENUM,
            D2D1_CHANNEL_SELECTOR_G.0.to_le_bytes(),
        )?;

        // The output is painted with an image brush into the rounded shape, so no layer is needed.
        let output = bend.GetOutput()?;
        let brush = dc.CreateImageBrush(
            &output,
            &D2D1_IMAGE_BRUSH_PROPERTIES {
                sourceRectangle: D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: size.width as f32,
                    bottom: size.height as f32,
                },
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
            },
            None,
        )?;
        brush.SetTransform(&Matrix3x2::translation(left as f32, top as f32));
        let shape = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: g.radius,
            radiusY: g.radius,
        };
        dc.FillRoundedRectangle(&shape, &brush);
        let (rgb, alpha) = g.tint;
        if alpha > 0.0 {
            let part = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
            let tint = D2D1_COLOR_F {
                r: part(16),
                g: part(8),
                b: part(0),
                a: alpha,
            };
            dc.FillRoundedRectangle(&shape, &dc.CreateSolidColorBrush(&tint, None)?);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_leaves_the_middle_and_pulls_the_rim_inward() {
        let m = bend_map(
            100,
            60,
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: 100.0,
                bottom: 60.0,
            },
            20.0,
            12.0,
        );
        let at = |x: usize, y: usize| &m[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
        assert_eq!(at(50, 30), &[128, 128, 128, 255]);
        assert!(at(0, 30)[2] > 200, "the left rim samples from the right");
        assert!(at(99, 30)[2] < 56, "the right rim samples from the left");
        assert!(at(50, 0)[1] > 200, "the top rim samples from below");
    }

    /// Draws `paint` on a target that cannot be sampled (like the window's back buffer), then `g`'s lens over
    /// `bar`, and returns the pixels.
    fn through_a_lens(
        w: u32,
        h: u32,
        bar: D2D_RECT_F,
        g: Glass,
        paint: impl Fn(&ID2D1DeviceContext),
    ) -> Vec<u8> {
        let mut off = crate::d2d::Offscreen::new(w, h).expect("offscreen");
        off.render(|dc| unsafe {
            let screen: ID2D1Bitmap1 = dc.GetTarget().expect("target").cast().expect("bitmap");
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let back = dc
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    None,
                    0,
                    &props,
                )
                .expect("back");
            dc.SetTarget(&back);
            paint(dc);
            draw(dc, bar, g).expect("lens");
            dc.Flush(None, None).expect("flush");
            dc.SetTarget(&screen);
            screen.CopyFromBitmap(None, &back, None).expect("copy");
        })
        .expect("render")
    }

    fn fill(dc: &ID2D1DeviceContext, r: D2D_RECT_F, rgb: u32) {
        let c = D2D1_COLOR_F {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
            a: 1.0,
        };
        // SAFETY: a brush made and used on our own offscreen context.
        unsafe {
            dc.FillRectangle(&r, &dc.CreateSolidColorBrush(&c, None).expect("brush"));
        }
    }

    const BAR: D2D_RECT_F = D2D_RECT_F {
        left: 40.0,
        top: 20.0,
        right: 160.0,
        bottom: 80.0,
    };
    const GLASS: Glass = Glass {
        radius: 20.0,
        sigma: 8.0,
        band: 14.0,
        bend: 10.0,
        tint: (0, 0.0),
    };

    fn all(w: f32, h: f32) -> D2D_RECT_F {
        D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: w,
            bottom: h,
        }
    }

    #[test]
    fn a_lens_blurs_a_target_it_cannot_sample() {
        let px = through_a_lens(200, 100, BAR, GLASS, |dc| {
            fill(dc, all(200.0, 100.0), 0xFFFFFF);
            for i in 0..25 {
                let x = i as f32 * 8.0;
                fill(
                    dc,
                    D2D_RECT_F {
                        left: x,
                        top: 0.0,
                        right: x + 4.0,
                        bottom: 100.0,
                    },
                    0x000000,
                );
            }
        });
        let row = |y: usize| {
            (90..110)
                .map(|x| i32::from(px[(y * 200 + x) * 4]))
                .collect::<Vec<_>>()
        };
        let spread = |v: &[i32]| v.iter().max().unwrap() - v.iter().min().unwrap();
        let mean = |v: &[i32]| v.iter().sum::<i32>() / v.len() as i32;
        assert!(
            spread(&row(5)) > 200,
            "outside the bar the stripes stay sharp"
        );
        assert!(
            spread(&row(50)) < 40,
            "inside the bar they are blurred away"
        );
        let m = mean(&row(50));
        assert!(
            (90..170).contains(&m),
            "the blur is of the stripes: mid grey, got {m}"
        );
    }

    #[test]
    fn the_rim_bends_and_the_middle_does_not() {
        // One hard edge just inside the bar's left rim.
        let scene = |dc: &ID2D1DeviceContext| {
            fill(dc, all(200.0, 100.0), 0xFFFFFF);
            fill(
                dc,
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: 47.0,
                    bottom: 100.0,
                },
                0x000000,
            );
        };
        let flat = through_a_lens(
            200,
            100,
            BAR,
            Glass {
                sigma: 2.0,
                bend: 0.0,
                ..GLASS
            },
            scene,
        );
        let bent = through_a_lens(
            200,
            100,
            BAR,
            Glass {
                sigma: 2.0,
                ..GLASS
            },
            scene,
        );
        let at = |px: &[u8], x: usize| i32::from(px[(50 * 200 + x) * 4]);
        assert!(
            (at(&bent, 44) - at(&flat, 44)).abs() > 80,
            "the rim: {} vs {}",
            at(&bent, 44),
            at(&flat, 44)
        );
        assert!(
            (at(&bent, 100) - at(&flat, 100)).abs() <= 2,
            "the middle: {} vs {}",
            at(&bent, 100),
            at(&flat, 100)
        );
    }

    /// For eyes: lights, text lines and a colour block under a pill, `lens-probe.png`.
    #[test]
    #[ignore = "writes a review png"]
    fn write_lens_probe_png() {
        let (w, h) = (640u32, 200u32);
        let bar = D2D_RECT_F {
            left: 120.0,
            top: 60.0,
            right: 520.0,
            bottom: 140.0,
        };
        let g = Glass {
            radius: 40.0,
            sigma: 5.0,
            band: 30.0,
            bend: 34.0,
            tint: (0, 0.0),
        };
        let px = through_a_lens(w, h, bar, g, |dc| {
            fill(dc, all(640.0, 200.0), 0x14222E);
            let lights = [0xFF6A55u32, 0xFFC24D, 0x4ADE80, 0x5B8CFF];
            for i in 0..32 {
                let x = i as f32 * 20.0 + 4.0;
                fill(
                    dc,
                    D2D_RECT_F {
                        left: x,
                        top: 66.0,
                        right: x + 7.0,
                        bottom: 73.0,
                    },
                    lights[i % 4],
                );
            }
            for i in 0..9 {
                let y = i as f32 * 22.0 + 6.0;
                fill(
                    dc,
                    D2D_RECT_F {
                        left: 30.0,
                        top: y,
                        right: 330.0,
                        bottom: y + 7.0,
                    },
                    0xE8EDF2,
                );
                fill(
                    dc,
                    D2D_RECT_F {
                        left: 380.0,
                        top: y,
                        right: 600.0,
                        bottom: y + 7.0,
                    },
                    0x8A97A5,
                );
            }
            fill(
                dc,
                D2D_RECT_F {
                    left: 420.0,
                    top: 80.0,
                    right: 600.0,
                    bottom: 190.0,
                },
                0xF0B040,
            );
        });
        crate::d2d::write_png(&crate::d2d::eyes_dir().join("lens-probe.png"), w, h, &px);
    }

    /// The side panel's words sit bare on the glass: they hold over anything behind it.
    #[test]
    fn bare_words_hold_on_the_tint() {
        let lum = |rgb: u32| {
            let lin = |sh: u32| {
                let v = ((rgb >> sh) & 0xFF) as f32 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
        };
        for dark in [false, true] {
            let p = crate::fluent::palette_for(crate::look::Look::Relay, dark);
            for under in [0x000000, 0xFFFFFF] {
                let (a, b) = (
                    lum(p.text),
                    lum(crate::fluent::mix(under, p.card, super::tint_bare(dark))),
                );
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 4.5, "dark={dark} under={under:06X}: {ratio}");
            }
        }
    }

    #[test]
    fn a_bar_takes_the_lens_in_relay_and_not_in_native() {
        for (look, want) in [
            (crate::look::Look::Relay, true),
            (crate::look::Look::Native, false),
        ] {
            let shot = crate::d2d::Shot {
                look,
                dark: false,
                high_contrast: false,
                s: 1.0,
            };
            let mut took = false;
            crate::d2d::render_surface(
                crate::look::SurfaceKind::MainWindow,
                shot,
                200,
                100,
                |c, _| {
                    took = super::bar(c, crate::fluent::rectf(20.0, 20.0, 180.0, 80.0), 16.0, 0.5);
                },
            );
            assert_eq!(took, want, "{look:?}");
        }
    }

    #[test]
    fn a_dark_bar_has_no_bright_rim() {
        // The old lit rim was white at 0.75 at the top and 0.38 at the bottom: a bright outline on every dark bar.
        // The edge is now the hairline plus a faint top highlight.
        let bar = crate::fluent::rectf(40.0, 60.0, 360.0, 140.0);
        let shot = crate::d2d::Shot {
            look: crate::look::Look::Relay,
            dark: true,
            high_contrast: false,
            s: 1.0,
        };
        let px = crate::d2d::render_surface(
            crate::look::SurfaceKind::MainWindow,
            shot,
            400,
            200,
            |c, _| {
                super::bar(c, bar, 32.0, super::TINT_BUTTONS);
            },
        );
        let at = |x: usize, y: usize| {
            let i = (y * 400 + x) * 4;
            (0..3).map(|k| px[i + k] as i32).max().unwrap()
        };
        for x in [120, 200, 280] {
            let (top, below) = (at(x, 60), at(x, 64));
            assert!(
                top - below <= 48,
                "top edge at x={x}: {top} vs {below} just inside"
            );
            let (bottom, above) = (at(x, 139), at(x, 135));
            assert!(
                bottom - above <= 32,
                "bottom edge at x={x}: {bottom} vs {above} just inside"
            );
        }
    }

    #[test]
    fn a_floating_shadow_never_darkens_its_bar() {
        // The shadow belongs outside the bar. Painted before the glass copies what is under the bar, it would be
        // blurred into the bar itself: a grey smear inside the dock.
        let bar = crate::fluent::rectf(40.0, 60.0, 360.0, 140.0);
        for dark in [false, true] {
            let shot = crate::d2d::Shot {
                look: crate::look::Look::Relay,
                dark,
                high_contrast: false,
                s: 1.0,
            };
            let draw = |shadow: bool| {
                crate::d2d::render_surface(
                    crate::look::SurfaceKind::MainWindow,
                    shot,
                    400,
                    200,
                    |c, _| {
                        if shadow {
                            super::floating(c, bar, 32.0, super::TINT_BUTTONS);
                        } else {
                            super::bar(c, bar, 32.0, super::TINT_BUTTONS);
                        }
                    },
                )
            };
            let (with, without) = (draw(true), draw(false));
            let at = |px: &[u8], x: usize, y: usize| {
                let i = (y * 400 + x) * 4;
                [px[i], px[i + 1], px[i + 2]]
            };
            for (x, y) in [(200, 100), (64, 100), (336, 100), (200, 72), (200, 128)] {
                let (a, b) = (at(&with, x, y), at(&without, x, y));
                let off = (0..3)
                    .map(|k| (a[k] as i32 - b[k] as i32).abs())
                    .max()
                    .unwrap();
                assert!(
                    off <= 1,
                    "dark={dark} ({x},{y}): {a:?} with the shadow, {b:?} without"
                );
            }
            let (a, b) = (at(&with, 200, 152), at(&without, 200, 152));
            assert!(
                a[1] < b[1],
                "dark={dark}: no shadow below the bar ({a:?} vs {b:?})"
            );
        }
    }
}
