//! What stands still behind a window's contents: the wallpaper, the frosted copy of it that every pane shows, and the
//! glass bars. Each is painted once and kept as a picture. Painted in every frame, the side bar's glass alone took
//! 3 to 5 ms, and a 240 Hz screen wants a frame every 4.2 ms.

#![allow(unsafe_code)] // Direct2D calls only; each block says why it is sound

use crate::{
    d2d::color,
    frost::{self, Light},
    lens::Glass,
    tokens::surface::{SHADOW_ALPHA, SHADOW_BLUR, SHADOW_DY, SHADOW_RGB},
};
use std::cell::RefCell;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_HARD, D2D1_COMPOSITE_MODE_SOURCE_COPY,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

/// What a frame lies on.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Ground {
    pub size: (u32, u32),
    pub light: Light,
    pub dark: bool,
    pub s: f32,
    /// Frosted all over. A small window shows only a corner of the pattern, and that reads as stray slivers.
    pub soft: bool,
}

/// What every pane of a window is painted with.
#[derive(Clone)]
pub(crate) struct Kit {
    /// The frosted wallpaper, lying where the window has it.
    pub back: ID2D1BitmapBrush1,
    pub tint: ID2D1SolidColorBrush,
    pub edge: ID2D1GradientStopCollection,
    pub gloss: ID2D1GradientStopCollection,
}

/// The pictures of one ground.
struct Still {
    ground: Ground,
    back: ID2D1Bitmap1,
    kit: Kit,
    bars: Vec<(D2D_RECT_F, Glass, ID2D1Bitmap1)>,
    /// A pane's shadow for each corner radius, in whole pixels.
    shades: Vec<(u32, ID2D1Bitmap1)>,
}

/// Bars kept for one window: a side bar and a head, each at the widths of the bar folded and open.
const BARS: usize = 4;
/// How deep the frost is, in logical px.
const FROST: f32 = 26.0;
/// The frosted copy is kept this much smaller: nothing in it is sharp.
const SMALLER: f32 = 4.0;

thread_local! {
    /// At most two, the main window's and that of the small window open beside it. The one in use is last.
    static STILLS: RefCell<Vec<Still>> = const { RefCell::new(Vec::new()) };
    #[cfg(test)]
    static PAINTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Something on the frame is moving or changing size (see [`moving`]).
    static MOVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Bytes of pictures made since [`let_go`].
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Bytes of pictures made since the graphics driver last let go of the ones that are gone.
pub(crate) fn made() -> usize {
    MADE.with(std::cell::Cell::get)
}

/// The driver has let go.
pub(crate) fn let_go() {
    MADE.with(|m| m.set(0));
}

/// Forgets every picture: they belong to the graphics device and go with it.
pub(crate) fn forget() {
    STILLS.with(|s| s.borrow_mut().clear());
}

/// Lays the wallpaper over the whole frame; `paint` draws it the first time.
pub(crate) fn light(
    dc: &ID2D1DeviceContext,
    ground: Ground,
    paint: impl FnOnce(&ID2D1DeviceContext),
) -> Result<()> {
    STILLS.with(|cell| {
        let mut stills = cell.borrow_mut();
        let still = match stills.iter().position(|s| s.ground == ground) {
            Some(k) => stills.remove(k),
            None => {
                stills.retain(|s| s.ground.soft != ground.soft);
                make(dc, ground, paint).inspect_err(|_| stills.clear())?
            }
        };
        lay(dc, &still.back, (0.0, 0.0), 1.0, None);
        stills.push(still);
        Ok(())
    })
}

fn make(
    dc: &ID2D1DeviceContext,
    ground: Ground,
    paint: impl FnOnce(&ID2D1DeviceContext),
) -> Result<Still> {
    let Ground { size, dark, s, .. } = ground;
    let mut back = picture(dc, size, (0.0, 0.0), |dc| {
        paint(dc);
        Ok(())
    })?;
    let small = |n: u32| (n as f32 / SMALLER).ceil();
    let (w, h) = (small(size.0), small(size.1));
    let whole = |w, h| D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: w,
        bottom: h,
    };
    // SAFETY: device resources made and used on the frame's own context.
    unsafe {
        let shrunk = picture(dc, (w as u32, h as u32), (0.0, 0.0), |dc| {
            dc.DrawBitmap(
                &back,
                Some(&whole(w, h)),
                1.0,
                D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR,
                None,
                None,
            );
            Ok(())
        })?;
        let frosted = picture(dc, (w as u32, h as u32), (0.0, 0.0), |dc| {
            let blurred = blur(dc, &shrunk, FROST * s / SMALLER)?;
            dc.DrawImage(
                &gather(dc, &blurred.GetOutput()?)?.GetOutput()?,
                None,
                None,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_COMPOSITE_MODE_SOURCE_COPY,
            );
            Ok(())
        })?;
        let lies = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: Matrix3x2 {
                M11: size.0 as f32 / w,
                M22: size.1 as f32 / h,
                ..Default::default()
            },
        };
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let glass = dc.CreateBitmapBrush(&frosted, Some(&props), Some(&lies))?;
        if ground.soft {
            back = picture(dc, size, (0.0, 0.0), |dc| {
                let whole = whole(size.0 as f32, size.1 as f32);
                dc.FillRectangle(&whole, &glass);
                // Half a pane's tint: words lie straight on it, and small panes must still stand out.
                let (rgb, a) = frost::glass_tint(dark);
                let calm = dc.CreateSolidColorBrush(&color(rgb, a / 2.0), None)?;
                dc.FillRectangle(&whole, &calm);
                Ok(())
            })?;
        }
        let (rgb, a) = frost::glass_tint(dark);
        let (lit, between) = frost::edge_light(dark);
        let white = |stops: &[(f32, f32)]| stops_of(dc, 0xFFFFFF, stops);
        Ok(Still {
            ground,
            back,
            kit: Kit {
                back: glass,
                tint: dc.CreateSolidColorBrush(&color(rgb, a), None)?,
                edge: white(&[(0.0, lit), (0.42, between), (0.72, between), (1.0, lit)])?,
                gloss: white(&[(0.0, frost::gloss(dark)), (1.0, 0.0)])?,
            },
            bars: Vec::new(),
            shades: Vec::new(),
        })
    }
}

/// What this frame's panes are painted with; none where no wallpaper lies.
pub(crate) fn kit() -> Option<Kit> {
    STILLS.with(|s| s.borrow().last().map(|s| s.kit.clone()))
}

/// Says whether the frames drawn from now on hold something on the move. A bar that has no lens yet is then drawn
/// from the frosted copy, with the bar's own tint.
pub(crate) fn moving(on: bool) {
    MOVING.with(|m| m.set(on));
}

/// Lays the glass bar `r` over the frame's wallpaper. An error means there is no picture of it or no glass effect: the
/// caller then paints a plain pane.
pub(crate) fn bar(dc: &ID2D1DeviceContext, r: D2D_RECT_F, glass: Glass) -> Result<()> {
    STILLS.with(|cell| {
        let mut stills = cell.borrow_mut();
        let still = stills.last_mut().ok_or_else(windows::core::Error::empty)?;
        let at = (r.left.floor(), r.top.floor());
        let kept = still.bars.iter().any(|(q, g, _)| *q == r && *g == glass);
        if !kept && MOVING.with(std::cell::Cell::get) {
            shade(dc, still, &r, glass.radius)?;
            let shape = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: glass.radius,
                radiusY: glass.radius,
            };
            let (rgb, a) = glass.tint;
            // SAFETY: drawing on the frame's own context, with brushes of the same device.
            unsafe {
                let tint = dc.CreateSolidColorBrush(&color(rgb, a), None)?;
                dc.FillRoundedRectangle(&shape, &still.kit.back);
                dc.FillRoundedRectangle(&shape, &tint);
            }
            shine(dc, &still.kit, &r, glass.radius, still.ground.s);
            return Ok(());
        }
        if !kept {
            let size = (
                (r.right.ceil() - at.0).max(1.0) as u32,
                (r.bottom.ceil() - at.1).max(1.0) as u32,
            );
            let (back, kit) = (still.back.clone(), still.kit.clone());
            let bar = picture(dc, size, at, |dc| {
                crate::lens::draw(dc, &back, r, glass)?;
                shine(dc, &kit, &r, glass.radius, still.ground.s);
                Ok(())
            })?;
            still.bars.push((r, glass, bar));
            if still.bars.len() > BARS {
                still.bars.remove(0);
            }
        }
        shade(dc, still, &r, glass.radius)?;
        if let Some((_, _, bar)) = still.bars.iter().find(|(q, g, _)| *q == r && *g == glass) {
            lay(dc, bar, at, 1.0, None);
        }
        Ok(())
    })
}

/// The one soft shadow around the pane `r`, for a pane that covers what is under it.
pub(crate) fn shadow(dc: &ID2D1DeviceContext, r: &D2D_RECT_F, radius: f32) {
    STILLS.with(|cell| {
        if let Some(still) = cell.borrow_mut().last_mut() {
            // Without it the pane still has its edge.
            let _ = shade(dc, still, r, radius);
        }
    });
}

/// A round shadow is kept for each radius; its quarters go to the corners and its middle is stretched along the sides.
fn shade(dc: &ID2D1DeviceContext, still: &mut Still, r: &D2D_RECT_F, radius: f32) -> Result<()> {
    let (dark, s) = (usize::from(still.ground.dark), still.ground.s);
    // In a small window the panes stand close together: whole shadows would run into one grey.
    let part = if still.ground.soft { 0.5 } else { 1.0 };
    let radius = radius.round().max(1.0);
    let reach = (SHADOW_BLUR * s * part).round();
    let corner = radius + reach;
    let key = radius as u32;
    let kept = still.shades.iter().position(|(k, _)| *k == key);
    let round = match kept {
        Some(k) => still.shades[k].1.clone(),
        None => {
            let n = 2.0 * corner + 1.0;
            let round = picture(dc, (n as u32, n as u32), (0.0, 0.0), |dc| {
                let mid = Vector2 {
                    X: n / 2.0,
                    Y: n / 2.0,
                };
                let a = SHADOW_ALPHA[dark] * part;
                halo(dc, mid, radius, corner, (SHADOW_RGB[dark], a))
            })?;
            still.shades.push((key, round.clone()));
            round
        }
    };
    let dy = SHADOW_DY * s * part;
    // Whole pixels: between two pieces that share half a pixel a line would show.
    let ends = |a: f32, b: f32| {
        let (a, b) = (a.round(), b.round());
        [
            a - reach,
            a + radius,
            (b - radius).max(a + radius),
            b + reach,
        ]
    };
    let (xs, ys) = (ends(r.left, r.right), ends(r.top + dy, r.bottom + dy));
    let from = [0.0, corner, corner + 1.0, 2.0 * corner + 1.0];
    for i in 0..3 {
        for j in 0..3 {
            let to = D2D_RECT_F {
                left: xs[i],
                top: ys[j],
                right: xs[i + 1],
                bottom: ys[j + 1],
            };
            if (i, j) == (1, 1) || to.right <= to.left || to.bottom <= to.top {
                continue;
            }
            let piece = D2D_RECT_F {
                left: from[i],
                top: from[j],
                right: from[i + 1],
                bottom: from[j + 1],
            };
            // SAFETY: a drawing call inside the frame with a picture of the same device.
            unsafe {
                dc.DrawBitmap(
                    &round,
                    Some(&to),
                    1.0,
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    Some(&piece),
                    None,
                );
            }
        }
    }
    Ok(())
}

/// A round shadow at `mid`: `ink` up to `inner`, falling softly to nothing at `outer`.
pub(crate) fn halo(
    dc: &ID2D1DeviceContext,
    mid: Vector2,
    inner: f32,
    outer: f32,
    (rgb, a): (u32, f32),
) -> Result<()> {
    let t = inner / outer;
    let at = |k: f32| t + (1.0 - t) * k;
    let stops = [
        (0.0, a),
        (at(0.0), a),
        (at(0.25), 0.854 * a),
        (at(0.5), 0.5 * a),
        (at(0.75), 0.146 * a),
        (1.0, 0.0),
    ];
    // SAFETY: a brush made and used on the frame's own context.
    unsafe {
        let stops = stops_of(dc, rgb, &stops)?;
        disc(dc, mid, outer, &stops)
    }
}

/// A round sheet of `stops`, from its middle to its edge.
///
/// # Safety
/// Drawing calls inside the surface's BeginDraw/EndDraw.
pub(crate) unsafe fn disc(
    dc: &ID2D1DeviceContext,
    mid: Vector2,
    r: f32,
    stops: &ID2D1GradientStopCollection,
) -> Result<()> {
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: mid,
        radiusX: r,
        radiusY: r,
        ..Default::default()
    };
    let shape = D2D1_ELLIPSE {
        point: mid,
        radiusX: r,
        radiusY: r,
    };
    // SAFETY: as the caller's.
    unsafe {
        let brush = dc.CreateRadialGradientBrush(&props, None, stops)?;
        dc.FillEllipse(&shape, &brush);
    }
    Ok(())
}

/// Gradient stops of one colour: where, and how much of it.
///
/// # Safety
/// `dc` is the frame's own context.
unsafe fn stops_of(
    dc: &ID2D1DeviceContext,
    rgb: u32,
    stops: &[(f32, f32)],
) -> Result<ID2D1GradientStopCollection> {
    let stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, a)| D2D1_GRADIENT_STOP {
            position,
            color: color(rgb, a),
        })
        .collect();
    let rt: &ID2D1RenderTarget = dc;
    // SAFETY: the stops outlive the call that copies them.
    unsafe { rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
}

/// The light on a pane: along its top, and on its edge, brightest at two opposite corners.
pub(crate) fn shine(dc: &ID2D1DeviceContext, kit: &Kit, r: &D2D_RECT_F, radius: f32, s: f32) {
    let line = |from: (f32, f32), to: (f32, f32)| D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 {
            X: from.0,
            Y: from.1,
        },
        endPoint: Vector2 { X: to.0, Y: to.1 },
    };
    let shape = |inset: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: r.left + inset,
            top: r.top + inset,
            right: r.right - inset,
            bottom: r.bottom - inset,
        },
        radiusX: (radius - inset).max(0.0),
        radiusY: (radius - inset).max(0.0),
    };
    let down = (0.46 * (r.bottom - r.top)).min(64.0 * s);
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw with brushes of the same device.
    unsafe {
        let gloss = line((r.left, r.top), (r.left, r.top + down));
        if let Ok(b) = dc.CreateLinearGradientBrush(&gloss, None, &kit.gloss) {
            dc.FillRoundedRectangle(&shape(0.0), &b);
        }
        let edge = line((r.left, r.top), (r.right, r.bottom));
        if let Ok(b) = dc.CreateLinearGradientBrush(&edge, None, &kit.edge) {
            dc.DrawRoundedRectangle(&shape(0.5), &b, 1.0, None);
        }
    }
}

/// Lets what scrolls out under `r`'s upper edge fade away: the wallpaper is laid over it, thinner line by line.
pub(crate) fn fade(dc: &ID2D1DeviceContext, r: &D2D_RECT_F) {
    STILLS.with(|cell| {
        let stills = cell.borrow();
        let Some(still) = stills.last() else {
            return;
        };
        let lines = (r.bottom - r.top).round().max(1.0) as u32;
        for k in 0..lines {
            let left = 1.0 - (k as f32 + 0.5) / lines as f32;
            let top = r.top.round() + k as f32;
            let strip = D2D_RECT_F {
                top,
                bottom: top + 1.0,
                ..*r
            };
            lay(
                dc,
                &still.back,
                (0.0, 0.0),
                left * left * (3.0 - 2.0 * left),
                Some(&strip),
            );
        }
    });
}

/// Lays `picture` at `at`, or the part `only` of a picture of the whole window where it lies.
fn lay(
    dc: &ID2D1DeviceContext,
    picture: &ID2D1Bitmap1,
    at: (f32, f32),
    opacity: f32,
    only: Option<&D2D_RECT_F>,
) {
    // SAFETY: a drawing call inside the frame with a picture of the same device.
    unsafe {
        let size = picture.GetPixelSize();
        let whole = D2D_RECT_F {
            left: at.0,
            top: at.1,
            right: at.0 + size.width as f32,
            bottom: at.1 + size.height as f32,
        };
        dc.DrawBitmap(
            picture,
            Some(only.map_or(&whole as *const _, |r| r as *const _)),
            opacity,
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            only.map(|r| r as *const _),
            None,
        );
    }
}

/// `image` blurred by `sigma` pixels, with its own edge going on beyond it.
pub(crate) fn blur(
    dc: &ID2D1DeviceContext,
    image: &ID2D1Bitmap1,
    sigma: f32,
) -> Result<ID2D1Effect> {
    // SAFETY: an effect made and set up on the frame's own context.
    unsafe {
        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        blur.SetInput(0, image, true);
        set(
            &blur,
            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0,
            D2D1_PROPERTY_TYPE_FLOAT,
            &sigma.to_le_bytes(),
        )?;
        set(
            &blur,
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0,
            D2D1_PROPERTY_TYPE_ENUM,
            &D2D1_BORDER_MODE_HARD.0.to_le_bytes(),
        )?;
        Ok(blur)
    }
}

/// `image` with more of its own colour (`frost::GATHER`) at the same brightness.
pub(crate) fn gather(dc: &ID2D1DeviceContext, image: &ID2D1Image) -> Result<ID2D1Effect> {
    let k = frost::GATHER;
    let grey = [0.213, 0.715, 0.072f32];
    // Rows are what goes in (red, green, blue, alpha, one), columns what comes out.
    let mut m = [[0.0f32; 4]; 5];
    for (i, row) in m.iter_mut().take(3).enumerate() {
        for (j, v) in row.iter_mut().take(3).enumerate() {
            *v = grey[i] * (1.0 - k) + if i == j { k } else { 0.0 };
        }
    }
    m[3][3] = 1.0;
    let bytes: Vec<u8> = m.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    // SAFETY: an effect made and set up on the frame's own context; the bytes are copied by the call.
    unsafe {
        let gather = dc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
        gather.SetInput(0, image, true);
        set(
            &gather,
            D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0,
            D2D1_PROPERTY_TYPE_MATRIX_5X4,
            &bytes,
        )?;
        Ok(gather)
    }
}

/// Sets one property of an effect.
pub(crate) fn set(
    e: &ID2D1Effect,
    index: i32,
    kind: D2D1_PROPERTY_TYPE,
    bytes: &[u8],
) -> Result<()> {
    // SAFETY: the bytes are copied by the call, which checks their number against the property's type.
    unsafe {
        e.cast::<ID2D1Properties>()?
            .SetValue(index as u32, kind, bytes)
    }
}

/// A picture of `size` holding what `paint` draws from `at` on, in the frame's own coordinates.
pub(crate) fn picture(
    dc: &ID2D1DeviceContext,
    size: (u32, u32),
    at: (f32, f32),
    paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
) -> Result<ID2D1Bitmap1> {
    #[cfg(test)]
    PAINTED.with(|p| p.set(p.get() + 1));
    MADE.with(|m| m.set(m.get() + size.0 as usize * size.1 as usize * 4));
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    let size = D2D_SIZE_U {
        width: size.0,
        height: size.1,
    };
    // SAFETY: the frame's own target and transform are put back before anything else draws, also after a failure.
    unsafe {
        let picture = dc.CreateBitmap(size, None, 0, &props)?;
        let frame = dc.GetTarget()?;
        let mut transform = Matrix3x2::identity();
        dc.GetTransform(&mut transform);
        dc.SetTarget(&picture);
        dc.SetTransform(&Matrix3x2::translation(-at.0, -at.1));
        dc.Clear(None);
        // Finished before anyone copies from it.
        let painted = paint(dc).and_then(|()| dc.Flush(None, None));
        dc.SetTransform(&transform);
        dc.SetTarget(&frame);
        painted.map(|()| picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{frost, look::Look};

    /// One frame of a 300 by 200 window with a glass bar of `width`, in the light of `mood`.
    fn frame(off: &mut crate::d2d::Offscreen, mood: frost::Mood, width: f32) -> Vec<u8> {
        let sys = crate::look::SysState {
            dark: false,
            transparency_on: true,
            high_contrast: false,
            animations_on: true,
            dwm_backdrop_ok: true,
        };
        let mut p = crate::fluent::palette_for(Look::Relay, false);
        p.frost = Some(false);
        let start = crate::fluent::FrameStart {
            w: 300.0,
            h: 200.0,
            translucent: false,
            cleartype: true,
            relay_glass: false,
            bg: p.bg,
            glass: &crate::look::surface_glass(
                crate::look::SurfaceKind::MainWindow,
                Look::Relay,
                sys,
            ),
            light: crate::fluent::light_for(Look::Relay, sys, mood),
            s: 1.0,
            soft: false,
        };
        off.render(|dc| {
            crate::fluent::begin_frame(dc, &start);
            let mut c = crate::fluent::Canvas { dc, s: 1.0, p };
            let bar = crate::fluent::rectf(10.0, 10.0, 10.0 + width, 190.0);
            assert!(crate::lens::bar(&mut c, bar, 20.0), "glass");
        })
        .expect("frame")
    }

    #[test]
    fn what_stands_still_is_painted_once() {
        let mut off = crate::d2d::Offscreen::new(300, 200).expect("offscreen");
        let painted = || PAINTED.with(|p| p.replace(0));
        painted();
        let first = frame(&mut off, frost::Mood::On, 120.0);
        assert_eq!(
            painted(),
            5,
            "the wallpaper, shrunk, frosted, the bar and its shadow"
        );
        // The glass shows the light behind it, not an unfinished picture: over nothing its tint alone would be grey.
        let glass = &first[(100 * 300 + 70) * 4..][..3];
        assert!(glass.iter().all(|v| *v > 200), "{glass:?}");
        for _ in 0..5 {
            assert!(
                frame(&mut off, frost::Mood::On, 120.0) == first,
                "a kept picture looks as the painted one"
            );
        }
        assert_eq!(painted(), 0);
        // The bar changes its width: only the bar is painted again.
        frame(&mut off, frost::Mood::On, 60.0);
        assert_eq!(painted(), 1);
        // Another state has another light, and glass that shows it.
        assert!(frame(&mut off, frost::Mood::Off, 120.0) != first);
        assert_eq!(painted(), 5);
    }

    /// A page with a glass head needs two lenses at each width of the side bar: folding and opening again must
    /// find all four.
    #[test]
    fn two_bars_at_two_widths_are_all_kept() {
        let mut off = crate::d2d::Offscreen::new(300, 200).expect("offscreen");
        let painted = || PAINTED.with(|p| p.replace(0));
        let pairs = [[120.0, 40.0], [60.0, 80.0]];
        let mut show = |w: [f32; 2]| {
            w.iter()
                .for_each(|&w| drop(frame(&mut off, frost::Mood::On, w)))
        };
        pairs.iter().for_each(|&w| show(w));
        painted();
        pairs.iter().for_each(|&w| show(w));
        assert_eq!(painted(), 0, "every lens was kept");
    }

    /// Owner, 2026-12-24: the side bar glides. A lens takes over 10 ms to make, so none is made for a moving bar:
    /// the frosted copy stands in until it rests.
    #[test]
    fn a_moving_bar_makes_no_new_lens() {
        let mut off = crate::d2d::Offscreen::new(300, 200).expect("offscreen");
        let painted = || PAINTED.with(|p| p.replace(0));
        frame(&mut off, frost::Mood::On, 120.0);
        painted();
        moving(true);
        let slid = frame(&mut off, frost::Mood::On, 60.0);
        assert_eq!(painted(), 0, "nothing is painted for a width on the way");
        let glass = &slid[(100 * 300 + 40) * 4..][..3];
        assert!(
            glass.iter().all(|v| *v > 200),
            "it is still glass: {glass:?}"
        );
        moving(false);
        frame(&mut off, frost::Mood::On, 60.0);
        assert_eq!(painted(), 1, "at rest the lens is made");
    }

    #[test]
    fn a_small_window_keeps_the_main_windows_ground() {
        use crate::d2d::{Backdrop, Offscreen, Surface};
        use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
        let sys = crate::look::SysState {
            dark: false,
            transparency_on: true,
            high_contrast: false,
            animations_on: true,
            dwm_backdrop_ok: true,
        };
        let mut p = crate::fluent::palette_for(Look::Relay, false);
        p.frost = Some(false);
        // One target for every frame: a new one forgets the kept pictures.
        let mut off = Offscreen::new(600, 400).expect("offscreen");
        // One frame of a window of the given surface, as `fluent::paint_with` starts it.
        let mut draw = |surface: &Surface, w: u32, h: u32| {
            let glass = crate::look::surface_glass(surface.kind(), Look::Relay, sys);
            let start = crate::fluent::FrameStart {
                w: w as f32,
                h: h as f32,
                translucent: false,
                cleartype: true,
                relay_glass: false,
                bg: p.bg,
                glass: &glass,
                light: crate::fluent::light_for(Look::Relay, sys, frost::Mood::On),
                s: 1.0,
                soft: surface.kind() != crate::look::SurfaceKind::MainWindow,
            };
            off.render(|dc| crate::fluent::begin_frame(dc, &start))
                .expect("frame");
        };
        let (h1, h2) = (crate::d2d::test_window(), crate::d2d::test_window());
        let main = Surface::new(h1, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let small =
            Surface::new(h2, Backdrop::Opaque, crate::look::SurfaceKind::Dialog).expect("surface");
        let painted = || PAINTED.with(|p| p.replace(0));
        draw(&main, 600, 400);
        draw(&small, 300, 200);
        painted();
        draw(&main, 600, 400);
        assert_eq!(painted(), 0, "the main window's ground was thrown away");
        drop((main, small));
        // SAFETY: our own test windows, made above on this thread.
        unsafe {
            let _ = DestroyWindow(h1);
            let _ = DestroyWindow(h2);
        }
    }

    /// A 1000 by 700 window of `kind`, with a pane at `pane` if there is one.
    fn window(kind: crate::look::SurfaceKind, dark: bool, pane: Option<D2D_RECT_F>) -> Vec<u8> {
        let shot = crate::d2d::Shot {
            look: Look::Relay,
            dark,
            high_contrast: false,
            s: 1.0,
        };
        crate::d2d::render_surface(kind, shot, 1000, 700, |c, _| {
            if let Some(r) = pane {
                crate::fluent::round_rect(c, &r, Some((c.p.card, 1.0)), None, 16.0, false);
            }
        })
    }

    /// The biggest step between two neighbours in row `y` from `x0` to `x1`, and the row's whole range, over the colours.
    fn steps(px: &[u8], y: usize, x0: usize, x1: usize) -> (u8, u8) {
        let at = |x: usize, k: usize| px[(y * 1000 + x) * 4 + k];
        let step = |k| {
            (x0 + 2..x1)
                .map(|x| at(x, k).abs_diff(at(x - 2, k)))
                .max()
                .unwrap()
        };
        let range = |k| {
            let row = (x0..x1).map(|x| at(x, k));
            row.clone().max().unwrap() - row.min().unwrap()
        };
        (
            (0..3).map(step).max().unwrap(),
            (0..3).map(range).max().unwrap(),
        )
    }

    #[test]
    fn the_pattern_is_sharp_beside_a_pane_and_frosted_under_it() {
        use crate::look::SurfaceKind::MainWindow;
        let pane = crate::fluent::rectf(230.0, 300.0, 960.0, 600.0);
        for dark in [false, true] {
            let (bare, glass) = (
                window(MainWindow, dark, None),
                window(MainWindow, dark, Some(pane)),
            );
            let (step, _) = steps(&bare, 450, 250, 940);
            assert!(step >= 12, "dark {dark}: no pattern, biggest step {step}");
            let (step, range) = steps(&glass, 450, 250, 940);
            assert!(
                step <= 5,
                "dark {dark}: a sharp edge under the glass, {step}"
            );
            assert!(range >= 14, "dark {dark}: nothing shows through, {range}");
        }
    }

    #[test]
    fn a_pane_and_a_bar_cover_what_is_under_them() {
        let r = crate::fluent::rectf(230.0, 300.0, 960.0, 600.0);
        for dark in [false, true] {
            for bar in [false, true] {
                let over = |under: Option<u32>| {
                    let shot = crate::d2d::Shot {
                        look: Look::Relay,
                        dark,
                        high_contrast: false,
                        s: 1.0,
                    };
                    let kind = crate::look::SurfaceKind::MainWindow;
                    crate::d2d::render_surface(kind, shot, 1000, 700, |c, _| {
                        if let Some(rgb) = under {
                            crate::fluent::round_rect(c, &r, Some((rgb, 1.0)), None, 0.0, false);
                        }
                        if bar {
                            assert!(crate::lens::bar(c, r, 16.0));
                        } else {
                            crate::fluent::pane(c, &r, 16.0);
                        }
                    })
                };
                let (clear, black) = (over(None), over(Some(0x000000)));
                let at = |x: usize, y: usize| (y * 1000 + x) * 4;
                // The first lies where the wallpaper has no sheet, only its ground.
                for (x, y) in [(300, 590), (260, 450), (600, 320), (930, 580)] {
                    let (a, b) = (&clear[at(x, y)..][..3], &black[at(x, y)..][..3]);
                    let off = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(
                        off <= Some(1),
                        "dark {dark} bar {bar} at {x},{y}: {a:?} {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_window_shows_the_colours_and_no_shapes() {
        for dark in [false, true] {
            let px = window(crate::look::SurfaceKind::Flyout, dark, None);
            for y in (40..700).step_by(60) {
                let (step, _) = steps(&px, y, 0, 1000);
                assert!(step <= 6, "dark {dark} row {y}: {step}");
            }
        }
    }

    #[test]
    fn a_pane_throws_one_soft_shadow_and_nothing_further_out() {
        use crate::look::SurfaceKind::MainWindow;
        let pane = crate::fluent::rectf(230.0, 300.0, 960.0, 500.0);
        for dark in [false, true] {
            let (bare, glass) = (
                window(MainWindow, dark, None),
                window(MainWindow, dark, Some(pane)),
            );
            let darker = |x: usize, y: usize| {
                let sum = |px: &[u8]| -> i32 {
                    (0..3).map(|k| i32::from(px[(y * 1000 + x) * 4 + k])).sum()
                };
                sum(&bare) - sum(&glass)
            };
            let below: Vec<i32> = [502, 512, 522, 540].map(|y| darker(700, y)).to_vec();
            assert!(
                below[0] > below[1] && below[1] > below[2],
                "dark {dark}: {below:?}"
            );
            assert_eq!((below[3], darker(700, 270)), (0, 0), "dark {dark}");
        }
    }
}
