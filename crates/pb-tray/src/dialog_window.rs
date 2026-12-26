//! Fluent modal dialog for the questions the tray asks (pair with this
//! phone? allow control? accept this file?) and for plain notices. It
//! replaces the classic Win32 message box so every window looks alike.
//! Drawn with Direct2D on an opaque surface.
//!
//! Each dialog runs on its own thread with its own message loop, so the tray
//! keeps working while one is open. It is topmost and brought to the front,
//! but never blocks anything. The answer callback runs exactly once.
//!
//! Keys: Esc and the close button answer "no" (dismiss). Enter accepts only
//! on a notice; on a question it does nothing, so a stray Enter can never
//! approve a security prompt. Tab moves between the buttons, Space presses
//! the focused one.
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    uia::WM_UIA_ACT,
};
use std::{
    cell::RefCell,
    sync::{Arc, OnceLock},
    time::Instant,
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::AdjustWindowRectExForDpi,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
                TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
            },
            WindowsAndMessaging::{
                AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow,
                DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, KillTimer,
                LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
                SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage,
                ASFW_ANY, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_SHOW, WM_APP, WM_CLOSE, WM_DESTROY,
                WM_DPICHANGED, WM_ERASEBKGND, WM_GETDLGCODE, WM_GETOBJECT, WM_KEYDOWN,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR,
                WM_TIMER, WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOPMOST, WS_OVERLAPPED,
                WS_SYSMENU,
            },
        },
    },
};

use crate::pages::{Desc, Role};
use crate::{
    d2d::{Backdrop, Surface},
    ease,
    fluent::{self, from_rect, px, round_rect, text, text_wrapped, Align, Canvas, Font},
};

const CLASS: PCWSTR = w!("PhoneBridgeDialog");
/// Polls whether the question is still wanted; far slower than a frame loop.
const TIMER_ALIVE: usize = 2;
const ALIVE_MS: u32 = 500;
/// The gate's verdict is in.
const WM_VERDICT: u32 = WM_APP + 1;
/// DLGC_WANTALLKEYS: keep Tab, Enter and Esc for us instead of the dialog manager.
const DLGC_WANTALLKEYS: isize = 0x0004;

/// What a dialog says. Pure data, so the wording can be tested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    /// Window caption (task switcher, taskbar).
    pub title: String,
    pub heading: String,
    pub body: String,
    /// A short code to compare, drawn large in its own card.
    pub code: Option<String>,
    pub primary: String,
    /// `None` makes it a notice with a single button.
    pub secondary: Option<String>,
    /// A consent question's "Always allow", between the two (ruling P5).
    pub tertiary: Option<String>,
}

/// How a question was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The primary button: this time only.
    Once,
    /// The third button: remember it for this device.
    Always,
    /// The secondary button, Esc, the close button, or the question died.
    No,
}

impl Answer {
    pub fn is_yes(self) -> bool {
        self != Answer::No
    }
}

impl Dialog {
    /// A question with two answers. Enter does not answer it.
    pub fn question(heading: String, body: String, primary: &str, secondary: &str) -> Self {
        Self {
            title: "Relay".into(),
            heading,
            body,
            code: None,
            primary: primary.into(),
            secondary: Some(secondary.into()),
            tertiary: None,
        }
    }

    /// A consent question: `once` (primary), `always` (remembered for this device), `no`.
    pub fn consent(heading: String, body: String, once: &str, always: &str, no: &str) -> Self {
        Self {
            tertiary: Some(always.into()),
            ..Self::question(heading, body, once, no)
        }
    }

    /// How many buttons it shows.
    fn buttons(&self) -> u8 {
        1 + u8::from(self.secondary.is_some()) + u8::from(self.tertiary.is_some())
    }

    /// A notice with one button.
    pub fn notice(heading: String, body: String) -> Self {
        Self {
            title: "Relay".into(),
            heading,
            body,
            code: None,
            primary: "OK".into(),
            secondary: None,
            tertiary: None,
        }
    }

    /// The pairing check: compare the code with the phone's.
    pub fn pairing(peer_name: &str, sas: &str) -> Self {
        Self {
            code: Some(group_code(sas)),
            ..Self::question(
                format!("Pair with \"{peer_name}\"?"),
                "Check that your phone shows this same code. Only continue if it matches exactly."
                    .into(),
                "Yes, it matches",
                "No",
            )
        }
    }

    fn is_question(&self) -> bool {
        self.secondary.is_some()
    }

    /// The same question after a "yes" that Windows Hello must confirm: it says so, and only Cancel is left.
    fn confirming(&self) -> Self {
        Self {
            body: "Confirm with Windows Hello to finish.".into(),
            primary: "Cancel".into(),
            secondary: None,
            tertiary: None,
            ..self.clone()
        }
    }
}

/// Confirms a "yes" before it counts (Windows Hello): given the question's window, which the Hello box opens over,
/// the answer, and who to tell. See [`crate::unlock::gate`].
pub type Gate = Box<dyn FnOnce(isize, Answer, Box<dyn FnOnce(bool) + Send>) + Send>;

/// A "yes" whose gate is still asking, and the slot its verdict arrives in.
struct Confirming {
    answer: Answer,
    verdict: Arc<OnceLock<bool>>,
}

impl Confirming {
    /// The answer to deliver: `None` while the gate still asks. A question that died meanwhile stays "no".
    fn settled(&self, alive: bool) -> Option<Answer> {
        let ok = *self.verdict.get()?;
        Some(if ok && alive { self.answer } else { Answer::No })
    }
}

/// "628183" -> "628 183": two halves (the first takes the odd digit) so the
/// eye can compare it with the phone. Anything that is not a plain run of at
/// least four ASCII digits is returned as it is.
pub fn group_code(code: &str) -> String {
    let code = code.trim();
    if code.len() < 4 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return code.to_owned();
    }
    let (a, b) = code.split_at(code.len().div_ceil(2));
    format!("{a} {b}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Primary,
    Secondary,
    Tertiary,
}

/// What a screen reader and the hint card say about one of the question's buttons.
fn desc(d: &Dialog, b: Button) -> Desc {
    let label = match b {
        Button::Primary => d.primary.as_str(),
        Button::Secondary => d.secondary.as_deref().unwrap_or_default(),
        Button::Tertiary => d.tertiary.as_deref().unwrap_or_default(),
    };
    let consent = d.tertiary.is_some();
    let hint = match (label, b) {
        ("OK", _) => "Closes this message",
        ("Cancel" | "Keep history" | "Keep logs", _) => "Changes nothing",
        ("Keep running", _) => "Closes this question only",
        ("Quit and stop", _) => "Ends what's running and closes Relay",
        ("Remove", _) => "This phone must be paired again to connect",
        ("Clear", _) => "Deletes it for good; received files stay",
        ("Yes, it matches", _) => "Pairs with this phone",
        ("No", _) => "Stops pairing",
        (_, Button::Tertiary) => "Allows it now and every time after",
        (_, Button::Secondary) => "Refuses; nothing changes",
        (_, Button::Primary) if consent => "Allows it this time only",
        (_, Button::Primary) => "Goes ahead with this",
    };
    Desc::new(label, Role::Button).hint(hint)
}

#[cfg(test)]
pub(crate) fn all_descs() -> Vec<Desc> {
    let consent = Dialog::consent(
        "A?".into(),
        "B".into(),
        "Allow once",
        "Always allow",
        "Decline",
    );
    let mut all: Vec<Desc> = [Button::Primary, Button::Secondary, Button::Tertiary]
        .map(|b| desc(&consent, b))
        .into();
    all.push(desc(
        &Dialog::notice("A".into(), "B".into()),
        Button::Primary,
    ));
    let pairing = Dialog::pairing("Pixel 8", "628183");
    all.push(desc(&pairing, Button::Primary));
    all.push(desc(&pairing, Button::Secondary));
    all
}

/// The question as a screen reader has it: its words, then its buttons (1 to 3).
struct Spoken {
    dialog: Dialog,
    layout: Layout,
    hwnd: isize,
}

impl Spoken {
    fn now(hwnd: HWND) -> Option<Spoken> {
        STATE.with(|st| {
            let st = st.try_borrow().ok()?;
            let s = st.as_ref()?;
            Some(Spoken {
                dialog: s.dialog.clone(),
                layout: s.layout,
                hwnd: hwnd.0 as isize,
            })
        })
    }
}

const BUTTON_IDS: [(u32, Button); 3] = [
    (1, Button::Primary),
    (2, Button::Secondary),
    (3, Button::Tertiary),
];

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        let (d, l) = (&self.dialog, &self.layout);
        let mut v = vec![Node::text(10, &d.heading, fluent::from_rect(l.heading))];
        if !d.body.is_empty() {
            v.push(Node::text(11, &d.body, fluent::from_rect(l.body)));
        }
        if let (Some(r), Some(code)) = (l.code, &d.code) {
            v.push(Node::text(12, code, fluent::from_rect(r)));
        }
        let places = [Some(l.primary), l.secondary, l.tertiary];
        for ((id, b), r) in BUTTON_IDS.into_iter().zip(places) {
            if let Some(r) = r {
                v.push(Node::described(id, desc(d, b), fluent::from_rect(r)));
            }
        }
        v
    }

    fn act(&self, id: u32) {
        if let Some((_, b)) = BUTTON_IDS.into_iter().find(|(n, _)| *n == id) {
            press(HWND(self.hwnd as *mut _), b);
        }
    }
}

/// The node id of the button the keyboard is on.
fn focused_id() -> Option<u32> {
    let b = STATE.with(|st| st.try_borrow().ok()?.as_ref()?.focus)?;
    BUTTON_IDS
        .into_iter()
        .find(|(_, x)| *x == b)
        .map(|(n, _)| n)
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    let dialog = Dialog::pairing("Pixel 8", "628183");
    let layout = measure(1.0, &dialog);
    Spoken {
        dialog,
        layout,
        hwnd: 0,
    }
    .nodes()
}

/// The hint of the button under the pointer, else of the one the keyboard is on.
fn sync_hint(hwnd: HWND) {
    let under = crate::hint::pointer(hwnd);
    let at = STATE.with(|st| {
        let st = st.try_borrow().ok()?;
        let s = st.as_ref()?;
        let b = under
            .and_then(|p| hit(&s.layout, p.x, p.y))
            .or(s.focus.filter(|_| s.keys_hint))?;
        let r = match b {
            Button::Primary => s.layout.primary,
            Button::Secondary => s.layout.secondary?,
            Button::Tertiary => s.layout.tertiary?,
        };
        Some((b as u64, r, desc(&s.dialog, b)))
    });
    crate::hint::over(hwnd, at);
}

/// Calls the answer callback at most once, whatever closes the dialog.
struct Outcome<F: FnOnce(Answer)> {
    done: Option<F>,
}

impl<F: FnOnce(Answer)> Outcome<F> {
    fn new(done: F) -> Self {
        Self { done: Some(done) }
    }

    /// True if this call delivered the answer.
    fn finish(&mut self, a: Answer) -> bool {
        match self.done.take() {
            Some(f) => {
                f(a);
                true
            }
            None => false,
        }
    }
}

/// Blend `a` toward `b` (0xRRGGBB), `t` in 0..=1.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t.clamp(0.0, 1.0)).round() as u32) << shift
    };
    ch(0) | ch(8) | ch(16)
}

/// Which button Tab / Shift+Tab moves to, among `n` buttons in their order on screen.
fn next_focus(cur: Option<Button>, n: u8, back: bool) -> Option<Button> {
    let order: &[Button] = match n {
        0 | 1 => &[Button::Primary],
        2 => &[Button::Primary, Button::Secondary],
        _ => &[Button::Primary, Button::Tertiary, Button::Secondary],
    };
    let len = order.len();
    let at = cur.and_then(|c| order.iter().position(|b| *b == c));
    let next = match (at, back) {
        (None, false) => 0,
        (None, true) => len - 1,
        (Some(i), false) => (i + 1) % len,
        (Some(i), true) => (i + len - 1) % len,
    };
    Some(order[next])
}

/// The button focused when the dialog opens: a notice starts on its only
/// button, a question on neither (so Space cannot approve it unseen).
fn start_focus(d: &Dialog) -> Option<Button> {
    (!d.is_question()).then_some(Button::Primary)
}

/// What Enter does: accepts only a notice, never a question.
fn enter_presses(d: &Dialog) -> Option<Button> {
    (!d.is_question()).then_some(Button::Primary)
}

// ---- layout (all in device pixels at scale `s`) ----

const WIDTH: i32 = 400;
const MARGIN: i32 = 24;
const CODE_H: i32 = 76;
const BUTTON_H: i32 = 32;
const BUTTON_GAP: i32 = 8;
const SOLO_BUTTON_W: i32 = 120;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Layout {
    heading: RECT,
    body: RECT,
    code: Option<RECT>,
    primary: RECT,
    secondary: Option<RECT>,
    tertiary: Option<RECT>,
    /// Client height.
    height: i32,
    /// How far the text can scroll: 0 when all of it shows.
    scroll_max: i32,
    /// How far it has scrolled.
    scroll: i32,
}

thread_local! {
    /// The tallest client area the work area has room for.
    static MAX_CLIENT: std::cell::Cell<i32> = const { std::cell::Cell::new(i32::MAX / 2) };
}

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

/// Stack heading, body, code card and buttons. `heading_h` and `body_h` are
/// the heights of the wrapped text as they are to show.
fn layout(s: f32, heading_h: i32, body_h: i32, has_code: bool, buttons: u8) -> Layout {
    let (m, left, right) = (px(s, MARGIN), px(s, MARGIN), px(s, WIDTH - MARGIN));
    let mut y = m;
    let heading = rect(left, y, right, y + heading_h);
    y += heading_h;
    let body = if body_h > 0 {
        y += px(s, 8);
        let r = rect(left, y, right, y + body_h);
        y += body_h;
        r
    } else {
        rect(left, y, right, y)
    };
    let code = has_code.then(|| {
        y += px(s, 16);
        let r = rect(left, y, right, y + px(s, CODE_H));
        y += px(s, CODE_H);
        r
    });
    y += px(s, 24);
    let bh = px(s, BUTTON_H);
    let gap = px(s, BUTTON_GAP);
    let (primary, secondary, tertiary) = match buttons {
        0 | 1 => (
            rect(right - px(s, SOLO_BUTTON_W), y, right, y + bh),
            None,
            None,
        ),
        2 => {
            let w = (right - left - gap) / 2;
            (
                rect(left, y, left + w, y + bh),
                Some(rect(right - w, y, right, y + bh)),
                None,
            )
        }
        // Allow once, Always allow, Don't allow.
        _ => {
            let w = (right - left - 2 * gap) / 3;
            (
                rect(left, y, left + w, y + bh),
                Some(rect(right - w, y, right, y + bh)),
                Some(rect(left + w + gap, y, left + 2 * w + gap, y + bh)),
            )
        }
    };
    Layout {
        heading,
        body,
        code,
        primary,
        secondary,
        tertiary,
        height: y + bh + m,
        scroll_max: 0,
        scroll: 0,
    }
}

fn hit(l: &Layout, x: i32, y: i32) -> Option<Button> {
    if fluent::inside(&l.primary, x, y) {
        Some(Button::Primary)
    } else if l.secondary.is_some_and(|r| fluent::inside(&r, x, y)) {
        Some(Button::Secondary)
    } else if l.tertiary.is_some_and(|r| fluent::inside(&r, x, y)) {
        Some(Button::Tertiary)
    } else {
        None
    }
}

/// Where a dialog of outer size `size` goes after a DPI change: centred on
/// the rect Windows suggests (x, y, width, height).
/// Where a dialog of `size` goes in the work area `work`: centred, the `nth` open one 32 px lower and to
/// the right so several never hide each other, and always inside the work area.
pub(crate) fn place_on(work: RECT, size: (i32, i32), nth: usize) -> (i32, i32) {
    let step = (nth % 6) as i32 * 32;
    let x = work.left + (work.right - work.left - size.0) / 2 + step;
    let y = work.top + (work.bottom - work.top - size.1) / 2 + step;
    (
        x.clamp(work.left, (work.right - size.0).max(work.left)),
        y.clamp(work.top, (work.bottom - size.1).max(work.top)),
    )
}

/// The work area of the monitor under the pointer: a dialog opens where the person is looking (the
/// window they clicked in), not always on the primary monitor.
pub(crate) fn pointer_work_area() -> RECT {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    // SAFETY: plain queries into locals of the right size.
    unsafe {
        let mut pt = POINT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            rect(
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            )
        }
    }
}

fn dpi_rect(suggested: RECT, size: (i32, i32)) -> (i32, i32, i32, i32) {
    let cx = (suggested.left + suggested.right) / 2;
    let cy = (suggested.top + suggested.bottom) / 2;
    (cx - size.0 / 2, cy - size.1 / 2, size.0, size.1)
}

// ---- window ----

struct State {
    dialog: Dialog,
    layout: Layout,
    /// Hover amount 0..=1 per button (animated).
    hover: [f32; 3],
    pressed: Option<Button>,
    focus: Option<Button>,
    /// Tab moved the focus, so the hint follows it: no card opens over a question by itself.
    keys_hint: bool,
    /// How far the text is scrolled, and whether the pointer drags its bar.
    scroll: i32,
    bar_held: bool,
    last_tick: Instant,
    outcome: Outcome<Box<dyn FnOnce(Answer)>>,
    /// Asked on every tick and before a button acts: false means the
    /// question is dead (timed out) and the dialog closes without acting.
    alive: Option<Box<dyn Fn() -> bool + Send>>,
    /// Taken by the first "yes".
    gate: Option<Gate>,
    confirming: Option<Confirming>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The dialog's Direct2D surface (one dialog per thread).
    static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) };
}

fn idx(b: Button) -> usize {
    match b {
        Button::Primary => 0,
        Button::Secondary => 1,
        Button::Tertiary => 2,
    }
}

/// The height `t` takes wrapped to `width` in `font`, and the height of one line.
fn text_height(font: Font, s: f32, t: &str, width: i32) -> (i32, i32) {
    let (h, line) = fluent::wrapped_height(font, s, t, width as f32);
    (h.max(0.0).ceil() as i32, line.ceil() as i32)
}

/// The layout for `d` at scale `s`, with its texts measured (DirectWrite). Buttons whose words do not fit beside
/// each other are stacked, and a text the work area has no room for scrolls.
fn measure(s: f32, d: &Dialog) -> Layout {
    let width = px(s, WIDTH - 2 * MARGIN);
    let (heading, _) = text_height(Font::Subtitle, s, &d.heading, width);
    let (full, line) = text_height(Font::Body, s, &d.body, width);
    let n = d.buttons();
    let fit = |body: i32| layout(s, heading, body, d.code.is_some(), n);
    let mut l = fit(full);
    let row = l.primary.right - l.primary.left - px(s, 16);
    let stacked = [Some(&d.primary), d.secondary.as_ref(), d.tertiary.as_ref()]
        .into_iter()
        .flatten()
        .any(|label| {
            let (h, one) = text_height(Font::Body, s, label, row);
            h > one * 3 / 2
        });
    let step = px(s, BUTTON_H + BUTTON_GAP);
    let extra = if stacked { i32::from(n - 1) * step } else { 0 };
    let over = l.height + extra - MAX_CLIENT.with(|m| m.get());
    if over > 0 && full > line && line > 0 {
        // Whole lines only, so no line shows half.
        let shown = ((full - over) / line).max(1) * line;
        l = fit(shown);
        l.scroll_max = full - shown;
    }
    if stacked {
        // The main answer on top, "no" at the bottom.
        let (left, right) = (px(s, MARGIN), px(s, WIDTH - MARGIN));
        let at = |i: i32| {
            let top = l.primary.top + i * step;
            rect(left, top, right, top + px(s, BUTTON_H))
        };
        l.tertiary = l.tertiary.map(|_| at(1));
        l.secondary = l.secondary.map(|_| at(i32::from(n - 1)));
        l.primary = at(0);
        l.height += extra;
    }
    l
}

/// Says how tall the client area may be in `work` at scale `s`.
fn fit_within(work: RECT, s: f32) {
    let frame = frame_size(s, 0).1;
    MAX_CLIENT.with(|m| m.set(work.bottom - work.top - frame - px(s, 2 * MARGIN)));
}

/// The scroll position after moving `by`.
fn scrolled(at: i32, by: i32, max: i32) -> i32 {
    at.saturating_add(by).clamp(0, max.max(0))
}

/// The scroll position for a pointer at `y` on the bar beside the text.
fn bar_to(l: &Layout, y: i32) -> i32 {
    let high = (l.body.bottom - l.body.top).max(1);
    scrolled(0, (y - l.body.top) * l.scroll_max / high, l.scroll_max)
}

/// What one paint shows, copied out of the state.
struct View<'a> {
    dialog: &'a Dialog,
    layout: Layout,
    hover: [f32; 3],
    focus: Option<Button>,
    pressed: Option<Button>,
    /// Windows Hello is asking: the one button cancels, so it is not the accent one.
    confirming: bool,
}

fn paint_dialog(c: &mut Canvas, v: &View) {
    let (s, p) = (c.s, c.p);
    let (l, d) = (&v.layout, v.dialog);
    text_wrapped(
        c,
        Font::Subtitle,
        &d.heading,
        from_rect(l.heading),
        p.text,
        Align::Left,
    );
    let view = from_rect(l.body);
    let all = RECT {
        top: l.body.top - l.scroll,
        bottom: l.body.bottom - l.scroll + l.scroll_max,
        ..l.body
    };
    fluent::clipped(c, view, || {
        text_wrapped(c, Font::Body, &d.body, from_rect(all), p.text2, Align::Left);
    });
    if l.scroll_max > 0 {
        // The bar stands in the margin: how much shows, and where.
        let (x, high) = (view.right + 8.0 * s, view.bottom - view.top);
        let part = high / (high + l.scroll_max as f32);
        let thumb = (high * part).max(24.0 * s);
        let top = view.top + (high - thumb) * l.scroll as f32 / l.scroll_max as f32;
        let bar = fluent::rectf(x, top, x + 4.0 * s, top + thumb);
        round_rect(
            c,
            &bar,
            Some((p.text2, 1.0)),
            None,
            fluent::pill(&bar),
            false,
        );
    }
    if let (Some(r), Some(code)) = (l.code, &d.code) {
        let r = from_rect(r);
        round_rect(
            c,
            &r,
            Some((p.card, 1.0)),
            Some(p.stroke),
            fluent::row_radius(c),
            false,
        );
        // Spaced like the old GDI card (4 px per character) so the eye can
        // compare it digit by digit with the phone.
        fluent::text_spaced(c, Font::Code, code, r, p.text, Align::Center, 4.0 * s);
    }
    let button = |c: &mut Canvas, b: Button, r: RECT, label: &str, accent: bool| {
        let r = from_rect(r);
        let radius = fluent::control_radius(c, &r);
        let t = v.hover[idx(b)];
        let down = v.pressed == Some(b);
        let (fill, stroke, ink, wash) = button_style(&p, accent, t, down);
        if v.focus == Some(b) {
            fluent::focus_ring_around(c, r, radius);
        }
        round_rect(c, &r, Some((fill, 1.0)), stroke, radius, false);
        fluent::wash(c, &r, radius, wash);
        text(c, Font::Body, label, r, ink, Align::Center);
    };
    button(c, Button::Primary, l.primary, &d.primary, !v.confirming);
    if let (Some(r), Some(label)) = (l.secondary, &d.secondary) {
        button(c, Button::Secondary, r, label, false);
    }
    if let (Some(r), Some(label)) = (l.tertiary, &d.tertiary) {
        button(c, Button::Tertiary, r, label, false);
    }
}

fn draw(hwnd: HWND) {
    let painted = SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(surface) = slot.as_mut() else {
            return false;
        };
        fluent::paint_with(surface, hwnd, |c, _| {
            let snap = STATE.with(|st| {
                let mut st = st.borrow_mut();
                let st = st.as_mut()?;
                // Re-measured each paint: the scale may have changed.
                st.layout = measure(c.s, &st.dialog);
                st.scroll = scrolled(st.scroll, 0, st.layout.scroll_max);
                st.layout.scroll = st.scroll;
                Some((
                    st.dialog.clone(),
                    st.layout,
                    st.hover,
                    st.focus,
                    st.pressed,
                    st.confirming.is_some(),
                ))
            });
            if let Some((dialog, layout, hover, focus, pressed, confirming)) = snap {
                let v = View {
                    dialog: &dialog,
                    layout,
                    hover,
                    focus,
                    pressed,
                    confirming,
                };
                paint_dialog(c, &v);
            }
        });
        true
    });
    if !painted {
        // SAFETY: our own window; nothing to draw with.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
    }
}

/// The window size for a client `WIDTH` x `client_h` at scale `s`, with
/// the frame for that scale.
fn frame_size(s: f32, client_h: i32) -> (i32, i32) {
    let mut r = rect(0, 0, px(s, WIDTH), client_h);
    // SAFETY: plain computation on a local rect.
    let _ = unsafe {
        AdjustWindowRectExForDpi(
            &mut r,
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            false,
            WS_EX_APPWINDOW | WS_EX_TOPMOST,
            (s / fluent::text_scale() * 96.0).round() as u32,
        )
    };
    (r.right - r.left, r.bottom - r.top)
}

/// Deliver the answer (once) and close.
fn answer(hwnd: HWND, a: Answer) {
    // Taken out of the cell first: the callback must not run while it is borrowed.
    let mut outcome = STATE.with(|st| {
        st.borrow_mut()
            .as_mut()
            .map(|st| std::mem::replace(&mut st.outcome, Outcome { done: None }))
    });
    if let Some(o) = outcome.as_mut() {
        o.finish(a);
    }
    // SAFETY: our own window, on its own thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

fn scroll_by(hwnd: HWND, by: i32) {
    STATE.with(|st| {
        if let Some(st) = st.borrow_mut().as_mut() {
            st.scroll = scrolled(st.scroll, by, st.layout.scroll_max);
        }
    });
    // SAFETY: repaint our own window.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn drag_bar(hwnd: HWND, y: i32) {
    let by = STATE.with(|st| {
        st.borrow()
            .as_ref()
            .filter(|s| s.bar_held)
            .map(|s| bar_to(&s.layout, y) - s.scroll)
    });
    if let Some(by) = by {
        scroll_by(hwnd, by);
    }
}

fn press(hwnd: HWND, b: Button) {
    // A button never acts on a dead question.
    if !is_alive() {
        answer(hwnd, Answer::No);
        return;
    }
    let a = match b {
        Button::Primary => Answer::Once,
        Button::Tertiary => Answer::Always,
        Button::Secondary => Answer::No,
    };
    let confirming = STATE.with(|st| st.borrow().as_ref().is_some_and(|s| s.confirming.is_some()));
    if confirming || a == Answer::No {
        // While Hello asks, the only button is Cancel.
        answer(hwnd, Answer::No);
        return;
    }
    let gate = STATE.with(|st| st.borrow_mut().as_mut().and_then(|s| s.gate.take()));
    match gate {
        Some(gate) => confirm(hwnd, a, gate),
        None => answer(hwnd, a),
    }
}

/// Runs the gate for a "yes". The question stays on screen and owns the Hello box, so the box opens over it instead
/// of behind other windows, and a question that dies meanwhile closes itself as always.
fn confirm(hwnd: HWND, a: Answer, gate: Gate) {
    let verdict = Arc::new(OnceLock::new());
    let height = STATE.with(|st| {
        let mut st = st.borrow_mut();
        let st = st.as_mut()?;
        st.confirming = Some(Confirming {
            answer: a,
            verdict: verdict.clone(),
        });
        st.dialog = st.dialog.confirming();
        st.focus = None;
        st.pressed = None;
        st.layout = measure(fluent::scale(hwnd), &st.dialog);
        Some(st.layout.height)
    });
    if let Some(height) = height {
        let (w, h) = frame_size(fluent::scale(hwnd), height);
        // SAFETY: our own window: it shrinks to its shorter text and stops being topmost, so it can't cover the
        // Hello box. The click that led here lets this process hand the foreground on.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }
    let raw = hwnd.0 as isize;
    gate(
        raw,
        a,
        Box::new(move |ok| {
            let _ = verdict.set(ok);
            // SAFETY: posts to the question's window; if it is gone nothing happens, and the verdict stays unread.
            let _ = unsafe {
                PostMessageW(Some(HWND(raw as *mut _)), WM_VERDICT, WPARAM(0), LPARAM(0))
            };
        }),
    );
}

/// The gate answered: deliver what it confirmed.
fn on_verdict(hwnd: HWND) {
    let alive = is_alive();
    let settled = STATE.with(|st| {
        st.borrow()
            .as_ref()
            .and_then(|s| s.confirming.as_ref())
            .and_then(|c| c.settled(alive))
    });
    if let Some(a) = settled {
        answer(hwnd, a);
    }
}

fn is_alive() -> bool {
    STATE.with(|st| {
        st.borrow()
            .as_ref()
            .and_then(|s| s.alive.as_ref().map(|f| f()))
            .unwrap_or(true)
    })
}

fn cursor_client(hwnd: HWND) -> Option<POINT> {
    let mut pt = POINT::default();
    // SAFETY: plain queries on our window.
    unsafe {
        GetCursorPos(&mut pt).ok()?;
        ScreenToClient(hwnd, &mut pt).as_bool().then_some(pt)
    }
}

/// Every button's hover value has reached what the pointer asks for: nothing to animate.
fn hover_settled(hover: &[f32; 3], over: Option<Button>) -> bool {
    [Button::Primary, Button::Secondary, Button::Tertiary]
        .iter()
        .all(|b| ease::settled(hover[idx(*b)], f32::from(over == Some(*b))))
}

/// The slow timer: the question timed out or was withdrawn, so close and answer "no" (a no-op for the
/// asker, which has stopped listening).
fn check_alive(hwnd: HWND) {
    if !is_alive() {
        answer(hwnd, Answer::No);
    }
}

/// Asks for a frame (asking again is free); the pointer moved, so a hover may change.
fn wake_frames(hwnd: HWND) {
    crate::frame_clock::request(hwnd);
}

/// A button's fill, boundary, label colour and the tint the pointer lays on it. The primary button is the
/// only one filled with the accent; a secondary button has a control boundary (`outline_strong`, 3:1 on the
/// dialog surface) and its label in the text colour. A secondary button's surface never changes under the
/// pointer (a changed fill turns the Relay look's glass into a flat one): it is washed with the text colour.
/// `hover` is 0..=1; `down` while pressed.
pub(crate) fn button_style(
    p: &fluent::Palette,
    accent: bool,
    hover: f32,
    down: bool,
) -> (u32, Option<u32>, u32, f32) {
    if accent {
        if p.hc {
            // No shades of Windows' colours: `wash` draws the pointer as an outline.
            return (
                p.primary,
                None,
                p.on_primary,
                hover.max(f32::from(u8::from(down))),
            );
        }
        let fill = if down {
            mix(p.primary, p.on_primary, 0.25)
        } else {
            mix(p.primary, p.on_primary, hover * 0.12)
        };
        (fill, None, p.on_primary, 0.0)
    } else {
        let wash = if down { 0.16 } else { hover * 0.08 };
        (p.card, Some(p.outline_strong), p.text, wash)
    }
}

/// A button that answers the pointer as a dialog's does, for the windows whose buttons are their own.
pub(crate) fn live_button(
    c: &fluent::Canvas,
    r: fluent::RectF,
    glyph: Option<char>,
    label: &str,
    accent: bool,
    over: bool,
    down: bool,
) {
    let hover = if over { 1.0 } else { 0.0 };
    let (fill, stroke, ink, wash) = button_style(&c.p, accent, hover, down);
    fluent::paint_button(c, r, glyph, label, (Some((fill, 1.0)), stroke, ink, wash));
}

fn tick(hwnd: HWND) {
    let pt = cursor_client(hwnd);
    let (changed, settled) = STATE.with(|st| {
        let mut st = st.borrow_mut();
        let Some(st) = st.as_mut() else {
            return (false, true);
        };
        let now = Instant::now();
        let dt = now.duration_since(st.last_tick).as_millis().min(100) as u32;
        st.last_tick = now;
        let over = pt.and_then(|p| hit(&st.layout, p.x, p.y));
        let mut changed = false;
        for b in [Button::Primary, Button::Secondary, Button::Tertiary] {
            let target = f32::from(over == Some(b));
            let cur = st.hover[idx(b)];
            let next = ease::approach(cur, target, dt);
            changed |= next != cur;
            st.hover[idx(b)] = next;
        }
        (changed, hover_settled(&st.hover, over))
    });
    if changed {
        // SAFETY: repaint our own window.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
    // SAFETY: our own window; sends WM_PAINT at once.
    let _ = unsafe { windows::Win32::Graphics::Gdi::UpdateWindow(hwnd) };
    // Settled: nothing is asked for until the pointer moves again.
    if ease::needs_frame_timer(!settled) {
        crate::frame_clock::request(hwnd);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Esc takes an open hint away first; only the next one answers "no".
    if crate::hint::handles(hwnd, msg, wparam) {
        return LRESULT(0);
    }
    if let Some(tree) =
        Spoken::now(hwnd).filter(|_| matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY))
    {
        if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &tree) {
            return done;
        }
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            draw(hwnd);
            if let Some(tree) = Spoken::now(hwnd) {
                crate::uia::refresh(hwnd, &tree, focused_id());
            }
            sync_hint(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            check_alive(hwnd);
            LRESULT(0)
        }
        crate::frame_clock::WM_FRAME => {
            tick(hwnd);
            LRESULT(0)
        }
        WM_VERDICT => {
            on_verdict(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // A notch moves three lines.
            let turned = i32::from((wparam.0 >> 16) as i16);
            scroll_by(hwnd, -turned * px(fluent::scale(hwnd), 60) / 120);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            drag_bar(hwnd, y);
            STATE.with(|st| {
                if let Some(st) = st.borrow_mut().as_mut() {
                    st.keys_hint = false;
                }
            });
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: asks Windows for one WM_MOUSELEAVE for our own window.
            let _ = unsafe { TrackMouseEvent(&mut track) };
            wake_frames(hwnd);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            wake_frames(hwnd);
            LRESULT(0)
        }
        WM_GETDLGCODE => LRESULT(DLGC_WANTALLKEYS),
        // Moved to a monitor with another scale: re-measure at the new
        // scale and fit the window to it (centred on Windows' suggestion).
        WM_DPICHANGED => {
            // SAFETY: lParam is the suggested RECT Windows passes for this message.
            let sug = unsafe { *(lparam.0 as *const RECT) };
            let s = ((wparam.0 >> 16) & 0xffff).max(96) as f32 / 96.0 * fluent::text_scale();
            fit_within(pointer_work_area(), s);
            let lay = STATE.with(|st| {
                let mut st = st.borrow_mut();
                let st = st.as_mut()?;
                st.layout = measure(s, &st.dialog);
                Some(st.layout)
            });
            if let Some(lay) = lay {
                let (x, y, w, h) = dpi_rect(sug, frame_size(s, lay.height));
                // SAFETY: moves our own window.
                let _ =
                    unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
            }
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let over = cursor_client(hwnd).and_then(|p| {
                STATE.with(|st| st.borrow().as_ref().and_then(|s| hit(&s.layout, p.x, p.y)))
            });
            if over.is_some() {
                fluent::set_cursor(true);
                return LRESULT(1);
            }
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = (
                (lparam.0 & 0xffff) as i16 as i32,
                ((lparam.0 >> 16) & 0xffff) as i16 as i32,
            );
            let b = STATE.with(|st| {
                let mut st = st.borrow_mut();
                let st = st.as_mut()?;
                st.bar_held = st.layout.scroll_max > 0
                    && x >= st.layout.body.right
                    && (st.layout.body.top..st.layout.body.bottom).contains(&y);
                st.pressed = hit(&st.layout, x, y);
                st.focus = st.pressed.or(st.focus);
                st.keys_hint = false;
                st.pressed
            });
            if STATE.with(|st| st.borrow().as_ref().is_some_and(|s| s.bar_held)) {
                // SAFETY: capture the mouse so the drag stays ours.
                unsafe { SetCapture(hwnd) };
                drag_bar(hwnd, y);
            }
            if b.is_some() {
                // SAFETY: capture the mouse so the release is ours.
                unsafe { SetCapture(hwnd) };
                // SAFETY: repaint our own window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = (
                (lparam.0 & 0xffff) as i16 as i32,
                ((lparam.0 >> 16) & 0xffff) as i16 as i32,
            );
            // SAFETY: release our own capture.
            let _ = unsafe { ReleaseCapture() };
            let hit_b = STATE.with(|st| {
                let mut st = st.borrow_mut();
                let st = st.as_mut()?;
                st.bar_held = false;
                let down = st.pressed.take();
                let up = hit(&st.layout, x, y);
                down.filter(|d| Some(*d) == up)
            });
            match hit_b {
                Some(b) => press(hwnd, b),
                // SAFETY: repaint our own window.
                None => {
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            let line = px(fluent::scale(hwnd), 20);
            // Up, Down, Page up, Page down, Home, End.
            let by = match key {
                0x26 => -line,
                0x28 => line,
                0x21 => -5 * line,
                0x22 => 5 * line,
                0x24 => i32::MIN / 2,
                0x23 => i32::MAX / 2,
                _ => 0,
            };
            if by != 0 {
                scroll_by(hwnd, by);
            }
            if key == VK_ESCAPE.0 {
                answer(hwnd, Answer::No);
            } else if key == VK_RETURN.0 && presses(key, lparam.0) {
                let b =
                    STATE.with(|st| st.borrow().as_ref().and_then(|s| enter_presses(&s.dialog)));
                if let Some(b) = b {
                    press(hwnd, b);
                }
            } else if key == VK_TAB.0 {
                // SAFETY: plain key-state query.
                let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                STATE.with(|st| {
                    if let Some(st) = st.borrow_mut().as_mut() {
                        st.focus = next_focus(st.focus, st.dialog.buttons(), back);
                        st.keys_hint = true;
                    }
                });
                // SAFETY: repaint our own window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            } else if key == VK_SPACE.0 && presses(key, lparam.0) {
                let b = STATE.with(|st| st.borrow().as_ref().and_then(|s| s.focus));
                if let Some(b) = b {
                    press(hwnd, b);
                }
            }
            LRESULT(0)
        }
        // The close button and Alt+F4 mean "no".
        WM_CLOSE => {
            answer(hwnd, Answer::No);
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::hint::close(hwnd);
            // Safety net: a destroy by any other route still answers "no" once.
            let mut outcome = STATE.with(|st| {
                st.borrow_mut()
                    .as_mut()
                    .map(|st| std::mem::replace(&mut st.outcome, Outcome { done: None }))
            });
            if let Some(o) = outcome.as_mut() {
                o.finish(Answer::No);
            }
            fluent::unregister_window(hwnd);
            drop(SURFACE.with(|cell| cell.borrow_mut().take()));
            // SAFETY: our own timer and thread.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ALIVE);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Ask a yes/no question; `done(true)` only for the primary button. Any other
/// way out (No, Esc, the close button) calls `done(false)`. Runs on its own
/// thread; `done` runs there, exactly once.
pub fn ask(d: Dialog, done: impl FnOnce(bool) + Send + 'static) {
    spawn(d, Box::new(move |a: Answer| done(a.is_yes())), None, None);
}

/// A question whose "yes" must pass `gate` (Windows Hello) before `done` hears it; a refused gate is a "no". The
/// question can die while it is open (see [`ask_while`]).
pub fn ask_guarded(
    d: Dialog,
    gate: Gate,
    alive: impl Fn() -> bool + Send + 'static,
    done: impl FnOnce(Answer) + Send + 'static,
) {
    spawn(d, Box::new(done), Some(Box::new(alive)), Some(gate));
}

/// `test-hooks` builds only: the next consent questions are answered by themselves (0 = ask, 1 once, 2 always,
/// 3 no), so a device test needs nobody at the PC. A release build has no way to set it.
#[cfg(feature = "test-hooks")]
pub static TEST_ANSWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(feature = "test-hooks")]
fn test_answer(d: &Dialog) -> Option<Answer> {
    d.tertiary.as_ref()?;
    match TEST_ANSWER.load(std::sync::atomic::Ordering::SeqCst) {
        1 => Some(Answer::Once),
        2 => Some(Answer::Always),
        3 => Some(Answer::No),
        _ => None,
    }
}

#[cfg(not(feature = "test-hooks"))]
fn test_answer(_: &Dialog) -> Option<Answer> {
    None
}

/// Like [`ask`], for a question that can die while it is open (an offer
/// that times out): `alive` is polled, and once it is false the dialog
/// closes itself and its buttons do nothing.
pub fn ask_while(
    d: Dialog,
    alive: impl Fn() -> bool + Send + 'static,
    done: impl FnOnce(bool) + Send + 'static,
) {
    spawn(
        d,
        Box::new(move |a: Answer| done(a.is_yes())),
        Some(Box::new(alive)),
        None,
    );
}

/// Show a notice with one button.
pub fn info(d: Dialog) {
    spawn(d, Box::new(|_| {}), None, None);
}

type Alive = Box<dyn Fn() -> bool + Send>;

fn spawn(
    d: Dialog,
    done: Box<dyn FnOnce(Answer) + Send>,
    alive: Option<Alive>,
    gate: Option<Gate>,
) {
    // The caller logs the answer it got.
    if let Some(a) = test_answer(&d) {
        match gate {
            Some(gate) if a.is_yes() => gate(
                0,
                a,
                Box::new(move |ok| done(if ok { a } else { Answer::No })),
            ),
            _ => done(a),
        }
        return;
    }
    std::thread::spawn(move || run(d, done, alive, gate));
}

/// Dialogs open now: each new one is placed a little lower and to the
/// right, so several at once never hide each other.
static OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct OpenGuard(usize);

impl OpenGuard {
    fn new() -> Self {
        Self(OPEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn run(d: Dialog, done: Box<dyn FnOnce(Answer) + Send>, alive: Option<Alive>, gate: Option<Gate>) {
    let open = OpenGuard::new();
    // SAFETY: window creation and a message loop on this dedicated thread.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            // No window: an unanswered question is a "no".
            crate::applog::emit(crate::applog::error(
                "dialog",
                "no module handle: the question was answered no",
            ));
            done(Answer::No);
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(
                Some(hinstance.into()),
                PCWSTR(std::ptr::without_provenance::<u16>(1)),
            )
            .unwrap_or_default(),
            // No background brush: every pixel is ours (WM_ERASEBKGND).
            ..Default::default()
        };
        // Fails harmlessly when an earlier dialog registered it already.
        RegisterClassW(&wc);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_APPWINDOW | WS_EX_TOPMOST;
        let title: Vec<u16> = d.title.encode_utf16().chain(Some(0)).collect();
        // Made on the pointer's monitor first, so its scale is that monitor's.
        let work = pointer_work_area();
        let Ok(hwnd) = CreateWindowExW(
            ex,
            CLASS,
            PCWSTR(title.as_ptr()),
            style,
            work.left,
            work.top,
            WIDTH,
            200,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            crate::applog::emit(crate::applog::error(
                "dialog",
                "the window couldn't be created: the question was answered no",
            ));
            done(Answer::No);
            return;
        };
        match Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Dialog) {
            Ok(surface) => SURFACE.with(|cell| *cell.borrow_mut() = Some(surface)),
            Err(e) => {
                // Nothing can draw it: an unshown question is a "no".
                crate::applog::emit(crate::applog::error(
                    "dialog",
                    &format!("nothing could draw it ({e:?}): the question was answered no"),
                ));
                let _ = DestroyWindow(hwnd);
                done(Answer::No);
                return;
            }
        }
        let s = fluent::scale(hwnd);
        fit_within(work, s);
        let lay = measure(s, &d);
        STATE.with(|st| {
            *st.borrow_mut() = Some(State {
                dialog: d.clone(),
                layout: lay,
                hover: [0.0; 3],
                pressed: None,
                focus: start_focus(&d),
                keys_hint: false,
                scroll: 0,
                bar_held: false,
                last_tick: Instant::now(),
                outcome: Outcome::new(done),
                alive,
                gate,
                confirming: None,
            });
        });
        let (w, h) = frame_size(s, lay.height);
        let (x, y) = place_on(work, (w, h), open.0);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        fluent::frame(hwnd, false);
        fluent::register_window(hwnd);
        // One frame to settle the first hover; frames stop themselves. The alive check is a slow timer.
        wake_frames(hwnd);
        let _ = SetTimer(Some(hwnd), TIMER_ALIVE, ALIVE_MS, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    STATE.with(|st| *st.borrow_mut() = None);
    drop(SURFACE.with(|cell| cell.borrow_mut().take()));
}

/// Whether a key-down is a fresh Enter or Space: a held key presses a control once. Tab and the arrows repeat.
pub(crate) fn presses(vk: u16, lparam: isize) -> bool {
    matches!(vk, 0x0D | 0x20) && !crate::main_window::is_key_repeat(lparam)
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        let dialog = super::Dialog {
            code: Some("428 119".into()),
            ..super::Dialog::question(
                "Pair with Pixel 8?".into(),
                "Check that the phone shows the same code.".into(),
                "Pair",
                "Cancel",
            )
        };
        let layout = super::measure(1.0, &dialog);
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::Dialog,
            "dialog",
            (super::WIDTH as u32, layout.height as u32),
            |c, _| {
                let view = super::View {
                    dialog: &dialog,
                    layout: super::measure(1.0, &dialog),
                    hover: [1.0, 0.0, 0.0],
                    focus: None,
                    pressed: None,
                    confirming: false,
                };
                super::paint_dialog(c, &view);
            },
        );
    }

    fn wraps_to(font: Font, s: f32, t: &str, width: i32) -> i32 {
        fluent::wrapped_height(font, s, t, width as f32).0.ceil() as i32
    }

    #[test]
    fn the_file_question_shows_every_word() {
        let d = Dialog::consent(
            format!("Pixel 8 wants to send {}.pdf", "a_very_long_report_name_".repeat(5)),
            "1 file, 24 MB, to Downloads.\n\n\"Always accept\" saves this phone's ordinary files without asking; programs and shortcuts still ask.".into(),
            "Accept",
            "Always accept files from this phone",
            "Decline",
        );
        for s in [1.0, 1.25, 1.5, 2.0] {
            let l = measure(s, &d);
            let w = px(s, WIDTH - 2 * MARGIN);
            assert!(l.heading.bottom - l.heading.top >= wraps_to(Font::Subtitle, s, &d.heading, w));
            assert!(
                l.body.bottom - l.body.top >= wraps_to(Font::Body, s, &d.body, w),
                "{s}"
            );
            let buttons = [l.primary, l.tertiary.unwrap(), l.secondary.unwrap()];
            let labels = [
                &d.primary,
                d.tertiary.as_ref().unwrap(),
                d.secondary.as_ref().unwrap(),
            ];
            for (r, label) in buttons.iter().zip(labels) {
                let room = r.right - r.left - px(s, 16);
                let line = fluent::wrapped_height(Font::Body, s, "", 1.0).1;
                assert!(
                    wraps_to(Font::Body, s, label, room) as f32 <= line * 1.5,
                    "{label} at {s}"
                );
            }
            assert!(buttons[0].bottom < buttons[1].top && buttons[1].bottom < buttons[2].top);
        }
        // Buttons whose words fit stay in one row.
        let short = measure(
            1.0,
            &Dialog::consent("A?".into(), "B".into(), "Accept", "Always", "No"),
        );
        assert_eq!(short.primary.top, short.secondary.unwrap().top);
    }

    #[test]
    fn a_long_notice_shows_all_its_text() {
        let d = Dialog::notice("Details".into(), "word ".repeat(600));
        MAX_CLIENT.with(|m| m.set(600));
        let l = measure(1.0, &d);
        let full = wraps_to(Font::Body, 1.0, &d.body, WIDTH - 2 * MARGIN);
        let view = l.body.bottom - l.body.top;
        assert!(l.height <= 600 && view > 108, "{} {view}", l.height);
        assert!(
            view + l.scroll_max >= full,
            "{view} + {} of {full}",
            l.scroll_max
        );
        assert!(l.primary.bottom < l.height);
        assert_eq!(
            measure(1.0, &Dialog::notice("A".into(), "B".into())).scroll_max,
            0
        );
    }

    #[test]
    fn a_held_key_presses_once() {
        let held = 1 << 30;
        for vk in [0x0D, 0x20] {
            assert!(presses(vk, 0));
            assert!(!presses(vk, held), "{vk}");
        }
        assert!(!presses(0x09, 0));
    }

    use super::*;
    use std::cell::Cell;

    /// Review renders of a consent question, a pairing comparison and a notice, both looks, light and dark:
    /// `cargo test -p pb-tray -- --ignored review_pngs`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_dialog_review_pngs() {
        let consent = Dialog::consent(
            "Let Pixel 8 control this PC?".into(),
            "It can move the pointer and type until you stop it.".into(),
            "Allow once",
            "Always allow",
            "Don't allow",
        );
        let pairing = Dialog {
            code: Some("428 119".into()),
            ..Dialog::question(
                "Pair with Pixel 8?".into(),
                "Check that the phone shows the same code.".into(),
                "Pair",
                "Cancel",
            )
        };
        let notice = Dialog::notice("Sent".into(), "itinerary.pdf reached Pixel 8.".into());
        let hello = pairing.confirming();
        for (stem, dlg) in [
            ("dialog-hello", hello),
            ("dialog-consent", consent),
            ("dialog-pairing", pairing),
            ("dialog-notice", notice),
        ] {
            crate::d2d::write_review(
                crate::look::SurfaceKind::Dialog,
                stem,
                |s| (px(s, WIDTH) as u32, measure(s, &dlg).height as u32),
                |c, _, _| {
                    let view = View {
                        dialog: &dlg,
                        layout: measure(c.s, &dlg),
                        hover: [0.0; 3],
                        focus: None,
                        pressed: None,
                        confirming: false,
                    };
                    paint_dialog(c, &view);
                },
            );
        }
    }

    /// Every button of a question hovered and focused: `dialog-every-*.png`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_every_dialog_button() {
        let d = Dialog::consent(
            "Let Pixel 8 control this PC?".into(),
            "It can move the pointer and type until you stop it.".into(),
            "Allow once",
            "Always allow",
            "Don't allow",
        );
        for (i, b) in [Button::Primary, Button::Secondary, Button::Tertiary]
            .into_iter()
            .enumerate()
        {
            for (state, focused) in [("hover", false), ("focus", true)] {
                crate::d2d::write_review(
                    crate::look::SurfaceKind::Dialog,
                    &format!("dialog-every-{i}-{state}"),
                    |s| (px(s, WIDTH) as u32, measure(s, &d).height as u32),
                    |c, _, _| {
                        let mut hover = [0.0; 3];
                        if !focused {
                            hover[idx(b)] = 1.0;
                        }
                        let view = View {
                            dialog: &d,
                            layout: measure(c.s, &d),
                            hover,
                            focus: focused.then_some(b),
                            pressed: None,
                            confirming: false,
                        };
                        paint_dialog(c, &view);
                    },
                );
            }
        }
    }

    fn lum(rgb: u32) -> f64 {
        let ch = |sh: u32| {
            let c = ((rgb >> sh) & 0xFF) as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn dialog_buttons_have_3_to_1_boundaries() {
        use crate::look::Look;
        for (look, dark) in [Look::Native, Look::Relay]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let p = fluent::palette_for(look, dark);
            for hover in [0.0, 1.0] {
                // The secondary button: a boundary in the control colour, 3:1 on the dialog surface.
                let (fill, stroke, ink, _) = button_style(&p, false, hover, false);
                let stroke = stroke.expect("a secondary button has a boundary");
                assert_eq!(stroke, p.outline_strong);
                assert!(contrast(stroke, p.bg) >= 3.0, "dark {dark}");
                assert!(contrast(ink, fill) >= 4.5, "label on its fill, dark {dark}");
                assert_ne!(fill, p.primary, "only the primary button is primary-filled");
            }
            // The primary button is filled with the accent and needs no boundary.
            let (fill, stroke, ink, _) = button_style(&p, true, 0.0, false);
            assert_eq!((fill, stroke, ink), (p.primary, None, p.on_primary));
            assert!(contrast(ink, fill) >= 4.5, "dark {dark}");
        }
    }

    /// The pointer only tints: a button that swapped its fill or edge under it changed material (glass to flat).
    #[test]
    fn a_secondary_button_keeps_its_surface_under_the_pointer() {
        use crate::look::Look;
        for (look, dark) in [Look::Native, Look::Relay]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let p = fluent::palette_for(look, dark);
            let rest = button_style(&p, false, 0.0, false);
            let mut washes = vec![rest.3];
            for (hover, down) in [(1.0, false), (1.0, true)] {
                let s = button_style(&p, false, hover, down);
                assert_eq!(
                    (s.0, s.1, s.2),
                    (rest.0, rest.1, rest.2),
                    "{look:?} dark {dark}"
                );
                washes.push(s.3);
            }
            assert!(
                washes[0] == 0.0 && washes[1] > 0.0 && washes[2] > washes[1],
                "{washes:?}"
            );
            // The label stays readable on the deepest tint.
            assert!(
                contrast(rest.2, mix(rest.0, p.text, washes[2])) >= 4.5,
                "dark {dark}"
            );
        }
    }

    #[test]
    fn the_dialog_timer_stops_when_settled() {
        // At rest: no hover value is moving, so no frame timer is needed.
        assert!(hover_settled(&[0.0, 0.0, 0.0], None));
        assert!(!ease::needs_frame_timer(!hover_settled(
            &[0.0, 0.0, 0.0],
            None
        )));
        assert!(hover_settled(&[1.0, 0.0, 0.0], Some(Button::Primary)));
        // Moving toward a hovered button, or fading away from one that is not hovered: keep ticking.
        assert!(!hover_settled(&[0.4, 0.0, 0.0], Some(Button::Primary)));
        assert!(!hover_settled(&[0.0, 0.7, 0.0], None));
        assert!(ease::needs_frame_timer(!hover_settled(
            &[0.4, 0.0, 0.0],
            Some(Button::Primary)
        )));
    }

    #[test]
    fn the_alive_check_has_its_own_slow_timer() {
        // Polling is_alive is not a frame loop (checked when the crate is built).
        const _: () = assert!(ALIVE_MS >= 250);
    }

    #[test]
    fn code_is_grouped_in_two_halves() {
        assert_eq!(group_code("628183"), "628 183");
        assert_eq!(group_code("1234"), "12 34");
        assert_eq!(group_code(" 628183 "), "628 183");
    }

    #[test]
    fn an_odd_length_code_gives_the_extra_digit_to_the_first_half() {
        assert_eq!(group_code("12345"), "123 45");
        assert_eq!(group_code("1234567"), "1234 567");
    }

    #[test]
    fn short_or_non_digit_codes_are_left_alone() {
        assert_eq!(group_code(""), "");
        assert_eq!(group_code("123"), "123");
        assert_eq!(group_code("ab12cd"), "ab12cd");
        assert_eq!(group_code("12 34"), "12 34");
        assert_eq!(
            group_code("\u{661}\u{662}\u{663}\u{664}"),
            "\u{661}\u{662}\u{663}\u{664}"
        );
    }

    #[test]
    fn the_pairing_dialog_carries_the_code_apart_from_the_text() {
        let d = Dialog::pairing("RMX3561", "628183");
        assert_eq!(d.heading, "Pair with \"RMX3561\"?");
        assert_eq!(d.code.as_deref(), Some("628 183"));
        assert!(!d.body.contains("628"));
        assert_eq!(d.primary, "Yes, it matches");
        assert_eq!(d.secondary.as_deref(), Some("No"));
        assert!(d.is_question());
    }

    #[test]
    fn a_yes_that_hello_must_confirm_keeps_the_question_and_offers_only_cancel() {
        let d = Dialog::pairing("RMX3561", "628183").confirming();
        assert_eq!(d.heading, "Pair with \"RMX3561\"?");
        assert_eq!(d.code.as_deref(), Some("628 183"));
        assert!(d.body.contains("Windows Hello"));
        assert_eq!((d.primary.as_str(), d.buttons()), ("Cancel", 1));
    }

    /// The question stays open until the gate answers, and a verdict for a question that ended is a "no".
    #[test]
    fn a_gated_yes_counts_only_once_hello_said_so() {
        let c = Confirming {
            answer: Answer::Always,
            verdict: Arc::default(),
        };
        assert_eq!(c.settled(true), None);
        c.verdict.set(true).unwrap();
        assert_eq!(c.settled(true), Some(Answer::Always));
        assert_eq!(c.settled(false), Some(Answer::No), "withdrawn meanwhile");
        let refused = Confirming {
            answer: Answer::Once,
            verdict: Arc::new(OnceLock::from(false)),
        };
        assert_eq!(refused.settled(true), Some(Answer::No));
    }

    /// The whole path through a real (never shown) question window: the gate gets that window, nothing is answered
    /// while it asks, and its verdict answers.
    #[test]
    fn the_gate_gets_the_questions_own_window_and_its_verdict_answers() {
        use std::sync::mpsc;
        for ok in [true, false] {
            let hwnd = crate::d2d::test_window();
            let (told, heard) = mpsc::channel();
            let (asked, gate_got) = mpsc::channel();
            STATE.with(|st| {
                let d = Dialog::question("Q".into(), "B".into(), "Yes", "No");
                *st.borrow_mut() = Some(State {
                    layout: Layout::default(),
                    dialog: d,
                    hover: [0.0; 3],
                    pressed: None,
                    focus: None,
                    keys_hint: false,
                    scroll: 0,
                    bar_held: false,
                    last_tick: Instant::now(),
                    outcome: Outcome::new(Box::new(move |a| told.send(a).unwrap())),
                    alive: None,
                    gate: Some(Box::new(move |w, a, then| {
                        asked.send((w, a, then)).unwrap()
                    })),
                    confirming: None,
                });
            });
            press(hwnd, Button::Primary);
            let (w, a, then) = gate_got.try_recv().expect("the gate was asked");
            assert_eq!((w, a), (hwnd.0 as isize, Answer::Once));
            assert!(
                heard.try_recv().is_err(),
                "nothing is answered while Hello asks"
            );
            then(ok);
            on_verdict(hwnd);
            assert_eq!(
                heard.try_recv(),
                Ok(if ok { Answer::Once } else { Answer::No })
            );
            STATE.with(|st| *st.borrow_mut() = None);
        }
    }

    #[test]
    fn done_runs_once_whatever_closes_the_dialog() {
        let calls = Cell::new(0);
        let last = Cell::new(None);
        let mut o = Outcome::new(|yes| {
            calls.set(calls.get() + 1);
            last.set(Some(yes));
        });
        assert!(o.finish(Answer::No));
        assert!(!o.finish(Answer::Once));
        assert!(!o.finish(Answer::No));
        assert_eq!(calls.get(), 1);
        assert_eq!(last.get(), Some(Answer::No));
    }

    #[test]
    fn enter_never_answers_a_question_but_accepts_a_notice() {
        let q = Dialog::pairing("X", "123456");
        assert_eq!(enter_presses(&q), None);
        let n = Dialog::notice("Done".into(), String::new());
        assert_eq!(enter_presses(&n), Some(Button::Primary));
    }

    #[test]
    fn tab_cycles_between_the_buttons() {
        assert_eq!(next_focus(None, 2, false), Some(Button::Primary));
        assert_eq!(
            next_focus(Some(Button::Primary), 2, false),
            Some(Button::Secondary)
        );
        assert_eq!(
            next_focus(Some(Button::Secondary), 2, false),
            Some(Button::Primary)
        );
        assert_eq!(next_focus(None, 2, true), Some(Button::Secondary));
        assert_eq!(
            next_focus(Some(Button::Primary), 2, true),
            Some(Button::Secondary)
        );
        assert_eq!(next_focus(None, 1, false), Some(Button::Primary));
    }

    /// Ruling P5: a consent question offers Allow once, Always allow and Don't allow, in one row, nothing overlapping.
    #[test]
    fn three_buttons_share_one_row_in_order() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let l = layout(s, px(s, 20), px(s, 36), false, 3);
            let (p, t, n) = (l.primary, l.tertiary.unwrap(), l.secondary.unwrap());
            assert!(p.right < t.left && t.right < n.left, "{p:?} {t:?} {n:?}");
            assert_eq!(p.top, t.top);
            assert_eq!(t.top, n.top);
            assert!(p.left >= 0 && n.right <= px(s, WIDTH));
            assert_eq!(hit(&l, t.left + 1, t.top + 1), Some(Button::Tertiary));
        }
    }

    #[test]
    fn tab_visits_all_three_buttons() {
        let mut f = None;
        let mut seen = Vec::new();
        for _ in 0..3 {
            f = next_focus(f, 3, false);
            seen.push(f.unwrap());
        }
        assert_eq!(
            seen,
            vec![Button::Primary, Button::Tertiary, Button::Secondary]
        );
        assert_eq!(
            next_focus(Some(Button::Secondary), 3, false),
            Some(Button::Primary)
        );
        assert_eq!(
            next_focus(Some(Button::Primary), 3, true),
            Some(Button::Secondary)
        );
    }

    /// A two-answer caller hears yes for "Always" too; only a three-answer caller can tell them apart.
    #[test]
    fn always_is_a_yes_for_a_two_answer_caller() {
        assert!(Answer::Once.is_yes() && Answer::Always.is_yes() && !Answer::No.is_yes());
        let d = Dialog::consent(
            "Allow X?".into(),
            String::new(),
            "Allow once",
            "Always allow",
            "Deny",
        );
        assert_eq!(d.tertiary.as_deref(), Some("Always allow"));
        assert_eq!(enter_presses(&d), None, "Enter never answers a question");
        assert_eq!(start_focus(&d), None);
    }

    #[test]
    fn mix_blends_each_channel() {
        assert_eq!(mix(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x102030, 0x102030, 0.7), 0x102030);
        assert_eq!(mix(0x000000, 0x0000fe, 0.5), 0x00007f);
        assert_eq!(mix(0x000000, 0xffffff, 9.0), 0xffffff);
    }

    fn overlaps(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn nothing_overlaps_and_everything_fits_at_every_scale() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            for (hh, bh) in [(20, 36), (40, 500), (900, 900), (20, 0)] {
                for code in [false, true] {
                    for two in [false, true] {
                        let (hh, bh) = (px(s, hh), px(s, bh));
                        let l = layout(s, hh, bh, code, if two { 2 } else { 1 });
                        let mut parts = vec![l.heading, l.primary];
                        if l.body.bottom > l.body.top {
                            parts.push(l.body);
                        }
                        parts.extend(l.code);
                        parts.extend(l.secondary);
                        for (i, a) in parts.iter().enumerate() {
                            assert!(a.left >= 0 && a.right <= px(s, WIDTH), "{a:?} width");
                            assert!(a.top >= 0 && a.bottom <= l.height, "{a:?} height");
                            for b in &parts[i + 1..] {
                                assert!(!overlaps(a, b), "{a:?} overlaps {b:?} at {s}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// However long the text, the buttons stay below it and inside the work area.
    /// The wheel and the keys move by `scrolled`, the bar by `bar_to`: neither leaves the text.
    #[test]
    fn a_long_text_scrolls_by_wheel_keys_and_bar() {
        assert_eq!(scrolled(0, 60, 100), 60);
        assert_eq!(scrolled(60, 60, 100), 100);
        assert_eq!(scrolled(60, i32::MIN / 2, 100), 0);
        MAX_CLIENT.with(|m| m.set(600));
        let mut l = measure(1.0, &Dialog::notice("A".into(), "word ".repeat(2000)));
        assert!(l.scroll_max > 0);
        assert_eq!(bar_to(&l, l.body.top), 0);
        assert_eq!(bar_to(&l, l.body.bottom), l.scroll_max);
        assert_eq!(bar_to(&l, l.body.bottom + 500), l.scroll_max);
        l.scroll_max = 0;
        assert_eq!(bar_to(&l, l.body.bottom), 0);
    }

    #[test]
    fn long_text_is_capped_not_pushed() {
        MAX_CLIENT.with(|m| m.set(480));
        let l = measure(1.0, &Dialog::pairing(&"Pixel ".repeat(20), "628183"));
        assert!(l.primary.top >= l.code.unwrap().bottom);
        let l = measure(1.0, &Dialog::notice("A".into(), "word ".repeat(2000)));
        assert!(
            l.height <= 480 && l.primary.top >= l.body.bottom,
            "{}",
            l.height
        );
    }

    /// Every dialog button answers the pointer, the press and the keyboard, on itself only.
    #[test]
    fn each_button_shows_hover_press_and_focus_on_itself() {
        let d = Dialog::consent(
            "Allow?".into(),
            "Body.".into(),
            "Allow once",
            "Always allow",
            "No",
        );
        let l = measure(1.0, &d);
        let (w, h) = (px(1.0, WIDTH), l.height);
        let mut off = crate::d2d::Offscreen::new(w as u32, h as u32).expect("offscreen");
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let mut picture = |hover: [f32; 3], pressed, focus| {
                let p = fluent::palette_for(look, dark);
                let v = View {
                    dialog: &d,
                    layout: l,
                    hover,
                    focus,
                    pressed,
                    confirming: false,
                };
                off.render(|dc| {
                    // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                    unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                    paint_dialog(&mut fluent::Canvas { dc, s: 1.0, p }, &v);
                })
                .expect("render")
            };
            let rest = picture([0.0; 3], None, None);
            for (b, r) in [
                (Button::Primary, l.primary),
                (Button::Secondary, l.secondary.unwrap()),
                (Button::Tertiary, l.tertiary.unwrap()),
            ] {
                let mut on = [0.0; 3];
                on[idx(b)] = 1.0;
                // A press comes over a hover, so that is what it has to show against.
                let hovered = picture(on, None, None);
                for (state, seen) in [
                    ("hover", picture(on, None, None)),
                    ("press", picture(on, Some(b), None)),
                    ("focus", picture([0.0; 3], None, Some(b))),
                ] {
                    let before = if state == "press" { &hovered } else { &rest };
                    let changed = crate::d2d::seen_changes(before, &seen, w);
                    // A fill covers most of its button; a ring runs at least half way round it.
                    let (bw, bh) = (r.right - r.left, r.bottom - r.top);
                    let wanted = if state == "focus" {
                        bw + bh
                    } else {
                        bw * bh / 2
                    };
                    assert!(
                        changed.len() >= wanted as usize,
                        "{b:?} {state} ({look:?}, dark {dark}) barely shows: {} of {wanted}",
                        changed.len()
                    );
                    let out = changed
                        .iter()
                        .filter(|(x, y)| {
                            *x < r.left - 4
                                || *x > r.right + 4
                                || *y < r.top - 4
                                || *y > r.bottom + 4
                        })
                        .count();
                    assert_eq!(out, 0, "{b:?} {state} ({look:?}) spills past {r:?}");
                }
            }
        }
    }

    #[test]
    fn two_buttons_split_the_width_and_one_sits_right() {
        let l = layout(1.0, 20, 36, false, 2);
        let sec = l.secondary.unwrap();
        assert_eq!(l.primary.right - l.primary.left, sec.right - sec.left);
        assert!(l.primary.right < sec.left);
        assert_eq!(sec.right, WIDTH - MARGIN);
        let solo = layout(1.0, 20, 36, false, 1);
        assert!(solo.secondary.is_none());
        assert_eq!(solo.primary.right, WIDTH - MARGIN);
    }

    #[test]
    fn hit_testing_finds_the_button_under_the_pointer() {
        let l = layout(1.0, 20, 36, true, 2);
        let (p, s) = (l.primary, l.secondary.unwrap());
        assert_eq!(hit(&l, p.left + 1, p.top + 1), Some(Button::Primary));
        assert_eq!(hit(&l, s.right - 1, s.bottom - 1), Some(Button::Secondary));
        // The gap, the code card and the margins hit nothing.
        assert_eq!(hit(&l, p.right + 1, p.top + 1), None);
        assert_eq!(hit(&l, p.left, p.top - 1), None);
        assert_eq!(
            hit(&l, l.code.unwrap().left + 5, l.code.unwrap().top + 5),
            None
        );
    }

    #[test]
    fn dialog_buttons_keep_their_order_and_default() {
        // Primary (the answer that acts) on the left, the safe answer on the
        // right; a notice starts focused on its only button, a question on
        // neither.
        let l = layout(1.5, 30, 50, true, 2);
        assert!(l.primary.right < l.secondary.unwrap().left);
        assert_eq!(start_focus(&Dialog::pairing("X", "123456")), None);
        assert_eq!(
            start_focus(&Dialog::notice("Done".into(), String::new())),
            Some(Button::Primary)
        );
    }

    #[cfg(windows)]
    #[test]
    fn dialog_measures_whole_lines_and_draws_in_a_hidden_window() {
        let hwnd = crate::d2d::test_window();
        let mut surface = crate::d2d::Surface::new(
            hwnd,
            crate::d2d::Backdrop::Opaque,
            crate::look::SurfaceKind::Dialog,
        )
        .expect("surface");
        let mut d = Dialog::pairing("RMX3561", "628183");
        d.body = "word ".repeat(200);
        for s in [1.0, 1.5, 2.0] {
            MAX_CLIENT.with(|m| m.set(px(s, 600)));
            let l = measure(s, &d);
            let body = l.body.bottom - l.body.top;
            assert!(body > 0 && l.height <= px(s, 600), "capped at {s}: {body}");
            let (_, line) = fluent::wrapped_height(fluent::Font::Body, s, "", 1.0);
            let lines = body as f32 / line;
            assert!((lines - lines.round()).abs() < 0.2, "whole lines: {lines}");
            assert!(l.height > l.primary.bottom);
        }
        let l = measure(1.0, &d);
        surface
            .draw(|dc| {
                let mut c = fluent::Canvas {
                    dc,
                    s: 1.0,
                    p: fluent::palette(),
                };
                let v = View {
                    dialog: &d,
                    layout: l,
                    hover: [0.5, 0.0, 0.0],
                    focus: Some(Button::Secondary),
                    pressed: None,
                    confirming: false,
                };
                paint_dialog(&mut c, &v);
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    /// Review renders of a History row's Details dialog, light and dark, without capturing any screen:
    /// `cargo test -p pb-tray -- --ignored write_details_review_pngs`.
    #[test]
    #[ignore]
    fn write_details_review_pngs() {
        let dir = crate::d2d::eyes_dir();
        let d = Dialog::notice(
            "Details".to_owned(),
            "Relay keeps only the length of copied text, never the text itself.\n\
             Text, 5 characters\n\u{2191} To Pixel 8 \u{b7} 07:35"
                .to_owned(),
        );
        let l = measure(1.0, &d);
        let (w, h) = (px(1.0, WIDTH) as u32, l.height as u32);
        for (look, dark) in [
            (crate::look::Look::Native, false),
            (crate::look::Look::Native, true),
            (crate::look::Look::Relay, false),
            (crate::look::Look::Relay, true),
        ] {
            let p = fluent::palette_for(look, dark);
            let mut off = crate::d2d::Offscreen::new(w, h).expect("offscreen");
            let img = off
                .render(|dc| {
                    // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                    unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                    let mut c = fluent::Canvas { dc, s: 1.0, p };
                    let v = View {
                        dialog: &d,
                        layout: l,
                        hover: [0.0; 3],
                        focus: Some(Button::Primary),
                        pressed: None,
                        confirming: false,
                    };
                    paint_dialog(&mut c, &v);
                })
                .expect("render");
            let mode = if dark { "dark" } else { "light" };
            let lk = if look == crate::look::Look::Relay {
                "relay"
            } else {
                "native"
            };
            crate::d2d::write_png(&dir.join(format!("details-{lk}-{mode}.png")), w, h, &img);
        }
    }

    #[test]
    fn a_dialog_opens_centred_on_the_monitor_it_is_asked_from() {
        // A second monitor to the right of a 1920 px primary.
        let second = rect(1920, 0, 3840, 1040);
        assert_eq!(place_on(second, (400, 200), 0), (2680, 420));
        assert_eq!(
            place_on(second, (400, 200), 1),
            (2712, 452),
            "the next one steps down"
        );
        // A monitor left of the primary, with negative coordinates.
        let left = rect(-1280, 0, 0, 1024);
        assert_eq!(place_on(left, (400, 200), 0), (-840, 412));
        // Too big for the work area: its top-left corner stays inside.
        assert_eq!(place_on(rect(0, 0, 300, 100), (400, 200), 3), (0, 0));
    }

    #[test]
    fn after_a_dpi_change_the_dialog_stays_centred_on_the_suggestion() {
        let sug = rect(100, 200, 700, 600);
        let (x, y, w, h) = dpi_rect(sug, (800, 500));
        assert_eq!((w, h), (800, 500));
        assert_eq!((x + w / 2, y + h / 2), (400, 400));
    }

    #[test]
    fn the_frame_grows_with_the_scale() {
        let (w1, h1) = frame_size(1.0, 200);
        let (w2, h2) = frame_size(2.0, 400);
        assert!(w1 >= WIDTH && h1 > 200);
        assert!(w2 >= 2 * WIDTH && h2 > 400 && h2 - 400 > h1 - 200);
    }
}
