//! A small status pill near the tray for answers to the user's own actions
//! ("Asking RMX3561…", "RMX3561 said no", "Controlling RMX3561"). Shell
//! balloons are hidden by Do Not Disturb, and these are not notifications:
//! they are the app answering what the user just did. One pill at a time;
//! a new message replaces the old one. Never takes focus.
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    uia::WM_UIA_ACT,
};
use std::{cell::RefCell, sync::Mutex};
use windows::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetClientRect};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO,
            MONITOR_DEFAULTTOPRIMARY,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::WM_MOUSELEAVE,
        UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, LoadCursorW, RegisterClassW,
            SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE,
            SW_SHOWNOACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_GETOBJECT, WM_LBUTTONUP, WM_MOUSEMOVE,
            WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_POPUP,
        },
    },
};

use crate::{
    d2d::{Backdrop, Surface},
    fluent::{self, px, rectf, Align, Canvas, Font, RectF},
};

const CLASS: PCWSTR = w!("PhoneBridgeStatus");
/// Logical (96-dpi) size.
const W: i32 = 440;
const H: i32 = 52;
/// One more line of text makes the pill this much taller (logical pixels).
const LINE_H: i32 = 20;
/// The longest message shown in full; anything past this many lines is clipped.
const MAX_LINES: usize = 6;
/// Characters that fit on a line of the pill, rounded down so a line never overflows: the pill is taller than
/// needed rather than cutting the message.
const PER_LINE: usize = 46;
const TIMER_HIDE: usize = 1;
/// How long a message stays after the pointer leaves it.
const LEAVE_MS: u32 = 4000;

/// How many lines `text` takes in the pill (word wrapping; a word longer than a line is broken).
fn lines_needed(text: &str) -> usize {
    let mut lines = 1;
    let mut used = 0;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if used > 0 && used + 1 + len <= PER_LINE {
            used += 1 + len;
            continue;
        }
        if used > 0 {
            lines += 1;
        }
        // A word longer than a line is broken over whole lines.
        let rows = len.div_ceil(PER_LINE).max(1);
        lines += rows - 1;
        used = len - (rows - 1) * PER_LINE;
    }
    lines.min(MAX_LINES)
}

/// The pill's height in logical pixels for `lines` lines.
fn pill_height(lines: usize) -> i32 {
    H + (lines.clamp(1, MAX_LINES) as i32 - 1) * LINE_H
}

struct Pill {
    hwnd: isize,
    text: String,
}

static CURRENT: Mutex<Option<Pill>> = Mutex::new(None);

thread_local! {
    /// The pill's Direct2D surface (made at its first paint, on the UI
    /// thread), with the window it belongs to.
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

/// The message on one line, inset like the pill's layout, cut with "…".
fn draw(c: &mut Canvas, client: RectF, text: &str) {
    let r = rectf(
        client.left + 18.0 * c.s,
        client.top,
        client.right - fluent::ROW_PAD as f32 * c.s,
        client.bottom,
    );
    if lines_needed(text) == 1 {
        fluent::text(c, Font::Body, text, r, c.p.text, Align::Left);
    } else {
        // A longer message wraps over as many lines as the pill was made tall for.
        let r = rectf(r.left, r.top + 16.0 * c.s, r.right, r.bottom - 8.0 * c.s);
        fluent::text_wrapped(c, Font::Body, text, r, c.p.text, fluent::Align::Left);
    }
}

fn paint(hwnd: HWND) {
    let text = CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|p| p.text.clone()))
        .unwrap_or_default();
    SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|(h, _)| *h) != Some(hwnd.0 as isize) {
            *slot = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::StatusPill)
                .ok()
                .map(|s| (hwnd.0 as isize, s));
        }
        match slot.as_mut() {
            Some((_, surface)) => {
                fluent::paint_with(surface, hwnd, |c, client| draw(c, client, &text))
            }
            // Nothing can draw (no Direct2D at all): validate so WM_PAINT
            // does not repeat forever.
            // SAFETY: our own window.
            None => unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            },
        }
    });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY) {
        if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &Spoken::now(hwnd)) {
            return done;
        }
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        // The primary monitor's scale changed: the pill keeps its own place (bottom right of the work area) at
        // the new size, rather than the rectangle Windows suggests.
        windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
            let text = CURRENT
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|p| p.text.clone()))
                .unwrap_or_default();
            // SAFETY: our own window, on the UI thread.
            unsafe {
                place(hwnd, lines_needed(&text));
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        // The pointer over the message keeps it on screen (it may be long); it goes a few seconds after the
        // pointer leaves.
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: our own window, on the UI thread.
            unsafe {
                let _ = TrackMouseEvent(&mut t);
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            // SAFETY: our own window, on the UI thread.
            unsafe {
                SetTimer(Some(hwnd), TIMER_HIDE, LEAVE_MS, None);
            }
            LRESULT(0)
        }
        // Click to dismiss; it also goes away by itself.
        WM_TIMER | WM_LBUTTONUP => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => {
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
                if g.as_ref().is_some_and(|p| p.hwnd == hwnd.0 as isize) {
                    *g = None;
                }
            }
            crate::transfer_window::replace();
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Sizes the pill for `lines` lines and puts it at the bottom-right of the primary monitor's work area, above
/// the taskbar (a taller pill grows upward).
///
/// # Safety
/// `hwnd` is the pill's own window, called on the UI thread.
unsafe fn place(hwnd: HWND, lines: usize) {
    let s = fluent::scale(hwnd);
    let (w, h) = (px(s, W), px(s, pill_height(lines)));
    let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (x, y) = if GetMonitorInfoW(mon, &mut mi).as_bool() {
        let wa = mi.rcWork;
        (
            wa.right - w - px(s, fluent::GROUP_GAP),
            wa.bottom - h - px(s, fluent::GROUP_GAP),
        )
    } else {
        (0, 0)
    };
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
}

/// Where the message is on screen, while there is one.
pub fn rect() -> Option<windows::Win32::Foundation::RECT> {
    let h = CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|p| p.hwnd))?;
    let mut r = Default::default();
    // SAFETY: a query of our own window into a local.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(HWND(h as *mut _), &mut r) }
        .ok()
        .map(|()| r)
}

/// Show `text` for `secs` seconds (replacing any current message). UI thread.
/// The pill as a screen reader has it: its words.
struct Spoken {
    words: String,
    client: RectF,
}

impl Spoken {
    fn now(hwnd: HWND) -> Spoken {
        let words = CURRENT
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.text.clone()));
        let mut c = RECT::default();
        // SAFETY: a plain query on our own window.
        let _ = unsafe { GetClientRect(hwnd, &mut c) };
        Spoken {
            words: words.unwrap_or_default(),
            client: fluent::from_rect(c),
        }
    }
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        vec![Node::text(1, &self.words, self.client)]
    }

    fn act(&self, _id: u32) {}
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        words: "Sent to Pixel 8".into(),
        client: rectf(0.0, 0.0, W as f32, H as f32),
    }
    .nodes()
}

pub fn show(text: &str, secs: u32) {
    // Reuse the open pill: new text, timer restarted.
    let open = CURRENT.lock().ok().and_then(|mut g| {
        g.as_mut().map(|p| {
            p.text = text.to_owned();
            p.hwnd
        })
    });
    if let Some(h) = open {
        let hwnd = HWND(h as *mut _);
        // SAFETY: our own window, on the UI thread.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_HIDE);
            SetTimer(Some(hwnd), TIMER_HIDE, secs * 1000, None);
            place(hwnd, lines_needed(text));
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
        crate::uia::announce(hwnd, text);
        crate::transfer_window::replace();
        return;
    }
    // SAFETY: window creation and positioning on the UI thread.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            // Without a class cursor Windows keeps showing the busy cursor.
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS,
            w!("Relay"),
            WS_POPUP,
            0,
            0,
            W,
            H,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };
        if let Ok(mut g) = CURRENT.lock() {
            *g = Some(Pill {
                hwnd: hwnd.0 as isize,
                text: text.to_owned(),
            });
        }
        place(hwnd, lines_needed(text));
        fluent::frame(hwnd, false);
        fluent::register_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(Some(hwnd), TIMER_HIDE, secs * 1000, None);
        crate::uia::announce(hwnd, text);
    }
    crate::transfer_window::replace();
}

/// Closes the pill only while it still shows an "Asking ..." / "Connecting ..." message, so a
/// finished request never wipes an unrelated message ("Sent x to phone") that replaced it.
pub fn close_if_asking() {
    let text = CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|p| p.text.clone()));
    if is_asking(text.as_deref()) {
        close();
    }
}

fn is_asking(text: Option<&str>) -> bool {
    text.is_some_and(|t| t.starts_with("Asking ") || t.starts_with("Connecting "))
}

pub fn close() {
    let h = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|p| p.hwnd));
    if let Some(h) = h {
        // SAFETY: our own window.
        let _ = unsafe { DestroyWindow(HWND(h as *mut _)) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::StatusPill,
            "status",
            (super::W as u32, super::H as u32),
            |c, area| super::draw(c, area, "Pixel 8 is connected"),
        );
    }

    /// Review renders of the status pill, both looks, light and dark: `cargo test -p pb-tray -- --ignored review_pngs`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_status_review_pngs() {
        let text = "Pixel 8 is connected";
        crate::d2d::write_review(
            crate::look::SurfaceKind::StatusPill,
            "status",
            |s| (fluent::px(s, W) as u32, fluent::px(s, H) as u32),
            |c, area, _| draw(c, area, text),
        );
    }

    use super::*;

    /// The pill's fill and text come from the palette (the text is `Palette.text`; the fill is the window's
    /// token background), so a theme change reaches it. No colour literal is in the drawing code.
    #[test]
    fn status_pill_uses_token_colours() {
        let src = include_str!("status.rs");
        let code = src.split("#[cfg(test)]").next().unwrap_or("");
        assert!(
            !code.contains("0x"),
            "a colour literal in the pill's drawing code"
        );
        for dark in [false, true] {
            let p = fluent::palette_for(crate::look::Look::Native, dark);
            assert_eq!(
                p.text,
                if dark {
                    crate::tokens::DARK.text
                } else {
                    crate::tokens::LIGHT.text
                }
            );
        }
    }

    #[test]
    fn a_short_message_keeps_the_one_line_pill() {
        assert_eq!(lines_needed("RMX3561 said no"), 1);
        assert_eq!(pill_height(1), H);
    }

    #[test]
    fn the_public_network_notice_shows_in_full() {
        let notice = "Windows calls this network Public, so it blocks your phone.                       Set the network to Private in Windows settings, or use USB tethering.";
        let lines = lines_needed(notice);
        assert!(lines >= 3, "{lines} lines for {} characters", notice.len());
        assert!(pill_height(lines) > H, "the pill grows to fit the text");
    }

    #[test]
    fn a_very_long_message_is_capped_so_the_pill_stays_on_screen() {
        let long = "word ".repeat(400);
        assert_eq!(lines_needed(&long), MAX_LINES);
        assert_eq!(pill_height(lines_needed(&long)), pill_height(MAX_LINES));
    }

    #[test]
    fn one_long_word_still_wraps_and_empty_text_is_one_line() {
        assert!(lines_needed(&"x".repeat(200)) >= 4);
        assert_eq!(lines_needed(""), 1);
    }

    #[test]
    fn only_an_asking_pill_is_closed_by_a_finished_request() {
        assert!(is_asking(Some("Asking Phone to share its screen…")));
        assert!(is_asking(Some("Connecting to Phone…")));
        assert!(!is_asking(Some("Sent photo.jpg to Phone")));
        assert!(!is_asking(None));
    }

    #[cfg(windows)]
    #[test]
    fn a_long_message_draws_in_a_hidden_window() {
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::StatusPill)
                .expect("surface");
        let msg = "Asking a phone with a very long name to share its screen\u{2026}";
        surface
            .draw(|dc| {
                let mut c = Canvas {
                    dc,
                    s: 1.0,
                    p: fluent::palette(),
                };
                draw(&mut c, rectf(0.0, 0.0, 200.0, 52.0), msg);
                draw(&mut c, rectf(0.0, 0.0, 200.0, 52.0), "");
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}
