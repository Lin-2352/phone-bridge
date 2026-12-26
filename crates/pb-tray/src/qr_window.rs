//! Small Win32 window that shows the rotating pairing QR code with a
//! countdown, like an authenticator app. One window at a time. Closing it
//! (by the user) revokes the current code immediately.
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    uia::WM_UIA_ACT,
};
use std::{
    cell::RefCell,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE},
            Gdi::{InvalidateRect, ValidateRect},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadIconW,
            RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, CW_USEDEFAULT,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_SHOW, WINDOW_EX_STYLE, WM_CLOSE,
            WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETOBJECT, WM_PAINT, WM_TIMER, WNDCLASSW,
            WS_CAPTION, WS_OVERLAPPED, WS_SYSMENU,
        },
    },
};

use crate::{
    d2d::{color, Backdrop, Surface},
    fluent::{self, rectf, Align, Canvas, Font, RectF},
    qr::{self, Matrix},
};

const CLASS: PCWSTR = w!("PhoneBridgePairQr");
const QUIET: usize = 4;
const TEXT_H: i32 = 90;
/// Height of one text line under the code, logical px.
const LINE_H: f32 = 24.0;
const TIMER_ID: usize = 1;

struct Shown {
    hwnd: isize,
    matrix: Matrix,
    shown_at: Instant,
    refresh_in: Duration,
    closes_at: Instant,
}

static CURRENT: Mutex<Option<Shown>> = Mutex::new(None);
static ON_USER_CLOSE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

thread_local! {
    /// The window's Direct2D surface (COM objects stay on the UI thread),
    /// with the window it belongs to.
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

/// The keys that close the QR window (and revoke its code): Esc only.
/// The window as a screen reader has it: what the code is, then the lines under it. It has nothing to press.
struct Spoken {
    lines: [String; 3],
    /// The window's client size and scale, and the code's size in squares.
    client: (i32, i32),
    s: f32,
    modules: usize,
}

impl Spoken {
    fn now(hwnd: HWND) -> Spoken {
        let now = Instant::now();
        let shown = CURRENT.lock().ok().and_then(|g| {
            g.as_ref().map(|s| {
                (
                    s.refresh_in.saturating_sub(now.duration_since(s.shown_at)),
                    s.closes_at.saturating_duration_since(now),
                    s.matrix.size,
                )
            })
        });
        let (new_code_in, closes_in, modules) = shown.unwrap_or_default();
        let mut client = RECT::default();
        // SAFETY: a plain query on our own window.
        let _ = unsafe { GetClientRect(hwnd, &mut client) };
        Spoken {
            lines: lines(new_code_in, closes_in),
            client: (client.right, client.bottom),
            s: own_scale(hwnd),
            modules,
        }
    }
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        let (width, height) = self.client;
        let text_h = (TEXT_H as f32 * self.s) as i32;
        let q = qr_box(width, height, text_h, self.modules);
        let code = rectf(
            q.off_x as f32,
            q.off_y as f32,
            (q.off_x + q.side) as f32,
            (q.off_y + q.side) as f32,
        );
        let mut v = vec![Node::text(1, "Code to scan with your phone", code)];
        let mut top = code.bottom + 10.0 * self.s;
        for (i, line) in self.lines.iter().enumerate() {
            let r = rectf(
                12.0 * self.s,
                top,
                width as f32 - 12.0 * self.s,
                top + LINE_H * self.s,
            );
            v.push(Node::text(i as u32 + 2, line, r));
            top = r.bottom;
        }
        v
    }

    fn act(&self, _id: u32) {}
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        lines: lines(Duration::from_secs(20), Duration::from_secs(100)),
        client: (444, 536),
        s: 1.0,
        modules: 33,
    }
    .nodes()
}

fn closes_on_key(vk: usize) -> bool {
    vk == 0x1B
}

/// Windows' text size grows this window while it still fits on its screen.
fn own_scale(hwnd: HWND) -> f32 {
    fluent::scale_on_screen(hwnd, (460, 575))
}

fn sys_scale() -> f32 {
    // SAFETY: plain query.
    (unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96)) as f32 / 96.0
        * fluent::text_scale()
}

/// The window is made at the system scale (it has no monitor yet); once it has one, its size follows
/// that monitor's scale, as every later scale change does through `take_dpi_rect`.
fn fit_to_own_scale(h: HWND) {
    let (sys, own) = (sys_scale(), own_scale(h));
    if (sys - own).abs() < 0.01 {
        return;
    }
    let mut r = RECT::default();
    // SAFETY: plain queries and a resize of our own window.
    unsafe {
        if GetWindowRect(h, &mut r).is_ok() {
            let k = own / sys;
            let (w, hh) = (
                ((r.right - r.left) as f32 * k) as i32,
                ((r.bottom - r.top) as f32 * k) as i32,
            );
            let _ = SetWindowPos(
                h,
                None,
                0,
                0,
                w,
                hh,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// Called when the user closes the window (not when we close it).
pub fn set_on_user_close(f: Box<dyn Fn() + Send + Sync>) {
    let _ = ON_USER_CLOSE.set(f);
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY) {
        if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &Spoken::now(hwnd)) {
            return done;
        }
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            crate::uia::refresh(hwnd, &Spoken::now(hwnd), None);
            LRESULT(0)
        }
        // We paint every pixel ourselves (Direct2D): skipping the
        // background erase is what removes the once-a-second flicker.
        WM_DPICHANGED => fluent::take_dpi_rect(hwnd, lparam),
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            // SAFETY: repaint our own window once a second for the countdown.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        // Esc closes it, like the X: the code is revoked. Enter does nothing (C2: Enter never ends
        // something by accident; a stray Enter used to cancel the pairing).
        windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN if closes_on_key(wparam.0) => {
            // SAFETY: a message to our own window.
            let _ = unsafe {
                windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(f) = ON_USER_CLOSE.get() {
                f();
            }
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: timer created in `show` for this window.
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID) };
            fluent::unregister_window(hwnd);
            // Taken out first, dropped outside the borrow (dropping the last
            // surface runs the device idle hook).
            let surface = SURFACE.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.as_ref().is_some_and(|(h, _)| *h == hwnd.0 as isize) {
                    slot.take()
                } else {
                    None
                }
            });
            drop(surface);
            if let Ok(mut g) = CURRENT.lock() {
                if g.as_ref().is_some_and(|s| s.hwnd == hwnd.0 as isize) {
                    *g = None;
                }
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn paint(hwnd: HWND) {
    SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|(h, _)| *h) != Some(hwnd.0 as isize) {
            *slot = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Qr)
                .ok()
                .map(|s| (hwnd.0 as isize, s));
        }
        match slot.as_mut() {
            Some((_, surface)) => fluent::paint_with(surface, hwnd, draw),
            // Nothing can draw (no Direct2D at all): validate so WM_PAINT
            // does not repeat forever.
            // SAFETY: our own window.
            None => unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            },
        }
    });
}

/// The three lines under the code: what to do, the countdowns, the rules.
fn lines(new_code_in: Duration, closes_in: Duration) -> [String; 3] {
    let secs = closes_in.as_secs();
    // Whole seconds left, rounded up, and never "0 s" while the refresh is a moment late.
    let next = (new_code_in.as_secs() + u64::from(new_code_in.subsec_nanos() > 0)).max(1);
    [
        "On your phone, open Relay and tap Pair a PC.".to_owned(),
        format!(
            "New code in {} s \u{2022} pairing closes in {}:{:02}",
            next,
            secs / 60,
            secs % 60
        ),
        "Each code works once. Closing this window cancels pairing.".to_owned(),
    ]
}

/// The card's fill and the modules' ink: dark on white in both themes (phone scanners expect it).
fn qr_colours(_dark: bool) -> (u32, u32) {
    (0xFFFFFF, 0x000000)
}

/// Where the code goes: whole pixels per module, the white card (modules plus the quiet zone on every
/// side) centred in `width`, with the same margin above it where the height allows.
struct QrBox {
    scale: i32,
    off_x: i32,
    off_y: i32,
    side: i32,
}

fn qr_box(width: i32, height: i32, text_h: i32, modules: usize) -> QrBox {
    let margin = width / 32;
    let avail = (width - 2 * margin).min(height - text_h - margin).max(1) as usize;
    let total = modules + 2 * QUIET;
    let scale = (avail / total).max(1) as i32;
    let side = scale * total as i32;
    let off_x = (width - side) / 2;
    QrBox {
        scale,
        off_x,
        off_y: off_x.min(height - text_h - side).max(0),
        side,
    }
}

fn draw(c: &mut Canvas, client: RectF) {
    let Ok(guard) = CURRENT.lock() else { return };
    let Some(s) = guard.as_ref() else { return };
    let width = client.right as i32;
    let text_h = (TEXT_H as f32 * c.s) as i32;
    let QrBox {
        scale,
        off_x,
        off_y,
        side,
    } = qr_box(width, client.bottom as i32, text_h, s.matrix.size);
    let (fill, ink) = qr_colours(fluent::dark());
    let px = |v: i32| v as f32;
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        // The white card has the corner every card has; the quiet zone keeps it clear of the code.
        fluent::round_rect(
            c,
            &rectf(px(off_x), px(off_y), px(off_x + side), px(off_y + side)),
            Some((fill, 1.0)),
            None,
            fluent::row_radius(c),
            false,
        );
        // Always dark on white with its quiet zone, whatever the theme (`qr_colours`). Aliased on whole
        // pixels, so the modules meet without seams.
        c.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        if let Ok(black) = c.dc.CreateSolidColorBrush(&color(ink, 1.0), None) {
            for y in 0..s.matrix.size {
                for x in 0..s.matrix.size {
                    if s.matrix.is_dark(x, y) {
                        let l = off_x + scale * (x + QUIET) as i32;
                        let t = off_y + scale * (y + QUIET) as i32;
                        let r = rectf(px(l), px(t), px(l + scale), px(t + scale));
                        c.dc.FillRectangle(&r, &black);
                    }
                }
            }
        }
        c.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let now = Instant::now();
    let new_code_in = s.refresh_in.saturating_sub(now.duration_since(s.shown_at));
    let closes_in = s.closes_at.saturating_duration_since(now);
    let line_h = LINE_H * c.s;
    let mut top = (off_y + side) as f32 + 10.0 * c.s;
    for line in lines(new_code_in, closes_in) {
        let r = rectf(12.0 * c.s, top, client.right - 12.0 * c.s, top + line_h);
        fluent::text(c, Font::Body, &line, r, c.p.text, Align::Center);
        top += line_h;
    }
}

/// Show (or update with a fresh code) the pairing QR window.
pub fn show(code: &str, refresh_in: Duration, closes_in: Duration) -> Result<(), String> {
    let matrix = qr::encode(code).map_err(|e| format!("QR encode failed: {e:?}"))?;
    let now = Instant::now();
    let existing = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|s| s.hwnd));
    let hwnd = match existing {
        Some(h) => HWND(h as *mut _),
        // SAFETY: class registration (idempotent) and window creation on the UI thread.
        None => unsafe {
            let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance.into(),
                lpszClassName: CLASS,
                // The Relay logo (resource 1), not the default program icon, in the title bar and taskbar.
                hIcon: LoadIconW(
                    Some(hinstance.into()),
                    PCWSTR(std::ptr::without_provenance::<u16>(1)),
                )
                .unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Relay: pair a phone"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                (460.0 * sys_scale()) as i32,
                (575.0 * sys_scale()) as i32,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            fit_to_own_scale(h);
            SetTimer(Some(h), TIMER_ID, 1000, None);
            fluent::frame(h, false);
            fluent::register_window(h);
            let _ = ShowWindow(h, SW_SHOW);
            h
        },
    };
    if let Ok(mut g) = CURRENT.lock() {
        *g = Some(Shown {
            hwnd: hwnd.0 as isize,
            matrix,
            shown_at: now,
            refresh_in,
            closes_at: now + closes_in,
        });
    }
    // SAFETY: repaint our own window, and raise it only the first time: a
    // new code every 30 s must not pull focus from what is being typed.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, true);
        if existing.is_none() {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}

/// Close the window without revoking (pairing moved on, or expired).
pub fn close() {
    let h = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|s| s.hwnd));
    if let Some(h) = h {
        // SAFETY: our own window; DestroyWindow does not send WM_CLOSE, so the
        // user-close callback is not triggered.
        let _ = unsafe { DestroyWindow(HWND(h as *mut _)) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        use std::time::{Duration, Instant};
        *super::CURRENT.lock().unwrap() = Some(super::Shown {
            hwnd: 0,
            matrix: super::qr::encode("relay-review-only").unwrap(),
            shown_at: Instant::now(),
            refresh_in: Duration::from_secs(30),
            closes_at: Instant::now() + Duration::from_secs(120),
        });
        // The code stays black on white in every theme, so that the phone's camera reads it.
        crate::d2d::assert_windows_colours_but(
            crate::look::SurfaceKind::Qr,
            "pairing-code",
            (460, 536),
            &[0xFF_FFFF, 0x00_0000],
            |c, area| super::draw(c, area),
        );
        *super::CURRENT.lock().unwrap() = None;
    }

    #[test]
    #[ignore]
    fn write_qr_window_pngs() {
        use std::time::{Duration, Instant};
        *super::CURRENT.lock().unwrap() = Some(super::Shown {
            hwnd: 0,
            matrix: super::qr::encode("relay-review-only").unwrap(),
            shown_at: Instant::now(),
            refresh_in: Duration::from_secs(30),
            closes_at: Instant::now() + Duration::from_secs(120),
        });
        crate::d2d::write_review(
            crate::look::SurfaceKind::Qr,
            "qr-window",
            |s| ((460.0 * s) as u32, (536.0 * s) as u32),
            |c, area, _| super::draw(c, area),
        );
        *super::CURRENT.lock().unwrap() = None;
    }

    /// The window takes Windows' rect on a scale change (`take_dpi_rect`), so it must lay out and size
    /// itself at its own monitor's scale, never the system's: otherwise the text is cut on a monitor of
    /// a lower scale and small on a higher one.
    #[test]
    fn the_qr_window_lays_out_at_its_own_scale() {
        let src = include_str!("qr_window.rs").replace("\r\n", "\n");
        let body = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        assert!(body.contains("fluent::take_dpi_rect"));
        assert!(
            !body.contains(concat!("c.s = ", "sys_scale()")),
            "draw keeps the canvas's window scale"
        );
        assert!(
            body.contains("fit_to_own_scale(h)"),
            "made at the system scale, then sized to the monitor it opened on"
        );
    }

    #[test]
    fn only_esc_closes_the_qr_window_enter_does_not() {
        assert!(super::closes_on_key(0x1B));
        assert!(
            !super::closes_on_key(0x0D),
            "a stray Enter must not cancel the pairing"
        );
    }

    use super::*;
    use crate::d2d::test_window;

    /// Each line is drawn on one row and cut with "…" if too wide, so all
    /// three (with the widest countdown) must fit the client area.
    #[cfg(windows)]
    #[test]
    fn every_line_fits_the_window_at_100_percent() {
        let hwnd = test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Qr).expect("surface");
        // 460 px window minus the fixed frame (about 8 px a side) and the
        // 12 px margins.
        let room = 460.0 - 2.0 * 8.0 - 2.0 * 12.0;
        let mut widths = Vec::new();
        surface
            .draw(|dc| {
                let c = Canvas {
                    dc,
                    s: 1.0,
                    p: fluent::palette(),
                };
                for line in lines(Duration::from_secs(59), Duration::from_secs(599)) {
                    widths.push((fluent::text_width(&c, Font::Body, &line), line));
                }
            })
            .expect("draw");
        for (w, line) in widths {
            assert!(w > 0.0 && w <= room, "{line:?} is {w} px, room {room}");
        }
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn qr_keeps_a_white_quiet_zone_in_dark_mode() {
        for dark in [false, true] {
            // Phone scanners need dark modules on white, whatever the theme.
            assert_eq!(qr_colours(dark), (0xFFFFFF, 0x000000), "dark {dark}");
        }
        // The quiet zone is at least 4 modules on every side.
        const _: () = assert!(QUIET >= 4);
        for (w, h, modules) in [
            (460, 700, 29),
            (460, 700, 41),
            (300, 420, 33),
            (460, 700, 57),
        ] {
            let b = qr_box(w, h, 120, modules);
            assert_eq!(b.side, b.scale * (modules + 2 * QUIET) as i32);
            assert!(b.scale >= 1);
            // The first module starts a full quiet zone inside the white card.
            assert!(b.scale * QUIET as i32 >= 4 * b.scale);
            assert!(b.off_x >= 0 && b.off_x + b.side <= w.max(b.side));
            // The card is framed: a margin above it as at its sides, never flush with the window's edge.
            assert!(b.off_y >= w / 32, "{w}x{h} {modules}: top {}", b.off_y);
            assert!(b.off_y <= b.off_x && b.off_y + b.side + 120 <= h);
        }
    }

    #[test]
    fn countdown_line_counts_up_to_the_next_second() {
        let [_, l, _] = lines(Duration::from_millis(29_400), Duration::from_secs(125));
        assert_eq!(l, "New code in 30 s \u{2022} pairing closes in 2:05");
    }

    /// Exactly 29 s left says 29, not 30; and a late refresh never shows "0 s".
    #[test]
    fn countdown_does_not_round_a_whole_second_up() {
        let [_, l, _] = lines(Duration::from_secs(29), Duration::from_secs(125));
        assert!(l.starts_with("New code in 29 s"), "{l}");
        let [_, l, _] = lines(Duration::ZERO, Duration::from_secs(125));
        assert!(l.starts_with("New code in 1 s"), "{l}");
    }
}
