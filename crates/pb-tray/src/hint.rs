//! The hint card: a control's name, a line about what it does and its shortcut, shown after the pointer or the
//! keyboard rests on it. What the card says and when it shows are pure; the window at the end is the Win32 part.
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{InvalidateRect, ValidateRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, KillTimer,
                LoadCursorW, RegisterClassW, SetTimer, SetWindowPos, ShowWindow, IDC_ARROW,
                MA_NOACTIVATE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
                SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_CONTEXTMENU, WM_DESTROY, WM_ENTERSIZEMOVE,
                WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEACTIVATE,
                WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCLBUTTONDOWN,
                WM_NCRBUTTONDOWN, WM_PAINT, WM_RBUTTONDOWN, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
};

use crate::{
    d2d::{Backdrop, Surface},
    fluent::{self, rectf, Align, Canvas, Font, RectF},
    pages::Desc,
};
use windows::Win32::{
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint},
};

/// What one card says. `text` and `keys` may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub title: String,
    pub text: String,
    pub keys: String,
}

/// The card for a control, or none. `on`: the "Show hints" switch. `cut`: the words to give in full when the
/// screen cuts them.
pub fn card(d: &Desc, on: bool, cut: Option<&str>) -> Option<Hint> {
    // A row shows its name and line: it needs a card when one is cut, or to say why it is off.
    let why = d.off.is_some_and(|w| w != d.hint);
    if d.on_screen && cut.is_none() && !(on && why) {
        return None;
    }
    // An icon keeps its own name, which holds the row's.
    let title = match cut {
        Some(_) if d.icon_only => &*d.name,
        Some(c) => c,
        None => d.title.unwrap_or(&d.name),
    }
    .to_owned();
    if !on {
        return (cut.is_some() || d.icon_only).then(|| Hint {
            title,
            text: String::new(),
            keys: String::new(),
        });
    }
    Some(Hint {
        title,
        text: d.off.unwrap_or(&d.hint).to_owned(),
        keys: if d.off.is_some() { "" } else { d.keys }.to_owned(),
    })
}

/// Before the first hint.
const FIRST: Duration = Duration::from_millis(700);
/// Before the next one, when a hint was open a moment ago.
const NEXT: Duration = Duration::from_millis(100);
/// How long ago still counts as a moment.
const RECENT: Duration = Duration::from_millis(500);
/// Time to cross from the control to the card (WCAG 1.4.13).
const GRACE: Duration = Duration::from_millis(150);

/// When the card shows, apart from any window.
#[derive(Debug, Default)]
pub struct Timing {
    /// The control under the pointer or the focus.
    over: Option<u64>,
    shown: Option<u64>,
    pending: Option<(u64, Instant)>,
    hide: Option<Instant>,
    closed: Option<Instant>,
    /// Dismissed by a press or a key: no new card for it until the pointer or focus moves on.
    spent: Option<u64>,
    on_card: bool,
}

impl Timing {
    pub fn over(&mut self, id: Option<u64>, now: Instant) {
        self.over = id;
        if id != self.spent {
            self.spent = None;
        }
        match id {
            Some(_) if id == self.spent => {}
            Some(id) if self.shown == Some(id) => {
                self.hide = None;
                self.pending = None;
            }
            Some(id) => {
                if self.pending.is_none_or(|p| p.0 != id) {
                    let recent = self.shown.is_some()
                        || self.closed.is_some_and(|t| now.duration_since(t) <= RECENT);
                    self.pending = Some((id, now + if recent { NEXT } else { FIRST }));
                }
                self.leave(now);
            }
            None => {
                self.pending = None;
                self.leave(now);
            }
        }
    }

    fn leave(&mut self, now: Instant) {
        if self.shown.is_some() && !self.on_card {
            self.hide.get_or_insert(now + GRACE);
        }
    }

    /// The pointer is on the card (true) or has left it.
    pub fn on_card(&mut self, on: bool, now: Instant) {
        self.on_card = on;
        if on {
            self.hide = None;
            self.pending = None;
        } else {
            self.leave(now);
        }
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some((id, _)) = self.pending.filter(|p| now >= p.1) {
            self.shown = Some(id);
            self.pending = None;
            self.hide = None;
        } else if self.hide.is_some_and(|t| now >= t) {
            self.shown = None;
            self.hide = None;
            self.closed = Some(now);
        }
    }

    /// A press, a key, the wheel, a page change, a move: the card goes now.
    pub fn close(&mut self, now: Instant) {
        if self.shown.is_some() {
            self.closed = Some(now);
        }
        self.spent = self.over;
        self.shown = None;
        self.pending = None;
        self.hide = None;
        self.on_card = false;
    }

    pub fn shown(&self) -> Option<u64> {
        self.shown
    }

    /// When `tick` next has something to do.
    pub fn due(&self) -> Option<Instant> {
        self.pending.map(|p| p.1).into_iter().chain(self.hide).min()
    }
}

/// Whether a message of the owner window takes the card away.
pub fn closes(msg: u32, wparam: usize) -> bool {
    matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_NCLBUTTONDOWN
            | WM_NCRBUTTONDOWN
            | WM_CONTEXTMENU
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_MOVE
            | WM_SIZE
            | WM_ENTERSIZEMOVE
            | WM_DESTROY
    ) || (msg == WM_ACTIVATE && wparam & 0xFFFF == 0)
}

/// A control as the owner points at it: its id, its rect on the screen and its card.
type Target = (u64, RECT, Hint);

#[derive(Default)]
struct State {
    timing: Timing,
    owner: isize,
    over: Option<Target>,
    /// What the open card shows.
    card: Option<Target>,
    window: Option<isize>,
    slide: Option<crate::ease::Slide>,
    /// The owner's timer as it is set: it is not set again for the same time, so that frames painted faster than
    /// it runs cannot push it away for ever.
    armed: Option<(isize, Instant)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

/// The one-shot timer on the owner (its own callback, so the owner handles nothing).
const TIMER: usize = 0x4849;

/// What the pointer or the keyboard is on in `owner` now; call on every change of hover or focus. UI thread, and
/// with no state of the owner borrowed: opening and closing the card sends messages.
pub fn point(owner: HWND, over: Option<(u64 /*control*/, RECT /*screen px*/, Hint)>) {
    let key = owner.0 as isize;
    let other = STATE.with(|s| {
        let s = s.borrow();
        (s.owner != key).then_some(s.owner)
    });
    if let Some(old) = other {
        // A late "nothing" from another window takes nothing away.
        if over.is_none() {
            return;
        }
        close(HWND(old as *mut _));
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.owner != key {
            s.owner = key;
            s.timing = Timing::default();
        }
        s.timing.over(over.as_ref().map(|t| t.0), Instant::now());
        s.over = over;
    });
    apply();
}

/// `point` for a control of `owner` at `at` (client pixels), described by `d`; `None` is no control.
pub fn over(owner: HWND, at: Option<(u64, RECT, Desc)>) {
    let over = at.and_then(|(id, r, d)| {
        let hint = card(&d, crate::main_window::hints_on(), None)?;
        let mut a = POINT {
            x: r.left,
            y: r.top,
        };
        // SAFETY: client to screen for the caller's own window.
        let _ = unsafe { ClientToScreen(owner, &mut a) };
        let screen = RECT {
            left: a.x,
            top: a.y,
            right: a.x + r.right - r.left,
            bottom: a.y + r.bottom - r.top,
        };
        Some((id, screen, hint))
    });
    point(owner, over);
}

/// The pointer in `owner`'s client pixels, only while `owner` is what lies under it: a repaint must not
/// open a card for a control that another window covers.
pub fn pointer(owner: HWND) -> Option<POINT> {
    let mut p = POINT::default();
    // SAFETY: plain cursor and window queries.
    unsafe {
        GetCursorPos(&mut p).ok()?;
        if WindowFromPoint(p) != owner {
            return None;
        }
        ScreenToClient(owner, &mut p).as_bool().then_some(p)
    }
}

/// Takes the card of `owner` away at once.
pub fn close(owner: HWND) {
    let mine = STATE.with(|s| {
        s.try_borrow_mut()
            .ok()
            .filter(|s| s.owner == owner.0 as isize)
            .map(|mut s| s.timing.close(Instant::now()))
            .is_some()
    });
    if mine {
        apply();
    }
}

/// The owner's messages that concern the card. True: the message was Esc and only closed the card.
pub fn handles(owner: HWND, msg: u32, wparam: WPARAM) -> bool {
    let esc = msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE.0 as usize && is_open(owner);
    if closes(msg, wparam.0) {
        close(owner);
    }
    esc
}

/// Whether `owner` has a card on screen.
pub fn is_open(owner: HWND) -> bool {
    STATE.with(|s| {
        s.try_borrow()
            .is_ok_and(|s| s.owner == owner.0 as isize && s.window.is_some())
    })
}

enum Do {
    Nothing,
    Destroy(isize),
    Open(isize, Target),
    Update(isize, Target),
}

/// Makes the window and the timer match the state.
fn apply() {
    let (owner, what, due) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let shown = s.timing.shown();
        let what = match shown {
            None => {
                s.card = None;
                s.window.take().map_or(Do::Nothing, Do::Destroy)
            }
            Some(id) => {
                let now = s.over.clone().filter(|t| t.0 == id);
                match (now, s.window) {
                    (Some(t), None) => Do::Open(s.owner, t),
                    (Some(t), Some(w)) if s.card.as_ref() != Some(&t) => Do::Update(w, t),
                    _ => Do::Nothing,
                }
            }
        };
        (s.owner, what, s.timing.due())
    });
    let owner = HWND(owner as *mut _);
    match what {
        Do::Nothing => {}
        // SAFETY: our own window, on the UI thread.
        Do::Destroy(w) => unsafe {
            let _ = DestroyWindow(HWND(w as *mut _));
        },
        Do::Open(owner, t) => open(HWND(owner as *mut _), t),
        Do::Update(w, t) => show(HWND(w as *mut _), t, false),
    }
    let want = due.map(|at| (owner.0 as isize, at));
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().armed, want)) == want {
        return;
    }
    // SAFETY: a timer on the owner window, replaced or removed.
    unsafe {
        match due {
            Some(at) => {
                let ms = at.saturating_duration_since(Instant::now()).as_millis() as u32;
                SetTimer(Some(owner), TIMER, ms.max(1), Some(timer));
            }
            None => {
                let _ = KillTimer(Some(owner), TIMER);
            }
        }
    }
}

unsafe extern "system" fn timer(owner: HWND, _: u32, id: usize, _: u32) {
    // SAFETY: the timer this module set.
    unsafe {
        let _ = KillTimer(Some(owner), id);
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.armed = None;
        // A little late never matters; a little early would leave the card waiting for ever.
        s.timing.tick(Instant::now() + Duration::from_millis(16));
    });
    apply();
}

fn open(owner: HWND, t: Target) {
    // SAFETY: registers our class (a second time fails harmlessly) and makes a popup owned by `owner`.
    let made = unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("RelayHint");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Relay"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            Some(owner),
            None,
            Some(hinstance.into()),
            None,
        )
    };
    let Ok(hwnd) = made else { return };
    let Ok(surface) = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Hint) else {
        // Nothing can draw: no card.
        // SAFETY: the window just made.
        let _ = unsafe { DestroyWindow(hwnd) };
        return;
    };
    SURFACE.with(|c| *c.borrow_mut() = Some((hwnd.0 as isize, surface)));
    STATE.with(|s| s.borrow_mut().window = Some(hwnd.0 as isize));
    show(hwnd, t, true);
}

/// Sizes and places the card for `t`; a new one slides out of its control.
fn show(hwnd: HWND, t: Target, new: bool) {
    let r = t.1;
    // SAFETY: our own window; moved onto the control's monitor first so it takes that monitor's scale.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            1,
            1,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    let s = fluent::scale(hwnd);
    let (w, h) = size(s, &t.2);
    let work = crate::flyout::work_area(r.left, r.top).unwrap_or(RECT {
        left: 0,
        top: 0,
        // SAFETY: plain system queries.
        right: unsafe { GetSystemMetrics(SM_CXSCREEN) },
        // SAFETY: plain system queries.
        bottom: unsafe { GetSystemMetrics(SM_CYSCREEN) },
    });
    let (x, y) = place(r, w, h, work, fluent::px(s, 4));
    let from = if y < r.top { 1 } else { -1 } * fluent::px(s, 4);
    let slide = new
        .then(|| crate::ease::Slide::new(fluent::reduced_motion(), x, y, from, Instant::now()))
        .flatten();
    let start = slide.map_or(y, |s| s.start());
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.card = Some(t);
        st.slide = slide;
    });
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, start, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        if new {
            fluent::frame(hwnd, false);
            fluent::register_window(hwnd);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    if slide.is_some() {
        crate::frame_clock::request(hwnd);
    }
}

/// Above the control, or below it where there is no room above: never over the control or the pointer on it.
fn place(control: RECT, w: i32, h: i32, work: RECT, gap: i32) -> (i32, i32) {
    let mid = (control.left + control.right) / 2;
    let above = POINT {
        x: mid,
        y: control.top,
    };
    let (x, y) = crate::menu::place(above, w, h, work, gap);
    if y + h <= control.top {
        return (x, y);
    }
    let below = POINT {
        x: mid,
        y: control.bottom,
    };
    let work = RECT {
        top: control.bottom,
        ..work
    };
    crate::menu::place(below, w, h, work, gap)
}

/// The card's padding and the space between its parts (logical px).
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;
const BETWEEN: f32 = 4.0;
const MAX_W: f32 = 320.0;

fn parts(h: &Hint) -> [(Font, &str); 3] {
    [
        (Font::BodyStrong, &h.title),
        (Font::Caption, &h.text),
        (Font::Caption, &h.keys),
    ]
}

/// The card's size in pixels at scale `s`.
fn size(s: f32, h: &Hint) -> (i32, i32) {
    let widest = parts(h)
        .iter()
        .flat_map(|&(f, t)| t.lines().map(move |l| (f, l)))
        .map(|(f, l)| fluent::line_layout(f, s, l).map_or(0.0, |l| l.width()))
        .fold(0.0, f32::max);
    let inner = (widest.ceil() + 1.0).min((MAX_W - 2.0 * PAD_X) * s);
    let body: f32 = heights(s, h, inner)
        .iter()
        .filter(|&&h| h > 0.0)
        .map(|h| h + BETWEEN * s)
        .sum();
    (
        (inner + 2.0 * PAD_X * s).ceil() as i32,
        (body + (2.0 * PAD_Y - BETWEEN) * s).ceil() as i32,
    )
}

fn heights(s: f32, h: &Hint, width: f32) -> [f32; 3] {
    parts(h).map(|(f, t)| fluent::wrapped_height(f, s, t, width).0.ceil())
}

fn draw(c: &mut Canvas, area: RectF, h: &Hint) {
    let s = c.s;
    let (left, right) = (area.left + PAD_X * s, area.right - PAD_X * s);
    let mut y = area.top + PAD_Y * s;
    let inks = [c.p.text, c.p.text, c.p.text2];
    for ((&(font, t), height), ink) in parts(h).iter().zip(heights(s, h, right - left)).zip(inks) {
        if height <= 0.0 {
            continue;
        }
        let r = rectf(left, y, right, y + height);
        fluent::text_wrapped(c, font, t, r, ink, Align::Left);
        y += height + BETWEEN * s;
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mine = || STATE.with(|s| s.borrow().window == Some(hwnd.0 as isize));
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let card = STATE.with(|s| s.borrow().card.clone());
            SURFACE.with(|cell| match (cell.borrow_mut().as_mut(), card) {
                (Some((h, surface)), Some((_, _, hint))) if *h == hwnd.0 as isize => {
                    fluent::paint_with(surface, hwnd, |c, area| draw(c, area, &hint));
                }
                // SAFETY: our own window.
                _ => unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                },
            });
            LRESULT(0)
        }
        crate::frame_clock::WM_FRAME => {
            let step = STATE.with(|s| s.borrow().slide.map(|s| s.at(Instant::now())));
            if let Some((x, y, running)) = step {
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
            LRESULT(0)
        }
        WM_MOUSEMOVE if mine() => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: a valid struct for our window.
            let _ = unsafe { TrackMouseEvent(&mut t) };
            STATE.with(|s| s.borrow_mut().timing.on_card(true, Instant::now()));
            apply();
            LRESULT(0)
        }
        WM_MOUSELEAVE if mine() => {
            STATE.with(|s| s.borrow_mut().timing.on_card(false, Instant::now()));
            apply();
            LRESULT(0)
        }
        WM_LBUTTONDOWN if mine() => {
            STATE.with(|s| s.borrow_mut().timing.close(Instant::now()));
            apply();
            LRESULT(0)
        }
        WM_DESTROY => {
            fluent::unregister_window(hwnd);
            // Taken out first, dropped outside the borrow.
            let surface = SURFACE.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.as_ref().is_some_and(|(h, _)| *h == hwnd.0 as isize) {
                    slot.take()
                } else {
                    None
                }
            });
            drop(surface);
            STATE.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    if s.window == Some(hwnd.0 as isize) {
                        // Destroyed with its owner.
                        s.window = None;
                        s.card = None;
                    }
                }
            });
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

const WM_MOUSELEAVE: u32 = 0x02A3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_small_window_control_has_a_hint() {
        let windows = [
            (
                "transfer card",
                crate::transfer_window::all_descs(),
                include_str!("transfer_window.rs"),
            ),
            (
                "dialog",
                crate::dialog_window::all_descs(),
                include_str!("dialog_window.rs"),
            ),
            (
                "camera",
                crate::camera_window::all_descs(),
                include_str!("camera_window.rs"),
            ),
            (
                "screen",
                crate::screen_window::all_descs(),
                include_str!("screen_window.rs"),
            ),
        ];
        for (name, descs, source) in windows {
            assert!(!descs.is_empty(), "{name}");
            for d in descs {
                let card = card(&d, true, None).unwrap_or_else(|| panic!("{name}: {d:?}"));
                assert!(
                    !card.text.is_empty() && card.text != d.name && !card.text.ends_with('.'),
                    "{name}: {d:?}"
                );
                assert!(card.text.chars().count() <= 90, "{name}: {d:?}");
            }
            // The window points the hint at its controls, lets Esc take it away and takes it along.
            for call in ["hint::over(", "hint::handles(", "hint::close("] {
                assert!(source.contains(call), "{name} has no {call}");
            }
        }
    }
    use crate::pages::Role;

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    #[test]
    fn turning_hints_off_keeps_the_names_of_icons() {
        let d = |name: &str| Desc::new(name, Role::Button).hint("Opens the file");
        // Words on screen: no card. An icon keeps its name, and nothing else.
        assert_eq!(card(&d("Open"), false, None), None);
        assert_eq!(card(&d("Pair a phone"), false, None), None);
        let icon = card(&d("Phone details").keys("Ctrl+B").icon_only(), false, None).unwrap();
        assert_eq!(
            (&*icon.title, &*icon.text, &*icon.keys),
            ("Phone details", "", "")
        );
        // A name a row cuts is given in full.
        let long = "Open report-final-v2.pdf, 1.2 MB, From Pixel 8";
        assert_eq!(card(&d(long), false, Some(long)).unwrap().title, long);
        assert_eq!(
            card(&d("a.pdf"), false, Some("a.pdf\n1 MB")).unwrap().text,
            ""
        );
        // An icon in a row that cuts the name keeps its own name, and the row's in full.
        let pencil = d("Rename A phone with a very long name")
            .title("Rename")
            .icon_only();
        for on in [false, true] {
            let got = card(&pencil, on, Some("A phone with a very long name")).unwrap();
            assert_eq!(got.title, "Rename A phone with a very long name");
        }
        // On, the card says what the control does.
        let on = card(&d("Open file").title("Open"), true, None).unwrap();
        assert_eq!((&*on.title, &*on.text), ("Open", "Opens the file"));
        // A line the row shows gets a card only when it is cut.
        let line = d("Share clipboard").on_screen();
        assert_eq!(card(&line, true, None), None);
        assert!(card(&line, true, Some("Share clipboard")).is_some());
        // A switch that is off says why, though its row shows its line.
        let row = d("Share images")
            .on_screen()
            .off("Turn on Share clipboard first");
        assert_eq!(
            card(&row, true, None).map(|h| h.text),
            Some("Turn on Share clipboard first".to_owned())
        );
        assert_eq!(card(&row, false, None), None);
        // A control that is off says why, and offers no shortcut.
        let off = d("Camera").keys("Ctrl+1").off("Connect your phone first");
        let off = card(&off, true, None).unwrap();
        assert_eq!((&*off.text, &*off.keys), ("Connect your phone first", ""));
    }

    #[test]
    fn the_first_hint_waits_and_the_next_comes_at_once() {
        let t0 = Instant::now();
        let mut t = Timing::default();
        t.over(Some(1), t0);
        t.tick(ms(t0, 699));
        assert_eq!(t.shown(), None);
        // Still on it: the wait goes on rather than starting again.
        t.over(Some(1), ms(t0, 699));
        t.tick(ms(t0, 700));
        assert_eq!(t.shown(), Some(1));
        t.over(None, ms(t0, 1000));
        t.tick(ms(t0, 1150));
        assert_eq!(t.shown(), None);
        t.over(Some(2), ms(t0, 1600));
        t.tick(ms(t0, 1699));
        assert_eq!(t.shown(), None);
        t.tick(ms(t0, 1700));
        assert_eq!(t.shown(), Some(2));
        // Long after, it waits again.
        t.over(None, ms(t0, 2000));
        t.tick(ms(t0, 2150));
        t.over(Some(3), ms(t0, 3000));
        t.tick(ms(t0, 3699));
        assert_eq!(t.shown(), None);
        t.tick(ms(t0, 3700));
        assert_eq!(t.shown(), Some(3));
    }

    #[test]
    fn the_pointer_may_cross_onto_the_hint() {
        let t0 = Instant::now();
        let mut t = Timing::default();
        t.over(Some(1), t0);
        t.tick(ms(t0, 700));
        // Off the control, over the gap, onto the card.
        t.over(None, ms(t0, 1000));
        t.tick(ms(t0, 1149));
        assert_eq!(t.shown(), Some(1));
        t.on_card(true, ms(t0, 1149));
        t.over(None, ms(t0, 1160));
        t.tick(ms(t0, 9000));
        assert_eq!(t.shown(), Some(1), "stays while the pointer is on it");
        t.on_card(false, ms(t0, 9000));
        t.tick(ms(t0, 9149));
        assert_eq!(t.shown(), Some(1));
        t.tick(ms(t0, 9150));
        assert_eq!(t.shown(), None);
        assert_eq!(t.due(), None, "nothing left to wake for");
    }

    #[test]
    fn press_key_wheel_and_page_change_close_it() {
        for msg in [
            WM_LBUTTONDOWN,
            WM_RBUTTONDOWN,
            WM_NCLBUTTONDOWN,
            WM_KEYDOWN,
            WM_MOUSEWHEEL,
            WM_MOVE,
            WM_SIZE,
        ] {
            assert!(closes(msg, 0), "{msg:#x}");
        }
        assert!(closes(WM_ACTIVATE, 0), "the window lost focus");
        assert!(!closes(WM_ACTIVATE, 1));
        assert!(!closes(WM_MOUSEMOVE, 0));
        assert!(!closes(WM_PAINT, 0));
        let t0 = Instant::now();
        let mut t = Timing::default();
        t.over(Some(1), t0);
        t.tick(ms(t0, 700));
        t.close(ms(t0, 800));
        assert_eq!((t.shown(), t.due()), (None, None));
        // The pointer has not moved: the card stays away.
        t.over(Some(1), ms(t0, 810));
        t.tick(ms(t0, 5000));
        assert_eq!(t.shown(), None);
        // Another control (another page's controls have other ids) gets its own.
        t.over(Some(2), ms(t0, 5000));
        t.tick(ms(t0, 5700));
        assert_eq!(t.shown(), Some(2));
    }

    fn pump_for(ms: u64) {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        };
        let end = Instant::now() + Duration::from_millis(ms);
        let mut msg = MSG::default();
        while Instant::now() < end {
            // SAFETY: a message loop step on this thread.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The window side: the timer on the owner opens the card, and a press or Esc destroys it.
    #[test]
    fn the_card_opens_by_its_timer_and_esc_takes_only_it() {
        let owner = crate::d2d::test_window();
        let rect = RECT {
            left: 200,
            top: 200,
            right: 232,
            bottom: 232,
        };
        let hint = || Hint {
            title: "Send clipboard".into(),
            text: "Sends this PC's copied text or picture once".into(),
            keys: "Ctrl+V".into(),
        };
        let esc = WPARAM(VK_ESCAPE.0 as usize);
        assert!(
            !handles(owner, WM_KEYDOWN, esc),
            "no card: Esc is not taken"
        );
        point(owner, Some((1, rect, hint())));
        assert!(!is_open(owner), "not before the wait");
        for _ in 0..200 {
            pump_for(20);
            if is_open(owner) {
                break;
            }
        }
        assert!(is_open(owner));
        assert!(handles(owner, WM_KEYDOWN, esc));
        assert!(!is_open(owner));
        // The pointer has not moved: nothing comes back.
        point(owner, Some((1, rect, hint())));
        pump_for(600);
        assert!(!is_open(owner));
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }

    #[test]
    #[ignore]
    fn hint_pictures() {
        let samples = [
            (
                "hint",
                "Send clipboard",
                "Sends this PC's copied text or picture once",
                "Ctrl+V",
            ),
            (
                "hint-off",
                crate::pages::home::Quick::Screen.label(),
                "Resume Relay first",
                "",
            ),
            (
                "hint-long",
                "report-final-v2.pdf\n1.2 MB, From Pixel 8",
                "Opens the file, or shows details if it cannot open",
                "Enter",
            ),
        ];
        for (stem, title, text, keys) in samples {
            let h = Hint {
                title: title.into(),
                text: text.into(),
                keys: keys.into(),
            };
            crate::d2d::write_review(
                crate::look::SurfaceKind::Hint,
                stem,
                |s| {
                    let (w, ht) = size(s, &h);
                    (w as u32, ht as u32)
                },
                |c, area, _| draw(c, area, &h),
            );
        }
    }

    /// The card stands above its control, below it at the top of the screen, and never over it.
    #[test]
    fn the_hint_never_covers_its_control() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        for (left, top) in [(500, 400), (0, 0), (980, 10), (500, 780)] {
            let c = RECT {
                left,
                top,
                right: left + 32,
                bottom: top + 20,
            };
            let (x, y) = place(c, 200, 60, work, 4);
            assert!(y + 60 <= c.top - 4 || y >= c.bottom + 4, "{c:?}: {x},{y}");
            assert!(x >= 0 && x + 200 <= 1000 && y >= 0 && y + 60 <= 800);
        }
    }
}
