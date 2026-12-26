//! "Phone camera": one window that answers "does the camera show up?" It
//! lists what has to be true (phone, install, Windows camera access, the
//! stream, Windows' device list), shows a live preview read the way an app
//! reads it, and holds the few buttons that matter (start or stop, switch
//! lens, Windows' camera privacy page, remove).
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    uia::WM_UIA_ACT,
};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_SIZE_U},
                D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_LINEAR,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{InvalidateRect, ValidateRect},
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW,
                LoadIconW, PostMessageW, RegisterClassW, SetForegroundWindow, SetWindowPos,
                ShowWindow, IDC_ARROW, SWP_NOZORDER, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WM_APP,
                WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
                WM_GETOBJECT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WNDCLASSW,
                WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
            },
        },
    },
};

use crate::pages::{Desc, Role};
use crate::{
    camera_preview::{Preview, Snapshot},
    camera_status::{button, offer_repair, rows, CameraButton, Inputs, Mark, Row},
    d2d::{Backdrop, Surface},
    fluent::{self, from_rect, glyph, px, rectf, Align, Canvas, Font, RectF, GROUP_GAP},
};

/// Not in the `windows` crate's messaging module.
const WM_MOUSELEAVE: u32 = 0x02A3;

const CLASS: PCWSTR = w!("PhoneBridgeCamera");
const W: i32 = 520;
const H: i32 = 662;

/// Windows' text size grows this window while it still fits on its screen.
fn own_scale(hwnd: HWND) -> f32 {
    fluent::scale_on_screen(hwnd, (W, H))
}
const WM_STATUS: u32 = WM_APP + 1;
const ROW_H: i32 = 36;

/// What the buttons ask for; the tray turns them into its own commands.
pub enum Action {
    Toggle,
    Lens,
    Remove,
    Repair,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Toggle,
    Lens,
    Privacy,
    Remove,
    Repair,
}

/// What a screen reader and the hint card say about a button.
fn desc(b: Button, streaming: bool, pending: bool) -> Desc {
    let hint = match b {
        Button::Toggle => "Starts or stops the phone webcam",
        Button::Lens => "Switches between the front and back camera",
        Button::Privacy => "Opens Windows' camera privacy settings",
        Button::Remove => "Removes Relay's camera from Windows",
        Button::Repair => "Sets up Relay's camera again",
    };
    Desc::new(button_label(b, streaming, pending), Role::Button)
        .hint(hint)
        .off((!enabled(b, streaming)).then_some("Start the camera first"))
}

#[cfg(test)]
pub(crate) fn all_descs() -> Vec<Desc> {
    let buttons = [
        Button::Toggle,
        Button::Lens,
        Button::Privacy,
        Button::Remove,
        Button::Repair,
    ];
    [false, true]
        .into_iter()
        .flat_map(|on| buttons.map(|b| desc(b, on, false)))
        .collect()
}

/// The window as a screen reader has it: its title, its checks, then the buttons (1 to 4, in their places).
struct Spoken {
    rows: Vec<Row>,
    streaming: bool,
    pending: bool,
    repair: bool,
    s: f32,
}

impl Spoken {
    fn now(hwnd: HWND) -> Option<Spoken> {
        let g = CURRENT.lock().ok()?;
        let st = g.as_ref()?;
        Some(Spoken {
            rows: st.rows.clone(),
            streaming: st.streaming,
            pending: st.pending,
            repair: st.repair,
            s: own_scale(hwnd),
        })
    }
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        let l = layout(self.s);
        let f = |v: i32| px(self.s, v) as f32;
        let verdict = verdict(&self.rows, !self.streaming && !self.pending);
        let mut v = vec![Node::text(
            10,
            "Phone camera",
            rectf(f(16), f(16), f(W - 16), f(48)),
        )];
        if !verdict.is_empty() {
            v.push(Node::text(
                11,
                verdict,
                rectf(f(16), f(40), f(W - 16), f(62)),
            ));
        }
        for (i, (r, (name, detail))) in self
            .rows
            .iter()
            .zip(row_places(self.s, &self.rows))
            .enumerate()
        {
            let words = format!("{}: {}", r.label, r.detail);
            let at = rectf(name.left, name.top, detail.right, detail.bottom);
            v.push(Node::text(20 + i as u32, &words, at));
        }
        for (i, (r, b)) in l.buttons.iter().zip(BUTTONS).enumerate() {
            let d = desc(shown(b, self.repair), self.streaming, self.pending);
            v.push(Node::described(i as u32 + 1, d, from_rect(*r)));
        }
        v
    }

    fn act(&self, id: u32) {
        let Some(&b) = (id as usize).checked_sub(1).and_then(|i| BUTTONS.get(i)) else {
            return;
        };
        let b = shown(b, self.repair);
        if enabled(b, self.streaming) {
            perform(b);
        }
    }
}

/// The node id of the button the keyboard is on.
fn focused_id() -> Option<u32> {
    let g = CURRENT.lock().ok()?;
    let st = g.as_ref()?;
    let focus = st.focus?;
    let at = shown_buttons(st.repair).iter().position(|&b| b == focus)?;
    Some(at as u32 + 1)
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        rows: vec![],
        streaming: false,
        pending: false,
        repair: false,
        s: 1.0,
    }
    .nodes()
}

/// The hint of the button under the pointer (a dimmed one says why), else of the focused one.
fn sync_hint(hwnd: HWND) {
    let under = crate::hint::pointer(hwnd);
    let l = layout(own_scale(hwnd));
    let at = CURRENT.lock().ok().and_then(|g| {
        let st = g.as_ref()?;
        let mut places = l
            .buttons
            .iter()
            .zip(BUTTONS)
            .map(|(r, b)| (*r, shown(b, st.repair)));
        let (r, b) = places
            .clone()
            .find(|(r, _)| under.is_some_and(|p| fluent::inside(r, p.x, p.y)))
            .or_else(|| places.find(|(_, b)| st.focus == Some(*b)))?;
        Some((b as u64, r, desc(b, st.streaming, st.pending)))
    });
    crate::hint::over(hwnd, at);
}

/// While the camera is off and needs repair, "Repair camera" takes the place
/// of "Switch lens" (the lens only matters while it streams).
fn shown(b: Button, repair: bool) -> Button {
    if b == Button::Lens && repair {
        Button::Repair
    } else {
        b
    }
}

struct State {
    hwnd: isize,
    rows: Vec<Row>,
    streaming: bool,
    pending: bool,
    repair: bool,
    preview: Option<Preview>,
    hover: Option<Button>,
    /// The button held down.
    pressed: Option<Button>,
    /// Keyboard focus (Tab, Shift+Tab), shown as a ring.
    focus: Option<Button>,
    on_action: Box<dyn Fn(Action) + Send>,
    collector_stop: Arc<AtomicBool>,
}

static CURRENT: Mutex<Option<State>> = Mutex::new(None);

thread_local! {
    /// The window's Direct2D surface (COM objects stay on the UI thread),
    /// with the window it belongs to.
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

pub fn close() {
    let h = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|s| s.hwnd));
    if let Some(h) = h {
        // SAFETY: posting to our own window.
        let _ = unsafe { PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

fn post_repaint(hwnd: isize) {
    // SAFETY: posting to our own window from any thread.
    let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_STATUS, WPARAM(0), LPARAM(0)) };
}

struct Layout {
    rows: RECT,
    preview: RECT,
    buttons: [RECT; 4],
}

fn layout(s: f32) -> Layout {
    let p = |v: i32| px(s, v);
    let rows_top = 64;
    // Six rows, a seventh when the camera could not start.
    let rows_bottom = rows_top + 7 * ROW_H;
    let pw = W - 2 * GROUP_GAP;
    let ph = pw * 9 / 16;
    let bw = (W - 2 * GROUP_GAP - 3 * 8) / 4;
    Layout {
        rows: RECT {
            left: p(GROUP_GAP),
            top: p(rows_top),
            right: p(W - GROUP_GAP),
            bottom: p(rows_bottom),
        },
        preview: RECT {
            left: p(GROUP_GAP),
            top: p(rows_bottom + 8),
            right: p(GROUP_GAP + pw),
            bottom: p(rows_bottom + 8 + ph),
        },
        buttons: std::array::from_fn(|i| {
            let l = GROUP_GAP + i as i32 * (bw + 8);
            RECT {
                left: p(l),
                top: p(rows_bottom + 8 + ph + GROUP_GAP),
                right: p(l + bw),
                bottom: p(rows_bottom + 8 + ph + GROUP_GAP + 32),
            }
        }),
    }
}

/// Where each status row's name and reason go.
fn row_places(s: f32, rows: &[Row]) -> Vec<(RectF, RectF)> {
    let l = layout(s).rows;
    let (left, right) = (l.left as f32, l.right as f32);
    let at = |x: i32| left + px(s, x) as f32;
    let high = px(s, ROW_H) as f32;
    let mut top = l.top as f32;
    rows.iter()
        .map(|r| {
            let (tall, line) = fluent::wrapped_height(Font::Caption, s, &r.detail, right - at(204));
            let (name, detail) = if tall <= line * 1.5 {
                (
                    rectf(at(34), top, at(200), top + high),
                    rectf(at(204), top, right, top + high),
                )
            } else {
                // A reason that does not fit beside its name takes its own lines under it.
                let under = top + px(s, 22) as f32;
                let (tall, _) = fluent::wrapped_height(Font::Caption, s, &r.detail, right - at(34));
                (
                    rectf(at(34), top, right, under),
                    rectf(at(34), under, right, under + tall.ceil()),
                )
            };
            top = detail.bottom.max(top + high);
            (name, detail)
        })
        .collect()
}

/// The line under the title.
fn verdict(rows: &[Row], off: bool) -> &'static str {
    if rows.is_empty() {
        ""
    } else if crate::camera_status::all_ok(rows) {
        "Working: apps can use Relay Camera"
    } else if off && rows.iter().all(|r| r.mark != Mark::Bad) {
        "Camera is off"
    } else {
        "Not working yet: see the marks below"
    }
}

/// Whether pressing `b` does anything now.
fn enabled(b: Button, streaming: bool) -> bool {
    b != Button::Lens || streaming
}

const BUTTONS: [Button; 4] = [
    Button::Toggle,
    Button::Lens,
    Button::Privacy,
    Button::Remove,
];

fn button_label(b: Button, streaming: bool, pending: bool) -> &'static str {
    match b {
        Button::Toggle => match button(streaming, pending) {
            CameraButton::Start => "Start camera",
            CameraButton::Cancel => "Cancel",
            CameraButton::Stop => "Stop camera",
        },
        Button::Lens => "Switch lens",
        Button::Privacy => "Camera privacy",
        Button::Remove => "Remove",
        Button::Repair => "Repair camera",
    }
}

/// The glyph and colour of a camera status mark, from the palette's status colours (never literals).
fn mark_glyph(m: Mark, p: &fluent::Palette) -> (char, u32) {
    match m {
        Mark::Ok => ('\u{E73E}', p.success),
        Mark::Bad => (glyph::CLOSE, p.danger),
        Mark::Wait => ('\u{E916}', p.attention),
        Mark::Idle => ('\u{E739}', p.text2),
    }
}

/// What one paint shows, copied out of the state so drawing holds no lock.
struct View {
    rows: Vec<Row>,
    streaming: bool,
    pending: bool,
    repair: bool,
    hover: Option<Button>,
    pressed: Option<Button>,
    focus: Option<Button>,
    snapshot: Option<Snapshot>,
}

fn paint(hwnd: HWND) {
    let view = {
        let Ok(guard) = CURRENT.lock() else { return };
        let Some(st) = guard.as_ref() else { return };
        View {
            rows: st.rows.clone(),
            streaming: st.streaming,
            pending: st.pending,
            repair: st.repair,
            hover: st.hover,
            pressed: st.pressed,
            focus: st.focus,
            snapshot: st.preview.as_ref().map(Preview::snapshot),
        }
    };
    SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|(h, _)| *h) != Some(hwnd.0 as isize) {
            *slot = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Camera)
                .ok()
                .map(|s| (hwnd.0 as isize, s));
        }
        match slot.as_mut() {
            Some((_, surface)) => fluent::paint_with(surface, hwnd, |c, _| draw(c, &view)),
            // Nothing can draw (no Direct2D at all): validate so WM_PAINT
            // does not repeat forever.
            // SAFETY: our own window.
            None => unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            },
        }
    });
}

/// The camera's picture (top-down BGRA) stretched into `r`. Its alpha
/// byte is ignored, as the GDI blit ignored it.
fn draw_picture(c: &Canvas, x: &Snapshot, r: RectF) {
    if x.width == 0 || x.bgra.len() < x.width as usize * x.height as usize * 4 {
        return;
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    let size = D2D_SIZE_U {
        width: x.width,
        height: x.height,
    };
    // SAFETY: the buffer holds width x height BGRA pixels (checked above);
    // drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        if let Ok(bmp) =
            c.dc.CreateBitmap(size, Some(x.bgra.as_ptr().cast()), x.width * 4, &props)
        {
            c.dc.DrawBitmap(
                &bmp,
                Some(&r),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    }
}

fn draw(c: &mut Canvas, v: &View) {
    let (s, p) = (c.s, c.p);
    let l = layout(s);
    let f = |v: i32| px(s, v) as f32;
    fluent::text(
        c,
        Font::Subtitle,
        "Phone camera",
        rectf(f(16), f(16), f(W - 16), f(48)),
        p.text,
        Align::Left,
    );
    let verdict = verdict(&v.rows, !v.streaming && !v.pending);
    fluent::text(
        c,
        Font::Caption,
        verdict,
        rectf(f(16), f(40), f(W - 16), f(62)),
        p.text2,
        Align::Left,
    );
    let places = row_places(s, &v.rows);
    for (r, (name, detail)) in v.rows.iter().zip(&places) {
        let (g, color) = mark_glyph(r.mark, &p);
        let left = l.rows.left as f32;
        fluent::icon(
            c,
            g,
            rectf(left, name.top, left + f(28), name.top + f(ROW_H)),
            color,
        );
        let name_at = rectf(name.left, name.top, name.right, name.bottom);
        fluent::text(c, Font::Body, r.label, name_at, p.text, Align::Left);
        let ink = if r.mark == Mark::Bad {
            p.danger
        } else {
            p.text2
        };
        if detail.top >= name.bottom {
            fluent::text_wrapped(c, Font::Caption, &r.detail, *detail, ink, Align::Left);
        } else {
            fluent::text(c, Font::Caption, &r.detail, *detail, ink, Align::Left);
        }
    }
    // Preview: what an app gets (or a hint why not).
    let mut preview = from_rect(l.preview);
    // Long reasons take their room from the picture, never from the buttons.
    if let Some((_, last)) = places.last() {
        preview.top = preview.top.max(last.bottom + f(8));
    }
    let radius = fluent::row_radius(c);
    fluent::round_rect(
        c,
        &preview,
        Some((p.card, 1.0)),
        Some(p.stroke),
        radius,
        false,
    );
    match v
        .snapshot
        .as_ref()
        .filter(|x| x.width > 0 && !x.bgra.is_empty())
    {
        Some(x) => {
            let inset = f(2);
            let r = rectf(
                preview.left + inset,
                preview.top + inset,
                preview.right - inset,
                preview.bottom - inset,
            );
            draw_picture(c, x, r);
        }
        None => fluent::text(
            c,
            Font::Caption,
            if v.streaming {
                "Opening the camera like an app does\u{2026}"
            } else {
                "Start the camera to see what apps get and to switch lenses"
            },
            preview,
            p.text2,
            Align::Center,
        ),
    }
    for (r, b) in l.buttons.iter().zip(BUTTONS) {
        let b = shown(b, v.repair);
        let accent = b == Button::Toggle;
        let r = from_rect(*r);
        let label = button_label(b, v.streaming, v.pending);
        if v.focus == Some(b) {
            fluent::focus_ring(c, r);
        }
        let (over, down) = (v.hover == Some(b), v.pressed == Some(b));
        if enabled(b, v.streaming) {
            crate::dialog_window::live_button(c, r, None, label, accent, over, down);
        } else {
            let off = (Some((p.card, 1.0)), Some(p.stroke), p.text2, 0.0);
            fluent::paint_button(c, r, None, label, off);
        }
    }
}

fn hit(hwnd: HWND, x: i32, y: i32) -> Option<Button> {
    let l = layout(own_scale(hwnd));
    let (repair, streaming) = CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| (s.repair, s.streaming)))
        .unwrap_or_default();
    l.buttons
        .iter()
        .zip(BUTTONS)
        .find(|(r, _)| fluent::inside(r, x, y))
        .map(|(_, b)| shown(b, repair))
        .filter(|&b| enabled(b, streaming))
}

/// Sets the button held down and returns the one before.
fn held(b: Option<Button>) -> Option<Button> {
    let mut g = CURRENT.lock().ok()?;
    std::mem::replace(&mut g.as_mut()?.pressed, b)
}

/// The buttons in Tab order, as drawn (Repair replaces Switch lens).
fn shown_buttons(repair: bool) -> Vec<Button> {
    BUTTONS.iter().map(|&b| shown(b, repair)).collect()
}

/// Where Tab (Shift+Tab when `back`) goes from `cur`, wrapping.
fn tab_to(order: &[Button], cur: Option<Button>, back: bool) -> Option<Button> {
    let ids: Vec<u32> = (0..order.len() as u32).collect();
    let at = cur
        .and_then(|c| order.iter().position(|&b| b == c))
        .map(|i| i as u32);
    crate::focus::next(&ids, at, back).map(|i| order[i as usize])
}

/// Presses a button (a click or Enter on the focused one).
fn perform(b: Button) {
    match b {
        Button::Privacy => open_privacy_settings(),
        Button::Toggle | Button::Lens | Button::Remove | Button::Repair => {
            if let Ok(g) = CURRENT.lock() {
                if let Some(st) = g.as_ref() {
                    (st.on_action)(match b {
                        Button::Toggle => Action::Toggle,
                        Button::Lens => Action::Lens,
                        Button::Repair => Action::Repair,
                        _ => Action::Remove,
                    });
                }
            }
        }
    }
}

fn open_privacy_settings() {
    // SAFETY: opens Windows' own settings page for the user to change.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:privacy-webcam"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Esc takes an open hint away first; only the next one closes the window.
    if crate::hint::handles(hwnd, msg, wparam) {
        return LRESULT(0);
    }
    if matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY) {
        if let Some(tree) = Spoken::now(hwnd) {
            if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &tree) {
                return done;
            }
        }
    }
    // SAFETY: standard window procedure for our own window.
    unsafe {
        match msg {
            WM_DPICHANGED => fluent::take_dpi_rect(hwnd, lparam),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint(hwnd);
                if let Some(tree) = Spoken::now(hwnd) {
                    crate::uia::refresh(hwnd, &tree, focused_id());
                }
                sync_hint(hwnd);
                LRESULT(0)
            }
            WM_STATUS => {
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (
                    (lparam.0 & 0xffff) as i16 as i32,
                    ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                );
                let h = hit(hwnd, x, y);
                if let Ok(mut g) = CURRENT.lock() {
                    if let Some(st) = g.as_mut() {
                        if st.hover != h {
                            st.hover = h;
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
                fluent::set_cursor(h.is_some());
                // A dimmed button changes no hover, so no repaint would bring its reason.
                sync_hint(hwnd);
                // Without this the last button stayed lit after the pointer had gone.
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if let Ok(mut g) = CURRENT.lock() {
                    if let Some(st) = g.as_mut() {
                        st.hover = None;
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                sync_hint(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (
                    (lparam.0 & 0xffff) as i16 as i32,
                    ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                );
                let b = hit(hwnd, x, y);
                held(b);
                if b.is_some() {
                    SetCapture(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if held(None).is_some() {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = (
                    (lparam.0 & 0xffff) as i16 as i32,
                    ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                );
                // Read the press first: giving up the capture sends WM_CAPTURECHANGED at once.
                let down = held(None);
                let _ = ReleaseCapture();
                if let Some(b) = hit(hwnd, x, y).filter(|b| Some(*b) == down) {
                    perform(b);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            // Tab / Shift+Tab move the focus ring over the buttons, Enter and
            // Space press the focused one, Esc closes the window.
            windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                if vk == 0x1B {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
                if vk == 0x09 {
                    let back = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
                    if let Ok(mut g) = CURRENT.lock() {
                        if let Some(st) = g.as_mut() {
                            let mut order = shown_buttons(st.repair);
                            order.retain(|&b| enabled(b, st.streaming));
                            st.focus = tab_to(&order, st.focus, back);
                        }
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    return LRESULT(0);
                }
                if crate::dialog_window::presses(vk, lparam.0) {
                    let f = CURRENT
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|s| s.focus));
                    if let Some(b) = f {
                        perform(b);
                    }
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                crate::hint::close(hwnd);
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
                let st = CURRENT.lock().ok().and_then(|mut g| g.take());
                if let Some(mut st) = st {
                    st.collector_stop.store(true, Ordering::Release);
                    // Closing the camera can take seconds: not on the window's thread.
                    let preview = st.preview.take();
                    std::thread::spawn(move || drop(preview));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Open (or raise) the window. `phone` names the paired phone, if any.
pub fn open(
    phone: Arc<dyn Fn() -> Option<(String, bool)> + Send + Sync>,
    on_action: Box<dyn Fn(Action) + Send>,
) {
    if let Some(h) = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|s| s.hwnd)) {
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(HWND(h as *mut _), SW_RESTORE);
            let _ = SetForegroundWindow(HWND(h as *mut _));
        }
        return;
    }
    // SAFETY: window creation on the UI thread.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The app icon (resource 1), as the settings window has it.
            hIcon: LoadIconW(
                Some(hinstance.into()),
                PCWSTR(std::ptr::without_provenance::<u16>(1)),
            )
            .unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        // Made on the pointer's monitor (where the person asked for it), at that monitor's scale.
        let work = crate::dialog_window::pointer_work_area();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Relay camera"),
            style,
            work.left,
            work.top,
            W,
            H,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = CURRENT.lock() {
            *g = Some(State {
                hwnd: hwnd.0 as isize,
                rows: Vec::new(),
                streaming: false,
                pending: false,
                repair: false,
                preview: None,
                hover: None,
                pressed: None,
                focus: None,
                on_action,
                collector_stop: stop.clone(),
            });
        }
        let s = own_scale(hwnd);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: px(s, W),
            bottom: px(s, H),
        };
        let _ = AdjustWindowRectEx(&mut r, style, false, WS_EX_APPWINDOW);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = crate::dialog_window::place_on(work, (w, h), 0);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER);
        fluent::frame(hwnd, false);
        fluent::register_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let raw = hwnd.0 as isize;
        std::thread::spawn(move || collect(raw, phone, stop));
    }
}

/// Every 1.5 s: gather the facts, start or stop the preview, repaint.
fn collect(
    hwnd: isize,
    phone: Arc<dyn Fn() -> Option<(String, bool)> + Send + Sync>,
    stop: Arc<AtomicBool>,
) {
    // SAFETY: COM and Media Foundation on this worker thread (the device list).
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = windows::Win32::Media::MediaFoundation::MFStartup(
            windows::Win32::Media::MediaFoundation::MF_VERSION,
            windows::Win32::Media::MediaFoundation::MFSTARTUP_FULL,
        );
    }
    while !stop.load(Ordering::Acquire) {
        let streaming = crate::camera::is_running();
        let pending = crate::camera::pending();
        let listed = streaming.then(|| {
            crate::camera_device::list_camera_names()
                .iter()
                .any(|n| crate::camera_device::is_our_camera(n))
        });
        // The preview reads the camera only while it streams and is listed.
        let want_preview = streaming && listed == Some(true);
        let (preview_fps, old) = {
            let Ok(mut g) = CURRENT.lock() else { break };
            let Some(st) = g.as_mut() else { break };
            st.streaming = streaming;
            st.pending = pending;
            // One that gave up is replaced: the camera may answer now.
            let old = (st.preview).take_if(|p| !want_preview || p.ended());
            if want_preview && st.preview.is_none() {
                let fps = old.as_ref().and_then(|p| p.snapshot().fps);
                st.preview = Some(Preview::start(fps, Box::new(move || post_repaint(hwnd))));
            }
            (st.preview.as_ref().and_then(|p| p.snapshot().fps), old)
        };
        // Outside the lock: closing the camera can take seconds, and the window needs the lock to paint.
        drop(old);
        let installed = crate::camera_register::is_registered();
        let update_ready = installed && crate::camera_register::needs_install();
        let start_error = crate::camera::last_error();
        let repair = !streaming
            && offer_repair(
                installed,
                update_ready,
                &start_error,
                crate::camera::playback_error(),
            );
        let shown = phone();
        let inputs = Inputs {
            phone: shown.as_ref().map(|(n, _)| n.clone()),
            phone_connected: shown.as_ref().is_some_and(|(_, up)| *up),
            installed,
            update_ready,
            access: crate::camera_register::camera_access(),
            streaming,
            fps: crate::camera::fps(),
            dark: crate::camera::picture_dark(),
            listed,
            preview_fps,
            pending,
            start_error,
            lens: streaming.then(|| crate::camera::lens() as u8),
        };
        if let Ok(mut g) = CURRENT.lock() {
            if let Some(st) = g.as_mut() {
                st.rows = rows(&inputs);
                st.repair = repair;
            }
        }
        post_repaint(hwnd);
        for _ in 0..15 {
            if stop.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // SAFETY: undoing the start-up above.
    unsafe {
        let _ = windows::Win32::Media::MediaFoundation::MFShutdown();
        CoUninitialize();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::Camera,
            "camera-window",
            (super::W as u32, super::H as u32),
            |c, _| super::draw(c, &looked_at(Some(super::Button::Lens), None)),
        );
    }

    #[cfg(windows)]
    #[test]
    fn every_camera_reason_fits() {
        use crate::camera_status::{rows, Access, Inputs};
        let base = Inputs {
            phone: Some("Pixel 8".into()),
            phone_connected: false,
            installed: false,
            update_ready: false,
            access: Access::Deny,
            streaming: false,
            pending: false,
            fps: 0,
            dark: false,
            lens: None,
            listed: None,
            preview_fps: None,
            start_error: Some(
                "Windows would not start the camera. Close other camera apps and try again".into(),
            ),
        };
        let black = Inputs {
            streaming: true,
            fps: 30,
            dark: true,
            listed: Some(false),
            preview_fps: Some(0),
            ..base.clone()
        };
        for s in [1.0, 1.25, 1.5, 2.0] {
            for i in [&base, &black] {
                let rows = rows(i);
                let places = row_places(s, &rows);
                for (r, (name, d)) in rows.iter().zip(&places) {
                    let (tall, line) =
                        fluent::wrapped_height(Font::Caption, s, &r.detail, d.right - d.left);
                    assert!(tall <= d.bottom - d.top, "{s} {}: cut off", r.detail);
                    // Beside the name a reason has one line; a longer one goes under it.
                    assert!(
                        d.top >= name.bottom || tall <= line * 1.5,
                        "{s} {}",
                        r.detail
                    );
                }
                for (a, b) in places.iter().zip(places.iter().skip(1)) {
                    assert!(b.0.top >= a.1.bottom, "rows overlap at {s}");
                }
            }
        }
        let off = rows(&Inputs {
            phone_connected: true,
            installed: true,
            access: Access::Allow,
            start_error: None,
            ..base
        });
        assert_eq!(verdict(&off, true), "Camera is off");
        assert!(!enabled(Button::Lens, false), "nothing to switch");
        assert!(enabled(Button::Lens, true));
        assert!(enabled(Button::Toggle, false) && enabled(Button::Repair, false));
    }

    #[test]
    fn small_windows_use_the_spacing_scale() {
        let b = layout(1.0).buttons;
        for r in b {
            assert_eq!(r.bottom - r.top, 32);
        }
        for w in b.windows(2) {
            assert_eq!(w[1].left - w[0].right, 8);
        }
        assert_eq!(b[0].left, 16);
        assert_eq!(W - b[3].right, 16);
        assert_eq!(H - b[0].bottom, 16);
    }

    /// Owner, 2026-12-24: boxy corners. A card is 12 in the Relay look and 8 in Native, never square or 4.
    #[test]
    fn every_card_uses_the_one_corner() {
        let code = |src: &'static str| src.split("mod tests {").next().unwrap_or("");
        let camera = code(include_str!("camera_window.rs"));
        assert!(!camera.contains("tokens::RADIUS[0]"), "camera preview");
        let code_card = code(include_str!("qr_window.rs"));
        assert!(code_card.contains("fluent::row_radius(c)"), "pairing code");
        assert!(!code_card.contains("FillRectangle(\n                &rectf(px(off_x)"));
        let tray = code(include_str!("flyout.rs"));
        assert!(
            tray.contains("let tile_r = fluent::row_radius(c);"),
            "tray tiles"
        );
    }

    use super::*;

    fn looked_at(hover: Option<Button>, pressed: Option<Button>) -> View {
        View {
            rows: vec![
                Row {
                    label: "Phone",
                    mark: Mark::Ok,
                    detail: "Pixel 8 connected".into(),
                },
                Row {
                    label: "Windows access",
                    mark: Mark::Bad,
                    detail: "Camera access is off in Windows".into(),
                },
            ],
            // On, so that every button does something (Switch lens is off with the camera off).
            streaming: true,
            pending: false,
            repair: false,
            hover,
            pressed,
            focus: None,
            snapshot: None,
        }
    }

    /// Every button answers the pointer: under it, and then held, in both looks and both themes.
    #[cfg(windows)]
    #[test]
    fn a_camera_button_shows_hover_and_press() {
        let (w, h) = (W, H);
        let mut off = crate::d2d::Offscreen::new(w as u32, h as u32).expect("offscreen");
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let mut picture = |v: View| {
                let p = fluent::palette_for(look, dark);
                off.render(|dc| {
                    // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                    unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                    draw(&mut Canvas { dc, s: 1.0, p }, &v);
                })
                .expect("render")
            };
            for (r, b) in layout(1.0).buttons.iter().zip(BUTTONS) {
                let half = ((r.right - r.left) * (r.bottom - r.top) / 2) as usize;
                let rest = picture(looked_at(None, None));
                let hover = picture(looked_at(Some(b), None));
                let press = picture(looked_at(Some(b), Some(b)));
                for (state, a, z) in [("hover", &rest, &hover), ("press", &hover, &press)] {
                    let changed = crate::d2d::seen_changes(a, z, w);
                    let out = changed
                        .iter()
                        .filter(|&&(x, y)| !fluent::inside(r, x, y))
                        .count();
                    assert_eq!(out, 0, "{b:?} {state} {look:?} dark {dark}: outside");
                    let n = changed.len();
                    assert!(
                        n >= half,
                        "{b:?} {state} {look:?} dark {dark}: {n} of {half}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn write_camera_window_pngs() {
        crate::d2d::write_review(
            crate::look::SurfaceKind::Camera,
            "camera-window",
            |s| (px(s, W) as u32, px(s, H) as u32),
            |c, _, _| draw(c, &looked_at(Some(Button::Lens), None)),
        );
    }

    /// Every button of the camera window hovered and focused: `camera-every-*.png`.
    #[test]
    #[ignore]
    fn write_every_camera_button() {
        for (i, b) in shown_buttons(false).into_iter().enumerate() {
            for (state, focused) in [("hover", false), ("focus", true)] {
                crate::d2d::write_review(
                    crate::look::SurfaceKind::Camera,
                    &format!("camera-every-{i}-{state}"),
                    |s| (px(s, W) as u32, px(s, H) as u32),
                    |c, _, _| {
                        let mut view = looked_at((!focused).then_some(b), None);
                        view.focus = focused.then_some(b);
                        draw(c, &view);
                    },
                );
            }
        }
    }

    /// Every part of the window draws on a Direct2D canvas: rows, a
    /// picture (alpha byte 0, as the camera gives it), hover and the hint.
    #[cfg(windows)]
    #[test]
    fn tab_walks_the_buttons_in_order_and_wraps() {
        let order = shown_buttons(false);
        assert_eq!(order.len(), 4);
        let first = tab_to(&order, None, false);
        assert_eq!(first, Some(Button::Toggle));
        let second = tab_to(&order, first, false);
        assert_eq!(second, Some(Button::Lens));
        assert_eq!(
            tab_to(&order, first, true),
            Some(Button::Remove),
            "wraps back"
        );
        let last = order[3];
        assert_eq!(tab_to(&order, Some(last), false), Some(Button::Toggle));
        // While it needs repair, Repair stands where Switch lens was.
        assert_eq!(shown_buttons(true)[1], Button::Repair);
    }

    #[test]
    fn the_window_draws_with_and_without_a_picture() {
        let hwnd = crate::d2d::test_window();
        let mut surface = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Camera)
            .expect("surface");
        let rows = rows(&Inputs {
            phone: Some("RMX3561".into()),
            phone_connected: true,
            installed: true,
            update_ready: false,
            access: crate::camera_status::Access::Allow,
            streaming: true,
            fps: 30,
            dark: false,
            listed: Some(true),
            preview_fps: Some(30),
            pending: false,
            start_error: None,
            lens: Some(0),
        });
        let picture = Snapshot {
            width: 4,
            height: 2,
            bgra: [0x40, 0x80, 0xC0, 0x00].repeat(8),
            fps: Some(30),
        };
        for (snapshot, hover) in [
            (Some(picture), Some(Button::Lens)),
            (None, None),
            (Some(Snapshot::default()), Some(Button::Toggle)),
        ] {
            let view = View {
                rows: rows.clone(),
                streaming: true,
                pending: false,
                repair: false,
                hover,
                pressed: None,
                focus: hover,
                snapshot,
            };
            surface
                .draw(|dc| {
                    let mut c = Canvas {
                        dc,
                        s: 1.5,
                        p: fluent::palette(),
                    };
                    draw(&mut c, &view);
                })
                .expect("draw");
        }
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod colour_tests {
    /// The camera window draws its status colours from the palette, so a theme change reaches it. The
    /// forbidden literals are split so this test does not match itself.
    #[test]
    fn camera_window_has_no_literal_colours() {
        let src = include_str!("camera_window.rs");
        for lit in [["0x00B0", "50"], ["0xE811", "23"], ["0xFFB9", "00"]] {
            let lit = lit.concat();
            assert!(!src.contains(&lit), "{lit} is a literal colour");
        }
    }
}
