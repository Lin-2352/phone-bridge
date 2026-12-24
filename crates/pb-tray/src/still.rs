//! What stands still behind a window's contents: the light, and the glass bars lying on it. Each is painted once and
//! kept as a picture. Painted in every frame, the side bar's glass alone took 3 to 5 ms, and a 240 Hz screen wants a
//! frame every 4.2 ms.

#![allow(unsafe_code)] // Direct2D calls only; each block says why it is sound

use crate::{frost::Light, lens::Glass};
use std::cell::RefCell;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Matrix3x2;

/// The pictures of one window size in one light.
struct Still {
    size: (u32, u32),
    light: (Light, bool),
    back: ID2D1Bitmap1,
    bars: Vec<(D2D_RECT_F, Glass, ID2D1Bitmap1)>,
}

/// The main window and the tray's can be open together; an older picture goes.
const KEPT: usize = 2;
/// Bars kept for one window: more than any window has, so only a changing one (a fold, a resize) drops old ones.
const BARS: usize = 3;

thread_local! {
    /// The one in use is last.
    static STILLS: RefCell<Vec<Still>> = const { RefCell::new(Vec::new()) };
    #[cfg(test)]
    static PAINTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Forgets every picture: they belong to the graphics device and go with it.
pub(crate) fn forget() {
    STILLS.with(|s| s.borrow_mut().clear());
}

/// Lays the light over the whole frame; `paint` draws it the first time.
pub(crate) fn light(
    dc: &ID2D1DeviceContext,
    size: (u32, u32),
    light: (Light, bool),
    paint: impl FnOnce(&ID2D1DeviceContext),
) -> Result<()> {
    STILLS.with(|cell| {
        let mut stills = cell.borrow_mut();
        let kept = stills
            .iter()
            .position(|s| s.size == size && s.light == light);
        let still = match kept {
            Some(k) => stills.remove(k),
            None => Still {
                size,
                light,
                back: picture(dc, size, (0.0, 0.0), |dc| {
                    paint(dc);
                    Ok(())
                })?,
                bars: Vec::new(),
            },
        };
        lay(dc, &still.back, (0.0, 0.0));
        stills.push(still);
        if stills.len() > KEPT {
            stills.remove(0);
        }
        Ok(())
    })
}

/// Lays the glass bar `r` over the frame's light. An error means there is no light picture or no glass effect: the
/// caller then paints its frost.
pub(crate) fn bar(dc: &ID2D1DeviceContext, r: D2D_RECT_F, glass: Glass, dark: bool) -> Result<()> {
    STILLS.with(|cell| {
        let mut stills = cell.borrow_mut();
        let still = stills.last_mut().ok_or_else(windows::core::Error::empty)?;
        let at = (r.left.floor(), r.top.floor());
        if !still.bars.iter().any(|(q, g, _)| *q == r && *g == glass) {
            let size = (
                (r.right.ceil() - at.0).max(1.0) as u32,
                (r.bottom.ceil() - at.1).max(1.0) as u32,
            );
            let back = still.back.clone();
            let bar = picture(dc, size, at, |dc| {
                crate::lens::draw(dc, &back, r, glass)?;
                // SAFETY: drawing calls inside the frame, after the lens.
                unsafe { crate::lens::edge(dc, r, glass.radius, dark) }
            })?;
            still.bars.push((r, glass, bar));
            if still.bars.len() > BARS {
                still.bars.remove(0);
            }
        }
        if let Some((_, _, bar)) = still.bars.iter().find(|(q, g, _)| *q == r && *g == glass) {
            lay(dc, bar, at);
        }
        Ok(())
    })
}

fn lay(dc: &ID2D1DeviceContext, picture: &ID2D1Bitmap1, at: (f32, f32)) {
    // SAFETY: a drawing call inside the frame with a picture of the same device.
    unsafe {
        let size = picture.GetPixelSize();
        let to = D2D_RECT_F {
            left: at.0,
            top: at.1,
            right: at.0 + size.width as f32,
            bottom: at.1 + size.height as f32,
        };
        dc.DrawBitmap(
            picture,
            Some(&to),
            1.0,
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            None,
            None,
        );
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
        };
        off.render(|dc| {
            crate::fluent::begin_frame(dc, &start);
            let mut c = crate::fluent::Canvas { dc, s: 1.0, p };
            let bar = crate::fluent::rectf(10.0, 10.0, 10.0 + width, 190.0);
            assert!(crate::lens::bar(&mut c, bar, 20.0, 0.5), "glass");
        })
        .expect("frame")
    }

    #[test]
    fn what_stands_still_is_painted_once() {
        let mut off = crate::d2d::Offscreen::new(300, 200).expect("offscreen");
        let painted = || PAINTED.with(|p| p.replace(0));
        painted();
        let first = frame(&mut off, frost::Mood::On, 120.0);
        assert_eq!(painted(), 2, "the light and the bar");
        // The glass shows the light behind it, not an unfinished picture.
        let at = |x: usize| &first[(100 * 300 + x) * 4..][..3];
        for (glass, light) in at(70).iter().zip(at(200)) {
            assert!(glass.abs_diff(*light) < 30, "{:?} on {:?}", at(70), at(200));
        }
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
        assert_eq!(painted(), 2);
    }
}
