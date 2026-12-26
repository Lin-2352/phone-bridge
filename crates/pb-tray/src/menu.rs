//! Right-click menu for the tray icon, drawn in the Fluent style with
//! Direct2D on an opaque surface (icons, rounded corners, hover,
//! light/dark). A few verbs only; everything else lives in the flyout and
//! the main window.
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    pages::Role,
    uia::WM_UIA_ACT,
};
use std::{cell::RefCell, sync::Mutex};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{InvalidateRect, ValidateRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
                VK_RETURN, VK_SPACE, VK_UP,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, LoadCursorW,
                PostMessageW, RegisterClassW, SetForegroundWindow, SetWindowPos, ShowWindow,
                HWND_TOPMOST, IDC_ARROW, SM_CXSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
                SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED,
                WM_ERASEBKGND, WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use crate::{
    d2d::{Backdrop, Surface},
    fluent::{self, from_rect, px, rectf, round_rect, text, Align, Canvas, Font},
    tokens::RADIUS,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const CLASS: PCWSTR = w!("PhoneBridgeMenu");
const W: i32 = 296;

/// Windows' text size grows this window while it still fits on its screen.
fn own_scale(hwnd: HWND) -> f32 {
    fluent::scale_on_screen(hwnd, (W, 560))
}
const ITEM: i32 = 36;
/// A row that also says why it is off.
const ITEM_REASON: i32 = 52;
const HEADING: i32 = 28;
const SEP: i32 = 9;
const PAD: i32 = 4;

/// One entry; `id: 0` is a separator.
#[derive(Clone)]
pub struct Item {
    pub glyph: char,
    pub label: String,
    pub id: usize,
    /// A checkable row: `Some(on)`.
    pub checked: Option<bool>,
    /// Why the row cannot be used now; it is shown dimmed under the label.
    pub disabled: Option<String>,
    /// A group title, not a choice.
    pub heading: bool,
}

impl Item {
    pub fn new(glyph: char, label: &str, id: usize) -> Self {
        Self {
            glyph,
            label: label.to_owned(),
            id,
            checked: None,
            disabled: None,
            heading: false,
        }
    }
    pub fn separator() -> Self {
        Self::new(' ', "", 0)
    }
    #[cfg(test)]
    pub fn heading(label: &str) -> Self {
        Self {
            heading: true,
            ..Self::new(' ', label, 0)
        }
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }
    pub fn disabled(mut self, reason: &str) -> Self {
        self.disabled = Some(reason.to_owned());
        self
    }
    /// Whether a click on the row does anything.
    pub fn clickable(&self) -> bool {
        self.id != 0 && !self.heading && self.disabled.is_none()
    }
    fn height(&self) -> i32 {
        if self.heading {
            HEADING
        } else if self.id == 0 {
            SEP
        } else if self.disabled.is_some() {
            ITEM_REASON
        } else {
            ITEM
        }
    }
}

/// Where a menu of `w` x `h` goes for an anchor point and the work area
/// of the anchor's monitor: centred on the anchor, above it when that fits
/// (a bottom taskbar), else below it (a top taskbar), and always inside the
/// work area.
pub fn place(anchor: POINT, w: i32, h: i32, work: RECT, gap: i32) -> (i32, i32) {
    let x = (anchor.x - w / 2).clamp(work.left, (work.right - w).max(work.left));
    let above = anchor.y - h - gap;
    let y = if above >= work.top {
        above
    } else {
        anchor.y + gap
    };
    (x, y.clamp(work.top, (work.bottom - h).max(work.top)))
}

/// Where a menu of `w` x `h` goes when it opens at a point (a right-click, the "..." button): its
/// top-left corner at `at`, flipped to the left or above where it would leave the work area, and
/// always inside it.
pub fn place_context(at: POINT, w: i32, h: i32, work: RECT) -> (i32, i32) {
    let x = if at.x + w <= work.right {
        at.x
    } else {
        at.x - w
    };
    let y = if at.y + h <= work.bottom {
        at.y
    } else {
        at.y - h
    };
    (
        x.clamp(work.left, (work.right - w).max(work.left)),
        y.clamp(work.top, (work.bottom - h).max(work.top)),
    )
}

/// Where a menu opens: at the tray icon (the tray menu), or at a point in screen pixels (a window's
/// context menu).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Tray,
    At(POINT),
}

/// What a key does in the menu: move the highlight to the next clickable
/// row (wrapping), the first or last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Next,
    Prev,
    First,
    Last,
}

/// The row after `nav` from `current`, skipping separators, headings and
/// disabled rows. None when no row can be chosen.
pub fn navigate(items: &[Item], current: Option<usize>, nav: Nav) -> Option<usize> {
    let ok: Vec<usize> = (0..items.len()).filter(|&i| items[i].clickable()).collect();
    if ok.is_empty() {
        return None;
    }
    let at = current.and_then(|c| ok.iter().position(|&i| i == c));
    let n = ok.len();
    let k = match (nav, at) {
        (Nav::First, _) | (Nav::Next, None) => 0,
        (Nav::Last, _) | (Nav::Prev, None) => n - 1,
        (Nav::Next, Some(k)) => (k + 1) % n,
        (Nav::Prev, Some(k)) => (k + n - 1) % n,
    };
    Some(ok[k])
}

/// The menu as a screen reader has it: one node per row but the separators, numbered by its place.
struct Spoken {
    hwnd: isize,
    owner: isize,
    items: Vec<Item>,
    s: f32,
}

impl Spoken {
    fn now(hwnd: HWND) -> Option<Spoken> {
        let g = CURRENT.lock().ok()?;
        let st = g.as_ref().filter(|s| s.hwnd == hwnd.0 as isize)?;
        Some(Spoken {
            hwnd: st.hwnd,
            owner: st.owner,
            items: st.items.clone(),
            s: own_scale(hwnd),
        })
    }
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        self.items
            .iter()
            .zip(rows(self.s, &self.items))
            .enumerate()
            .filter(|(_, (i, _))| i.heading || i.id != 0)
            .map(|(k, (i, r))| {
                let (id, r) = (k as u32 + 1, from_rect(r));
                if i.heading {
                    return Node::text(id, &i.label, r);
                }
                let role = if i.checked.is_some() {
                    Role::Toggle
                } else {
                    Role::Button
                };
                Node {
                    toggled: i.checked,
                    enabled: i.disabled.is_none(),
                    hint: i.disabled.clone().unwrap_or_default(),
                    ..Node::control(id, &i.label, role, r)
                }
            })
            .collect()
    }

    fn act(&self, id: u32) {
        let Some(item) = (id as usize).checked_sub(1).and_then(|k| self.items.get(k)) else {
            return;
        };
        if item.clickable() {
            choose(HWND(self.owner as *mut _), item.id);
            // SAFETY: a posted close to our own window.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }
}

/// Hands the chosen row to the window that opened the menu.
fn choose(owner: HWND, id: usize) {
    // SAFETY: posting to the owner's own window.
    let _ = unsafe { PostMessageW(Some(owner), WM_COMMAND, WPARAM(id), LPARAM(0)) };
}

/// Publishes the menu's tree; the highlighted row is the focused one.
fn speak(hwnd: HWND) {
    let focus = CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.hover))
        .map(|i| i as u32 + 1);
    if let Some(tree) = Spoken::now(hwnd) {
        crate::uia::refresh(hwnd, &tree, focus);
    }
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        hwnd: 0,
        owner: 0,
        items: vec![
            Item::new(' ', "Open Relay", 1),
            Item::separator(),
            Item::new(' ', "Pause Relay", 2),
            Item::new(' ', "Quit", 3),
        ],
        s: 1.0,
    }
    .nodes()
}

struct State {
    hwnd: isize,
    /// While it slides into place from its button.
    slide: Option<crate::ease::Slide>,
    owner: isize,
    items: Vec<Item>,
    hover: Option<usize>,
    /// The mouse button is held down.
    down: bool,
    tracking: bool,
}

static CURRENT: Mutex<Option<State>> = Mutex::new(None);

thread_local! {
    /// The Direct2D surface (UI thread), keyed by the window it draws.
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

fn rows(s: f32, items: &[Item]) -> Vec<RECT> {
    let mut y = px(s, PAD);
    items
        .iter()
        .map(|i| {
            let h = px(s, i.height());
            let r = RECT {
                left: px(s, PAD),
                top: y,
                right: px(s, W - PAD),
                bottom: y + h,
            };
            y += h;
            r
        })
        .collect()
}

fn height(s: f32, items: &[Item]) -> i32 {
    rows(s, items).last().map_or(0, |r| r.bottom) + px(s, PAD)
}

fn paint(hwnd: HWND) {
    // Copied out so the lock is not held while drawing.
    let snap = CURRENT.lock().ok().and_then(|g| {
        g.as_ref()
            .filter(|st| st.hwnd == hwnd.0 as isize)
            .map(|st| (st.items.clone(), st.hover, st.down))
    });
    let painted = SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        match (snap, slot.as_mut()) {
            (Some((items, hover, down)), Some((h, surface))) if *h == hwnd.0 as isize => {
                fluent::paint_with(surface, hwnd, |c, _| draw(c, &items, hover, down));
                true
            }
            _ => false,
        }
    });
    if !painted {
        // Nothing to draw with: validate so WM_PAINT does not repeat.
        // SAFETY: our own window.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
    }
}

fn draw(c: &mut Canvas, items: &[Item], hover: Option<usize>, down: bool) {
    let (s, p) = (c.s, c.p);
    for (i, (item, r)) in items.iter().zip(rows(s, items)).enumerate() {
        let r = from_rect(r);
        if item.heading {
            let tr = rectf(r.left + 12.0 * s, r.top, r.right - 8.0 * s, r.bottom);
            text(c, Font::Caption, &item.label, tr, p.text2, Align::Left);
            continue;
        }
        if item.id == 0 {
            let line = rectf(
                r.left + 8.0 * s,
                r.top + (4.0 * s).round(),
                r.right - 8.0 * s,
                r.top + (4.0 * s).round() + 1.0,
            );
            round_rect(
                c,
                &line,
                Some((crate::widgets::line_of(p.outline_strong), 1.0)),
                None,
                0.0,
                false,
            );
            continue;
        }
        if hover == Some(i) && item.clickable() {
            // Inside a menu Windows rounds by 8, so the row under the pointer rounds by 8 too.
            let radius = RADIUS[usize::from(p.relay)] * s;
            let fill = if down { p.held() } else { p.hover };
            round_rect(c, &r, Some((fill, 1.0)), None, radius, false);
        }
        let ink = if item.disabled.is_some() {
            p.text2
        } else {
            p.text
        };
        let ic = rectf(r.left + 8.0 * s, r.top, r.left + 36.0 * s, r.bottom);
        fluent::icon(c, item.glyph, ic, ink);
        // A switch that is on is ticked at the far side, so every row keeps its own icon.
        let mut end = r.right - 8.0 * s;
        if item.checked.is_some() {
            let tick = rectf(r.right - 36.0 * s, r.top, r.right - 8.0 * s, r.bottom);
            if item.checked == Some(true) {
                fluent::icon(c, fluent::glyph::CHECK, tick, p.primary);
            }
            end = tick.left - 4.0 * s;
        }
        let tr = rectf(r.left + 44.0 * s, r.top, end, r.bottom);
        match &item.disabled {
            Some(why) => {
                let mid = r.top + 28.0 * s;
                let label = rectf(tr.left, r.top + 4.0 * s, tr.right, mid);
                let reason = rectf(tr.left, mid - 6.0 * s, tr.right, r.bottom - 2.0 * s);
                text(c, Font::Body, &item.label, label, ink, Align::Left);
                text(c, Font::Caption, why, reason, p.text2, Align::Left);
            }
            None => text(c, Font::Body, &item.label, tr, ink, Align::Left),
        }
    }
}

fn hit(hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let g = CURRENT.lock().ok()?;
    let st = g.as_ref()?;
    let s = own_scale(hwnd);
    rows(s, &st.items)
        .iter()
        .position(|r| fluent::inside(r, x, y))
        .filter(|&i| st.items[i].clickable())
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let xy = || {
        (
            (lparam.0 & 0xffff) as i16 as i32,
            ((lparam.0 >> 16) & 0xffff) as i16 as i32,
        )
    };
    if matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY) {
        if let Some(tree) = Spoken::now(hwnd) {
            if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &tree) {
                return done;
            }
        }
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            speak(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => fluent::take_dpi_rect(hwnd, lparam),
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            let h = hit(hwnd, x, y);
            let mut changed = false;
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    changed = st.hover != h;
                    st.hover = h;
                    if !st.tracking {
                        st.tracking = true;
                        let mut t = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        // SAFETY: valid struct for our window.
                        let _ = unsafe { TrackMouseEvent(&mut t) };
                    }
                }
            }
            fluent::set_cursor(false);
            if changed {
                // SAFETY: repaint our own window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    st.hover = None;
                    st.down = false;
                    st.tracking = false;
                }
            }
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    st.down = true;
                }
            }
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    st.down = false;
                }
            }
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            let (x, y) = xy();
            if let Some(i) = hit(hwnd, x, y) {
                let target = CURRENT
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| (st.owner, st.items[i].id)));
                if let Some((owner, id)) = target {
                    choose(HWND(owner as *mut _), id);
                }
                close();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
            close();
            LRESULT(0)
        }
        // Up / Down / Home / End move the highlight; Enter and Space choose.
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let nav = match vk {
                k if k == VK_DOWN.0 => Some(Nav::Next),
                k if k == VK_UP.0 => Some(Nav::Prev),
                k if k == VK_HOME.0 => Some(Nav::First),
                k if k == VK_END.0 => Some(Nav::Last),
                _ => None,
            };
            if let Some(nav) = nav {
                if let Ok(mut g) = CURRENT.lock() {
                    if let Some(st) = g.as_mut() {
                        st.hover = navigate(&st.items, st.hover, nav);
                    }
                }
                // SAFETY: repaint our own window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                return LRESULT(0);
            }
            if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                let target = CURRENT.lock().ok().and_then(|g| {
                    g.as_ref()
                        .and_then(|st| st.hover.map(|i| (st.owner, st.items[i].id)))
                });
                if let Some((owner, id)) = target {
                    choose(HWND(owner as *mut _), id);
                    close();
                }
                return LRESULT(0);
            }
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        crate::frame_clock::WM_FRAME => {
            slide_on(hwnd);
            LRESULT(0)
        }
        // A menu closes as soon as you click anywhere else.
        WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => {
            fluent::unregister_window(hwnd);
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

/// Show the tray menu above the tray icon; choices arrive at `owner` as WM_COMMAND.
pub fn show(owner: HWND, items: Vec<Item>) {
    show_at(owner, items, Anchor::Tray, false);
}

/// Show the menu at `anchor`, on that monitor at its scale; choices arrive at `owner` as WM_COMMAND
/// with the item's id. Opened from the keyboard (`from_keys`), the first choice starts highlighted so
/// Enter works at once.
pub fn show_at(owner: HWND, items: Vec<Item>, anchor: Anchor, from_keys: bool) {
    close();
    // SAFETY: window creation and positioning on the UI thread.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // No background brush: every pixel is ours (WM_ERASEBKGND).
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Relay"),
            WS_POPUP,
            0,
            0,
            W,
            100,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };
        let Ok(surface) = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Menu)
        else {
            // Nothing can draw (no Direct2D at all): no menu.
            let _ = DestroyWindow(hwnd);
            return;
        };
        SURFACE.with(|cell| *cell.borrow_mut() = Some((hwnd.0 as isize, surface)));
        // The monitor that owns the tray icon (the shell's rect, else the
        // cursor): move there first so the window takes that monitor's DPI.
        let mut pt = POINT::default();
        match anchor {
            Anchor::At(p) => pt = p,
            Anchor::Tray => {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                if let Some(r) = crate::ui::tray_icon_rect(owner) {
                    pt = POINT {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    };
                }
            }
        }
        let _ = SetWindowPos(hwnd, None, pt.x, pt.y, 1, 1, SWP_NOACTIVATE | SWP_NOZORDER);
        let s = own_scale(hwnd);
        let (w, h) = (px(s, W), height(s, &items));
        let hover = if from_keys {
            navigate(&items, None, Nav::First)
        } else {
            None
        };
        if let Ok(mut g) = CURRENT.lock() {
            *g = Some(State {
                hwnd: hwnd.0 as isize,
                owner: owner.0 as isize,
                items,
                hover,
                down: false,
                tracking: false,
                slide: None,
            });
        }
        let work = crate::flyout::work_area(pt.x, pt.y).unwrap_or(RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN),
        });
        let (x, y) = match anchor {
            Anchor::Tray => place(pt, w, h, work, px(s, 8)),
            Anchor::At(p) => place_context(p, w, h, work),
        };
        // It comes out of the button it was opened from: down when it hangs below, up when it stands above.
        let from = rise(y, pt.y, px(s, 8));
        let now = std::time::Instant::now();
        let slide = crate::ease::Slide::new(fluent::reduced_motion(), x, y, from, now);
        let start = slide.map_or(y, |s| s.start());
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, start, w, h, SWP_NOACTIVATE);
        if let Ok(mut g) = CURRENT.lock() {
            if let Some(st) = g.as_mut() {
                st.slide = slide;
            }
        }
        fluent::frame(hwnd, false);
        fluent::register_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        crate::frame_clock::request(hwnd);
    }
}

/// Where a menu starts, as an offset from its place `y`: `by` pixels towards the point it was opened from.
pub(crate) fn rise(y: i32, anchor: i32, by: i32) -> i32 {
    if y >= anchor {
        -by
    } else {
        by
    }
}

/// One step of the slide into place.
fn slide_on(hwnd: HWND) {
    let now = std::time::Instant::now();
    let step = CURRENT.lock().ok().and_then(|mut g| {
        let st = g.as_mut().filter(|s| s.hwnd == hwnd.0 as isize)?;
        let (x, y, running) = st.slide?.at(now);
        if !running {
            st.slide = None;
        }
        Some((x, y, running))
    });
    let Some((x, y, running)) = step else {
        return;
    };
    // SAFETY: moves our own window.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
    };
    if running {
        crate::frame_clock::request(hwnd);
    }
}

/// Closes the open menu later (posted, safe inside a borrow), only if `owner` opened it: a tray menu
/// is never closed by the main window.
pub fn close_later(owner: HWND) {
    let h = CURRENT.lock().ok().and_then(|g| {
        g.as_ref()
            .filter(|s| s.owner == owner.0 as isize)
            .map(|s| s.hwnd)
    });
    if let Some(h) = h {
        // SAFETY: a posted close to our own window.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(h as *mut _)),
                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub fn close() {
    let h = CURRENT.lock().ok().and_then(|g| g.as_ref().map(|s| s.hwnd));
    if let Some(h) = h {
        // SAFETY: our own window.
        let _ = unsafe { DestroyWindow(HWND(h as *mut _)) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        let mut on = super::Item::new(' ', "Share clipboard", 1);
        on.checked = Some(true);
        let mut off = super::Item::new('\u{E7F4}', "Show screen", 2);
        off.disabled = Some("Phone not connected".into());
        let items = [
            super::Item::heading("Pixel 8"),
            on,
            off,
            super::Item::separator(),
            super::Item::new('\u{E7E8}', "Quit", 3),
        ];
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::Menu,
            "menu",
            (super::W as u32, super::height(1.0, &items) as u32),
            |c, _| super::draw(c, &items, Some(2), true),
        );
    }

    use super::*;

    /// `cargo test -p pb-tray -- --ignored write_menu_pngs`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_menu_pngs() {
        let mut on = Item::new(' ', "Share clipboard", 1);
        on.checked = Some(true);
        let mut off = Item::new('\u{E7F4}', "Show screen", 3);
        off.disabled = Some("Phone not connected".into());
        let items = [
            Item::heading("Pixel 8"),
            on,
            Item::new('\u{E72D}', "Send file", 2),
            off,
            Item::separator(),
            Item::new('\u{E7E8}', "Quit", 4),
        ];
        for (stem, down) in [("menu-hover", false), ("menu-pressed", true)] {
            crate::d2d::write_review(
                crate::look::SurfaceKind::Menu,
                stem,
                |s| (px(s, W) as u32, height(s, &items) as u32),
                |c, _, _| draw(c, &items, Some(2), down),
            );
        }
    }

    /// Every row of a menu under the pointer (the keyboard's mark is the same): `menu-every-*.png`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_every_menu_row() {
        let mut on = Item::new('\u{E8C8}', "Share clipboard", 1);
        on.checked = Some(true);
        let items = [
            Item::heading("Pixel 8"),
            on,
            Item::new('\u{E72D}', "Send file", 2),
            Item::separator(),
            Item::new('\u{E7E8}', "Quit", 4),
        ];
        for (i, _) in items.iter().enumerate().filter(|(_, it)| it.clickable()) {
            crate::d2d::write_review(
                crate::look::SurfaceKind::Menu,
                &format!("menu-every-{i}"),
                |s| (px(s, W) as u32, height(s, &items) as u32),
                |c, _, _| draw(c, &items, Some(i), false),
            );
        }
    }

    /// A press comes over a hover, so that is what it has to show against.
    #[cfg(windows)]
    #[test]
    fn a_held_row_looks_held() {
        let items = [Item::new(' ', "Send file", 1), Item::new(' ', "Quit", 2)];
        let (w, h) = (W, height(1.0, &items));
        let mut off = crate::d2d::Offscreen::new(w as u32, h as u32).expect("offscreen");
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let mut picture = |down| {
                let p = fluent::palette_for(look, dark);
                off.render(|dc| {
                    // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                    unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                    draw(&mut Canvas { dc, s: 1.0, p }, &items, Some(0), down);
                })
                .expect("render")
            };
            let changed = crate::d2d::seen_changes(&picture(false), &picture(true), w);
            let row = rows(1.0, &items)[0];
            let half = (row.right - row.left) * (row.bottom - row.top) / 2;
            assert!(
                changed.len() >= half as usize,
                "{look:?} dark {dark}: {} of {half}",
                changed.len()
            );
        }
    }

    #[test]
    fn a_menu_starts_nearer_its_button_than_it_ends() {
        // Hanging below the click it comes down; standing above the tray icon it comes up.
        assert_eq!(rise(500, 480, 8), -8);
        assert_eq!(rise(300, 1000, 8), 8);
    }

    fn items() -> Vec<Item> {
        vec![
            Item::new(fluent::glyph::PHONE, "Open Relay", 24),
            Item::separator(),
            Item::heading("Quick settings"),
            Item::new(' ', "Pause Relay", 26).checked(true),
            Item::new(' ', "Share clipboard", 5).checked(false),
            Item::new(fluent::glyph::SEND, "Send files", 4).disabled("Pair a phone first"),
            Item::separator(),
            Item::new(fluent::glyph::POWER, "Quit Relay", 2),
        ]
    }

    /// Review renders of the History row menu and the search field menu, light and dark, without
    /// capturing any screen: `cargo test -p pb-tray -- --ignored write_menu_review_pngs`.
    #[test]
    #[ignore]
    fn write_menu_review_pngs() {
        let dir = crate::d2d::eyes_dir();
        let row = vec![
            Item::new('\u{E8C8}', "Copy path", 0x5201),
            Item::new('\u{E946}', "Details", 0x5202),
            Item::new('\u{E74D}', "Delete from history", 0x5203),
        ];
        let field = crate::search_box::field_menu_items(false, true, true);
        for dark in [false, true] {
            let p = fluent::palette_for(crate::look::Look::Native, dark);
            for (name, items) in [("row-menu", &row), ("field-menu", &field)] {
                let (w, h) = (W as u32, height(1.0, items) as u32);
                let mut off = crate::d2d::Offscreen::new(w, h).expect("offscreen");
                let img = off
                    .render(|dc| {
                        // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                        unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                        let mut c = Canvas { dc, s: 1.0, p };
                        draw(&mut c, items, Some(1), false);
                    })
                    .expect("render");
                let mode = if dark { "dark" } else { "light" };
                crate::d2d::write_png(&dir.join(format!("{name}-{mode}.png")), w, h, &img);
            }
        }
    }

    #[test]
    fn a_context_menu_opens_at_the_point_and_flips_at_the_edges() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let at = |x, y| place_context(POINT { x, y }, 200, 150, work);
        assert_eq!(at(100, 100), (100, 100), "top-left corner at the pointer");
        assert_eq!(at(900, 100), (700, 100), "flips left at the right edge");
        assert_eq!(at(100, 700), (100, 550), "flips up at the bottom");
        assert_eq!(at(950, 750), (750, 600));
        assert_eq!(at(-50, -50), (0, 0), "never outside the work area");
    }

    #[test]
    fn menu_rows_stack_and_separators_are_thin() {
        for s in [1.0, 1.5, 2.0] {
            let r = rows(s, &items());
            assert_eq!(r.len(), 8);
            assert!(r.windows(2).all(|w| w[0].bottom == w[1].top));
            assert!(r[1].bottom - r[1].top < r[0].bottom - r[0].top);
            // A heading is shorter, a row with a reason is taller.
            assert!(r[2].bottom - r[2].top < r[0].bottom - r[0].top);
            assert!(r[5].bottom - r[5].top > r[0].bottom - r[0].top);
            assert_eq!(height(s, &items()), r[7].bottom + px(s, PAD));
        }
    }

    fn work(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    #[test]
    fn menu_opens_above_a_bottom_taskbar_icon_on_the_monitor_that_owns_it() {
        // Second monitor to the right of the primary: x stays on it.
        let w2 = work(1920, 0, 3840, 1040);
        let (x, y) = place(POINT { x: 3700, y: 1060 }, 296, 300, w2, 8);
        assert_eq!((x, y), (3840 - 296, 1040 - 300));
        assert!(x >= w2.left);
        // A monitor left of the primary (negative x).
        let w0 = work(-1920, 0, 0, 1040);
        let (x, _) = place(POINT { x: -50, y: 1060 }, 296, 300, w0, 8);
        assert!(x >= w0.left && x + 296 <= w0.right);
    }

    #[test]
    fn menu_opens_below_a_top_taskbar_icon_and_stays_in_the_work_area() {
        let w = work(0, 48, 1920, 1080);
        let (_, y) = place(POINT { x: 1900, y: 24 }, 296, 300, w, 8);
        assert_eq!(y, 48, "below the anchor, kept under the bar");
        let (_, y) = place(POINT { x: 10, y: 5000 }, 296, 300, w, 8);
        assert!(y + 300 <= w.bottom);
    }

    #[test]
    fn arrows_skip_headings_separators_and_disabled_rows_and_wrap() {
        let it = items();
        // Clickable: 0 (Open), 3 (Pause), 4 (Share), 7 (Quit).
        assert_eq!(navigate(&it, None, Nav::Next), Some(0));
        assert_eq!(navigate(&it, None, Nav::Prev), Some(7));
        assert_eq!(navigate(&it, Some(0), Nav::Next), Some(3));
        assert_eq!(navigate(&it, Some(4), Nav::Next), Some(7));
        assert_eq!(navigate(&it, Some(7), Nav::Next), Some(0), "wraps");
        assert_eq!(navigate(&it, Some(0), Nav::Prev), Some(7), "wraps back");
        assert_eq!(navigate(&it, Some(3), Nav::First), Some(0));
        assert_eq!(navigate(&it, Some(3), Nav::Last), Some(7));
        assert_eq!(navigate(&[Item::separator()], None, Nav::Next), None);
    }

    #[test]
    fn only_plain_enabled_rows_take_clicks() {
        let it = items();
        let live: Vec<bool> = it.iter().map(Item::clickable).collect();
        assert_eq!(live, [true, false, false, true, true, false, false, true]);
    }

    #[cfg(windows)]
    #[test]
    fn menu_draws_into_a_hidden_window() {
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Menu).expect("surface");
        surface
            .draw(|dc| {
                let mut c = Canvas {
                    dc,
                    s: 1.5,
                    p: fluent::palette(),
                };
                draw(&mut c, &items(), Some(0), false);
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}
