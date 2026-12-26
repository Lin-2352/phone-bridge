//! The transfer window: a small topmost window (never takes focus) that
//! appears when a file transfer starts and lists every transfer with its
//! progress, speed, ETA, "n of m", Cancel, Retry, Open and Show in folder.
//! Its buttons fade under the pointer and, once the window is clicked, Tab and the arrows walk them.
//!
//! It draws from `transfers::rows()` on a 250 ms timer; the transport's
//! progress callback only stores numbers, so a transfer never floods the
//! message queue. Closing it takes finished rows off the card (the Transfers page keeps them); running transfers go
//! on and the window comes back when the next one starts or ends.
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicIsize, Ordering},
    time::{Duration, Instant},
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetDoubleClickTime, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent,
                TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_SHIFT, VK_TAB,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
                GetMessageW, GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
                RegisterClassW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST,
                IDC_ARROW, MSG, SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOZORDER,
                SW_SHOWNOACTIVATE, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE,
                WM_DESTROY, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
                WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
                WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_OVERLAPPED, WS_SYSMENU,
            },
        },
    },
};

use crate::a11y::{Node, Tree};
use crate::pages::{Desc, Role};
use crate::uia::WM_UIA_ACT;
use crate::{
    d2d::{Backdrop, Surface},
    ease,
    fluent::{self, from_rect, px, rectf, round_rect, text, text_wrapped, Align, Canvas, Font},
    transfers::{self, CancelBy, Dir, Row, State},
};

const CLASS: PCWSTR = w!("RelayTransfers");
const TIMER: usize = 1;
const WM_POKE: u32 = WM_APP + 7;
const WIDTH: i32 = 440;

/// Windows' text size grows this window while it still fits on its screen.
fn own_scale(hwnd: HWND) -> f32 {
    fluent::scale_on_screen(hwnd, (WIDTH, 480))
}
const MARGIN: i32 = 16;
/// Between one file's buttons and the next file's name.
const ROW_GAP: i32 = 20;
const MAX_ROWS: usize = 4;
const BUTTON_H: i32 = 32;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// A button, named by its transfer so that it stays the same one while rows come and go.
type Key = (u64, Action);

pub(crate) static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static OPENING: AtomicBool = AtomicBool::new(false);
/// The person closed the window while transfers were running: it stays away (the transfers carry on) until they
/// choose "Show file transfers" in the tray menu, or every transfer has ended.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the window stays hidden: only while something still runs.
pub fn next_hidden(hidden: bool, running: usize) -> bool {
    hidden && running > 0
}

fn running_count() -> usize {
    transfers::pending_count()
}

/// How many transfers run behind a hidden window (0 when the window is up or nothing runs).
pub fn hidden_running() -> usize {
    let running = running_count();
    let hidden = next_hidden(HIDDEN.load(Ordering::SeqCst), running);
    HIDDEN.store(hidden, Ordering::SeqCst);
    if hidden {
        running
    } else {
        0
    }
}

/// The tray's "Show file transfers": bring the window back.
pub fn show_again() {
    HIDDEN.store(false, Ordering::SeqCst);
    poke();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Retry,
    Open,
    Show,
    Dismiss,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::Cancel => "Cancel",
            Action::Retry => "Retry",
            Action::Open => "Open",
            Action::Show => "Show in folder",
            Action::Dismiss => "Dismiss",
        }
    }
}

/// What a screen reader and the hint card say about a row's button.
fn desc(a: Action) -> Desc {
    let hint = match a {
        Action::Cancel => "Stops this transfer",
        Action::Retry => "Sends this file again",
        Action::Open => "Opens the file",
        Action::Show => "Opens the folder with this file selected",
        Action::Dismiss => "Takes this line off the list; the file stays",
    };
    Desc::new(a.label(), Role::Button).hint(hint)
}

#[cfg(test)]
pub(crate) fn all_descs() -> Vec<Desc> {
    [
        Action::Cancel,
        Action::Retry,
        Action::Open,
        Action::Show,
        Action::Dismiss,
    ]
    .map(desc)
    .into()
}

/// The hint of the button under the pointer, else of the one the keyboard is on.
fn sync_hint(hwnd: HWND) {
    let Some(key) = UI.with(|u| {
        let u = u.borrow();
        u.hover.or(u.focus)
    }) else {
        crate::hint::over(hwnd, None);
        return;
    };
    let rows = shown_rows();
    let (layouts, _) = layout(own_scale(hwnd), &rows);
    let at = rows.iter().zip(&layouts).find_map(|(row, l)| {
        l.buttons
            .iter()
            .enumerate()
            .find(|(_, (a, _))| (row.id, *a) == key)
            .map(|(i, (a, r))| (row.id * 8 + i as u64, *r, desc(*a)))
    });
    crate::hint::over(hwnd, at);
}

/// The buttons a row offers, left to right.
pub fn buttons_for(row: &Row) -> Vec<Action> {
    match row.state {
        State::Waiting | State::Active => vec![Action::Cancel],
        State::Done => {
            let mut v = Vec::new();
            if row.can_open {
                v.push(Action::Open);
                v.push(Action::Show);
            }
            v.push(Action::Dismiss);
            v
        }
        State::Failed(_) | State::Cancelled(_) => {
            let mut v = Vec::new();
            if row.can_retry {
                v.push(Action::Retry);
            }
            v.push(Action::Dismiss);
            v
        }
    }
}

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

#[derive(Clone, Debug)]
pub struct RowLayout {
    pub name: RECT,
    pub label: RECT,
    pub status: RECT,
    pub bar: RECT,
    pub buttons: Vec<(Action, RECT)>,
}

/// What each row's buttons were when last seen: a click that lands right after they change was aimed at the old ones.
#[derive(Default)]
struct Settle {
    seen: Vec<(u64, Vec<Action>, usize)>,
    /// Rows whose buttons just changed, and until when they ignore the pointer.
    until: Vec<(u64, Instant)>,
    /// The row a click just acted on.
    acted: Option<u64>,
    /// That row left the card, so another moved under the pointer: the whole card waits.
    card: Option<Instant>,
    /// The person dragged the card: its top stays put. Else it is anchored at the bottom right.
    from_top: bool,
}

impl Settle {
    fn see(&mut self, rows: &[Row], now: Instant, wait: Duration) {
        // Where each row is on screen counts from the edge that stays put, so a row that moved is a change too.
        let n = rows.len();
        let from_top = self.from_top;
        let seen: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let place = if from_top { i } else { n - 1 - i };
                (r.id, buttons_for(r), place)
            })
            .collect();
        let acted = self.acted.take();
        if seen == self.seen {
            return;
        }
        self.until
            .retain(|(id, t)| *t > now && seen.iter().any(|(i, ..)| i == id));
        // The card opening is not a change under anyone's finger.
        if !self.seen.is_empty() {
            for row in seen.iter().filter(|row| !self.seen.contains(row)) {
                self.until.retain(|(id, _)| *id != row.0);
                self.until.push((row.0, now + wait));
            }
            if acted.is_some_and(|a| !seen.iter().any(|(id, ..)| *id == a)) {
                self.card = Some(now + wait);
            }
        }
        self.seen = seen;
    }

    fn acted(&mut self, id: u64) {
        self.acted = Some(id);
    }

    fn ready(&self, id: u64, now: Instant) -> bool {
        self.card.is_none_or(|t| now >= t) && self.until.iter().all(|&(i, t)| i != id || now >= t)
    }
}

/// How `SetWindowPos` orders the card: over everything when it opens, left where it is on every later tick.
fn stacking(opening: bool) -> (Option<HWND>, SET_WINDOW_POS_FLAGS) {
    if opening {
        (Some(HWND_TOPMOST), SWP_NOACTIVATE)
    } else {
        (None, SWP_NOACTIVATE | SWP_NOZORDER)
    }
}

/// The card moved up out of the answer pill's way.
fn above_pill(card: RECT, pill: Option<RECT>, gap: i32) -> RECT {
    match pill {
        Some(p)
            if p.left < card.right
                && p.right > card.left
                && p.top < card.bottom
                && p.bottom > card.top =>
        {
            let up = card.bottom - (p.top - gap);
            rect(card.left, card.top - up, card.right, card.bottom - up)
        }
        _ => card,
    }
}

/// Sees the buttons as they are now; whether a press on them counts yet.
fn settle(rows: &[Row], id: u64) -> bool {
    // SAFETY: a plain system query.
    let wait = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
    UI.with(|u| {
        let mut u = u.borrow_mut();
        let now = Instant::now();
        u.settle.from_top = u.dragged;
        u.settle.see(rows, now, wait);
        u.settle.ready(id, now)
    })
}

/// Places the card again when it is up (the answer pill came or went). Any thread.
pub fn replace() {
    let raw = HWND_RAW.load(Ordering::SeqCst);
    if raw != 0 {
        // SAFETY: posting to our own window from any thread.
        let _ = unsafe { PostMessageW(Some(HWND(raw as *mut _)), WM_POKE, WPARAM(0), LPARAM(0)) };
    }
}

/// Row layouts at scale `s` (device px) and the client height. Only the
/// newest `MAX_ROWS` rows are shown.
pub fn layout(s: f32, rows: &[Row]) -> (Vec<RowLayout>, i32) {
    let (m, w) = (px(s, MARGIN), px(s, WIDTH));
    let shown = rows.len().min(MAX_ROWS);
    let first = rows.len() - shown;
    let mut out = Vec::new();
    let mut top = m;
    let mut end = m;
    for row in &rows[first..] {
        let name = rect(m, top, w - m - px(s, 70), top + px(s, 22));
        let label = rect(w - m - px(s, 64), top, w - m, top + px(s, 22));
        // Only why a file failed runs to more than a line: as tall as its words really wrap.
        let (tall, line) = match row.state {
            State::Failed(_) => {
                fluent::wrapped_height(Font::Caption, s, &row.status_line(), (w - 2 * m) as f32)
            }
            _ => (0.0, 0.0),
        };
        let one = tall <= line * 1.5;
        let high = if one { px(s, 18) } else { tall.ceil() as i32 };
        let status = rect(m, top + px(s, 24), w - m, top + px(s, 24) + high);
        // Every one-line row keeps room for the bar, so nothing moves when a file finishes. A longer reason
        // takes that room.
        let (gap, thick) = if one { (6, 4) } else { (0, 0) };
        let bar_top = status.bottom + px(s, gap);
        let bar = rect(m, bar_top, w - m, bar_top + px(s, thick));
        let by = bar.bottom + px(s, 12);
        let mut x = m;
        let mut buttons = Vec::new();
        for a in buttons_for(row) {
            let bw = px(
                s,
                match a {
                    Action::Show => 118,
                    _ => 84,
                },
            );
            buttons.push((a, rect(x, by, x + bw, by + px(s, BUTTON_H))));
            x += bw + px(s, 8);
        }
        out.push(RowLayout {
            name,
            label,
            status,
            bar,
            buttons,
        });
        end = by + px(s, BUTTON_H);
        top = end + px(s, ROW_GAP);
    }
    (out, end + m)
}

/// The (row index within the shown rows, action) under a point.
pub fn hit(layouts: &[RowLayout], x: i32, y: i32) -> Option<(usize, Action)> {
    layouts.iter().enumerate().find_map(|(i, l)| {
        l.buttons
            .iter()
            .find(|(_, r)| fluent::inside(r, x, y))
            .map(|(a, _)| (i, *a))
    })
}

/// The (transfer, action) under a point.
fn target(rows: &[Row], layouts: &[RowLayout], x: i32, y: i32) -> Option<(u64, Action)> {
    hit(layouts, x, y).and_then(|(i, a)| rows.get(i).map(|r| (r.id, a)))
}

fn shown_rows() -> Vec<Row> {
    let mut rows = transfers::card_rows();
    let n = rows.len().saturating_sub(MAX_ROWS);
    rows.drain(..n);
    rows
}

// ---- screen readers ----

struct Spoken {
    rows: Vec<Row>,
    s: f32,
    hwnd: isize,
}

/// The press node `id` stands for, if its row still offers that button.
fn press_of(rows: &[Row], id: u32) -> Option<(&Row, Action)> {
    let row = rows
        .iter()
        .find(|r| node_id(r.id, 0) == id / SLOTS * SLOTS)?;
    buttons_for(row)
        .into_iter()
        .find(|a| node_id(row.id, *a as u32) == id)
        .map(|a| (row, a))
}

/// A row's nodes: one place per kind of button, so a press never lands on the one that took its place, and the
/// last for the file's words.
const SLOTS: u32 = 8;
const WORDS: u32 = SLOTS - 1;

fn node_id(row: u64, slot: u32) -> u32 {
    (row as u32).wrapping_mul(SLOTS).wrapping_add(slot)
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        let (layouts, _) = layout(self.s, &self.rows);
        // The layout holds the newest rows only.
        let first = self.rows.len() - layouts.len();
        let mut nodes = Vec::new();
        for (row, l) in self.rows[first..].iter().zip(&layouts) {
            let mut words = format!("{}: {}", row.name, row.status_line());
            if let Some(label) = row.batch_label() {
                words = format!("{words}, {label}");
            }
            let at = from_rect(rect(
                l.name.left,
                l.name.top,
                l.label.right,
                l.status.bottom,
            ));
            nodes.push(Node::text(node_id(row.id, WORDS), &words, at));
            for (a, r) in &l.buttons {
                let mut d = desc(*a);
                d.name = format!("{} {}", d.name, row.name);
                let id = node_id(row.id, *a as u32);
                nodes.push(Node::described(id, d, from_rect(*r)));
            }
        }
        nodes
    }

    fn act(&self, id: u32) {
        if let Some((row, a)) = press_of(&self.rows, id) {
            press(row, a);
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(HWND(self.hwnd as *mut _)), None, false) };
        }
    }
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        rows: vec![tests::row_in("active")],
        s: 1.0,
        hwnd: 0,
    }
    .nodes()
}

impl Spoken {
    fn now(hwnd: HWND) -> Spoken {
        Spoken {
            rows: shown_rows(),
            s: own_scale(hwnd),
            hwnd: hwnd.0 as isize,
        }
    }
}

/// A click or a reader's press on a row's button.
fn press(row: &Row, a: Action) {
    act(row, a);
    // The row's buttons change now, not at the next tick: a double-click's second half is due.
    UI.with(|u| u.borrow_mut().settle.acted(row.id));
    settle(&shown_rows(), row.id);
}

// ---- window ----

#[derive(Default)]
struct Ui {
    hover: Option<Key>,
    /// By transfer id: rows can be pruned between press and release.
    pressed: Option<Key>,
    /// Keyboard focus, shown as a ring.
    focus: Option<Key>,
    /// How far each button's hover has faded in.
    fade: Vec<(Key, f32)>,
    /// The previous fade step, while one is under way.
    last_tick: Option<Instant>,
    /// The person dragged the window: ticks resize it and leave its place.
    dragged: bool,
    /// The person is dragging the window right now.
    moving: bool,
    /// The scale changed during the drag: the window is sized again when it ends.
    replace_owed: bool,
    settle: Settle,
    /// The 250 ms timer is running.
    ticking: bool,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
    static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) };
}

/// A transfer started, changed state or ended: make sure the window is up
/// and repaints. Safe from any thread.
pub fn poke() {
    // Hidden by the person: do not pop up again on every progress update.
    let hidden = next_hidden(HIDDEN.load(Ordering::SeqCst), running_count());
    HIDDEN.store(hidden, Ordering::SeqCst);
    if hidden {
        return;
    }
    let raw = HWND_RAW.load(Ordering::SeqCst);
    if raw != 0 {
        // SAFETY: posting to our own window from any thread.
        let _ = unsafe { PostMessageW(Some(HWND(raw as *mut _)), WM_POKE, WPARAM(0), LPARAM(0)) };
        return;
    }
    if transfers::card_rows().is_empty() || OPENING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let opened = run();
        HWND_RAW.store(0, Ordering::SeqCst);
        OPENING.store(false, Ordering::SeqCst);
        // Something may have started while we were closing. A window that could not be made would fail again at once.
        if opened && !transfers::card_rows().is_empty() {
            poke();
        }
    });
}

/// Runs the window until it closes; false when it could not be made.
fn run() -> bool {
    // SAFETY: window creation and a message loop on this dedicated thread.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return false;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("Relay: file transfers"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            0,
            0,
            px(1.0, WIDTH),
            200,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return false;
        };
        match Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Transfers) {
            Ok(s) => SURFACE.with(|c| *c.borrow_mut() = Some(s)),
            Err(_) => {
                let _ = DestroyWindow(hwnd);
                return false;
            }
        }
        fluent::frame(hwnd, false);
        fluent::register_window(hwnd);
        HWND_RAW.store(hwnd.0 as isize, Ordering::SeqCst);
        place(hwnd, true);
        let _ = SetTimer(Some(hwnd), TIMER, 250, None);
        UI.with(|u| u.borrow_mut().ticking = true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(SURFACE.with(|c| c.borrow_mut().take()));
    true
}

/// Which monitor the card sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Where {
    /// The monitor under the pointer: where the person just acted.
    Pointer,
    /// The monitor the card is already on.
    Own,
}

/// The card follows the pointer only when it opens; every later re-size (each tick, a new row, a scale
/// change) keeps it on its own monitor, so it never hops between screens as the pointer moves.
fn where_for(opening: bool) -> Where {
    if opening {
        Where::Pointer
    } else {
        Where::Own
    }
}

/// The work area of the monitor `hwnd` is on.
fn own_work_area(hwnd: HWND) -> RECT {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    // SAFETY: plain queries into locals of the right size.
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            crate::dialog_window::pointer_work_area()
        }
    }
}

/// Where the window goes: the corner, or where the person dragged it, pulled back inside the work area when new rows
/// would push it off.
fn window_rect(corner: RECT, kept: Option<(i32, i32)>, work: RECT) -> RECT {
    let Some((x, y)) = kept else { return corner };
    let (w, h) = (corner.right - corner.left, corner.bottom - corner.top);
    fluent::fit_in(rect(x, y, x + w, y + h), work)
}

fn being_dragged() -> bool {
    UI.with(|u| u.borrow().moving)
}

/// Whether time alone can still change what is shown: a running row moves, a finished one is pruned.
fn needs_timer(rows: &[Row]) -> bool {
    rows.iter()
        .any(|r| matches!(r.state, State::Waiting | State::Active | State::Done))
}

/// Size to the rows and sit at the bottom right of the work area, without
/// taking focus.
fn place(hwnd: HWND, opening: bool) {
    if being_dragged() && !opening {
        return;
    }
    let s = own_scale(hwnd);
    let (_, ch) = layout(s, &shown_rows());
    let mut r = rect(0, 0, px(s, WIDTH), ch.max(px(s, 60)));
    // SAFETY: plain computations and a move of our own window.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi(
            &mut r,
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            false,
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            (s / fluent::text_scale() * 96.0).round() as u32,
        );
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let work = match where_for(opening) {
            Where::Pointer => crate::dialog_window::pointer_work_area(),
            Where::Own => own_work_area(hwnd),
        };
        let (x, y) = (work.right - w - px(s, 16), work.bottom - h - px(s, 16));
        let dragged = UI.with(|u| {
            let mut u = u.borrow_mut();
            u.dragged &= !opening;
            u.moving &= !opening;
            u.dragged
        });
        let mut now = RECT::default();
        let kept =
            (dragged && GetWindowRect(hwnd, &mut now).is_ok()).then_some((now.left, now.top));
        let mut to = window_rect(rect(x, y, x + w, y + h), kept, work);
        if !dragged {
            to = above_pill(to, crate::status::rect(), px(s, 16));
        }
        let (after, flags) = stacking(opening);
        let _ = SetWindowPos(
            hwnd,
            after,
            to.left,
            to.top,
            to.right - to.left,
            to.bottom - to.top,
            flags,
        );
    }
}

fn client_pt(hwnd: HWND) -> Option<POINT> {
    let mut pt = POINT::default();
    // SAFETY: plain queries on our window.
    unsafe {
        GetCursorPos(&mut pt).ok()?;
        ScreenToClient(hwnd, &mut pt).as_bool().then_some(pt)
    }
}

fn act(row: &Row, a: Action) {
    match a {
        Action::Cancel => {
            transfers::cancel(row.id, CancelBy::User);
        }
        Action::Retry => transfers::retry(row.id),
        Action::Dismiss => transfers::dismiss(row.id),
        Action::Open | Action::Show => {
            let Some(p) = row.path.clone() else { return };
            std::thread::spawn(move || {
                if !transfers::file_actions(Some(&p)).open {
                    crate::ui::pill("File moved or deleted", 5);
                    return;
                }
                let s = p.to_string_lossy().into_owned();
                let ok = if a == Action::Open {
                    crate::ui::shell_open(&s, None)
                } else {
                    crate::ui::show_in_folder(&s)
                };
                if !ok {
                    crate::ui::pill("Windows couldn't open that file", 5);
                }
            });
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let repaint = || {
        // SAFETY: repaint our own window.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    };
    // Esc takes an open hint away first.
    if crate::hint::handles(hwnd, msg, wparam) {
        return LRESULT(0);
    }
    if matches!(msg, WM_GETOBJECT | WM_UIA_ACT | WM_DESTROY) {
        let tree = Spoken::now(hwnd);
        if let Some(done) = crate::uia::serve(hwnd, msg, wparam, lparam, &tree) {
            return done;
        }
    }
    match msg {
        // Another monitor's scale: size to the rows again at the new scale, in its corner.
        WM_DPICHANGED => {
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.replace_owed |= u.moving;
            });
            place(hwnd, false);
            // SAFETY: repaint our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            draw(hwnd);
            sync_hint(hwnd);
            let focus = UI.with(|u| u.borrow().focus);
            let focus = focus.map(|(id, a)| node_id(id, a as u32));
            crate::uia::refresh(hwnd, &Spoken::now(hwnd), focus);
            LRESULT(0)
        }
        WM_POKE | WM_TIMER => {
            if msg == WM_TIMER {
                transfers::tick();
            }
            if transfers::card_rows().is_empty() {
                // SAFETY: our own window.
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            // A failed row stays until dismissed: no timer for a window that cannot change by itself.
            let want = needs_timer(&transfers::card_rows());
            if UI.with(|u| std::mem::replace(&mut u.borrow_mut().ticking, want)) != want {
                // SAFETY: our own window's timer.
                unsafe {
                    if want {
                        let _ = SetTimer(Some(hwnd), TIMER, 250, None);
                    } else {
                        let _ = KillTimer(Some(hwnd), TIMER);
                    }
                }
            }
            place(hwnd, false);
            settle(&shown_rows(), 0);
            if let Some(p) = client_pt(hwnd) {
                let (l, _) = layout(own_scale(hwnd), &shown_rows());
                point_at(hwnd, target(&shown_rows(), &l, p.x, p.y));
            }
            repaint();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = (
                (lparam.0 & 0xffff) as i16 as i32,
                ((lparam.0 >> 16) & 0xffff) as i16 as i32,
            );
            let rows = shown_rows();
            let (l, _) = layout(own_scale(hwnd), &rows);
            point_at(hwnd, target(&rows, &l, x, y));
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: asks for WM_MOUSELEAVE on our own window.
            let _ = unsafe { TrackMouseEvent(&mut t) };
            LRESULT(0)
        }
        // Without this the last button stayed lit after the pointer had gone.
        WM_MOUSELEAVE => {
            point_at(hwnd, None);
            LRESULT(0)
        }
        crate::frame_clock::WM_FRAME => {
            fade_step(hwnd);
            LRESULT(0)
        }
        // The ring goes when the window stops being the one typed into.
        WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE => {
            UI.with(|u| u.borrow_mut().focus = None);
            repaint();
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            let over = UI.with(|u| u.borrow().hover.is_some());
            if over {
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
            let rows = shown_rows();
            let (l, _) = layout(own_scale(hwnd), &rows);
            let h = target(&rows, &l, x, y).filter(|(id, _)| settle(&rows, *id));
            UI.with(|u| {
                let mut u = u.borrow_mut();
                u.pressed = h;
                // The ring is for the keyboard.
                u.focus = None;
            });
            if h.is_some() {
                // SAFETY: capture so the release is ours.
                unsafe { SetCapture(hwnd) };
                repaint();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = (
                (lparam.0 & 0xffff) as i16 as i32,
                ((lparam.0 >> 16) & 0xffff) as i16 as i32,
            );
            // Read the press first: giving up the capture sends WM_CAPTURECHANGED at once, which forgets it.
            let down = UI.with(|u| u.borrow_mut().pressed.take());
            // SAFETY: release our own capture.
            let _ = unsafe { ReleaseCapture() };
            let rows = shown_rows();
            let (l, _) = layout(own_scale(hwnd), &rows);
            let up = target(&rows, &l, x, y);
            if let Some((id, a)) = down.filter(|d| Some(*d) == up) {
                if let Some(row) = rows.iter().find(|r| r.id == id) {
                    press(row, a);
                }
            }
            repaint();
            LRESULT(0)
        }
        // Alt+Tab or a UAC prompt took the mouse mid-press: the button is not held any more.
        WM_CAPTURECHANGED => {
            if UI.with(|u| u.borrow_mut().pressed.take()).is_some() {
                repaint();
            }
            LRESULT(0)
        }
        // A drag is under way: the timer keeps running inside Windows' move loop and must not place the window.
        WM_ENTERSIZEMOVE => {
            UI.with(|u| u.borrow_mut().moving = true);
            LRESULT(0)
        }
        // The person moved the window: it stays where they put it.
        WM_EXITSIZEMOVE => {
            let owed = UI.with(|u| {
                let mut u = u.borrow_mut();
                u.moving = false;
                u.dragged = true;
                std::mem::take(&mut u.replace_owed)
            });
            if owed {
                place(hwnd, false);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                // SAFETY: closing our own window through its own handler.
                let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            let back = vk == VK_LEFT.0
                // SAFETY: plain key state read on this thread.
                || (vk == VK_TAB.0 && unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0);
            if vk == VK_TAB.0 || vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                let rows = shown_rows();
                UI.with(|u| {
                    let mut u = u.borrow_mut();
                    u.focus = step_focus(&rows, u.focus, back);
                });
                repaint();
            }
            if crate::dialog_window::presses(vk, lparam.0) {
                if let Some((id, a)) = UI.with(|u| u.borrow().focus) {
                    if let Some(row) = shown_rows().iter().find(|r| r.id == id) {
                        act(row, a);
                    }
                    repaint();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // Closing while something still runs hides the window; the tray menu brings it back.
            if running_count() > 0 {
                HIDDEN.store(true, Ordering::SeqCst);
            }
            // Finished rows leave the card, not the Transfers page; running transfers carry on.
            transfers::mark_seen();
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::hint::close(hwnd);
            HWND_RAW.store(0, Ordering::SeqCst);
            fluent::unregister_window(hwnd);
            // SAFETY: our own timer and thread.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The pointer is over `key` now: starts the fade towards it and away from the last one.
fn point_at(hwnd: HWND, key: Option<Key>) {
    let changed = UI.with(|u| {
        let mut u = u.borrow_mut();
        if u.hover == key {
            return false;
        }
        u.hover = key;
        if let Some(k) = key {
            if !u.fade.iter().any(|f| f.0 == k) {
                u.fade.push((k, 0.0));
            }
        }
        u.last_tick.get_or_insert_with(Instant::now);
        true
    });
    // Asking twice is asking once, so a frame that never arrived cannot leave the hover stuck.
    if changed {
        crate::frame_clock::request(hwnd);
    }
}

fn fade_step(hwnd: HWND) {
    let moving = UI.with(|u| {
        let mut u = u.borrow_mut();
        let now = Instant::now();
        let was = u.last_tick.unwrap_or(now);
        let dt = now.duration_since(was).as_millis().clamp(1, 100) as u32;
        let hover = u.hover;
        let mut moving = false;
        for (k, t) in &mut u.fade {
            let to = if hover == Some(*k) { 1.0 } else { 0.0 };
            *t = ease::approach(*t, to, dt);
            moving |= !ease::settled(*t, to);
        }
        u.fade.retain(|(k, t)| hover == Some(*k) || *t > 0.01);
        u.last_tick = moving.then_some(now);
        moving
    });
    // SAFETY: repaint our own window.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    if moving {
        crate::frame_clock::request(hwnd);
    }
}

/// The button Tab goes to after `at` (before it when `back`), row by row, left to right.
fn step_focus(rows: &[Row], at: Option<Key>, back: bool) -> Option<Key> {
    let order: Vec<Key> = rows
        .iter()
        .skip(rows.len().saturating_sub(MAX_ROWS))
        .flat_map(|r| buttons_for(r).into_iter().map(|a| (r.id, a)))
        .collect();
    let ids: Vec<u32> = (0..order.len() as u32).collect();
    let at = at
        .and_then(|k| order.iter().position(|o| *o == k))
        .map(|i| i as u32);
    crate::focus::next(&ids, at, back).map(|i| order[i as usize])
}

fn draw(hwnd: HWND) {
    let painted = SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(surface) = slot.as_mut() else {
            return false;
        };
        fluent::paint_with(surface, hwnd, |c, _| {
            let rows = shown_rows();
            let (l, _) = layout(c.s, &rows);
            let (fade, pressed, focus) = UI.with(|u| {
                let u = u.borrow();
                (u.fade.clone(), u.pressed, u.focus)
            });
            paint_rows(c, &rows, &l, &fade, pressed, focus);
        });
        true
    });
    if !painted {
        // SAFETY: our own window; nothing to draw with.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
    }
}

fn paint_rows(
    c: &mut Canvas,
    rows: &[Row],
    layouts: &[RowLayout],
    fade: &[(Key, f32)],
    pressed: Option<Key>,
    focus: Option<Key>,
) {
    let p = c.p;
    for (row, l) in rows.iter().zip(layouts) {
        let arrow = match row.dir {
            Dir::Send => "\u{2191} ",
            Dir::Receive => "\u{2193} ",
        };
        text(
            c,
            Font::BodyStrong,
            &format!("{arrow}{}", row.name),
            from_rect(l.name),
            p.text,
            Align::Left,
        );
        if let Some(label) = row.batch_label() {
            text(
                c,
                Font::Caption,
                &label,
                from_rect(l.label),
                p.text2,
                Align::Right,
            );
        }
        let status_ink = match row.state {
            State::Failed(_) => p.danger,
            _ => p.text2,
        };
        text_wrapped(
            c,
            Font::Caption,
            &row.status_line(),
            from_rect(l.status),
            status_ink,
            Align::Left,
        );
        // Only a file that waits, moves or arrived has a progress line: track, then the part across.
        if !matches!(row.state, State::Failed(_) | State::Cancelled(_)) {
            let bar = from_rect(l.bar);
            let pill = fluent::pill(&bar);
            round_rect(c, &bar, Some((p.stroke, 1.0)), None, pill, false);
            let frac = f32::from(row.percent() as u16) / 100.0;
            if frac > 0.0 {
                let right = bar.left + (bar.right - bar.left) * frac;
                let fill = rectf(bar.left, bar.top, right, bar.bottom);
                let ink = if matches!(row.state, State::Done) {
                    p.success
                } else {
                    p.primary
                };
                round_rect(c, &fill, Some((ink, 1.0)), None, pill, false);
            }
        }
        for (a, r) in &l.buttons {
            let r = from_rect(*r);
            let key = (row.id, *a);
            let t = fade.iter().find(|f| f.0 == key).map_or(0.0, |f| f.1);
            let accent = matches!(a, Action::Retry | Action::Open);
            let (fill, stroke, ink, wash) =
                crate::dialog_window::button_style(&p, accent, t, pressed == Some(key));
            let radius = crate::fluent::control_radius(c, &r);
            if focus == Some(key) {
                fluent::focus_ring_around(c, r, radius);
            }
            round_rect(c, &r, Some((fill, 1.0)), stroke, radius, false);
            crate::fluent::wash(c, &r, radius, wash);
            let again = row.retry_files;
            let counted = (*a == Action::Retry && again > 0).then(|| format!("Retry {again}"));
            let label = counted.as_deref().unwrap_or(a.label());
            text(c, Font::Body, label, r, ink, Align::Center);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        let mut rows = [row_in("active"), row_in("failed"), row_in("done")];
        for (k, r) in rows.iter_mut().enumerate() {
            r.id = k as u64 + 1;
        }
        let (l, h) = super::layout(1.0, &rows);
        let hover = [((rows[0].id, l[0].buttons[0].0), 1.0)];
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::Transfers,
            "transfer-card",
            (super::WIDTH as u32, h as u32),
            |c, _| super::paint_rows(c, &rows, &l, &hover, None, None),
        );
    }

    use super::*;
    use crate::transfers::{Failure, Registry};
    use std::time::Instant;

    #[test]
    fn a_hidden_window_stays_hidden_while_transfers_run_and_resets_when_they_end() {
        assert!(
            next_hidden(true, 2),
            "still running: stay hidden, no pop-up on every update"
        );
        assert!(
            !next_hidden(true, 0),
            "all done: the next transfer shows the window again"
        );
        assert!(!next_hidden(false, 3), "never hidden by itself");
    }

    /// A reader presses the button it named, or nothing when the row no longer offers it.
    #[test]
    fn a_readers_press_stays_with_its_button() {
        let mut row = row_in("active");
        row.id = 3;
        let id_of = |row: &Row, name: &str| {
            let spoken = Spoken {
                rows: vec![row.clone()],
                s: 1.0,
                hwnd: 0,
            };
            let nodes = spoken.nodes();
            let file = nodes.iter().find(|n| n.text).expect("the file's words");
            assert!(file.name.contains("a.zip"), "{}", file.name);
            let node = nodes.iter().find(|n| n.name == name);
            node.unwrap_or_else(|| panic!("no {name}: {nodes:?}")).id
        };
        let cancel = id_of(&row, "Cancel a.zip");
        let rows = [row.clone()];
        let press = press_of(&rows, cancel).map(|(r, a)| (r.id, a));
        assert_eq!(press, Some((3, Action::Cancel)));
        // It finishes: Dismiss stands where Cancel was, and takes none of its presses.
        row.state = State::Done;
        assert!(press_of(&[row.clone()], cancel).is_none());
        assert_ne!(id_of(&row, "Dismiss a.zip"), cancel);
    }

    /// COMPONENTS C6.3: buttons are 32 px high, and a row's buttons keep 8 px from the next row.
    #[test]
    fn card_buttons_are_32_px_and_keep_their_gap() {
        let rows = [row_in("active"), row_in("active")];
        let (l, _) = layout(1.0, &rows);
        let b = l[0].buttons[0].1;
        assert_eq!(b.bottom - b.top, 32);
        assert!(
            l[1].name.top - b.bottom >= 8,
            "gap {}",
            l[1].name.top - b.bottom
        );
    }

    /// `cargo test -p pb-tray -- --ignored write_transfer_window_pngs`: one button each focused, hovered and held.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_transfer_window_pngs() {
        let (mut a, mut b, mut d) = (row_in("active"), row_in("failed"), row_in("done"));
        (a.id, b.id, d.id) = (1, 2, 3);
        // The longest reason there is.
        b.state = State::Failed(transfers::describe(
            Dir::Receive,
            &pb_transport::Error::Io(String::new()),
            &transfers::Ctx {
                peer: "Realme GT Neo 3",
                file: "IMG_20261224_101112_portrait.jpg",
                folder: "C:\\Users\\Someone\\Downloads\\Relay",
                refusal: None,
            },
        ));
        let rows = [a, b, d];
        crate::d2d::write_review(
            crate::look::SurfaceKind::Transfers,
            "transfers-window",
            |s| (px(s, WIDTH) as u32, layout(s, &rows).1 as u32),
            |c, _, _| {
                let (l, _) = layout(c.s, &rows);
                let key = |row: usize, n: usize| (rows[row].id, l[row].buttons[n].0);
                let hover = [(key(1, 0), 1.0)];
                paint_rows(c, &rows, &l, &hover, Some(key(2, 0)), Some(key(0, 0)));
            },
        );
    }

    /// Every button of the transfer card hovered and focused: `transfers-every-*.png`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_every_transfer_button() {
        let rows = [row_in("active"), row_in("done"), row_in("failed")];
        let (places, _) = layout(1.0, &rows);
        for (row, place) in places.iter().enumerate() {
            for n in 0..place.buttons.len() {
                for (state, focused) in [("hover", false), ("focus", true)] {
                    crate::d2d::write_review(
                        crate::look::SurfaceKind::Transfers,
                        &format!("transfers-every-{row}-{n}-{state}"),
                        |s| (px(s, WIDTH) as u32, layout(s, &rows).1 as u32),
                        |c, _, _| {
                            let (l, _) = layout(c.s, &rows);
                            let key = (rows[row].id, l[row].buttons[n].0);
                            let hover = if focused { vec![] } else { vec![(key, 1.0)] };
                            paint_rows(c, &rows, &l, &hover, None, focused.then_some(key));
                        },
                    );
                }
            }
        }
    }

    /// Owner, 2026-12-24: uneven spacing. Buttons sat nearer the next file's name than their own progress.
    #[test]
    fn a_rows_buttons_belong_to_their_own_row() {
        let rows = [row_in("active"), row_in("done"), row_in("failed")];
        let (l, h) = layout(1.0, &rows);
        for (i, row) in l.iter().enumerate() {
            let button = row.buttons[0].1;
            let above = button.top - row.status.bottom;
            assert!(
                (12..=22).contains(&above),
                "row {i}: {above} under its words"
            );
            match l.get(i + 1) {
                Some(next) => assert_eq!(next.name.top - button.bottom, 20, "row {i}"),
                None => assert_eq!(
                    h - button.bottom,
                    MARGIN,
                    "as far from the edge as the first name"
                ),
            }
        }
    }

    /// A press comes over a hover, so that is what it has to show against.
    #[cfg(windows)]
    #[test]
    fn a_held_button_looks_held() {
        let rows = [row_in("active"), row_in("failed")];
        let (l, h) = layout(1.0, &rows);
        let mut off = crate::d2d::Offscreen::new(WIDTH as u32, h as u32).expect("offscreen");
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            for (row, place) in rows.iter().zip(&l) {
                for &(a, r) in &place.buttons {
                    let key = (row.id, a);
                    let mut picture = |held| {
                        let p = fluent::palette_for(look, dark);
                        off.render(|dc| {
                            // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                            unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                            let mut c = Canvas { dc, s: 1.0, p };
                            paint_rows(&mut c, &rows, &l, &[(key, 1.0)], held, None);
                        })
                        .expect("render")
                    };
                    let (before, after) = (picture(None), picture(Some(key)));
                    let changed = crate::d2d::seen_changes(&before, &after, WIDTH);
                    let half = (r.right - r.left) * (r.bottom - r.top) / 2;
                    assert!(
                        changed.len() >= half as usize,
                        "{a:?} {look:?} dark {dark}: {} of {half}",
                        changed.len()
                    );
                }
            }
        }
    }

    /// A reason takes the lines it wraps to, no more: no hole above its buttons.
    #[cfg(windows)]
    #[test]
    fn a_long_reason_leaves_no_hole_above_its_buttons() {
        let mut row = row_in("failed");
        row.state = State::Failed(Failure {
            title: "Couldn't save IMG_20261224_101112_portrait.jpg in Downloads".into(),
            hint: "Check the folder exists and can be written to, or choose another in Settings, \
                   then send it again from the phone."
                .into(),
        });
        let (l, _) = layout(1.0, std::slice::from_ref(&row));
        let status = l[0].status;
        let (tall, _) = fluent::wrapped_height(
            Font::Caption,
            1.0,
            &row.status_line(),
            (status.right - status.left) as f32,
        );
        assert!(tall > 30.0, "it wraps");
        let spare = l[0].buttons[0].1.top - status.top - tall.ceil() as i32;
        assert!((0..=14).contains(&spare), "spare {spare}");
    }

    #[test]
    fn a_file_finishing_moves_nothing() {
        let (before, h_before) = layout(1.0, &[row_in("active"), row_in("active")]);
        let (after, h_after) = layout(1.0, &[row_in("done"), row_in("active")]);
        assert_eq!(h_before, h_after, "the window");
        assert_eq!(before[1].name, after[1].name, "the file below");
        assert_eq!(before[0].buttons[0].1.top, after[0].buttons[0].1.top);
    }

    #[test]
    fn tab_walks_every_button_and_wraps() {
        let (mut a, mut b) = (row_in("active"), row_in("failed"));
        (a.id, b.id) = (7, 8);
        let rows = [a, b];
        let first = step_focus(&rows, None, false);
        assert_eq!(first, Some((7, Action::Cancel)));
        let second = step_focus(&rows, first, false);
        assert_eq!(second.map(|k| k.0), Some(8));
        assert_eq!(
            step_focus(&rows, first, true).map(|k| k.0),
            Some(8),
            "back from the first wraps"
        );
        assert_eq!(step_focus(&[], first, false), None);
    }

    /// Alt+Tab or a UAC prompt in the middle of a press left the button drawn pressed.
    #[test]
    fn losing_the_capture_forgets_the_press() {
        UI.with(|u| u.borrow_mut().pressed = Some((7, Action::Cancel)));
        let _ = wndproc(HWND::default(), WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
        assert_eq!(UI.with(|u| u.borrow().pressed), None);
    }

    /// Every tick put a dragged window back in its corner.
    #[test]
    fn a_dragged_window_keeps_its_place() {
        let work = rect(0, 0, 1920, 1040);
        let corner = rect(1500, 800, 1900, 1020);
        assert_eq!(window_rect(corner, None, work), corner);
        assert_eq!(
            window_rect(corner, Some((100, 50)), work),
            rect(100, 50, 500, 270)
        );
        // New rows must not push it under the taskbar.
        assert_eq!(
            window_rect(corner, Some((100, 900)), work),
            rect(100, 820, 500, 1040)
        );
    }

    #[test]
    fn closing_the_card_keeps_the_failed_file_on_the_page() {
        // A made-up window handle: a failed transfer must not open a real card here.
        HWND_RAW.store(1, Ordering::SeqCst);
        let (id, _) = transfers::start(crate::transfers::NewTransfer {
            dir: Dir::Send,
            peer_id: "phone-1".into(),
            peer: "Pixel 8".into(),
            name: "a.zip".into(),
            size: 100,
            path: None,
            batch: None,
        });
        transfers::fail(
            id,
            Failure {
                title: "Pixel 8 declined a.zip".into(),
                hint: String::new(),
            },
        );
        let _ = wndproc(HWND::default(), WM_CLOSE, WPARAM(0), LPARAM(0));
        HWND_RAW.store(0, Ordering::SeqCst);
        assert!(
            transfers::rows().iter().any(|r| r.id == id),
            "the Transfers page still has it"
        );
        assert!(
            shown_rows().iter().all(|r| r.id != id),
            "the card does not bring it back"
        );
    }

    /// The 250 ms tick put the window back in its corner in the middle of its first drag.
    #[test]
    fn the_window_is_not_placed_while_it_is_being_dragged() {
        let _ = wndproc(HWND::default(), WM_ENTERSIZEMOVE, WPARAM(0), LPARAM(0));
        assert!(being_dragged());
        let _ = wndproc(HWND::default(), WM_EXITSIZEMOVE, WPARAM(0), LPARAM(0));
        assert!(!being_dragged());
        assert!(UI.with(|u| u.borrow().dragged));
    }

    /// A window dragged to a screen with another scale kept its old pixel size until something new arrived.
    #[test]
    fn a_scale_change_during_a_drag_is_applied_when_it_ends() {
        let send = |m| {
            let _ = wndproc(HWND::default(), m, WPARAM(0), LPARAM(0));
        };
        send(WM_ENTERSIZEMOVE);
        send(WM_DPICHANGED);
        assert!(
            UI.with(|u| u.borrow().replace_owed),
            "owed until the drag ends"
        );
        send(WM_EXITSIZEMOVE);
        assert!(!UI.with(|u| u.borrow().replace_owed), "applied");
    }

    /// A failed row stays until dismissed; the window repainted four times a second for as long as it did.
    #[test]
    fn no_timer_once_nothing_can_change() {
        assert!(needs_timer(&[row_in("active")]));
        assert!(
            needs_timer(&[row_in("done")]),
            "a finished row is pruned by the timer"
        );
        assert!(!needs_timer(&[row_in("failed")]));
        assert!(!needs_timer(&[]));
    }

    /// A row pruned between press and release cancelled the file that moved into its place.
    #[test]
    fn a_press_survives_a_row_shift() {
        let (mut a, mut b) = (row_in("active"), row_in("active"));
        (a.id, b.id) = (7, 8);
        let rows = [a, b.clone()];
        let (l, _) = layout(1.0, &rows);
        let r = l[0].buttons[0].1;
        let (x, y) = (r.left + 1, r.top + 1);
        let down = target(&rows, &l, x, y);
        assert_eq!(down, Some((7, Action::Cancel)));
        let after = [b];
        let (l, _) = layout(1.0, &after);
        let up = target(&after, &l, x, y);
        assert_eq!(up, Some((8, Action::Cancel)));
        assert_ne!(down, up, "not the same transfer: the release does nothing");
    }

    #[test]
    fn the_card_follows_the_pointer_only_when_it_opens() {
        assert_eq!(where_for(true), Where::Pointer);
        assert_eq!(
            where_for(false),
            Where::Own,
            "a tick never moves it to the pointer's screen"
        );
    }

    pub(super) fn row_in(state: &str) -> Row {
        let mut r = Registry::new();
        let now = Instant::now();
        let (id, _) = r.add(
            transfers::NewTransfer {
                dir: Dir::Send,
                peer_id: "phone-1".into(),
                peer: "Pixel".into(),
                name: "a.zip".into(),
                size: 100,
                path: Some("C:\\a.zip".into()),
                batch: None,
            },
            now,
        );
        match state {
            "active" => r.set_progress(id, 10, 100),
            "done" => r.finish(id, None, now),
            "failed" => r.fail(
                id,
                Failure {
                    title: "x".into(),
                    hint: String::new(),
                },
                now,
            ),
            "cancelled" => {
                r.cancel(id, CancelBy::User, now);
            }
            _ => {}
        }
        r.row(id, now).unwrap()
    }

    #[test]
    fn a_running_row_offers_only_cancel() {
        assert_eq!(buttons_for(&row_in("waiting")), vec![Action::Cancel]);
        assert_eq!(buttons_for(&row_in("active")), vec![Action::Cancel]);
    }

    #[test]
    fn a_done_row_offers_open_show_dismiss() {
        assert_eq!(
            buttons_for(&row_in("done")),
            vec![Action::Open, Action::Show, Action::Dismiss]
        );
    }

    #[test]
    fn a_failed_or_cancelled_send_offers_retry() {
        for st in ["failed", "cancelled"] {
            assert_eq!(
                buttons_for(&row_in(st)),
                vec![Action::Retry, Action::Dismiss],
                "{st}"
            );
        }
    }

    #[test]
    fn buttons_are_hit_where_they_are_drawn_and_nowhere_else() {
        let rows = [row_in("done"), row_in("active")];
        let (l, h) = layout(1.0, &rows);
        assert!(h > 0);
        let (a, r) = l[0].buttons[1];
        assert_eq!(a, Action::Show);
        assert_eq!(hit(&l, r.left + 2, r.top + 2), Some((0, Action::Show)));
        let (a, r) = l[1].buttons[0];
        assert_eq!(a, Action::Cancel);
        assert_eq!(hit(&l, r.left + 2, r.top + 2), Some((1, Action::Cancel)));
        assert_eq!(hit(&l, 1, 1), None);
        // Buttons are at least 16 px tall and wide.
        for row in &l {
            for (_, r) in &row.buttons {
                assert!(r.bottom - r.top >= 16 && r.right - r.left >= 16);
            }
        }
    }

    #[test]
    fn rows_do_not_overlap_and_more_than_four_show_the_newest() {
        let rows: Vec<Row> = (0..6).map(|_| row_in("active")).collect();
        let (l, _) = layout(1.0, &rows);
        assert_eq!(l.len(), MAX_ROWS);
        for pair in l.windows(2) {
            assert!(pair[0].buttons[0].1.bottom <= pair[1].name.top);
        }
    }

    /// A double-click on Cancel: the second click would land on the Retry that took its place.
    #[test]
    fn a_second_click_on_cancel_does_not_retry() {
        let wait = Duration::from_millis(500);
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.see(&[row_in("active")], t0, wait);
        let id = row_in("active").id;
        assert!(s.ready(id, t0), "the first click counts");
        let mut cancelled = row_in("failed");
        cancelled.state = State::Cancelled(CancelBy::User);
        s.see(&[cancelled.clone()], t0 + Duration::from_millis(5), wait);
        assert!(
            !s.ready(id, t0 + Duration::from_millis(100)),
            "double-click"
        );
        s.see(&[cancelled], t0 + Duration::from_millis(400), wait);
        assert!(
            s.ready(id, t0 + Duration::from_millis(600)),
            "a later click counts"
        );
    }

    /// Many small files: rows come, finish and go all the time, and the others' buttons must keep working.
    #[test]
    fn another_rows_change_leaves_this_rows_cancel_ready() {
        let wait = Duration::from_millis(500);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let row = |id, state| Row {
            id,
            ..row_in(state)
        };
        let mut s = Settle::default();
        s.see(&[row(1, "active"), row(2, "active")], t0, wait);
        s.see(&[row(1, "active"), row(2, "done")], at(5), wait);
        assert!(s.ready(1, at(10)), "file 1 did not change");
        assert!(!s.ready(2, at(10)), "file 2 did");
        s.see(&[row(1, "active"), row(3, "active")], at(600), wait);
        assert!(s.ready(1, at(610)));
        assert!(!s.ready(3, at(610)), "its buttons just appeared");
    }

    /// A row that comes or goes moves others under the pointer: those wait, the ones that stay put do not.
    #[test]
    fn a_row_that_moved_ignores_a_click() {
        let wait = Duration::from_millis(500);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let row = |id| Row {
            id,
            ..row_in("active")
        };
        for (from_top, moved, still) in [(false, 1, 3), (true, 3, 1)] {
            let mut s = Settle {
                from_top,
                ..Settle::default()
            };
            s.see(&[row(1), row(2), row(3)], t0, wait);
            s.see(&[row(1), row(3)], at(5), wait);
            assert!(!s.ready(moved, at(10)), "{from_top}: {moved} moved");
            assert!(s.ready(still, at(10)), "{from_top}: {still} did not");
            assert!(s.ready(moved, at(600)));
        }
    }

    /// Dismiss takes its row away and the neighbour moves under the pointer.
    #[test]
    fn a_double_click_on_dismiss_does_not_hit_the_neighbour() {
        let wait = Duration::from_millis(500);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let row = |id| Row {
            id,
            ..row_in("done")
        };
        let mut s = Settle::default();
        s.see(&[row(1), row(2)], t0, wait);
        s.acted(1);
        s.see(&[row(2)], at(5), wait);
        assert!(!s.ready(2, at(100)));
        assert!(s.ready(2, at(600)));
    }

    #[test]
    fn a_tick_does_not_raise_the_card() {
        assert_eq!(stacking(true).0, Some(HWND_TOPMOST));
        assert!(!stacking(true).1.contains(SWP_NOZORDER));
        assert!(stacking(false).1.contains(SWP_NOZORDER));
        let card = rect(1000, 600, 1440, 800);
        let pill = rect(1100, 730, 1440, 800);
        assert_eq!(above_pill(card, Some(pill), 16), rect(1000, 514, 1440, 714));
        assert_eq!(above_pill(card, Some(rect(0, 0, 10, 10)), 16), card);
        assert_eq!(above_pill(card, None, 16), card);
    }
}

#[cfg(test)]
#[path = "transfer_window_ux.rs"]
mod transfer_window_ux;
