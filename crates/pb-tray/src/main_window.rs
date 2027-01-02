//! The Relay main window: Mica backdrop (opaque token surface when Mica is
//! unavailable), a custom title bar with the standard caption buttons, a
//! nav rail (Home, Timeline, Devices, Settings) and a content pane drawn by
//! `pages`. The Settings page's search box is a native edit (`search_box`)
//! shown only on that page. Size and position are remembered in the
//! settings. Everything
//! here runs on the UI thread (the tray's message loop), so the window's
//! state lives in thread-locals; a borrow is never held across a call that
//! can send messages back into `wndproc`.
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_SIZE_U},
                D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_PROPERTIES1,
                D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_PARAMETERS1,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{
                EnumDisplayMonitors, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
                ScreenToClient, UpdateWindow, ValidateRect, HDC, HMONITOR, MONITORINFO,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetDoubleClickTime, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
                TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, VK_DOWN, VK_END,
                VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetCursorPos,
                GetSystemMetrics, GetWindowPlacement, GetWindowRect, IsIconic, IsWindowVisible,
                IsZoomed, KillTimer, LoadCursorW, LoadIconW, PeekMessageW, PostMessageW,
                RegisterClassW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
                TranslateMessage, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, HTCLIENT, HTCLOSE,
                HTMAXBUTTON, HTMINBUTTON, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEWE, MINMAXINFO,
                MSG, NCCALCSIZE_PARAMS, PM_QS_INPUT, PM_REMOVE, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE,
                SC_RESTORE, SIZE_RESTORED, SM_CXDRAG, SM_CXFRAME, SM_CXPADDEDBORDER, SM_CYDRAG,
                SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE,
                SW_SHOW, SW_SHOWMAXIMIZED, WINDOWPLACEMENT, WM_ACTIVATE, WM_CAPTURECHANGED,
                WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND,
                WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE,
                WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
                WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_SYSCOMMAND,
                WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WPF_RESTORETOMAXIMIZED, WS_CLIPCHILDREN,
                WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
            },
        },
    },
};

use crate::{
    app_name::APP_NAME,
    core::{Log, SharedSettings},
    d2d::{self, Backdrop, Surface},
    ease::Anim,
    fluent::{self, rectf, round_rect, text, Align, Canvas, Font, RectF},
    focus,
    pages::{self, settings, timeline, Hit, Model},
    search_box::{self, SearchBox},
    settings_rows::{self, Key},
    titlebar::{self, Caption},
    tokens::{motion, RADIUS, SPACE},
    widgets::{
        self,
        scrollbar::{self, Bar, Look, Part},
        Scroll,
    },
};

const CLASS: PCWSTR = w!("PhoneBridgeMain");
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Default and minimum window sizes, nav rail width, in logical px.
const DEFAULT_W: f32 = 1000.0;
const DEFAULT_H: f32 = 700.0;
const MIN_W: f32 = 640.0;
const MIN_H: f32 = 480.0;
const RAIL_W: f32 = 80.0;
/// The Relay side bar folded to icons, which stay where they stand in the open one.
const FOLD_W: f32 = 64.0;
/// The Relay side bar names its pages beside the icons from the window width where the page still holds two columns
/// next to it: `MARGIN` left and right of the bar and right of the page.
/// Its narrowest open width, and the one it starts with; dragging its edge widens it (`settings::SIDE_WIDTHS`).
const SIDE_W: f32 = 200.0;
/// A phone's row needs `widgets::SIDE_OPEN`, and this is that plus the bar's insets.
const SIDE_NARROW: f32 = 184.0;
const MARGIN: f32 = SPACE[2];
/// By the narrowest open width: dragging the bar wider takes room from the page, it never folds the bar.
const SIDE_FROM: f32 = 3.0 * MARGIN + SIDE_W + PAGE_BESIDE;
/// The narrowest page the named side bar stands beside (logical px).
const PAGE_BESIDE: f32 = 752.0;
/// One-shot: the undo time of a History delete is over.
const UNDO_TIMER: usize = 1;
/// Says History's "10 min ago" again while that page is on screen.
const AGO_TIMER: usize = 0x7101;
/// Focus ids: nav items are 1..=5, the Settings search box `SEARCH_FOCUS`,
/// page hits `HIT_BASE + id`.
const HIT_BASE: u32 = 100;
const SEARCH_FOCUS: u32 = 6;
const FOLD_FOCUS: u32 = 7;
const UNDO_FOCUS: u32 = 8;
/// Screen-reader ids of Minimise, Maximise and Close, in that order from this one.
const CAPTION_FOCUS: u32 = 9;
/// The "three lines" menu glyph of Segoe Fluent Icons.
const FOLD_GLYPH: char = '\u{E700}';
/// A saved rect must show this much of its caption strip on one monitor.
const MIN_VISIBLE_W: i32 = 64;
const MIN_VISIBLE_H: i32 = 20;
const CAPTION_STRIP: i32 = 40;
/// Control id of the Settings search box.
const ID_SEARCH: u16 = 1;

/// A saved window rectangle: x, y, width, height in screen pixels.
pub type SavedRect = (i32, i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Devices,
    Transfers,
    Timeline,
    Settings,
}

impl Page {
    /// Nav rail order.
    pub const ALL: [Page; 5] = [
        Page::Home,
        Page::Devices,
        Page::Transfers,
        Page::Timeline,
        Page::Settings,
    ];

    fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Devices => "Devices",
            Page::Transfers => "Transfers",
            Page::Timeline => "History",
            Page::Settings => "Settings",
        }
    }

    fn glyph(self) -> char {
        match self {
            Page::Home => '\u{E80F}',
            Page::Devices => '\u{E8EA}',
            Page::Transfers => '\u{E8AB}',
            Page::Timeline => '\u{E81C}',
            Page::Settings => '\u{E713}',
        }
    }
}

/// What the window needs from the tray: the log, the settings (for the
/// saved rect), a way to build the page model and a handler for page
/// actions other than switching pages (it must only post messages).
pub struct Host {
    pub log: Log,
    pub settings: SharedSettings,
    pub settings_path: PathBuf,
    pub model: Box<dyn Fn() -> Model + Send + Sync>,
    pub act: Box<dyn Fn(pages::Action) + Send + Sync>,
    /// Asks which paired devices still answer as themselves (debounced by
    /// the tray); called when the window enters Settings or Devices.
    pub check_peers: Box<dyn Fn() + Send + Sync>,
}

static HOST: OnceLock<Host> = OnceLock::new();
/// The first paint is logged once per process.
static FIRST_PAINT: AtomicBool = AtomicBool::new(false);

/// Called once by the tray before anything opens the window.
pub fn init(host: Host) {
    let _ = HOST.set(host);
}

/// Something the pointer or keyboard can act on in the client area.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// The side bar's fold button.
    Fold,
    Nav(Page),
    Hit(u32),
    /// The undo bar's button.
    Undo,
}

fn focus_id(t: Target) -> u32 {
    match t {
        Target::Nav(p) => p.index() as u32 + 1,
        Target::Fold => FOLD_FOCUS,
        Target::Hit(id) => HIT_BASE + id,
        Target::Undo => UNDO_FOCUS,
    }
}

fn target_of(id: u32) -> Option<Target> {
    match id {
        1..=5 => Some(Target::Nav(Page::ALL[id as usize - 1])),
        FOLD_FOCUS => Some(Target::Fold),
        UNDO_FOCUS => Some(Target::Undo),
        n if n >= HIT_BASE => Some(Target::Hit(n - HIT_BASE)),
        _ => None,
    }
}

/// Whether `t` is a control that takes no click and no Tab (it says why in its hint).
fn is_off(page: Page, hits: &[Hit], m: &pages::Model, t: Target) -> bool {
    let Target::Hit(id) = t else { return false };
    hits.iter()
        .find(|h| h.id == id)
        .and_then(|h| pages::describe(page, h, m))
        .is_some_and(|d| d.off.is_some())
}

/// What a click on the page's control `t` does now.
fn does(page: Page, hits: &[Hit], m: &pages::Model, t: Target) -> Option<pages::Action> {
    let Target::Hit(id) = t else { return None };
    let hit = hits.iter().find(|h| h.id == id)?;
    pages::click(page, hit, m)
}

/// The hits the keyboard can reach: all but the ones that are off.
fn usable(page: Page, mut hits: Vec<Hit>, m: &pages::Model) -> Vec<Hit> {
    hits.retain(|h| pages::describe(page, h, m).is_none_or(|d| d.off.is_none()));
    hits
}

/// Tab order: the nav rail, the search box (Settings), then the page's hits
/// in layout order.
fn focus_order(nav: &[Page], hits: &[Hit], search: bool) -> Vec<u32> {
    nav.iter()
        .map(|&p| focus_id(Target::Nav(p)))
        .chain(search.then_some(SEARCH_FOCUS))
        .chain(hits.iter().map(|h| focus_id(Target::Hit(h.id))))
        .collect()
}

/// Where Tab (Shift+Tab when `back`) goes from the focus ring `focus`, or
/// from the search box when the keys are in it (`in_search`).
fn tab(order: &[u32], focus: Option<u32>, in_search: bool, back: bool) -> Option<u32> {
    let from = if in_search { Some(SEARCH_FOCUS) } else { focus };
    focus::next(order, from, back)
}

/// The window's regions in client pixels.
struct Frame {
    cap: Caption,
    page: Page,
    /// Relay's list pages: the glass bar with the title and the page's buttons. It stays while the rows pass under it.
    head: Option<RectF>,
    /// What a page shows through.
    pane: RectF,
    /// The pane minus its padding: what a page lays out into.
    content: RectF,
    nav: Vec<(RectF, Page)>,
    /// The Relay side bar, and with words in it the devices block above its pages.
    bar: Option<RectF>,
    side: Option<RectF>,
    /// The side bar's fold button.
    fold: Option<RectF>,
}

/// What the person chose for the Relay side bar.
/// A thing on its way somewhere after a change.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    /// A switch of this setting, its knob crossing.
    Knob(Key),
    /// A switch of the app list, by place.
    App(usize),
    /// The side bar's mark, on its way from where it was drawn.
    Mark(RectF),
    /// The Settings mark, on its way from this place in the list, and the new page's rows coming in.
    Sub(f32),
    /// A list's rows, on their way from where they stood. `back`: to where a glide still running set off from.
    List { back: bool },
    /// The undo bar coming up, or going down again with the count it last showed.
    Undo { count: usize, leaving: bool },
}

impl Motion {
    /// Whether starting `self` ends `other`: there is one mark of each kind, and one knob per switch.
    fn turns_back(&self, running: &Motion) -> bool {
        match (self, running) {
            // A switch is only ever moved by being turned the other way, and a list is told apart by `cross`.
            (Motion::Knob(_) | Motion::App(_), _) => self.replaces(running),
            (Motion::Undo { leaving: a, .. }, Motion::Undo { leaving: b, .. }) => a != b,
            (Motion::List { back: true }, Motion::List { .. }) => true,
            _ => false,
        }
    }

    fn replaces(&self, other: &Motion) -> bool {
        match (self, other) {
            (Motion::Knob(a), Motion::Knob(b)) => a == b,
            (Motion::App(a), Motion::App(b)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// Sets `what` moving; under reduced motion it is simply there.
fn start_moving(moving: &mut Vec<(Motion, Anim)>, what: Motion, reduced: bool, now: Instant) {
    // Something turned back on its way goes back from where it has got to.
    let from = moving
        .iter()
        .find(|m| what.turns_back(&m.0))
        .map_or(0.0, |m| 1.0 - m.1.value(now));
    moving.retain(|m| !what.replaces(&m.0));
    let a = Anim::new_with(reduced, from, 1.0, now, motion::NORMAL_MS);
    if a.running(now) {
        moving.push((what, a));
    }
}

/// What the Settings page needs of the things on their way.
fn settings_motion(moving: &[(Motion, f32)]) -> settings::Moving {
    let mut out = settings::Moving::default();
    for &(what, t) in moving {
        match what {
            Motion::Knob(k) => out.knobs.push((k, t)),
            Motion::App(i) => out.apps.push((i, t)),
            Motion::Sub(from) => out.from = Some((from, t)),
            Motion::Mark(_) | Motion::List { .. } | Motion::Undo { .. } => {}
        }
    }
    out
}

/// Where the side bar marks `page`: its row, or for a phone's conversation in Relay's bar that phone's.
fn page_mark(f: &Frame, page: Page, s: f32, model: &Model) -> Option<RectF> {
    f.nav.iter().find(|n| n.1 == page).map(|n| n.0).or_else(|| {
        let block = f.side.filter(|_| page == Page::Home)?;
        pages::combined::here_mark(block, s, &model.devices)
    })
}

/// What the side bar's mark stands for: the page shown and, on a phone's conversation, which phone.
type MarkAt = (Page, usize);

/// Where the side bar's mark is drawn this frame: at `to`, or on its way there from wherever it was drawn last, so
/// that another click while it glides does not make it jump.
fn follow_mark(
    shown: &mut Option<(MarkAt, RectF)>,
    moving: &mut Vec<(Motion, Anim)>,
    at: MarkAt,
    to: Option<RectF>,
    reduced: bool,
    now: Instant,
) -> Option<RectF> {
    let gliding = |m: &(Motion, Anim)| matches!(m.0, Motion::Mark(_));
    let Some(to) = to else {
        *shown = None;
        moving.retain(|m| !gliding(m));
        return None;
    };
    if let Some((was, drawn)) = *shown {
        if was != at {
            start_moving(moving, Motion::Mark(drawn), reduced, now);
        }
    }
    let here = moving
        .iter()
        .find_map(|(m, a)| match m {
            Motion::Mark(from) => Some(settings::between(*from, to, a.value(now))),
            _ => None,
        })
        .unwrap_or(to);
    *shown = Some((at, here));
    Some(here)
}

/// The switches flipped since the Settings rows were last built. They are built only while that page shows, so
/// the first set after arriving has nothing to be compared with.
fn flips(
    live: &mut bool,
    showing: bool,
    old: &settings_rows::Model,
    new: &settings_rows::Model,
) -> Vec<Motion> {
    let out = if *live && showing {
        flipped(old, new)
    } else {
        Vec::new()
    };
    *live = showing;
    out
}

/// Whether the list `now` shows is the one `was` set off from: a day closed and opened again, say.
fn returns_to(was: &pages::Was, now: &pages::Model) -> bool {
    let history = was.timeline.as_deref();
    let files = was.transfers.as_deref();
    history.is_some_and(|h| h.items == now.timeline.items)
        || files.is_some_and(|f| f.keys() == now.transfers.keys())
}

/// Sets the undo bar coming or going when it appears or leaves; a second delete while it shows moves nothing.
fn follow_undo(
    was: &mut usize,
    moving: &mut Vec<(Motion, Anim)>,
    count: usize,
    reduced: bool,
    now: Instant,
) {
    if (*was == 0) != (count == 0) {
        let leaving = count == 0;
        let count = count.max(*was);
        start_moving(moving, Motion::Undo { count, leaving }, reduced, now);
    }
    *was = count;
}

/// History as it is shown now and how far it is scrolled, to be taken before a change that moves its rows.
fn history_now(st: &State) -> (std::sync::Arc<timeline::TimelineModel>, f32) {
    let offset = st.scroll[Page::Timeline.index()].offset;
    (st.model.timeline.clone(), offset)
}

/// Sets History's rows gliding from where they stood `before` the change.
fn cross_history(hwnd: HWND, before: Option<(std::sync::Arc<timeline::TimelineModel>, f32)>) {
    with(hwnd, |st| {
        if let Some((list, offset)) = before {
            cross(
                st,
                pages::Was {
                    timeline: Some(list),
                    transfers: None,
                    shift: st.scroll[Page::Timeline.index()].offset - offset,
                    t: 0.0,
                },
            );
        }
    });
    sync_timer(hwnd);
}

fn cross(st: &mut State, was: pages::Was) {
    let reduced = fluent::reduced_motion();
    let back = st
        .was
        .as_ref()
        .is_some_and(|prev| returns_to(prev, &st.model));
    start_moving(
        &mut st.moving,
        Motion::List { back },
        reduced,
        Instant::now(),
    );
    st.was = Some(was);
}

/// The switches that differ between two sets of settings.
fn flipped(old: &settings_rows::Model, new: &settings_rows::Model) -> Vec<Motion> {
    let mut out: Vec<Motion> = Key::SWITCHES
        .iter()
        .filter(|k| old.get(**k) != new.get(**k))
        .map(|k| Motion::Knob(*k))
        .collect();
    // Apps are matched by name: a list that was reordered has not been switched.
    for (i, (name, on)) in new.apps.iter().enumerate() {
        if old.apps.iter().any(|(n, was)| n == name && was != on) {
            out.push(Motion::App(i));
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SideBar {
    /// Folded to icons.
    folded: bool,
    /// Opened in a window too narrow for the usual choice: the page moves aside and it opens slimmer.
    over: bool,
    /// The bar's width (logical px) while it slides between folded and open.
    width: Option<f32>,
    /// The open width the person dragged it to; 0 before they did.
    wide: f32,
}

impl SideBar {
    fn open_width(&self) -> f32 {
        self.wide.max(SIDE_W)
    }
}

/// `phones`: how many are paired. The Relay side bar lists them above the pages, so whoever draws, clicks or reads the
/// window has to say.
#[cfg(test)]
fn frame_for(look: crate::look::Look, w: f32, h: f32, s: f32, phones: usize) -> Frame {
    frame_with(look, w, h, s, phones, SideBar::default(), Page::Home)
}

fn frame_with(
    look: crate::look::Look,
    w: f32,
    h: f32,
    s: f32,
    phones: usize,
    side: SideBar,
    page: Page,
) -> Frame {
    let cap = titlebar::layout(w, s);
    if look == crate::look::Look::Relay {
        let mut f = relay_frame(cap, w, h, s, phones, side);
        f.page = page;
        if page != Page::Home {
            // Home has a head of its own. The rows run on to the window's edges, so the scroll bar stands beside them.
            let head = rectf(
                f.pane.left,
                f.pane.top,
                f.pane.right,
                f.pane.top + widgets::HEAD_H * s,
            );
            f.head = Some(head);
            f.content = rectf(head.left, head.bottom, head.right, h.max(head.bottom));
            f.pane = rectf(head.left, head.bottom, w.max(head.left), f.content.bottom);
        }
        return f;
    }
    let top = cap.close.bottom;
    let rail = rectf(0.0, top, RAIL_W * s, h);
    let pane = rectf(rail.right, top, w.max(rail.right), h.max(top));
    let pad = SPACE[4] * s;
    let content = rectf(
        pane.left + pad,
        pane.top + pad,
        (pane.right - pad).max(pane.left + pad),
        (pane.bottom - pad).max(pane.top + pad),
    );
    let labels = Page::ALL.map(Page::label);
    let nav = widgets::nav_rail(rail, s, &labels, 0)
        .into_iter()
        .map(|(r, i)| (r, Page::ALL[i]))
        .collect();
    Frame {
        cap,
        page,
        head: None,
        pane,
        content,
        nav,
        bar: None,
        side: None,
        fold: None,
    }
}

/// Home's page in either look, for tests that measure it.
#[cfg(test)]
pub fn home_page(look: crate::look::Look, w: f32, h: f32, s: f32) -> RectF {
    frame_for(look, w * s, h * s, s, 1).content
}

/// The same for a list page: its head, its content and what it shows through.
#[cfg(test)]
pub fn relay_list(w: f32, h: f32, s: f32) -> (RectF, RectF, RectF) {
    let (look, side) = (crate::look::Look::Relay, SideBar::default());
    let f = frame_with(look, w * s, h * s, s, 1, side, Page::Timeline);
    (f.head.expect("a head"), f.content, f.pane)
}

/// The pages the Relay side bar lists. With a phone paired its row is the way to Home, and Home's own button the
/// way to Devices, so neither is listed twice.
fn bar_pages(phones: usize) -> &'static [Page] {
    if phones == 0 {
        &[Page::Home, Page::Transfers, Page::Timeline, Page::Settings]
    } else {
        &[Page::Transfers, Page::Timeline, Page::Settings]
    }
}

/// The Relay frame: the side bar and the page are two panes with one margin around and between them, so they start and
/// end on the same lines. Every page has its own padding inside its pane.
fn relay_frame(cap: Caption, w: f32, h: f32, s: f32, phones: usize, chosen: SideBar) -> Frame {
    let (margin, inset, gap) = (MARGIN * s, SPACE[1] * s, SPACE[0] * s);
    // Open where the page keeps two columns; else folded, and opened on request.
    let fits = w >= SIDE_FROM * s;
    let open = if fits { !chosen.folded } else { chosen.over };
    // In a narrow window it opens slimmer, so the page beside it keeps its room.
    let wide = if fits {
        chosen.open_width()
    } else {
        SIDE_NARROW
    };
    let settled = if open { wide } else { FOLD_W };
    let bar_w = (chosen.width.unwrap_or(settled) * s).round();
    let row = pages::combined::SIDE_ROW * s;
    let top = cap.close.bottom;
    let bottom = (h - margin).max(top);
    let bar = rectf(margin, top, margin + bar_w, bottom);
    // The page always stands beside the bar, also in a narrow window.
    let left = bar.right + margin;
    let pane = rectf(left, top, (w - margin).max(left), bottom);
    let (l, r) = (bar.left + inset, bar.right - inset);
    // The fold button, the phones with Pair a phone and a rule, then the pages; Settings sits at the foot.
    // As wide as it is tall, round the menu glyph, which stands where every row's icon does (24 px in).
    let fold = rectf(
        l + 6.0 * s,
        // Centred on Home's head, which is one bar high (64) from the same top line.
        bar.top + 14.0 * s,
        l + 6.0 * s + row,
        bar.top + 14.0 * s + row,
    );
    let top_of_phones = fold.bottom + gap;
    let side = rectf(
        l,
        top_of_phones,
        r,
        top_of_phones + pages::combined::side_height(phones) * s,
    );
    let first = side.bottom + inset;
    let pages = bar_pages(phones);
    let foot = pages.len() - 1;
    let nav = pages
        .iter()
        .enumerate()
        .map(|(k, &page)| {
            let y = if k == foot {
                bar.bottom - inset - row
            } else {
                first + k as f32 * (row + gap)
            };
            (rectf(l, y, r, y + row), page)
        })
        .collect();
    Frame {
        cap,
        page: Page::Home,
        head: None,
        pane,
        content: pane,
        nav,
        bar: Some(bar),
        side: Some(side),
        fold: Some(fold),
    }
}

impl Frame {
    /// Top and length of the scroll bar's track: along the content, or on a pane with round corners between them.
    fn track(&self, s: f32) -> (f32, f32) {
        let clear = if self.bar.is_some() {
            RADIUS[3] * s
        } else {
            0.0
        };
        let (top, bottom) = (self.content.top + clear, self.content.bottom - clear);
        (top, (bottom - top).max(0.0))
    }
}

impl Frame {
    /// Whether (x, y) is on the page or on its head.
    fn on_page(&self, x: f32, y: f32) -> bool {
        within(&self.pane, x, y) || self.on_head(x, y)
    }

    fn on_head(&self, x: f32, y: f32) -> bool {
        self.head.is_some_and(|r| within(&r, x, y))
    }
}

/// Whether (x, y) is on the edge that drags the open side bar wider: the gap between it and the page.
fn on_side_edge(f: &Frame, side: SideBar, s: f32, x: f32, y: f32) -> bool {
    f.bar.is_some_and(|r| {
        !side.folded
            && r.right - r.left > FOLD_W * s + 1.0
            && x >= r.right - SPACE[0] * s
            && x < r.right + MARGIN * s
            && y >= r.top
            && y < r.bottom
    })
}

fn within(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn fold_name(f: &Frame) -> &'static str {
    if folded(f) {
        "Open side bar"
    } else {
        "Fold side bar"
    }
}

/// The Relay side bar shows icons only, so every control in it wants its name in a tooltip.
fn folded(f: &Frame) -> bool {
    // Folded, a row is not much wider than it is tall.
    f.fold
        .zip(f.side)
        .is_some_and(|(button, rows)| rows.right - rows.left < 2.0 * (button.bottom - button.top))
}

/// Changes what is chosen for the Relay side bar, and lets the bar slide to the width that gives it in a window of
/// `w` by `h`. Under reduced motion it is there at once.
fn slide_side(st: &mut State, w: f32, h: f32, change: impl FnOnce(&mut SideBar)) {
    let width = |st: &State| st.frame(w, h).bar.map(|b| (b.right - b.left) / st.scale);
    let from = width(st);
    change(&mut st.side);
    st.side.width = None;
    let to = width(st);
    st.slide = None;
    if let (Some(from), Some(to)) = (from, to) {
        let now = Instant::now();
        let slide = Anim::new(from, to, now, motion::NORMAL_MS);
        if (from - to).abs() > 0.5 && slide.running(now) {
            st.side.width = Some(from);
            st.slide = Some(slide);
        }
    }
}

/// What a click at (x, y) lands on: a nav item or a page hit. Nothing under the search field (`search`)
/// takes it: the field is on top (COMPONENTS C4.5).
fn target_at(f: &Frame, hits: &[Hit], search: Option<RectF>, x: f32, y: f32) -> Option<Target> {
    if f.fold.is_some_and(|r| within(&r, x, y)) {
        return Some(Target::Fold);
    }
    if let Some((_, p)) = f.nav.iter().find(|(r, _)| within(r, x, y)) {
        return Some(Target::Nav(*p));
    }
    let on_side = f.side.is_some_and(|r| within(&r, x, y));
    if !(f.on_page(x, y) || on_side) || search.is_some_and(|r| within(&r, x, y)) {
        return None;
    }
    // Rows go on under the head, where only its own buttons take a click.
    let mine = |h: &&Hit| f.head.is_none() || pages::on_head(f.page, h.id) == f.on_head(x, y);
    hits.iter()
        .filter(mine)
        .find(|h| within(&h.r, x, y))
        .map(|h| Target::Hit(h.id))
}

/// Where the search field is, if the page shows one: on Settings fixed above the rows; on History in
/// the title row, which scrolls with the page in the Native look (COMPONENTS C4.5). `tsearch`: History
/// has rows or a query.
fn search_frame(page: Page, f: &Frame, s: f32, sc: &Scroll, tsearch: bool) -> Option<RectF> {
    let relay = f.bar.is_some();
    match page {
        Page::Settings => Some(settings::search_rect(f.content, f.pane, s, relay)),
        Page::Timeline if tsearch => {
            let line = widgets::title_line(scrolled(f.content, s, sc), f.pane, s, relay);
            Some(timeline::search_rect(line, s, relay))
        }
        _ => None,
    }
}

/// Whether History shows its search field: it has rows, or a query hides them all.
fn tsearch_of(st: &State) -> bool {
    st.page == Page::Timeline && (!st.tl_base.groups.is_empty() || !st.tquery.is_empty())
}

/// The field's frame on the current page, if any: a search, or on Home the message being typed.
fn search_now(st: &State, f: &Frame) -> Option<RectF> {
    if st.page == Page::Home {
        let home = &st.model.home;
        return pages::combined::field(f.content, st.scale, home);
    }
    if st.page == Page::Devices {
        let k = RENAME.with(|n| n.borrow().as_ref().map(|(k, _)| *k))?;
        let r = scrolled(f.content, st.scale, &st.scroll[st.page.index()]);
        return pages::devices::field(r, st.scale, &st.model.devices, k);
    }
    // Under the page's head with the rows, which pass under it together.
    if st.page == Page::Transfers {
        let r = scrolled(f.content, st.scale, &st.scroll[st.page.index()]);
        let m = &st.model.transfers;
        return pages::transfers::search_rect(r, view_of(st.page, f), st.scale, m);
    }
    search_frame(
        st.page,
        f,
        st.scale,
        &st.scroll[st.page.index()],
        tsearch_of(st),
    )
}

/// The page's full content rect, moved up by the scroll offset (logical px).
fn scrolled(content: RectF, s: f32, sc: &Scroll) -> RectF {
    let off = sc.offset * s;
    let h = (sc.content * s).max(content.bottom - content.top);
    rectf(
        content.left,
        content.top - off,
        content.right,
        content.top - off + h,
    )
}

/// The saved rect if its caption strip is visible enough on some monitor
/// (`monitors` are work areas) to be grabbed; otherwise None (the monitor
/// was unplugged or the layout changed), and the window opens centred.
pub fn restore_rect(saved: Option<SavedRect>, monitors: &[RECT]) -> Option<SavedRect> {
    let (x, y, w, h) = saved?;
    // A crafted or corrupt value whose far edge does not fit an i32: ignored.
    if w <= 0 || h <= 0 || x.checked_add(w).is_none() || y.checked_add(h).is_none() {
        return None;
    }
    // In i64: a monitor edge minus a far-off strip edge can overflow i32.
    let wide = |v: i32| i64::from(v);
    let strip = (
        wide(x),
        wide(y),
        wide(x) + wide(w),
        wide(y) + wide(h.min(CAPTION_STRIP)),
    );
    let visible = monitors.iter().any(|m| {
        let iw = strip.2.min(wide(m.right)) - strip.0.max(wide(m.left));
        let ih = strip.3.min(wide(m.bottom)) - strip.1.max(wide(m.top));
        iw >= wide(MIN_VISIBLE_W) && ih >= wide(MIN_VISIBLE_H)
    });
    visible.then_some((x, y, w, h))
}

/// How the window opens again: where it was, if its monitor is still there, and what it showed.
struct Comeback {
    rect: Option<SavedRect>,
    maximized: bool,
    page: Page,
    sub: settings::Page,
    open: bool,
}

/// The names in the settings file are the pages' own; one this build does not know is Home, or the first Settings page.
fn comes_back(s: &crate::settings::Settings, monitors: &[RECT]) -> Comeback {
    Comeback {
        rect: restore_rect(s.main_window_rect, monitors),
        maximized: s.window_maximized,
        page: Page::ALL
            .into_iter()
            .find(|p| format!("{p:?}") == s.last_page)
            .unwrap_or(Page::Home),
        sub: crate::settings_groups::pages()
            .into_iter()
            .map(|(p, _)| p)
            .find(|p| format!("{p:?}") == s.last_settings)
            .unwrap_or(settings::Page::Devices),
        open: s.settings_open,
    }
}

/// Ctrl+V sends the clipboard from the two pages whose job is sending (Home, Transfers); never from a page with
/// a text field, never while the search box has the keyboard, and once per press.
fn paste_sends(page: Page, ctrl: bool, vk: u16, search_focused: bool, repeat: bool) -> bool {
    const V: u16 = 0x56;
    ctrl && vk == V && !search_focused && !repeat && matches!(page, Page::Home | Page::Transfers)
}

/// WM_KEYDOWN's lParam bit 30: the key was already down (auto-repeat).
pub fn is_key_repeat(lparam: isize) -> bool {
    lparam & (1 << 30) != 0
}

/// WM_DPICHANGED: the rect Windows suggests and the new scale.
pub fn on_dpi(suggested: RECT, dpi: u32) -> (RECT, f32) {
    (suggested, dpi.max(96) as f32 / 96.0)
}

/// The smallest window size at scale `s`, so the caption never collapses.
fn min_size(s: f32) -> (i32, i32) {
    ((MIN_W * s).round() as i32, (MIN_H * s).round() as i32)
}

/// The main window's scale: its text grows while the window still holds the narrowest layout.
fn main_scale(hwnd: HWND) -> f32 {
    let (w, h) = client_size(hwnd);
    fluent::zoomed(
        fluent::dpi_scale(hwnd),
        fluent::text_scale(),
        (MIN_W, MIN_H),
        (w, h),
    )
}

/// The window's size or Windows' text size changed: take the scale that goes with them.
fn rescale(hwnd: HWND) {
    let s = main_scale(hwnd);
    with(hwnd, |st| st.scale = s);
}

/// Windows' text size changed while the window is open. UI thread only.
pub fn text_scale_changed() {
    let Some(hwnd) = current() else {
        return;
    };
    rescale(hwnd);
    fit_scroll(hwnd);
    sync_search(hwnd);
    repaint(hwnd);
}

struct State {
    /// The page change in flight.
    enter: Option<crate::ease::Enter>,
    side: SideBar,
    /// The side bar's fold or opening in flight, and how evenly its frames came, for the log.
    slide: Option<Anim>,
    slide_pace: crate::frame_clock::Pace,
    /// The smaller things on their way (switches, the selection mark), each from 0 to 1.
    moving: Vec<(Motion, Anim)>,
    /// The side bar's mark as last drawn.
    mark: Option<(MarkAt, RectF)>,
    /// The Settings rows held are of the page as it now shows, so a difference is a flip.
    rows_live: bool,
    /// The rows the undo bar last counted (0: it was not up).
    undo_was: usize,
    /// The list whose rows are gliding, as it stood.
    was: Option<pages::Was>,
    hwnd: isize,
    page: Page,
    model: Model,
    /// Current DPI scale (updated before WM_DPICHANGED resizes the window).
    scale: f32,
    active: bool,
    /// Caption button (`HT*`) under the pointer / held down.
    cap_hover: Option<u32>,
    cap_pressed: Option<u32>,
    nc_tracking: bool,
    tracking: bool,
    /// How strongly each control lights under the pointer: the one it is on rising, the ones it left fading.
    glow: Vec<(Target, Anim)>,
    /// Home's panel is open over the page.
    panel: bool,
    /// What the pressed control did when it was pressed: a list that moved under the pointer does not change it.
    pressed_does: Option<pages::Action>,
    pressed: Option<Target>,
    /// Keyboard focus (a focus id); shown as a ring, cleared by the mouse.
    focus: Option<u32>,
    scroll: [Scroll; 5],
    pace: crate::frame_clock::Pace,
    /// The pointer is over the scrollbar's hit area; its fade (0 = thin).
    bar_hover: bool,
    bar_fade: Anim,
    drag: Option<Drag>,
    /// Where the pointer is over the client area, for the hint.
    pointer: Option<(f32, f32)>,
    /// The hint follows the focus ring (Tab, arrows) until the pointer moves.
    keys_hint: bool,
    /// The wheel moved the page under the pointer: it points at nothing for the hint until it moves.
    wheeled: bool,
    /// The clickable thing under the pointer (hover fill, hand cursor).
    hover: Option<Target>,
    /// What the Timeline model was built from (the host's, every day on its
    /// first-view rule); the window applies the user's open / closed days.
    tl_base: Arc<timeline::TimelineModel>,
    /// The Timeline search text, rows deleted but still undoable, and that
    /// undo window.
    tquery: String,
    /// The Transfers search text.
    xquery: String,
    /// The kind of row History is narrowed to.
    tfilter: pages::timeline::Filter,
    /// The ticked History rows, and where a Shift+click starts in each list.
    sel: Vec<u32>,
    anchor: Option<u32>,
    anchor_transfer: Option<pages::transfers::SelKey>,
    /// The page Alt+Left goes back to.
    came_from: Option<Page>,
    /// A file the button went down on, and where: a drag once the pointer has gone far enough.
    drag_file: Option<(String, (i32, i32))>,
    undo_transfers: bool,
    hidden: std::collections::HashSet<u32>,
    undo: Option<Undo>,
    /// The last restored (not maximized or minimized) window rect.
    normal: Option<SavedRect>,
    opened: Instant,
    timing: Timing,
    /// The Settings page picked in its second column, and the search text.
    sub: settings::Page,
    query: String,
    search_focused: bool,
    /// The History row whose menu is open: its choice acts on this row, if it is still there.
    menu_row: Option<u32>,
    /// What the entries of the open phone or transfer menu do.
    menu_acts: Vec<Vec<pages::Action>>,
    /// The search field had the focus when the window last went inactive.
    field_focus_saved: bool,
    /// The last press in the search field (when and where), to tell a double click.
    box_click: Option<(Instant, f32, f32)>,
    /// The page last entered (`note_page`).
    entered: Option<Page>,
}

/// Rows removed from the list that can still come back: the host deletes
/// them for good at `due`, or when the window closes.
struct Undo {
    /// How many rows the bar stands for (they are already out of their list).
    count: usize,
    /// The rows came off Transfers, not out of History.
    transfers: bool,
}

/// How long a Timeline delete can be undone.
const UNDO_FOR: Duration = Duration::from_secs(8);

/// A press on the scrollbar, until the button comes up.
#[derive(Clone, Copy, Debug)]
enum Drag {
    /// The thumb, grabbed at pointer `grab_y` when the offset was `start`.
    Thumb { grab_y: f32, start: f32 },
    /// The track held down: pages toward `y` at `next`, then repeatedly.
    Track { y: f32, next: Instant },
    /// A press in the search field's text: the selection follows the pointer.
    Select,
    /// The side bar's edge is held: its width follows the pointer.
    Side,
}

impl State {
    /// A window just made, before anything has happened to it.
    fn new(
        hwnd: HWND,
        page: Page,
        mut model: Model,
        tl_base: Arc<timeline::TimelineModel>,
        rect: SavedRect,
        opened: Instant,
        timing: Timing,
    ) -> State {
        let now = Instant::now();
        // A narrow window starts on the list of Settings pages.
        model.settings.open = false;
        State {
            enter: None,
            slide: None,
            slide_pace: Default::default(),
            moving: Vec::new(),
            mark: None,
            rows_live: false,
            undo_was: 0,
            was: None,
            panel: false,
            pressed_does: None,
            side: SideBar {
                folded: HOST
                    .get()
                    .and_then(|h| h.settings.lock().ok().map(|s| s.side_folded))
                    .unwrap_or(false),
                over: false,
                width: None,
                wide: HOST
                    .get()
                    .and_then(|h| h.settings.lock().ok().map(|s| s.side_width as f32))
                    .unwrap_or(0.0),
            },
            hwnd: hwnd.0 as isize,
            page,
            model,
            scale: main_scale(hwnd),
            active: true,
            cap_hover: None,
            cap_pressed: None,
            nc_tracking: false,
            tracking: false,
            pointer: None,
            keys_hint: false,
            wheeled: false,
            hover: None,
            glow: Vec::new(),
            pressed: None,
            focus: None,
            scroll: std::array::from_fn(|_| Scroll::new(0.0, 0.0)),
            pace: Default::default(),
            bar_hover: false,
            bar_fade: Anim::new(0.0, 0.0, now, 0),
            drag: None,
            tl_base,
            tquery: String::new(),
            xquery: String::new(),
            tfilter: Default::default(),
            sel: Vec::new(),
            anchor: None,
            anchor_transfer: None,
            came_from: None,
            drag_file: None,
            undo_transfers: false,
            hidden: Default::default(),
            undo: None,
            normal: Some(rect),
            opened,
            timing,
            sub: settings::Page::Devices,
            query: String::new(),
            search_focused: false,
            menu_row: None,
            menu_acts: Vec::new(),
            field_focus_saved: false,
            box_click: None,
            entered: None,
        }
    }

    /// The scroll bar's thumb or track is held (not a text selection in the search field).
    fn bar_drag(&self) -> bool {
        matches!(self.drag, Some(Drag::Thumb { .. } | Drag::Track { .. }))
    }

    /// The page or a control on it is on its way somewhere: no hint is worked out for these frames.
    fn in_motion(&self, now: Instant) -> bool {
        self.bar_drag()
            || self.enter.is_some_and(|e| e.running(now))
            || self.slide.is_some()
            || !self.moving.is_empty()
            || self.scroll.iter().any(Scroll::animating)
    }

    fn animating(&self, now: Instant) -> bool {
        self.glow.iter().any(|g| g.1.running(now))
            || self.bar_fade.running(now)
            || self.enter.is_some_and(|e| e.running(now))
            // Until the frame that ends it, which puts the bar at its settled width.
            || self.slide.is_some()
            || !self.moving.is_empty()
            || matches!(self.drag, Some(Drag::Track { .. }))
            || self.scroll.iter().any(Scroll::animating)
    }

    /// The current page's scrollbar for a frame `f`; its offset is where
    /// the scroll is heading, so a held track click pages from there.
    /// The window's regions for a client area of `w` by `h` pixels.
    fn frame(&self, w: f32, h: f32) -> Frame {
        let phones = self.model.devices.devices.len();
        frame_with(
            fluent::look(),
            w,
            h,
            self.scale,
            phones,
            self.side,
            self.page,
        )
    }

    fn bar(&self, f: &Frame) -> Bar {
        let sc = &self.scroll[self.page.index()];
        let (top, len) = track_of(f, self.scale, self.page, &self.model);
        Bar {
            content: sc.content,
            view: sc.view,
            offset: sc.target(),
            top,
            len,
            s: self.scale,
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The Direct2D surface, apart from `STATE` so painting never needs both
    /// borrowed (COM objects stay on the UI thread).
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
    /// The Settings search box, apart from `STATE` because its calls send
    /// notifications back into `wndproc`: only `borrow()` it around a call.
    static SEARCH: RefCell<Option<SearchBox>> = const { RefCell::new(None) };
    // The message being typed; it outlives the window, as a draft does.
    static DRAFT: RefCell<String> = const { RefCell::new(String::new()) };
    /// The phone being renamed on its page, and what is typed so far.
    static RENAME: RefCell<Option<(usize, String)>> = const { RefCell::new(None) };
}

// Start and end of every frame drawn on this thread, for `smooth_run`.
#[cfg(test)]
thread_local! {
    static PAINTS: RefCell<Vec<(Instant, Instant, f32)>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` on the search box, if there is one. `f` may send messages to
/// the window (the box is only borrowed shared).
fn with_search<R>(f: impl FnOnce(&SearchBox) -> R) -> Option<R> {
    SEARCH.with(|cell| cell.borrow().as_ref().map(f))
}

/// Runs `f` on the window's state if `hwnd` is the main window. `f` must not
/// call anything that sends messages to the window.
fn with<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut g = cell.borrow_mut();
        g.as_mut().filter(|st| st.hwnd == hwnd.0 as isize).map(f)
    })
}

fn current() -> Option<HWND> {
    STATE.with(|cell| cell.borrow().as_ref().map(|st| HWND(st.hwnd as *mut _)))
}

/// Says `words` to a screen reader.
pub fn announce(words: &str) {
    if let Some(h) = current() {
        crate::uia::announce(h, words);
    }
}

/// Draws the window again: something it reads outside its model changed.
pub fn invalidate() {
    if let Some(h) = current() {
        repaint(h);
    }
}

/// Relay leaves the screen: what the eye showed is hidden, and drawn so before Windows takes the window's picture.
fn hide_texts(hwnd: HWND) {
    if crate::kept::with(|k| k.hide()) {
        refresh();
        // SAFETY: paints our own window now.
        let _ = unsafe { windows::Win32::Graphics::Gdi::UpdateWindow(hwnd) };
    }
}

pub fn is_open() -> bool {
    current().is_some()
}

/// Whether someone can be looking at the window: a minimized one needs no ticking and no phone checks.
fn looked_at(open: bool, minimized: bool) -> bool {
    open && !minimized
}

/// The window is open and not minimized.
pub fn is_looked_at() -> bool {
    // SAFETY: a query on our own window.
    looked_at(
        is_open(),
        current().is_some_and(|h| unsafe { IsIconic(h) }.as_bool()),
    )
}

/// Whether the Settings page is showing (the tray builds its rows only then).
pub fn shows_settings() -> bool {
    STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .is_some_and(|g| g.as_ref().is_some_and(|st| st.page == Page::Settings))
    })
}

/// After the page may have changed: entering Settings or Devices asks for
/// a peer check, and Settings rebuilds the model (its rows are built only
/// while it shows). Call with no borrow of the state held.
/// Runs the time-ago timer only while History can be seen.
fn keep_time(hwnd: HWND) {
    // SAFETY: a plain query and a timer on our own window.
    let seen = with(hwnd, |st| st.page == Page::Timeline) == Some(true)
        && !unsafe { IsIconic(hwnd) }.as_bool();
    if !seen {
        // SAFETY: our own window's timer.
        let _ = unsafe { KillTimer(Some(hwnd), AGO_TIMER) };
        return;
    }
    let changed = with(hwnd, |st| {
        Arc::make_mut(&mut st.model.timeline).retime(crate::timeline::now_unix())
    });
    // SAFETY: our own window's timer.
    unsafe { SetTimer(Some(hwnd), AGO_TIMER, 30_000, None) };
    if changed == Some(true) {
        repaint(hwnd);
    }
}

fn note_page(hwnd: HWND) {
    keep_time(hwnd);
    let Some(Some(page)) = with(hwnd, |st| {
        (st.entered != Some(st.page)).then(|| {
            st.entered = Some(st.page);
            st.page
        })
    }) else {
        return;
    };
    crate::hint::close(hwnd);
    fit_scroll(hwnd);
    // Kept at once: a Relay that is stopped from outside still comes back here.
    save_rect(hwnd);
    // The new page is on its way in: ask for its frames.
    sync_timer(hwnd);
    // Someone looks at a phone's state: check it (at most every 30 s; ruling P3).
    if matches!(page, Page::Home | Page::Settings | Page::Devices) {
        if let Some(host) = HOST.get() {
            (host.check_peers)();
        }
    }
    if page == Page::Settings {
        refresh();
    }
}

/// Whether the window shows something that needs the camera status (the
/// Settings page on Camera, or a search that may list it): measuring it
/// costs a little.
pub fn wants_camera() -> bool {
    STATE.with(|cell| {
        cell.try_borrow().ok().is_some_and(|g| {
            g.as_ref().is_some_and(|st| {
                st.page == Page::Settings
                    && (st.sub == settings::Page::Camera || !st.query.trim().is_empty())
            })
        })
    })
}

/// Shows the search box where the Settings page wants it, or hides it on
/// the other pages. Call with no borrow of the state held.
fn sync_search(hwnd: HWND) {
    let (w, h) = client_size(hwnd);
    let Some(place) = with(hwnd, |st| {
        let f = st.frame(w, h);
        let r = search_now(st, &f)?;
        Some(match st.page {
            Page::Settings => (
                r,
                st.scale,
                st.query.clone(),
                "Search settings".to_owned(),
                false,
            ),
            Page::Home => {
                let name = st.model.home.phone.as_ref().map_or("", |p| p.name.as_str());
                let draft = DRAFT.with(|d| d.borrow().clone());
                (r, st.scale, draft, format!("Message {name}"), true)
            }
            Page::Devices => (
                r,
                st.scale,
                RENAME.with(|n| {
                    n.borrow()
                        .as_ref()
                        .map_or_else(String::new, |n| n.1.clone())
                }),
                "Name for this phone".to_owned(),
                // A name takes Enter like a message and keeps what is typed on Esc.
                true,
            ),
            Page::Transfers => (
                r,
                st.scale,
                st.xquery.clone(),
                "Search transfers".to_owned(),
                false,
            ),
            _ => (
                r,
                st.scale,
                st.tquery.clone(),
                "Search history".to_owned(),
                false,
            ),
        })
    }) else {
        return;
    };
    with_search(|sb| match &place {
        Some((r, s, text, cue, message)) => {
            sb.set_message(*message);
            // UTF-16 units: a message stays under the protocol's bytes, a query under what it keeps.
            sb.limit(if *message {
                MESSAGE_MAX
            } else {
                settings::QUERY_MAX
            });
            sb.place(*r, *s);
            if sb.text() != *text {
                sb.set_text(text);
            }
            sb.set_cue(cue);
            sb.show(true);
        }
        None => sb.show(false),
    });
}

/// The longest typed message in UTF-16 units: under `MAX_CLIPBOARD_TEXT` bytes in any script.
const MESSAGE_MAX: usize = pb_protocol::control::MAX_CLIPBOARD_TEXT / 3;

/// Sends what is typed, if it can go now, and empties the box.
fn send_draft(hwnd: HWND) {
    let can = with(hwnd, |st| pages::combined::can_send_text(&st.model.home)).unwrap_or(false);
    let text = DRAFT.with(|d| d.borrow().trim_end().to_owned());
    let Some(host) = HOST.get().filter(|_| can && !text.is_empty()) else {
        return;
    };
    DRAFT.with(|d| d.borrow_mut().clear());
    with_search(|sb| sb.set_text(""));
    (host.act)(pages::Action::SendText(text));
    repaint(hwnd);
}

/// A typed message that could not be sent goes back into the box, unless something new is there.
pub fn restore_draft(text: &str) {
    DRAFT.with(|d| {
        if d.borrow().is_empty() {
            text.clone_into(&mut d.borrow_mut());
        }
    });
    if let Some(hwnd) = current() {
        sync_search(hwnd);
        repaint(hwnd);
    }
}

/// Back to the list of Settings pages, where a narrow window shows one or the other.
fn list_settings(st: &mut State) {
    if std::mem::take(&mut st.model.settings.open) {
        rewind_settings(st);
        if st.focus.is_some_and(|id| id >= HIT_BASE) {
            st.focus = None;
        }
    }
}

/// Starts the Settings rows from the top (a new page or a new search).
fn rewind_settings(st: &mut State) {
    let sc = &mut st.scroll[Page::Settings.index()];
    *sc = Scroll::new(sc.content, sc.view);
}

/// The search box's notifications: the text changed, or it gained or lost
/// the focus.
fn on_search(hwnd: HWND, code: u32) {
    if code == EN_CHANGE {
        crate::hint::close(hwnd);
    }
    match code {
        search_box::EN_SUBMIT if with(hwnd, |st| st.page == Page::Devices) == Some(true) => {
            let text = with_search(|sb| sb.text()).unwrap_or_default();
            if let (Some((k, _)), Some(host)) = (RENAME.with(|n| n.borrow_mut().take()), HOST.get())
            {
                (host.act)(pages::Action::Rename(k, text));
            }
            sync_search(hwnd);
            repaint(hwnd);
        }
        search_box::EN_SUBMIT => send_draft(hwnd),
        EN_CHANGE if with(hwnd, |st| st.page == Page::Devices) == Some(true) => {
            let t = with_search(|sb| sb.text()).unwrap_or_default();
            RENAME.with(|n| {
                if let Some(n) = n.borrow_mut().as_mut() {
                    n.1 = t;
                }
            });
            repaint(hwnd);
        }
        // Leaving the name box gives the rename up.
        EN_KILLFOCUS if RENAME.with(|n| n.borrow().is_some()) => {
            RENAME.with(|n| n.borrow_mut().take());
            with(hwnd, |st| st.search_focused = false);
            sync_search(hwnd);
            repaint(hwnd);
        }
        EN_CHANGE if with(hwnd, |st| st.page == Page::Home) == Some(true) => {
            let t = with_search(|sb| sb.text()).unwrap_or_default();
            DRAFT.with(|d| *d.borrow_mut() = t);
            repaint(hwnd);
        }
        EN_CHANGE => {
            let q = with_search(|sb| settings::clamp_query(&sb.text())).unwrap_or_default();
            let changed = with(hwnd, |st| {
                if st.page == Page::Timeline {
                    if st.tquery == q {
                        return false;
                    }
                    st.tquery = q;
                    let exp = st.model.timeline.exp.clone();
                    rebuild_timeline(st, &exp);
                    let sc = &mut st.scroll[Page::Timeline.index()];
                    *sc = Scroll::new(sc.content, sc.view);
                    return true;
                }
                if st.page == Page::Transfers {
                    if st.xquery == q {
                        return false;
                    }
                    st.xquery = q;
                    let sc = &mut st.scroll[Page::Transfers.index()];
                    *sc = Scroll::new(sc.content, sc.view);
                    return true;
                }
                if st.query == q {
                    return false;
                }
                st.query = q.clone();
                st.model.settings.query = q;
                rewind_settings(st);
                true
            });
            if changed == Some(true) {
                // A search may list the camera card: fetch its status now.
                refresh();
                fit_scroll(hwnd);
                repaint(hwnd);
            }
        }
        EN_SETFOCUS | EN_KILLFOCUS => {
            with(hwnd, |st| {
                st.search_focused = code == EN_SETFOCUS;
                // The keys go to the box now: no ring elsewhere.
                if st.search_focused {
                    st.focus = None;
                }
            });
            repaint(hwnd);
        }
        _ => {}
    }
}

fn client_size(hwnd: HWND) -> (f32, f32) {
    let mut r = RECT::default();
    // SAFETY: reads our own window's client rect.
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    ((r.right - r.left) as f32, (r.bottom - r.top) as f32)
}

/// The side bar's own hits (devices, Pair a phone): on every page, ahead of the page's.
fn side_hits(f: &Frame, s: f32, m: &pages::Model) -> Vec<Hit> {
    f.side
        .map_or_else(Vec::new, |r| pages::combined::side_layout(r, s, &m.devices))
}

/// What `pages` takes as the view: Home places its fixed parts in the unscrolled content, a list page lays out only
/// what shows through its pane.
fn view_of(page: Page, f: &Frame) -> RectF {
    if page == Page::Home {
        f.content
    } else {
        f.pane
    }
}

/// The scroll bar's track: the page's, or on Home the conversation's.
fn track_of(f: &Frame, s: f32, page: Page, m: &pages::Model) -> (f32, f32) {
    if page != Page::Home {
        return f.track(s);
    }
    let area = pages::combined::scroll_area(f.content, s, &m.home);
    (area.top, (area.bottom - area.top).max(0.0))
}

/// The x the scroll bar is placed against. Home's panes reach the page's side in Relay's look, so its bar stands in
/// the window's margin, clear of the cards.
fn bar_right(f: &Frame, page: Page, s: f32) -> f32 {
    if page == Page::Home && f.bar.is_some() {
        f.pane.right + MARGIN * s
    } else {
        f.pane.right
    }
}

/// What only the window knows about Home: whether the panel stands beside it, or was opened over it.
fn home_flags(width: f32, scale: f32, panel: bool, m: &mut pages::Model) {
    m.home.beside = width >= pages::combined::BESIDE_FROM * scale;
    m.home.panel_open = panel && !m.home.beside;
}

/// The frame and the current page's hits, from the live client size.
fn layout_now(hwnd: HWND, st: &State) -> (Frame, Vec<Hit>) {
    let (w, h) = client_size(hwnd);
    let f = st.frame(w, h);
    let sc = &st.scroll[st.page.index()];
    let mut hits = side_hits(&f, st.scale, &st.model);
    hits.extend(pages::layout(
        st.page,
        scrolled(f.content, st.scale, sc),
        view_of(st.page, &f),
        st.scale,
        &st.model,
    ));
    (f, hits)
}

/// Re-measures every page's scroll range for the current size and model.
fn fit_scroll(hwnd: HWND) {
    let (w, h) = client_size(hwnd);
    with(hwnd, |st| {
        let f = st.frame(w, h);
        let (cw, ch) = (
            f.content.right - f.content.left,
            f.content.bottom - f.content.top,
        );
        // Only the page on screen: the others are measured when they are opened (`note_page`).
        let p = st.page;
        home_flags(w, st.scale, st.panel, &mut st.model);
        let area = pages::combined::scroll_area(f.content, st.scale, &st.model.home);
        let sc = &mut st.scroll[p.index()];
        let content = pages::content_height(p, cw, st.scale, &st.model);
        if p == Page::Home {
            follow_end(sc, (area.bottom - area.top) / st.scale, content);
        } else {
            (sc.view, sc.content) = (ch / st.scale, content);
            sc.clamp();
        }
    });
}

/// Home's conversation opens at its newest entry and stays there as entries arrive, unless the person scrolled back.
fn follow_end(sc: &mut Scroll, view: f32, content: f32) {
    let at_end = sc.target() >= sc.content - sc.view - 0.5;
    (sc.view, sc.content) = (view, content);
    if at_end {
        sc.jump(content);
    }
    sc.clamp();
}

fn repaint(hwnd: HWND) {
    // SAFETY: repaint request on our own window.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// Asks the frame clock for the next frame while something animates.
fn sync_timer(hwnd: HWND) {
    let now = Instant::now();
    if with(hwnd, |st| st.animating(now)).unwrap_or(false) {
        crate::frame_clock::request(hwnd);
    }
}

fn log_scroll(line: Option<String>) {
    if let (Some(line), Some(host)) = (line, HOST.get()) {
        host.log.line(&line);
    }
}

/// Handles the mouse and keys that arrived, before a frame is drawn: posted frames are served ahead of input, so a
/// frame that takes longer than the screen's would otherwise keep input waiting for as long as things move.
fn take_input() {
    let mut msg = MSG::default();
    // SAFETY: a message loop step on this thread; no state is borrowed here.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE | PM_QS_INPUT).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Lets the light under the pointer move to `to`: it rises there and fades where it was, at one pace for every
/// control. True when something changed.
fn set_glow(glow: &mut Vec<(Target, Anim)>, to: Option<Target>, now: Instant) -> bool {
    let mut changed = false;
    for (t, a) in glow.iter_mut() {
        let target = if to == Some(*t) { 1.0 } else { 0.0 };
        if a.to != target {
            *a = Anim::new(a.value(now), target, now, motion::FAST_MS);
            changed = true;
        }
    }
    if let Some(t) = to.filter(|t| !glow.iter().any(|g| g.0 == *t)) {
        glow.push((t, Anim::new(0.0, 1.0, now, motion::FAST_MS)));
        changed = true;
    }
    glow.retain(|(_, a)| a.to > 0.0 || a.running(now));
    changed
}

/// Starts the scrollbar's widen / thin fade when its hover (or drag) changes.
fn set_bar_hover(st: &mut State, over: bool, now: Instant) {
    st.bar_hover = over;
    let target = if over || st.bar_drag() { 1.0 } else { 0.0 };
    if st.bar_fade.to != target {
        let from = st.bar_fade.value(now);
        st.bar_fade = Anim::new(from, target, now, motion::FAST_MS);
    }
}

/// Recomputes what is under the pointer at client (x, y) (scrollbar first,
/// then nav and page hits). True when something visible changed.
fn point_at(hwnd: HWND, st: &mut State, x: f32, y: f32, now: Instant) -> bool {
    let (f, hits) = layout_now(hwnd, st);
    let on_bar = st.bar_drag()
        || st
            .bar(&f)
            .part_at(bar_right(&f, st.page, st.scale), x, y)
            .is_some();
    if st.bar_hover != on_bar {
        set_bar_hover(st, on_bar, now);
    }
    let t = if on_bar {
        None
    } else {
        target_at(&f, &hits, search_now(st, &f), x, y)
            .filter(|&t| !is_off(st.page, &hits, &st.model, t))
    };
    let hover_changed = std::mem::replace(&mut st.hover, t) != t;
    set_glow(&mut st.glow, t, now) | hover_changed
}

#[cfg(test)]
thread_local! {
    /// The scripted run (`ux`) stands in for the real pointer.
    static FAKE_CURSOR: std::cell::Cell<Option<Option<(f32, f32)>>> =
        const { std::cell::Cell::new(None) };
}

/// The pointer's client position, if it is over our window.
fn cursor_client(hwnd: HWND) -> Option<(f32, f32)> {
    #[cfg(test)]
    if let Some(p) = FAKE_CURSOR.with(|c| c.get()) {
        return p;
    }
    let mut pt = POINT::default();
    // SAFETY: plain queries on our own window.
    unsafe {
        GetCursorPos(&mut pt).ok()?;
        ScreenToClient(hwnd, &mut pt).as_bool().then_some(())?;
    }
    let (w, h) = client_size(hwnd);
    let (x, y) = (pt.x as f32, pt.y as f32);
    (x >= 0.0 && y >= 0.0 && x < w && y < h).then_some((x, y))
}

/// Re-tests hover after the content moved under a still pointer.
fn rehover(hwnd: HWND, st: &mut State, now: Instant) {
    if st.drag.is_none() {
        if let Some((x, y)) = cursor_client(hwnd) {
            point_at(hwnd, st, x, y, now);
        }
    }
}

/// Brings the focused page hit into the pane (Tab to something off screen).
fn reveal_focus(hwnd: HWND, st: &mut State, now: Instant) {
    let Some(id) = st.focus.filter(|&id| id >= HIT_BASE) else {
        return;
    };
    let (f, hits) = layout_now(hwnd, st);
    let Some(h) = hits.iter().find(|h| focus_id(Target::Hit(h.id)) == id) else {
        return;
    };
    let mut h = *h;
    if f.head.is_some() && pages::on_head(f.page, h.id) {
        return;
    }
    let mut bounds = f.content;
    if st.page == Page::Home {
        // Only the conversation's rows move; everything else on Home is always in view.
        let r = scrolled(f.content, st.scale, &st.scroll[st.page.index()]);
        let Some(full) = pages::full_rect(st.page, h.id, r, f.content, st.scale, &st.model) else {
            return;
        };
        h.r = full;
        bounds = pages::combined::scroll_area(f.content, st.scale, &st.model.home);
        // A focused row button stops above "Go to the newest".
        bounds.bottom -= (pages::combined::BUTTON_H + SPACE[1]) * st.scale;
    } else if h.r.bottom <= h.r.top {
        // Out of view: its hit is empty; ask the page where it really is.
        let sc = &st.scroll[st.page.index()];
        let r = scrolled(f.content, st.scale, sc);
        if let Some(full) = pages::full_rect(st.page, h.id, r, f.content, st.scale, &st.model) {
            h.r = full;
        }
    }
    let margin = SPACE[1] * st.scale;
    let sc = &mut st.scroll[st.page.index()];
    let shift = if h.r.top < bounds.top + margin {
        h.r.top - bounds.top - margin
    } else if h.r.bottom > bounds.bottom - margin {
        h.r.bottom - bounds.bottom + margin
    } else {
        return;
    };
    let to = sc.offset + shift / st.scale;
    sc.ease_to(to, now);
}

/// The side bar, the page's hits as laid out now and the title bar's buttons.
fn nodes_of(
    f: &Frame,
    page: Page,
    hits: &[Hit],
    model: &Model,
    maximized: bool,
) -> Vec<crate::a11y::Node> {
    let mut nav: Vec<crate::a11y::NavItem> = f
        .nav
        .iter()
        .map(|(r, p)| crate::a11y::NavItem {
            id: focus_id(Target::Nav(*p)),
            label: p.label(),
            desc: nav_hint(*p, false),
            rect: *r,
            current: *p == page,
        })
        .collect();
    if let Some(r) = f.fold {
        nav.insert(
            0,
            crate::a11y::NavItem {
                id: FOLD_FOCUS,
                label: fold_name(f),
                desc: pages::fold_desc(folded(f)),
                rect: r,
                current: false,
            },
        );
    }
    let mut nodes = crate::a11y::tree(&nav, page, hits, HIT_BASE, model);
    nodes.extend(caption_nodes(&f.cap, maximized));
    nodes
}

/// The open window, as a screen reader sees it.
struct Spoken(HWND);

impl crate::a11y::Tree for Spoken {
    fn nodes(&self) -> Vec<crate::a11y::Node> {
        let hwnd = self.0;
        // SAFETY: plain query on our own window.
        let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
        with(hwnd, |st| {
            let (f, hits) = layout_now(hwnd, st);
            nodes_of(&f, st.page, &hits, &st.model, maximized)
        })
        .unwrap_or_default()
    }

    fn act(&self, id: u32) {
        uia_act(self.0, id, crate::uia::Act::Activate as isize);
    }
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<crate::a11y::Node> {
    let model = crate::review_samples::main_model();
    let f = frame_with(
        crate::look::Look::Relay,
        1000.0,
        700.0,
        1.0,
        1,
        SideBar::default(),
        Page::Home,
    );
    let hits = pages::layout(Page::Home, f.content, f.content, 1.0, &model);
    nodes_of(&f, Page::Home, &hits, &model, false)
}

/// Publishes the screen reader's tree. Skipped while no client listens, unless `force` (the first
/// `WM_GETOBJECT`).
fn publish_tree(hwnd: HWND, force: bool) {
    if !force && !crate::uia::listening() {
        return;
    }
    let nodes = crate::a11y::Tree::nodes(&Spoken(hwnd));
    if let Some(focus) = with(hwnd, |st| st.focus) {
        crate::uia::publish(hwnd.0 as isize, crate::uia::Snapshot { nodes, focus });
    }
}

/// What to say when the conversation gains a message from a phone: who sent what kind, never its words.
fn arrived(
    old: &[crate::timeline::Entry],
    new: &[crate::timeline::Entry],
    now: u64,
) -> Option<String> {
    use crate::timeline::{Dir, Kind};
    let fresh = new
        .iter()
        .filter(|e| e.dir == Dir::ToPc && now.saturating_sub(e.at) < 60)
        .filter(|e| !old.iter().any(|o| o.id == e.id))
        .filter_map(|e| match e.kind {
            Kind::ClipText => Some((e, "Text")),
            Kind::ClipImage => Some((e, "Picture")),
            Kind::File => Some((e, "File")),
            Kind::Notification | Kind::Audio => None,
        })
        .max_by_key(|(e, _)| e.id)?;
    Some(format!("{} from {}", fresh.1, fresh.0.peer))
}

/// A pattern call from a screen reader for node `id` (a focus id).
fn uia_act(hwnd: HWND, id: u32, act: isize) {
    if let Some(ht) = caption_of(id) {
        // The title bar takes no keyboard focus in Relay.
        if act == crate::uia::Act::Activate as isize {
            caption_command(hwnd, ht);
        }
        return;
    }
    let Some(t) = target_of(id) else { return };
    let off = with(hwnd, |st| {
        let (_, hits) = layout_now(hwnd, st);
        is_off(st.page, &hits, &st.model, t)
    });
    if off == Some(true) {
        return;
    }
    if act == crate::uia::Act::Focus as isize {
        with(hwnd, |st| st.focus = Some(id));
        reveal(hwnd);
        crate::uia::raise_focus(hwnd, id);
        repaint(hwnd);
    } else {
        activate(hwnd, t);
    }
}

/// Scrolls the focused hit into view now.
fn reveal(hwnd: HWND) {
    let now = Instant::now();
    with(hwnd, |st| reveal_focus(hwnd, st, now));
}

/// The undo bar along the bottom of the page, on the page's own edges, and its Undo button. On Home it stands above
/// the message box.
fn undo_rects(f: &Frame, s: f32) -> (RectF, RectF) {
    let h = 48.0 * s;
    let below = if f.page == Page::Home {
        (64.0 + SPACE[2]) * s
    } else {
        0.0
    };
    let bottom = (f.content.bottom - below).max(f.pane.top);
    let bar = rectf(
        f.content.left,
        (bottom - h).max(f.pane.top),
        f.content.right,
        bottom,
    );
    let bw = 88.0 * s;
    let button = rectf(
        (bar.right - SPACE[2] * s - bw).max(bar.left),
        bar.top + 8.0 * s,
        bar.right - SPACE[2] * s,
        bar.bottom - 8.0 * s,
    );
    (bar, button)
}

/// Brings the rows removed from the list back.
fn undo_delete(hwnd: HWND) {
    let held = with(hwnd, |st| st.undo.take().map(|u| u.transfers)).flatten();
    if held == Some(true) {
        crate::transfers::restore();
        refresh();
    } else if held == Some(false) {
        let before = with(hwnd, |st| history_now(st));
        crate::timeline::with(|t| t.restore_removed());
        with(hwnd, |st| {
            st.hidden.clear();
            let exp = st.model.timeline.exp.clone();
            rebuild_timeline(st, &exp);
        });
        refresh();
        cross_history(hwnd, before);
    }
    fit_scroll(hwnd);
    sync_timer(hwnd);
    repaint(hwnd);
}

/// The undo time passed (or the window is closing): the removed rows are gone for good.
fn commit_delete(hwnd: HWND) {
    match with(hwnd, |st| st.undo.take().map(|u| u.transfers)).flatten() {
        Some(true) => crate::transfers::forget_removed(),
        Some(false) => crate::timeline::with(|t| t.forget_removed()),
        None => {}
    }
}

/// A History row's full title and caption, only when one of them is cut (measured with the fonts `draw`
/// uses).
fn history_row_tip(
    row: &timeline::RowModel,
    h: &Hit,
    hits: &[Hit],
    s: f32,
    relay: bool,
) -> Option<String> {
    let present = hits.iter().any(|x| x.id == timeline::open_id(row.key));
    let (title_room, meta_room) = timeline::row_text_rooms(h.r, s, row, relay);
    // A row that says how long ago has its clock time in the hint.
    if let Some(full) = &row.full {
        return Some(format!("{}\n{full}", row.title));
    }
    let meta = timeline::shown_meta(row, row.file.is_none() || present);
    let width = |font, t: &str| fluent::line_layout(font, s, t).map_or(0.0, |l| l.width());
    timeline::row_tip(
        row,
        &meta,
        (width(Font::Body, &row.title), title_room),
        (width(Font::Caption, &meta), meta_room),
    )
}

/// The "Show hints" switch.
pub fn hints_on() -> bool {
    HOST.get()
        .and_then(|h| h.settings.try_lock().ok().map(|s| s.hints))
        .unwrap_or(true)
}

/// Hint ids past the focus ids: the caption buttons, Undo and the text field.
// Above every control's own id (a page and a focus id).
const HINT_CAP: u64 = 1 << 40;
const HINT_UNDO: u64 = 2 << 40;
const HINT_FIELD: u64 = 3 << 40;

/// What the field on `page` is for.
fn field_desc(page: Page, m: &pages::Model) -> pages::Desc {
    use pages::{Desc, Role};
    let (name, hint, keys) = match page {
        Page::Settings => (
            "Search settings",
            "Finds a setting by a word in it",
            "Ctrl+F; Esc clears",
        ),
        Page::Home => (
            "Message",
            "Type text to put on the phone's clipboard",
            "Enter sends; Shift+Enter new line; Esc leaves",
        ),
        Page::Devices => ("Name", "Press Enter to save", "Enter saves; Esc cancels"),
        Page::Transfers => (
            "Search transfers",
            "Finds a file by a word in its row",
            "Ctrl+F; Esc clears",
        ),
        _ => (
            "Search history",
            "Finds files, texts, links and notifications",
            "Ctrl+F; Esc clears",
        ),
    };
    let d = Desc::new(name, Role::Button).hint(hint).keys(keys);
    match &m.home.phone {
        Some(p) if page == Page::Home => Desc {
            name: format!("Message {}", p.name),
            ..d.title("Message")
        },
        _ => d,
    }
}

/// The hint's id for `t`. A control that stays from page to page keeps its id.
fn hint_id(page: Page, t: Target, side: bool) -> u64 {
    let id = u64::from(focus_id(t));
    match t {
        Target::Hit(_) if !side => page_bits(page) | id,
        _ => id,
    }
}

/// What tells one page's controls from another's in a hint's id.
fn page_bits(page: Page) -> u64 {
    (page.index() as u64) << 32
}

/// The caption buttons' hints. Maximise has none: Windows' snap menu stands there.
fn caption_desc(ht: u32) -> Option<pages::Desc> {
    use pages::{Desc, Role};
    let d = match ht {
        HTMINBUTTON => Desc::new("Minimise", Role::Button)
            .hint("Puts the window in the taskbar; Relay keeps working"),
        HTCLOSE => Desc::new("Close", Role::Button)
            .hint("Closes this window; Relay keeps running in the tray")
            .keys("Alt+F4"),
        _ => return None,
    };
    Some(d.icon_only())
}

/// Minimise, Maximise (or Restore) and Close as a screen reader meets them: Relay draws them itself.
pub(crate) fn caption_nodes(cap: &Caption, maximized: bool) -> Vec<crate::a11y::Node> {
    use crate::a11y::Node;
    let described = |id, ht, r| caption_desc(ht).map(|d| Node::described(id, d, r));
    // Maximise has no hint card (Windows' snap menu stands there), so it is named here.
    let name = if maximized { "Restore" } else { "Maximise" };
    let max = Node::control(CAPTION_FOCUS + 1, name, pages::Role::Button, cap.max);
    [
        described(CAPTION_FOCUS, HTMINBUTTON, cap.min),
        Some(max),
        described(CAPTION_FOCUS + 2, HTCLOSE, cap.close),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The caption button a screen reader's node id stands for.
fn caption_of(id: u32) -> Option<u32> {
    [HTMINBUTTON, HTMAXBUTTON, HTCLOSE]
        .get(id.checked_sub(CAPTION_FOCUS)? as usize)
        .copied()
}

/// Does what a press on a caption button does.
fn caption_command(hwnd: HWND, ht: u32) {
    // SAFETY: plain query on our own window.
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    let sc = match ht {
        HTMINBUTTON => SC_MINIMIZE,
        HTMAXBUTTON if maximized => SC_RESTORE,
        HTMAXBUTTON => SC_MAXIMIZE,
        _ => SC_CLOSE,
    };
    // SAFETY: posting to our own window.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(sc as usize), LPARAM(0)) };
}

fn undo_desc() -> pages::Desc {
    pages::Desc::new("Undo", pages::Role::Button)
        .hint("Brings the removed entries back")
        .keys("Ctrl+Z")
}

/// What the pointer or the focus ring is on: its id, its rect in the window and its card.
fn hint_target(hwnd: HWND, st: &State, on: bool) -> Option<(u64, RectF, crate::hint::Hint)> {
    use pages::Desc;
    // Nothing is on anything: no layout for it in every frame.
    let pointer = st.pointer.filter(|_| !st.keys_hint && !st.wheeled);
    if pointer.is_none() && st.cap_hover.is_none() && !st.keys_hint {
        return None;
    }
    let (f, hits) = layout_now(hwnd, st);
    let s = st.scale;
    let done = |id: u64, r: RectF, d: &Desc, cut: Option<String>| {
        crate::hint::card(d, on, cut.as_deref()).map(|h| (id, r, h))
    };
    if let Some(ht) = st.cap_hover.filter(|_| !st.keys_hint) {
        let r = if ht == HTCLOSE {
            f.cap.close
        } else {
            f.cap.min
        };
        return done(HINT_CAP + u64::from(ht), r, &caption_desc(ht)?, None);
    }
    if let Some((x, y)) = pointer {
        let undo = undo_rects(&f, s).1;
        if st.undo.is_some() && within(&undo, x, y) {
            return done(HINT_UNDO, undo, &undo_desc(), None);
        }
        if let Some(r) = search_now(st, &f).filter(|r| within(r, x, y) && f.on_page(x, y)) {
            return done(
                page_bits(st.page) | HINT_FIELD,
                r,
                &field_desc(st.page, &st.model),
                None,
            );
        }
    }
    let t = if st.keys_hint {
        // Tab into the field shows its hint too.
        if let Some(r) = search_now(st, &f).filter(|_| st.search_focused) {
            return done(
                page_bits(st.page) | HINT_FIELD,
                r,
                &field_desc(st.page, &st.model),
                None,
            );
        }
        st.focus.and_then(target_of)?
    } else {
        let (x, y) = pointer?;
        target_at(&f, &hits, search_now(st, &f), x, y)?
    };
    let side = matches!(t, Target::Hit(h) if hits.iter().any(|x| x.id == h && pages::combined::is_side(x)));
    let id = hint_id(st.page, t, side);
    match t {
        Target::Undo => done(HINT_UNDO, undo_rects(&f, s).1, &undo_desc(), None),
        Target::Fold => done(id, f.fold?, &pages::fold_desc(folded(&f)), None),
        Target::Nav(p) => {
            let r = f.nav.iter().find(|n| n.1 == p)?.0;
            done(id, r, &nav_hint(p, folded(&f)), None)
        }
        Target::Hit(hit) => {
            let h = hits.iter().find(|h| h.id == hit)?;
            // Scrolled out of view: nothing to stand beside.
            if h.r.bottom <= h.r.top {
                return None;
            }
            let mut d = pages::describe(st.page, h, &st.model)?;
            if st.page == Page::Settings && d.name == "Back" {
                d = d.keys(Shortcut::Back.words());
            }
            let mut cut = None;
            if pages::combined::is_side(h) {
                if folded(&f) {
                    d = d.icon_only();
                } else {
                    cut = pages::combined::side_name_cut(h, s, &st.model.devices);
                }
            } else if st.page == Page::Timeline {
                if let Some(row) = timeline::row_at(h, &st.model.timeline) {
                    cut = history_row_tip(row, h, &hits, s, f.bar.is_some());
                }
            } else {
                // The same rect the page was laid out in.
                let r = scrolled(f.content, s, &st.scroll[st.page.index()]);
                let m = &st.model;
                cut = match st.page {
                    Page::Settings => {
                        let (name, line) = settings::cuts(hit, r, s, &m.settings);
                        name.or_else(|| (on && d.on_screen && line).then(|| d.name.clone()))
                    }
                    Page::Devices => pages::devices::name_cut(hit, r, f.content, s, &m.devices),
                    Page::Transfers => {
                        pages::transfers::name_cut(hit, r, f.content, s, &m.transfers)
                    }
                    Page::Home => pages::combined::bubble_cut(h, s, &m.home, r.right - r.left),
                    _ => None,
                };
            }
            done(id, h.r, &d, cut)
        }
    }
}

/// Tells the hint what the pointer or the keyboard is on now. Call with no borrow of the state held.
fn sync_hint(hwnd: HWND) {
    let on = hints_on();
    let now = Instant::now();
    let Some((over, held)) = with(hwnd, |st| {
        let over = (!st.in_motion(now)).then(|| hint_target(hwnd, st, on));
        (over, st.bar_drag())
    }) else {
        return;
    };
    let Some(over) = over else {
        // The motion may end before anything else asks for a frame; a held thumb repaints when let go.
        if !held {
            crate::frame_clock::request(hwnd);
        }
        return;
    };
    let over = over.map(|(id, r, hint)| {
        let mut a = POINT {
            x: r.left as i32,
            y: r.top as i32,
        };
        // SAFETY: client to screen for our own window.
        let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut a) };
        let screen = RECT {
            left: a.x,
            top: a.y,
            right: a.x + (r.right - r.left) as i32,
            bottom: a.y + (r.bottom - r.top) as i32,
        };
        (id, screen, hint)
    });
    crate::hint::point(hwnd, over);
}

/// The History row menu's choices, as WM_COMMAND ids from Relay's own menu (outside the tray's ids).
const ROW_COPY: usize = 0x5201;
const ROW_DETAILS: usize = 0x5202;
const ROW_DELETE: usize = 0x5203;
const ROW_REVEAL: usize = 0x5215;
const ROW_OPEN: usize = 0x5210;
const ROW_SHOW: usize = 0x5211;
const ROW_COPY_TEXT: usize = 0x5212;
const ROW_SEND: usize = 0x5213;
const ROW_LINK: usize = 0x5214;
/// The entries of a phone's or a transfer's menu, by their place in `State::menu_acts`.
const MENU_BASE: usize = 0x5240;
const MENU_MAX: usize = 16;

fn row_act_id(a: pages::timeline::RowAct) -> usize {
    use pages::timeline::RowAct;
    match a {
        RowAct::Open => ROW_OPEN,
        RowAct::Show => ROW_SHOW,
        RowAct::Reveal => ROW_REVEAL,
        RowAct::Copy => ROW_COPY_TEXT,
        RowAct::SendAgain => ROW_SEND,
        RowAct::OpenLink => ROW_LINK,
        RowAct::CopyPath => ROW_COPY,
        RowAct::Details => ROW_DETAILS,
        RowAct::Delete => ROW_DELETE,
    }
}

/// The row action a menu id stands for.
fn row_act_of(id: usize) -> Option<pages::timeline::RowAct> {
    use pages::timeline::RowAct;
    match id {
        ROW_OPEN => Some(RowAct::Open),
        ROW_SHOW => Some(RowAct::Show),
        ROW_REVEAL => Some(RowAct::Reveal),
        ROW_COPY_TEXT => Some(RowAct::Copy),
        ROW_SEND => Some(RowAct::SendAgain),
        ROW_LINK => Some(RowAct::OpenLink),
        ROW_COPY => Some(RowAct::CopyPath),
        ROW_DETAILS => Some(RowAct::Details),
        ROW_DELETE => Some(RowAct::Delete),
        _ => None,
    }
}

/// What "Send again" does: the text goes to the row's own phone, while that phone is paired. The default
/// phone is never changed for it.
fn send_again(
    said: &str,
    peer_id: Option<&str>,
    live: &[pages::devices::DeviceLive],
) -> Option<Vec<pages::Action>> {
    let to = live
        .iter()
        .map(|d| d.id.to_string())
        .find(|id| Some(id.as_str()) == peer_id)?;
    let what = pages::PhoneDo::Text(said.to_owned());
    Some(vec![pages::Action::OnPhone(to, what)])
}

/// The row menu as Relay's own menu items, in `acts` order.
fn row_menu_items(acts: &[pages::timeline::RowAct]) -> Vec<crate::menu::Item> {
    use pages::timeline::RowAct;
    acts.iter()
        .map(|&a| {
            let glyph = match a {
                RowAct::Open => '\u{E8E5}',
                RowAct::Show => '\u{E838}',
                RowAct::Reveal => '\u{E7B3}',
                RowAct::Copy => '\u{E8C8}',
                RowAct::SendAgain => '\u{E724}',
                RowAct::OpenLink => '\u{E71B}',
                RowAct::CopyPath => '\u{E8C8}',
                RowAct::Details => '\u{E946}',
                RowAct::Delete => '\u{E74D}',
            };
            crate::menu::Item::new(glyph, a.label(), row_act_id(a))
        })
        .collect()
}

/// The row with `key` anywhere in the history, shown or not.
fn row_of_history(m: &timeline::TimelineModel, key: u32) -> Option<timeline::RowModel> {
    let mut rows = m.groups.iter().flat_map(|g| g.rows.iter());
    rows.find(|x| x.key == key).cloned()
}

/// The row with `key` in the model now, if it is still there.
fn row_by_key(m: &timeline::TimelineModel, key: u32) -> Option<timeline::RowModel> {
    m.items.iter().find_map(|i| match i {
        timeline::Item::Row(x) if x.key == key => Some(x.clone()),
        _ => None,
    })
}

/// A row's or a phone's menu, the same one however it is asked for.
struct RowMenu {
    items: Vec<crate::menu::Item>,
    /// The History row the entries act on.
    row: Option<u32>,
    /// What each entry of a phone's or a transfer's menu does.
    acts: Vec<Vec<pages::Action>>,
}

/// The menu of the control `id` on `page`; `missing` says whether a row's file is gone.
fn menu_of(
    page: Page,
    id: u32,
    m: &pages::Model,
    missing: &dyn Fn(&str) -> bool,
) -> Option<RowMenu> {
    let entry =
        |k: usize, glyph: char, label: &str| crate::menu::Item::new(glyph, label, MENU_BASE + k);
    let phone = pages::combined::menu_phone(page, id, &m.devices).or_else(|| {
        let i = pages::devices::phone_of_hit(id).filter(|_| page == Page::Devices)?;
        (i < m.devices.devices.len()).then_some(i)
    });
    if let Some(i) = phone {
        let (mut items, mut acts) = (Vec::new(), Vec::new());
        for (glyph, label, off, does) in pages::combined::phone_menu(m, i) {
            let item = entry(acts.len(), glyph, label);
            items.push(match off {
                Some(why) => item.disabled(why),
                None => item,
            });
            acts.push(does);
        }
        return Some(RowMenu {
            items,
            row: None,
            acts,
        });
    }
    // The menu of a History row, wherever that row is shown.
    let of_row = |x: &timeline::RowModel| {
        let gone = x.file.as_deref().is_some_and(missing);
        let mut items = row_menu_items(&timeline::row_actions(x));
        for item in &mut items {
            if gone && matches!(item.id, ROW_OPEN | ROW_SHOW) {
                *item = item.clone().disabled("File moved or deleted");
            }
        }
        if x.said.is_some() {
            let there = send_again("", x.peer_id.as_deref(), &m.devices.live).is_some();
            for item in &mut items {
                if !there && item.id == ROW_SEND {
                    *item = item.clone().disabled("That phone is no longer paired");
                }
            }
        }
        Some(RowMenu {
            items,
            row: Some(x.key),
            acts: Vec::new(),
        })
    };
    match page {
        Page::Timeline => m.timeline.items.iter().find_map(|i| match i {
            timeline::Item::Row(x) if timeline::hit_ids(x.key).contains(&id) => of_row(x),
            _ => None,
        }),
        Page::Home => {
            let e = pages::combined::entry_of_hit(id, &m.home)?;
            of_row(&timeline::row(e, 0))
        }
        Page::Transfers => {
            let p = pages::transfers::row_of_hit(id)?;
            let (mut items, mut acts) = (Vec::new(), Vec::new());
            for (label, does) in pages::transfers::menu_of(&m.transfers, p) {
                let glyph = match label {
                    "Retry" => '\u{E72C}',
                    "Cancel" => '\u{E711}',
                    _ => '\u{E74D}',
                };
                items.push(entry(acts.len(), glyph, label));
                acts.push(vec![does]);
            }
            (!items.is_empty()).then_some(RowMenu {
                items,
                row: None,
                acts,
            })
        }
        _ => None,
    }
}

/// Shows the menu of the control `id` at screen point `at`: Relay's own menu on that monitor. The choice
/// comes back as WM_COMMAND. False when that control has none.
fn open_menu(hwnd: HWND, id: u32, at: POINT, from_keys: bool) -> bool {
    let missing = |p: &str| timeline::files::lookup(p) == timeline::FileState::Missing;
    let Some(menu) = with(hwnd, |st| menu_of(st.page, id, &st.model, &missing)).flatten() else {
        return false;
    };
    with(hwnd, |st| {
        st.menu_row = menu.row;
        st.menu_acts = menu.acts;
    });
    crate::menu::show_at(hwnd, menu.items, crate::menu::Anchor::At(at), from_keys);
    true
}

/// Opens the menu below the control `id`, as its "..." button does.
fn menu_below(hwnd: HWND, id: u32) {
    let at = with(hwnd, |st| {
        let (_, hits) = layout_now(hwnd, st);
        hits.iter()
            .find(|h| h.id == id)
            .map(|h| (h.r.left, h.r.bottom))
    })
    .flatten();
    let (x, y) = at.unwrap_or((0.0, 0.0));
    let from_keys = with(hwnd, |st| st.focus.is_some()).unwrap_or(false);
    open_menu(hwnd, id, on_screen(hwnd, x, y), from_keys);
}

fn on_screen(hwnd: HWND, x: f32, y: f32) -> POINT {
    let mut p = POINT {
        x: x as i32,
        y: y as i32,
    };
    // SAFETY: client to screen for our window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
    }
    p
}

/// Whether the History still holds the row with `key` (deleted rows are in `hidden`; a filtered or
/// collapsed row is still there).
fn history_has(
    base: &timeline::TimelineModel,
    hidden: &std::collections::HashSet<u32>,
    key: u32,
) -> bool {
    !hidden.contains(&key)
        && base
            .groups
            .iter()
            .any(|g| g.rows.iter().any(|r| r.key == key))
}

/// At most one Details dialog, for one row: the row's key plus one, 0 when none is open. A second
/// click on the same row (a double-click) opens nothing more; Details for another row replaces it; a
/// Details whose row went away closes itself.
struct DetailsSlot(std::sync::atomic::AtomicU64);

impl DetailsSlot {
    const fn new() -> Self {
        Self(std::sync::atomic::AtomicU64::new(0))
    }
    fn tag(key: u32) -> u64 {
        u64::from(key) + 1
    }
    /// Claims the slot for `key`; false when Details for that row is already open.
    fn open(&self, key: u32) -> bool {
        self.0
            .swap(Self::tag(key), std::sync::atomic::Ordering::SeqCst)
            != Self::tag(key)
    }
    /// Whether the Details for `key` is the one that may stay open.
    fn shows(&self, key: u32) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst) == Self::tag(key)
    }
    /// The Details for `key` was closed.
    fn closed(&self, key: u32) {
        let _ = self.0.compare_exchange(
            Self::tag(key),
            0,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
    /// Closes the open Details unless `present` still finds its row.
    fn drop_unless(&self, present: impl Fn(u32) -> bool) {
        let v = self.0.load(std::sync::atomic::Ordering::SeqCst);
        if v != 0 && !present((v - 1) as u32) {
            self.closed((v - 1) as u32);
        }
    }
    fn clear(&self) {
        self.0.store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

static DETAILS: DetailsSlot = DetailsSlot::new();

/// Whether the row menu that is open (for `menu_row`) lost its row from what is shown.
fn menu_row_gone(menu_row: Option<u32>, shown: impl Fn(u32) -> bool) -> bool {
    menu_row.is_some_and(|k| !shown(k))
}

/// Where keyboard focus goes when the main window is active again: back into the search field when it
/// had it when the window went inactive (a menu or dialog took the activation), else the window.
fn focus_on_activate(field_had_focus: bool) -> bool {
    field_had_focus
}

/// The Details dialog for the row with `key`: why it cannot open (when it cannot), then its facts.
/// One at a time; it closes itself when its row is deleted or the window closes.
fn show_details(hwnd: HWND, key: u32) {
    let row = with(hwnd, |st| row_of_history(&st.tl_base, key)).flatten();
    let Some(row) = row else { return };
    if !DETAILS.open(key) {
        return;
    }
    let present = row
        .file
        .as_deref()
        .is_none_or(|p| timeline::files::lookup(p) != timeline::FileState::Missing);
    crate::dialog_window::ask_while(
        crate::dialog_window::Dialog::notice(
            "Details".to_owned(),
            timeline::details(&row, present),
        ),
        move || DETAILS.shows(key),
        move |_| DETAILS.closed(key),
    );
}

/// A row menu choice `act` for the row with `key`; nothing if the row went away meanwhile.
fn row_act(hwnd: HWND, key: u32, act: pages::timeline::RowAct) {
    use pages::timeline::RowAct;
    let row = with(hwnd, |st| row_of_history(&st.tl_base, key)).flatten();
    let Some(row) = row else { return };
    let tell = |a: pages::Action| {
        if let Some(host) = HOST.get() {
            (host.act)(a);
        }
    };
    let said = row.said.as_deref().map(str::to_owned);
    match act {
        RowAct::Open => {
            if let Some(p) = row.file.clone() {
                tell(pages::Action::OpenFile(p));
            }
        }
        RowAct::Show => {
            if let Some(p) = row.file.clone() {
                tell(pages::Action::ShowInFolder(p));
            }
        }
        RowAct::Reveal => tell(pages::Action::Reveal(key)),
        RowAct::Copy => {
            if let Some(t) = said {
                tell(pages::Action::CopyText(t));
            }
        }
        RowAct::SendAgain => {
            let live = with(hwnd, |st| st.model.devices.live.clone()).unwrap_or_default();
            let does = said.and_then(|t| send_again(&t, row.peer_id.as_deref(), &live));
            for a in does.unwrap_or_default() {
                tell(a);
            }
        }
        RowAct::OpenLink => {
            if let Some(t) = said.filter(|t| timeline::is_link(t)) {
                std::thread::spawn(move || {
                    if !crate::ui::shell_open(t.trim(), None) {
                        crate::ui::pill("Windows couldn't open that link", 5);
                    }
                });
            }
        }
        RowAct::CopyPath => {
            if let (Some(p), Some(host)) = (row.file.clone(), HOST.get()) {
                (host.act)(pages::Action::CopyText(p));
            }
        }
        RowAct::Details => show_details(hwnd, key),
        RowAct::Delete => delete_rows(hwnd, &[key]),
    }
}

/// Deletes History rows as one step: out at once, so quitting during the undo time cannot bring them back.
fn delete_rows(hwnd: HWND, keys: &[u32]) {
    if keys.is_empty() {
        return;
    }
    // An Undo still up for Transfers ends here: the bar stands for one list.
    if with(hwnd, |st| st.undo.as_ref().is_some_and(|u| u.transfers)) == Some(true) {
        commit_delete(hwnd);
    }
    let before = with(hwnd, |st| history_now(st));
    let mut hidden = with(hwnd, |st| std::mem::take(&mut st.hidden)).unwrap_or_default();
    let mut count = with(hwnd, |st| st.undo.as_ref().map_or(0, |u| u.count)).unwrap_or(0);
    crate::timeline::with(|t| delete_rows_in(t, &mut hidden, &mut count, keys));
    with(hwnd, |st| {
        st.hidden = hidden;
        st.sel.clear();
        st.undo_transfers = false;
        st.undo = Some(Undo {
            count,
            transfers: false,
        });
        let exp = st.model.timeline.exp.clone();
        rebuild_timeline(st, &exp);
    });
    fit_scroll(hwnd);
    cross_history(hwnd, before);
    start_undo_time(hwnd);
}

fn start_undo_time(hwnd: HWND) {
    // SAFETY: our own window's timer; restarted by a second delete.
    unsafe { SetTimer(Some(hwnd), UNDO_TIMER, UNDO_FOR.as_millis() as u32, None) };
    sync_timer(hwnd);
    repaint(hwnd);
}

/// Delete on Transfers: finished rows go with one Undo, queued files are cancelled, moving ones stay.
fn delete_transfers(hwnd: HWND, ids: Vec<u64>, queued: Vec<pages::Action>) {
    for a in queued {
        perform(hwnd, Some(a));
    }
    pages::transfers::clear_selection();
    if !ids.is_empty() {
        if with(hwnd, |st| st.undo.as_ref().is_some_and(|u| !u.transfers)) == Some(true) {
            commit_delete(hwnd);
        }
        let n = crate::transfers::remove(&ids);
        with(hwnd, |st| {
            let count = st.undo.take().map_or(0, |u| u.count) + n;
            st.undo_transfers = true;
            st.undo = Some(Undo {
                count,
                transfers: true,
            });
        });
        start_undo_time(hwnd);
    }
    refresh();
    fit_scroll(hwnd);
    repaint(hwnd);
}

/// Ctrl or Shift held on a row ticks it; a plain click drops the History ticks. True when the click
/// was a tick and must do nothing else.
fn tick_row(hwnd: HWND, id: u32) -> bool {
    // SAFETY: plain keyboard state queries.
    let (ctrl, shift) = unsafe {
        (
            GetKeyState(0x11) < 0,
            GetKeyState(i32::from(VK_SHIFT.0)) < 0,
        )
    };
    let ticked = with(hwnd, |st| match st.page {
        Page::Timeline => {
            let key = timeline::row_key_of(id, &st.model.timeline)?;
            if !ctrl && !shift {
                return None;
            }
            let order = st.model.timeline.row_keys();
            timeline::pick(&mut st.sel, &mut st.anchor, &order, &key, shift);
            let exp = st.model.timeline.exp.clone();
            rebuild_timeline(st, &exp);
            Some(())
        }
        Page::Transfers if ctrl || shift => {
            let p = pages::transfers::row_of_hit(id)?;
            let order = st.model.transfers.keys();
            let key = order.get(p)?.clone();
            let mut keys = pages::transfers::selection();
            timeline::pick(&mut keys, &mut st.anchor_transfer, &order, &key, shift);
            pages::transfers::set_selection(keys.clone());
            st.model.transfers.selected = keys;
            Some(())
        }
        _ => None,
    })
    .flatten()
    .is_some();
    if ticked {
        fit_scroll(hwnd);
        repaint(hwnd);
    }
    ticked
}

/// A keyboard shortcut of the window. Each is named in the hint of the control that does the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortcut {
    Search,
    SendFiles,
    Go(Page),
    Back,
    Rename,
    Delete,
}

impl Shortcut {
    #[cfg(test)]
    const ALL: [Shortcut; 10] = [
        Shortcut::Search,
        Shortcut::SendFiles,
        Shortcut::Go(Page::Home),
        Shortcut::Go(Page::Devices),
        Shortcut::Go(Page::Transfers),
        Shortcut::Go(Page::Timeline),
        Shortcut::Go(Page::Settings),
        Shortcut::Back,
        Shortcut::Rename,
        Shortcut::Delete,
    ];

    /// As the hint writes it.
    fn words(self) -> &'static str {
        match self {
            Shortcut::Search => "Ctrl+F",
            Shortcut::SendFiles => "Ctrl+O",
            Shortcut::Go(Page::Home) => "Ctrl+1",
            Shortcut::Go(Page::Devices) => "Ctrl+2",
            Shortcut::Go(Page::Transfers) => "Ctrl+3",
            Shortcut::Go(Page::Timeline) => "Ctrl+4",
            Shortcut::Go(Page::Settings) => "Ctrl+,",
            Shortcut::Back => "Alt+Left",
            Shortcut::Rename => "F2",
            Shortcut::Delete => "Delete",
        }
    }

    /// The key press that means it. Delete is taken by the list it deletes from (`list_key`).
    fn of(vk: u16, ctrl: bool, alt: bool) -> Option<Shortcut> {
        Some(match (vk, ctrl, alt) {
            (0x46, true, false) => Shortcut::Search,
            (0x4F, true, false) => Shortcut::SendFiles,
            (0x31, true, false) => Shortcut::Go(Page::Home),
            (0x32, true, false) => Shortcut::Go(Page::Devices),
            (0x33, true, false) => Shortcut::Go(Page::Transfers),
            (0x34, true, false) => Shortcut::Go(Page::Timeline),
            (0xBC, true, false) => Shortcut::Go(Page::Settings),
            (0x25, false, true) => Shortcut::Back,
            (0x71, false, false) => Shortcut::Rename,
            (0x2E, false, false) => Shortcut::Delete,
            _ => return None,
        })
    }
}

fn nav_hint(page: Page, folded: bool) -> pages::Desc {
    pages::nav_desc(page, folded).keys(Shortcut::Go(page).words())
}

/// Whether a key press in the search or name field is the window's, not the field's.
pub(crate) fn is_window_shortcut(vk: u16, ctrl: bool, alt: bool) -> bool {
    let key = Shortcut::of(vk, ctrl, alt);
    key.is_some_and(|k| !matches!(k, Shortcut::Rename | Shortcut::Delete))
}

/// The phone F2 renames: the one with the focus, else the default one.
fn rename_of(page: Page, focused: Option<u32>, m: &pages::devices::DevicesModel) -> Option<usize> {
    let on_row = focused.and_then(|id| {
        pages::combined::menu_phone(page, id, m)
            .or_else(|| pages::devices::phone_of_hit(id).filter(|_| page == Page::Devices))
    });
    let k = on_row.or(m.default).unwrap_or(0);
    (k < m.devices.len()).then_some(k)
}

/// The files of a drop, and the drop's memory given back.
fn dropped_files(drop: HDROP) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    // SAFETY: the HDROP is the caller's own; each name is read into a buffer of the size the shell reported,
    // then the handle is released with DragFinish.
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            files.push(std::path::PathBuf::from(String::from_utf16_lossy(
                &buf[..len],
            )));
        }
        DragFinish(drop);
    }
    files
}

/// Does what a shortcut says; false when this press is none of them.
fn shortcut_key(hwnd: HWND, vk: u16, lparam: isize) -> bool {
    // SAFETY: plain keyboard state queries. Alt is asked too: AltGr arrives as Ctrl and Alt, and types.
    let (ctrl, alt) = unsafe { (GetKeyState(0x11) < 0, GetKeyState(0x12) < 0) };
    let Some(key) = Shortcut::of(vk, ctrl, alt) else {
        return false;
    };
    // Held down: once, not a file picker for every repeat.
    if is_key_repeat(lparam) {
        return true;
    }
    // An open name field ends here, so it is not carried to another page.
    if key != Shortcut::Rename && RENAME.with(|n| n.borrow().is_some()) {
        // SAFETY: focus to our own window; the field's EN_KILLFOCUS does the rest.
        let _ = unsafe { SetFocus(Some(hwnd)) };
        RENAME.with(|n| n.borrow_mut().take());
    }
    match key {
        Shortcut::Search => {
            with(hwnd, |st| {
                let here = st.page == Page::Transfers && st.model.transfers.searchable();
                // The Transfers field scrolls with its rows: bring it back into view.
                if here {
                    st.scroll[Page::Transfers.index()].jump(0.0);
                }
                if !here && !matches!(st.page, Page::Timeline | Page::Settings) {
                    switch(st, Page::Timeline);
                }
            });
            perform(hwnd, None);
            with_search(|sb| sb.focus());
        }
        Shortcut::SendFiles => perform(
            hwnd,
            Some(pages::Action::Flyout(crate::flyout::Action::SendFiles)),
        ),
        Shortcut::Go(p) => {
            with(hwnd, |st| switch(st, p));
            perform(hwnd, None);
        }
        Shortcut::Back => {
            // A page over its list (Settings, narrow) has a Back control of its own.
            let link = with(hwnd, |st| {
                let (_, hits) = layout_now(hwnd, st);
                hits.iter()
                    .find(|h| {
                        pages::describe(st.page, h, &st.model).is_some_and(|d| d.name == "Back")
                    })
                    .map(|h| h.id)
            });
            match link.flatten() {
                Some(id) => activate(hwnd, Target::Hit(id)),
                None => {
                    with(hwnd, |st| {
                        if let Some(p) = st.came_from {
                            switch(st, p);
                        }
                    });
                    perform(hwnd, None);
                }
            }
        }
        Shortcut::Rename => {
            let k = with(hwnd, |st| {
                let focused = st.focus.and_then(target_of).and_then(|t| match t {
                    Target::Hit(id) => Some(id),
                    _ => None,
                });
                let k = rename_of(st.page, focused, &st.model.devices);
                k.inspect(|_| switch(st, Page::Devices))
            });
            if let Some(k) = k.flatten() {
                perform(hwnd, Some(pages::Action::StartRename(k)));
            }
        }
        // The list takes it first (`list_key`).
        Shortcut::Delete => return false,
    }
    true
}

/// The received file of the row under a point, when it can be pulled out.
fn file_at(st: &State, f: &Frame, hits: &[Hit], x: f32, y: f32) -> Option<String> {
    if !f.on_page(x, y) {
        return None;
    }
    let target = target_at(f, hits, search_now(st, f), x, y);
    let r = scrolled(f.content, st.scale, &st.scroll[st.page.index()]);
    let view = view_of(st.page, f);
    let path = match st.page {
        Page::Timeline => {
            let Some(Target::Hit(id)) = target else {
                return None;
            };
            let key = timeline::row_key_of(id, &st.model.timeline)?;
            row_by_key(&st.model.timeline, key)?.file
        }
        Page::Home => {
            let m = &st.model.home;
            let id = pages::combined::bubble_at(r, view, st.scale, m, (x, y))?;
            pages::combined::entry_of_hit(id, m)?.path.clone()
        }
        Page::Transfers if target.is_none() => {
            let m = &st.model.transfers;
            let p = pages::transfers::row_at_point(r, view, st.scale, m, (x, y))?;
            let row = m.rows.get(p)?;
            let arrived = !row.outgoing && row.kind == pages::transfers::Kind::Done;
            let path = row.path.as_ref().filter(|_| arrived)?;
            Some(path.to_string_lossy().into_owned())
        }
        _ => None,
    };
    let missing = |p: &str| timeline::files::lookup(p) == timeline::FileState::Missing;
    path.filter(|p| crate::drag_out::can_drag(Some(p), missing))
}

/// Starts the drag once the held pointer is far enough from where it went down.
fn drag_row(hwnd: HWND, x: i32, y: i32, held: bool) -> bool {
    // SAFETY: plain metric queries.
    let distance = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
    let path = with(hwnd, |st| {
        if !held {
            st.drag_file = None;
        }
        let (_, down) = st.drag_file.as_ref()?;
        if !crate::drag_out::drag_starts(*down, (x, y), distance) {
            return None;
        }
        st.pressed = None;
        st.pressed_does = None;
        st.drag_file.take().map(|d| d.0)
    })
    .flatten();
    let Some(path) = path else { return false };
    // SAFETY: our own capture and window. The window takes no files while its own file is out, so a row
    // let go over Relay is not sent to the phone.
    unsafe {
        let _ = ReleaseCapture();
        DragAcceptFiles(hwnd, false);
        crate::drag_out::drag(hwnd, &path);
        DragAcceptFiles(hwnd, true);
    }
    repaint(hwnd);
    true
}

/// Ctrl+A, Esc and Delete on History and Transfers. The search and name fields keep these keys: they
/// have the keyboard themselves, so none of them arrives here.
fn list_key(hwnd: HWND, vk: u16, ctrl: bool) -> bool {
    let done = with(hwnd, |st| {
        let focused = st.focus.and_then(target_of).and_then(|t| match t {
            Target::Hit(id) => Some(id),
            _ => None,
        });
        match st.page {
            Page::Timeline => {
                if vk == 0x41 && ctrl {
                    st.sel = st.model.timeline.row_keys();
                } else if vk == 0x1B && !st.sel.is_empty() {
                    st.sel.clear();
                } else if vk == 0x2E {
                    let mut keys = st.sel.clone();
                    if keys.is_empty() {
                        let row = |id| {
                            st.model
                                .timeline
                                .row_keys()
                                .into_iter()
                                .find(|&k| timeline::hit_ids(k).contains(&id))
                        };
                        keys.extend(focused.and_then(row));
                    }
                    return (!keys.is_empty()).then_some(Some((keys, Vec::new(), Vec::new())));
                } else {
                    return None;
                }
                let exp = st.model.timeline.exp.clone();
                rebuild_timeline(st, &exp);
                Some(None)
            }
            Page::Transfers => {
                let mut m = st.model.transfers.clone();
                if vk == 0x41 && ctrl {
                    pages::transfers::set_selection(m.keys());
                    st.model.transfers.selected = m.keys();
                } else if vk == 0x1B && !m.selected.is_empty() {
                    pages::transfers::clear_selection();
                    st.model.transfers.selected.clear();
                } else if vk == 0x2E {
                    if m.selected.is_empty() {
                        let p = focused.and_then(pages::transfers::row_of_hit)?;
                        m.selected.extend(m.keys().get(p).cloned());
                    }
                    let (ids, queued) = pages::transfers::delete_of(&m);
                    let any = !ids.is_empty() || !queued.is_empty();
                    return any.then_some(Some((Vec::new(), ids, queued)));
                } else {
                    return None;
                }
                Some(None)
            }
            _ => None,
        }
    })
    .flatten();
    match done {
        None => false,
        Some(None) => {
            fit_scroll(hwnd);
            repaint(hwnd);
            true
        }
        Some(Some((rows, ids, queued))) => {
            if rows.is_empty() {
                delete_transfers(hwnd, ids, queued);
            } else {
                delete_rows(hwnd, &rows);
            }
            true
        }
    }
}

/// Takes the rows `keys` out of History at once, as one step that one Undo brings back.
pub(crate) fn delete_rows_in(
    t: &mut crate::timeline::Store,
    hidden: &mut std::collections::HashSet<u32>,
    count: &mut usize,
    keys: &[u32],
) {
    *count += t.remove_where(|e| keys.contains(&pages::timeline::entry_key(e)));
    hidden.extend(keys);
}

/// Keys that act on the focus ring; false when nothing is focused (the key
/// then scrolls as before). Runs the Timeline fold outside the borrow.
fn arrow_key(hwnd: HWND, vk: u16) -> bool {
    use focus::Move;
    let now = Instant::now();
    let mv = match vk {
        k if k == VK_UP.0 => Some(Move::Prev),
        k if k == VK_DOWN.0 => Some(Move::Next),
        k if k == VK_HOME.0 => Some(Move::First),
        k if k == VK_END.0 => Some(Move::Last),
        _ => None,
    };
    const VK_ESC: u16 = 0x1B;
    const VK_LEFT: u16 = 0x25;
    const VK_RIGHT: u16 = 0x27;
    let fold = (vk == VK_LEFT || vk == VK_RIGHT).then_some(vk == VK_RIGHT);
    if mv.is_none() && fold.is_none() && vk != VK_ESC {
        return false;
    }
    enum Out {
        None,
        Moved(u32),
        Fold(Target),
        Cleared,
    }
    let out = with(hwnd, |st| {
        // What lies over the page closes, ring or no ring.
        if vk == VK_ESC && (st.side.over || st.panel) {
            let (w, h) = client_size(hwnd);
            if st.side.over {
                slide_side(st, w, h, |side| side.over = false);
            }
            st.panel = false;
            home_flags(w, st.scale, false, &mut st.model);
            st.focus = None;
            return Out::Cleared;
        }
        if vk == VK_ESC && st.page == Page::Settings && st.query.trim().is_empty() {
            let (w, h) = client_size(hwnd);
            let f = st.frame(w, h);
            let narrow = settings::narrow(f.content.right - f.content.left, st.scale);
            if narrow && st.model.settings.open {
                list_settings(st);
                return Out::Cleared;
            }
        }
        let Some(cur) = st.focus else {
            return Out::None;
        };
        if vk == VK_ESC {
            st.focus = None;
            return Out::Cleared;
        }
        if let Some(right) = fold {
            let Some(Target::Hit(id)) = target_of(cur) else {
                return Out::None;
            };
            let (_, hits) = layout_now(hwnd, st);
            let open = hits
                .iter()
                .find(|h| h.id == id)
                .and_then(|h| pages::describe(st.page, h, &st.model).and_then(|d| d.expanded));
            return match open.and_then(|o| focus::header_key(o, right)) {
                Some(_) => Out::Fold(Target::Hit(id)),
                None => Out::None,
            };
        }
        let mv = mv.unwrap_or(Move::Next);
        let (_, hits) = layout_now(hwnd, st);
        let in_nav = cur < HIT_BASE;
        let order: Vec<u32> = if in_nav {
            let (w, h) = client_size(hwnd);
            let nav = st.frame(w, h).nav;
            nav.iter().map(|n| focus_id(Target::Nav(n.1))).collect()
        } else {
            usable(st.page, hits, &st.model)
                .iter()
                .map(|h| focus_id(Target::Hit(h.id)))
                .collect()
        };
        match focus::step(&order, Some(cur), mv) {
            Some(n) => {
                st.focus = Some(n);
                st.keys_hint = true;
                reveal_focus(hwnd, st, now);
                Out::Moved(n)
            }
            None => Out::None,
        }
    });
    match out {
        Some(Out::Moved(id)) => crate::uia::raise_focus(hwnd, id),
        Some(Out::Fold(t)) => {
            activate(hwnd, t);
            return true;
        }
        Some(Out::Cleared) => {
            save_rect(hwnd);
            // A closed panel gives the message box back.
            fit_scroll(hwnd);
            sync_search(hwnd);
        }
        _ => return false,
    }
    sync_timer(hwnd);
    repaint(hwnd);
    true
}

/// How far (logical px) a new page rises into place.
const PAGE_TRAVEL: f32 = 12.0;

fn switch(st: &mut State, page: Page) {
    // Coming to Settings, or asking for it again, shows its list first.
    if page == Page::Settings {
        list_settings(st);
    }
    if st.page == page {
        return;
    }
    st.rows_live = false;
    st.was = None;
    st.came_from = Some(st.page);
    st.page = page;
    st.panel = false;
    if page == Page::Home {
        // Opens at the newest entry.
        st.scroll[page.index()] = Scroll::new(0.0, 0.0);
    }
    st.enter = Some(crate::ease::Enter::start_with(
        fluent::reduced_motion(),
        Instant::now(),
        motion::NORMAL_MS,
        PAGE_TRAVEL,
    ));
    st.pressed = None;
    // A focused hit belonged to the old page.
    if st.focus.is_some_and(|id| id >= HIT_BASE) {
        st.focus = None;
    }
}

/// The Timeline list for the host's entries, the user's open days, the
/// search and the rows waiting to be deleted.
fn rebuild_timeline(st: &mut State, exp: &pages::timeline_view::Expansion) {
    let mut base = st.tl_base.with_expansion(exp);
    base.filter = st.tfilter;
    let mut shown = base.filtered(&st.tquery, &st.hidden);
    // A row that is not on screen is never ticked, so Delete cannot take what is not seen.
    let keys = shown.row_keys();
    st.sel.retain(|k| keys.contains(k));
    shown.selected = st.sel.clone();
    // The base list's "10 min ago" is as old as the base.
    shown.retime(crate::timeline::now_unix());
    st.model.timeline = Arc::new(shown);
    // A popup whose row went away goes too (review focus 2): Details when the row is deleted, the
    // row menu when its row is no longer drawn. Closing is posted: this runs inside a borrow.
    let (all, hidden) = (st.tl_base.clone(), &st.hidden);
    DETAILS.drop_unless(|k| history_has(&all, hidden, k));
    let shown = st.model.timeline.clone();
    let on_history = st.page == Page::Timeline;
    if menu_row_gone(st.menu_row, |k| {
        if on_history {
            row_by_key(&shown, k).is_some()
        } else {
            history_has(&all, &st.hidden, k)
        }
    }) {
        st.menu_row = None;
        crate::menu::close_later(HWND(st.hwnd as *mut _));
    }
}

/// Remembers the open and closed days across restarts (only days still in
/// the history are kept).
fn save_days(hwnd: HWND) {
    let Some(host) = HOST.get() else { return };
    let Some(text) = with(hwnd, |st| st.model.timeline.exp.encode(&st.tl_base.days())) else {
        return;
    };
    let changed = host.settings.lock().is_ok_and(|mut s| {
        let changed = s.timeline_days != text;
        s.timeline_days = text;
        changed
    });
    if changed {
        crate::ui::save_or_tell(&host.settings, &host.settings_path, &host.log);
    }
}

/// Opens or closes Timeline days through `change`, keeping what the user
/// was looking at where it was (a day closing above must not make the page
/// jump); the scroll range is re-measured and clamped.
fn retimeline(
    hwnd: HWND,
    change: impl FnOnce(&mut pages::timeline_view::Expansion, &timeline::TimelineModel),
) {
    let before = with(hwnd, |st| history_now(st));
    let anchor = with(hwnd, |st| {
        let ix = Page::Timeline.index();
        let anchor = st.model.timeline.anchor(st.scroll[ix].offset);
        let mut exp = st.model.timeline.exp.clone();
        change(&mut exp, &st.model.timeline);
        rebuild_timeline(st, &exp);
        anchor
    })
    .flatten();
    save_days(hwnd);
    fit_scroll(hwnd);
    with(hwnd, |st| {
        let held = anchor.and_then(|a| st.model.timeline.restore(&a));
        let sc = &mut st.scroll[Page::Timeline.index()];
        match held {
            Some(o) => sc.jump(o),
            None => sc.clamp(),
        }
    });
    cross_history(hwnd, before);
}

/// The fold button and Ctrl+B. Where the bar fits beside two columns the choice is kept; in a narrower window it opens
/// until folded again, and the page moves aside for it.
fn toggle_side(hwnd: HWND) {
    let (w, h) = client_size(hwnd);
    let kept = with(hwnd, |st| {
        if fluent::look() != crate::look::Look::Relay {
            return None;
        }
        if w >= SIDE_FROM * st.scale {
            let folded = !st.side.folded;
            slide_side(st, w, h, |side| side.folded = folded);
            Some(folded)
        } else {
            let over = !st.side.over;
            slide_side(st, w, h, |side| side.over = over);
            None
        }
    })
    .flatten();
    if let (Some(folded), Some(host)) = (kept, HOST.get()) {
        if let Ok(mut s) = host.settings.lock() {
            s.side_folded = folded;
        }
        crate::ui::save_or_tell(&host.settings, &host.settings_path, &host.log);
    }
    fit_scroll(hwnd);
    sync_search(hwnd);
    repaint(hwnd);
    sync_timer(hwnd);
}

/// A click, Enter or Space on `t`.
fn activate(hwnd: HWND, t: Target) {
    run_target(hwnd, t);
    // A Settings page opened or left is kept at once.
    save_rect(hwnd);
}

fn run_target(hwnd: HWND, t: Target) {
    if t == Target::Fold {
        toggle_side(hwnd);
        return;
    }
    let (w, _) = client_size(hwnd);
    if t == Target::Undo {
        with(hwnd, |st| st.focus = None);
        undo_delete(hwnd);
        return;
    }
    if let Target::Hit(id) = t {
        if tick_row(hwnd, id) {
            return;
        }
        let delete = with(hwnd, |st| {
            (st.page == Page::Transfers && pages::transfers::is_delete(id))
                .then(|| pages::transfers::delete_of(&st.model.transfers))
        });
        if let Some((ids, queued)) = delete.flatten() {
            delete_transfers(hwnd, ids, queued);
            return;
        }
    }
    let action = with(hwnd, |st| match t {
        Target::Fold | Target::Undo => None,
        Target::Nav(p) => {
            switch(st, p);
            None
        }
        Target::Hit(id) => {
            let (_, hits) = layout_now(hwnd, st);
            match hits
                .iter()
                .find(|h| h.id == id)
                .and_then(|h| pages::click(st.page, h, &st.model))
            {
                Some(pages::Action::Go(Page::Home)) if st.page == Page::Home => {
                    st.panel = !st.panel;
                    home_flags(w, st.scale, st.panel, &mut st.model);
                    None
                }
                Some(pages::Action::Go(p)) => {
                    switch(st, p);
                    None
                }
                Some(pages::Action::OpenPhone(i)) => {
                    switch(st, Page::Home);
                    Some(pages::Action::MakeDefault(i))
                }
                other => other,
            }
        }
    })
    .flatten();
    perform(hwnd, action);
}

/// Unfolds or folds a message on Home. The button stays where it was when its bubble folds, and what is being
/// read stays put when it unfolds, also at the newest entry.
fn show_more(hwnd: HWND, id: u32) {
    let was = with(hwnd, |st| {
        let open = &mut st.model.home.open_texts;
        match open.iter().position(|&x| x == id) {
            Some(k) => {
                open.remove(k);
            }
            None => open.push(id),
        }
        let sc = &st.scroll[Page::Home.index()];
        (sc.offset, sc.content)
    });
    fit_scroll(hwnd);
    with(hwnd, |st| {
        let sc = &mut st.scroll[Page::Home.index()];
        if let Some((offset, content)) = was {
            sc.jump(offset + (sc.content - content).min(0.0));
            sc.clamp();
        }
    });
    repaint(hwnd);
}

/// What a click or a menu entry asked for, outside the state borrow: the host posts to the tray window,
/// and the search box sends notifications back here.
fn perform(hwnd: HWND, action: Option<pages::Action>) {
    match action {
        Some(pages::Action::DeleteSelected) => {
            let keys = with(hwnd, |st| st.sel.clone()).unwrap_or_default();
            delete_rows(hwnd, &keys);
        }
        Some(pages::Action::ShowSelected) => {
            let path = with(hwnd, |st| {
                st.model.timeline.selected_file().map(str::to_owned)
            });
            if let (Some(p), Some(host)) = (path.flatten(), HOST.get()) {
                (host.act)(pages::Action::ShowInFolder(p));
            }
        }
        Some(pages::Action::TimelineFilter(f)) => {
            with(hwnd, |st| {
                st.tfilter = f;
                let exp = st.model.timeline.exp.clone();
                rebuild_timeline(st, &exp);
            });
            fit_scroll(hwnd);
        }
        Some(pages::Action::TimelineDay(day)) => retimeline(hwnd, |exp, m| {
            exp.toggle(&m.days(), day);
        }),
        Some(pages::Action::PhoneMenu) => menu_below(hwnd, pages::combined::MORE),
        Some(pages::Action::TimelineAll(open)) => retimeline(hwnd, |exp, m| {
            exp.set_all(&m.days(), open);
        }),
        // Below the "..." button that asked.
        Some(pages::Action::TimelineMenu(key)) => menu_below(hwnd, timeline::more_id(key)),
        Some(pages::Action::TimelineDetails(key)) => show_details(hwnd, key),
        Some(pages::Action::SettingsPage(p)) => {
            with(hwnd, |st| {
                if st.sub != p {
                    let now = Instant::now();
                    // From where the mark is drawn: it may still be on its way here.
                    let here = settings::place_of(st.sub).unwrap_or(0) as f32;
                    let from = st
                        .moving
                        .iter()
                        .find_map(|(m, a)| match m {
                            Motion::Sub(from) => Some(from + (here - from) * a.value(now)),
                            _ => None,
                        })
                        .unwrap_or(here);
                    let reduced = fluent::reduced_motion();
                    start_moving(&mut st.moving, Motion::Sub(from), reduced, now);
                }
                st.sub = p;
                st.model.settings.sub = p;
                rewind_settings(st);
            });
            // Narrow, the page takes the list's place (the one already picked too), so its link's ring goes.
            let (w, h) = client_size(hwnd);
            with(hwnd, |st| {
                let f = st.frame(w, h);
                if settings::narrow(f.content.right - f.content.left, st.scale) {
                    st.focus = None;
                    rewind_settings(st);
                }
                st.model.settings.open = true;
            });
            sync_timer(hwnd);
            // Picking a page ends a search (EN_CHANGE clears the query).
            with_search(|sb| {
                if !sb.text().is_empty() {
                    sb.set_text("");
                }
            });
            // The Camera page shows the camera status: measure it now.
            refresh();
            fit_scroll(hwnd);
        }
        Some(pages::Action::SendDraft) => send_draft(hwnd),
        Some(pages::Action::ShowMore(id)) => show_more(hwnd, id),
        Some(pages::Action::Newest) => {
            with(hwnd, |st| {
                let sc = &mut st.scroll[Page::Home.index()];
                sc.ease_to(sc.content - sc.view, Instant::now());
            });
            sync_timer(hwnd);
            repaint(hwnd);
        }
        Some(pages::Action::StartRename(k)) => {
            let name = with(hwnd, |st| {
                st.model.devices.devices.get(k).map(|d| d.0.clone())
            });
            if let Some(name) = name.flatten() {
                RENAME.with(|n| *n.borrow_mut() = Some((k, name)));
                sync_search(hwnd);
                with_search(|sb| sb.focus());
                repaint(hwnd);
            }
        }
        // One row taken off the list has the same Undo as several.
        Some(pages::Action::TransferDismiss(id)) => delete_transfers(hwnd, vec![id], Vec::new()),
        Some(a) => {
            if let Some(host) = HOST.get() {
                (host.act)(a);
            }
        }
        None => {}
    }
    sync_search(hwnd);
    note_page(hwnd);
    // Settings may have gone back to its shorter list without the page changing.
    if with(hwnd, |st| st.page == Page::Settings) == Some(true) {
        fit_scroll(hwnd);
    }
    repaint(hwnd);
}

/// Home's pictures: made by the shell on a thread of their own, at most [`pictures::HELD`] in memory.
mod pictures {
    use std::sync::{Arc, Mutex};

    use windows::{
        core::HSTRING,
        Win32::{
            Foundation::{HWND, SIZE},
            Graphics::Gdi::{
                DeleteObject, GetDC, GetDIBits, GetObjectW, InvalidateRect, ReleaseDC, BITMAP,
                BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
            },
            System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
            UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT},
        },
    };

    pub const HELD: usize = 12;

    /// Pixels, top row first, 4 bytes each.
    pub struct Picture {
        pub w: u32,
        pub h: u32,
        pub bgra: Vec<u8>,
    }

    /// By file, the one used last at the end; `None` while it is being made or when it cannot be.
    #[derive(Default)]
    pub struct Cache(Vec<(String, Option<Arc<Picture>>)>);

    impl Cache {
        /// What is held for `path`; `Err` the first time, when it has to be made.
        pub fn take(&mut self, path: &str) -> Result<Option<Arc<Picture>>, ()> {
            if let Some(k) = self.0.iter().position(|e| e.0 == path) {
                let e = self.0.remove(k);
                let held = e.1.clone();
                self.0.push(e);
                return Ok(held);
            }
            if self.0.len() >= HELD {
                self.0.remove(0);
            }
            self.0.push((path.to_owned(), None));
            Err(())
        }

        /// Keeps what was made, unless its place has gone meanwhile (pushed out, or the window closed).
        pub fn put(&mut self, path: &str, made: Option<Picture>) {
            if let Some(e) = self.0.iter_mut().find(|e| e.0 == path) {
                e.1 = made.map(Arc::new);
            }
        }

        #[cfg(test)]
        pub fn len(&self) -> usize {
            self.0.len()
        }
    }

    static CACHE: Mutex<Cache> = Mutex::new(Cache(Vec::new()));

    fn cache() -> std::sync::MutexGuard<'static, Cache> {
        CACHE.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The picture of `path` if it is ready; else it is made, and `window` repainted when it is.
    pub fn want(path: &str, window: Option<isize>) -> Option<Arc<Picture>> {
        let held = cache().take(path);
        if held.is_err() {
            let path = path.to_owned();
            std::thread::spawn(move || {
                let made = load(&path);
                cache().put(&path, made);
                if let Some(w) = window {
                    // SAFETY: a repaint request; a window that has closed meanwhile just fails it.
                    let _ = unsafe { InvalidateRect(Some(HWND(w as *mut _)), None, false) };
                }
            });
        }
        held.ok().flatten()
    }

    /// All of them freed: the window closed.
    pub fn clear() {
        cache().0.clear();
    }

    /// Makes `path`'s picture now, for an offscreen render.
    #[cfg(test)]
    pub fn load_now(path: &str) {
        let _ = cache().take(path);
        let made = std::thread::scope(|t| t.spawn(|| load(path)).join().ok().flatten());
        cache().put(path, made);
    }

    /// The shell's thumbnail of `path`, no larger than a picture's box at 200 %. A missing or unreadable file is none.
    fn load(path: &str) -> Option<Picture> {
        // SAFETY: COM for this thread of our own, undone below after every COM object is dropped.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let made = thumbnail(path);
        if com.is_ok() {
            // SAFETY: pairs the successful initialise above.
            unsafe { CoUninitialize() };
        }
        made
    }

    fn thumbnail(path: &str) -> Option<Picture> {
        // SAFETY: the bitmap is ours until deleted; GetDIBits writes exactly the w*h*4 bytes the header asks for.
        unsafe {
            let item: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
            let size = SIZE { cx: 480, cy: 320 };
            let bmp = item.GetImage(size, SIIGBF_RESIZETOFIT).ok()?;
            let mut about = BITMAP::default();
            let got = GetObjectW(
                bmp.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&raw mut about).cast()),
            );
            let (w, h) = (about.bmWidth.max(0), about.bmHeight.abs());
            let mut bgra = vec![0u8; w as usize * h as usize * 4];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let screen = GetDC(None);
            let lines = if got != 0 && !bgra.is_empty() {
                GetDIBits(
                    screen,
                    bmp,
                    0,
                    h as u32,
                    Some(bgra.as_mut_ptr().cast()),
                    &mut info,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };
            ReleaseDC(None, screen);
            let _ = DeleteObject(bmp.into());
            (lines == h && h > 0).then_some(Picture {
                w: w as u32,
                h: h as u32,
                bgra,
            })
        }
    }
}

/// Paints the pictures over the marks `combined` drew for them, fitted and in the middle of their boxes.
fn draw_pictures(c: &Canvas, pr: RectF, view: RectF, model: &pages::Model) {
    let s = c.s;
    let boxes = pages::combined::pictures(pr, view, s, &model.home);
    if boxes.is_empty() {
        return;
    }
    let window = current().map(|h| h.0 as isize);
    let area = pages::combined::rows_area(pr, view, s, &model.home);
    fluent::clipped(c, area, || {
        for (r, path) in boxes {
            let Some(p) = pictures::want(&path, window) else {
                continue;
            };
            let k = ((r.right - r.left) / p.w as f32).min((r.bottom - r.top) / p.h as f32);
            let (w, h) = ((p.w as f32 * k).round(), (p.h as f32 * k).round());
            let to = rectf(r.left, r.top, r.left + w, r.top + h);
            round_rect(c, &to, Some((c.p.card, 1.0)), None, 0.0, false);
            let size = D2D_SIZE_U {
                width: p.w,
                height: p.h,
            };
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            // SAFETY: the pixels are `h` rows of `w` BGRA pixels, the pitch given; the bitmap copies them.
            unsafe {
                if let Ok(b) =
                    c.dc.CreateBitmap(size, Some(p.bgra.as_ptr().cast()), p.w * 4, &props)
                {
                    c.dc.DrawBitmap(
                        &b,
                        Some(&to),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            }
        }
    });
}

/// What `paint` needs, copied out of the state.
struct Snapshot {
    side: SideBar,
    look: crate::look::Look,
    page: Page,
    model: Model,
    active: bool,
    maximized: bool,
    cap_hover: Option<u32>,
    cap_pressed: Option<u32>,
    /// Each lit control and how strongly (0 to 1).
    glow: Vec<(Target, f32)>,
    focus: Option<u32>,
    scroll: Scroll,
    /// Scrollbar fade (0 = thin) and whether the thumb is being dragged.
    bar_t: f32,
    bar_look: Look,
    pressed: Option<Target>,
    /// Rows waiting for their delete (the undo bar shows).
    undo: usize,
    /// The Undo bar is for rows of Transfers (kept while it goes down).
    from_transfers: bool,
    /// The search field as this frame draws it, if the page shows one.
    search: Option<search_box::FieldSnap>,
    /// What is on its way, and how far (0 to 1).
    moving: Vec<(Motion, f32)>,
    /// The side bar's mark while it glides.
    mark: Option<RectF>,
    /// How far the page has arrived after a change.
    enter: crate::ease::Fx,
}

fn paint(hwnd: HWND) {
    let now = Instant::now();
    // SAFETY: plain query on our own window.
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    // Where the side bar's mark is in this frame; a glide set off here asks for its frames.
    let mark = with(hwnd, |st| {
        let count = st.undo.as_ref().map_or(0, |u| u.count);
        let reduced = fluent::reduced_motion();
        follow_undo(&mut st.undo_was, &mut st.moving, count, reduced, now);
        let (w, h) = client_size(hwnd);
        let f = st.frame(w, h);
        let phone = st.model.devices.default.filter(|_| st.page == Page::Home);
        let at = (st.page, phone.unwrap_or(0));
        let to = page_mark(&f, st.page, st.scale, &st.model);
        let reduced = fluent::reduced_motion();
        let here = follow_mark(&mut st.mark, &mut st.moving, at, to, reduced, now);
        here.filter(|_| st.moving.iter().any(|m| matches!(m.0, Motion::Mark(_))))
    })
    .flatten();
    sync_timer(hwnd);
    let snap = with(hwnd, |st| Snapshot {
        enter: st.enter.map_or(crate::ease::Fx::REST, |e| e.fx(now)),
        side: st.side,
        look: fluent::look(),
        page: st.page,
        model: {
            let mut model = st.model.clone();
            let t = st
                .moving
                .iter()
                .find(|m| matches!(m.0, Motion::List { .. }));
            model.was = t.and_then(|(_, a)| {
                let t = a.value(now);
                st.was.clone().map(|w| pages::Was { t, ..w })
            });
            model
        },
        active: st.active,
        maximized,
        cap_hover: st.cap_hover,
        cap_pressed: st.cap_pressed,
        glow: st.glow.iter().map(|(t, a)| (*t, a.value(now))).collect(),
        focus: st.focus,
        scroll: st.scroll[st.page.index()].clone(),
        bar_t: st.bar_fade.value(now),
        bar_look: if st.bar_drag() {
            Look::Pressed
        } else if st.bar_hover {
            Look::Hover
        } else {
            Look::Idle
        },
        pressed: st.pressed,
        undo: st.undo.as_ref().map_or(0, |u| u.count),
        from_transfers: st.undo_transfers,
        search: None,
        moving: st.moving.iter().map(|(m, a)| (*m, a.value(now))).collect(),
        mark,
    })
    .map(|mut snap| {
        snap.model.settings.motion = settings_motion(&snap.moving);
        snap
    });
    // The search field: placed where this frame puts it (History's scrolls), then measured.
    let mut snap = snap;
    let place = with(hwnd, |st| {
        let (w, h) = client_size(hwnd);
        let f = st.frame(w, h);
        search_now(st, &f).map(|r| (r, st.scale))
    })
    .flatten();
    if let (Some(sn), Some((r, s))) = (snap.as_mut(), place) {
        // Only Home's message has a button in its end (a phone's new name is typed in the same box).
        let tail = if sn.page == Page::Home {
            pages::combined::BUTTON_H
        } else {
            0.0
        };
        sn.search = with_search(|sb| {
            sb.place(r, s);
            search_box::FieldSnap { tail, ..sb.snap() }
        });
    }
    let t_draw = Instant::now();
    let painted = SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        match (snap.as_ref(), slot.as_mut()) {
            (Some(snap), Some((h, surface))) if *h == hwnd.0 as isize => {
                fluent::paint_with(surface, hwnd, |c, area| draw(c, area, snap));
                true
            }
            _ => false,
        }
    });
    if !painted {
        // Nothing to draw with (yet): validate so WM_PAINT does not repeat.
        // SAFETY: our own window.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
        return;
    }
    #[cfg(test)]
    PAINTS.with(|p| {
        let at = snap.as_ref().map_or(0.0, |s| s.scroll.offset);
        p.borrow_mut().push((now, Instant::now(), at));
    });
    if !FIRST_PAINT.swap(true, Ordering::Relaxed) {
        let draw_ms = t_draw.elapsed().as_millis();
        let (ms, t) =
            with(hwnd, |st| (st.opened.elapsed().as_millis(), st.timing)).unwrap_or_default();
        if let Some(host) = HOST.get() {
            host.log.line(&format!(
                "UI main window first paint {ms} ms (window {} ms, surface {} ms, draw {draw_ms} ms)",
                t.window_ms, t.surface_ms
            ));
        }
    }
}

/// The shared accent ring just outside `r`.
use fluent::focus_ring;

/// The side bar: in Relay's look a panel with the fold button, the phones and the pages; else the rail.
fn draw_side_bar(c: &mut Canvas, f: &Frame, snap: &Snapshot) {
    let (s, p) = (c.s, c.p);
    // The Relay side bar is a glass panel with the devices above the pages.
    if let Some(panel) = f.bar {
        if !crate::lens::bar(c, panel, RADIUS[3]) {
            round_rect(
                c,
                &panel,
                Some((p.card, 1.0)),
                Some(p.stroke),
                fluent::pane_radius(c),
                false,
            );
        }
    }
    // While it glides the one mark is drawn here and no row marks itself.
    let mark = snap.mark;
    if let Some(r) = mark {
        widgets::draw_selection(c, r);
    }
    if let Some(block) = f.side {
        let home = snap.page == Page::Home && mark.is_none();
        pages::combined::side_draw(c, block, &snap.model, home);
        for h in side_hits(f, s, &snap.model) {
            let mark = pages::combined::mark_of(h.r, s);
            if let Some(a) = tint(snap, Target::Hit(h.id)) {
                let round = fluent::shape_radius(c, &mark);
                round_rect(c, &mark, Some((p.text, a)), None, round, false);
            }
            if snap.focus == Some(focus_id(Target::Hit(h.id))) {
                focus_ring(c, mark);
            }
        }
    }

    if let Some(r) = f.fold {
        let round = fluent::pill(&r);
        if let Some(a) = tint(snap, Target::Fold) {
            round_rect(c, &r, Some((p.text, a)), None, round, false);
        }
        fluent::icon_sized(c, Font::IconLarge, FOLD_GLYPH, r, p.text);
        if snap.focus == Some(FOLD_FOCUS) {
            fluent::focus_ring_around(c, r, round);
        }
    }

    // Nav rail.
    for (r, page) in &f.nav {
        let selected = *page == snap.page;
        if let Some(a) = tint(snap, Target::Nav(*page)).filter(|_| !selected) {
            round_rect(c, r, Some((p.text, a)), None, fluent::row_radius(c), false);
        }
        if mark.is_some() {
            widgets::draw_nav_label(c, *r, page.glyph(), page.label(), selected);
        } else {
            widgets::draw_nav_item(c, *r, page.glyph(), page.label(), selected);
        }
        if snap.focus == Some(focus_id(Target::Nav(*page))) {
            focus_ring(c, *r);
        }
    }
}

/// How dark the light under the pointer lays on `t`: none away from it, deeper while it is held down.
fn tint(snap: &Snapshot, t: Target) -> Option<f32> {
    let lit = snap.glow.iter().find(|g| g.0 == t).map_or(0.0, |g| g.1);
    if lit > 0.0 && snap.pressed == Some(t) {
        return Some(0.12);
    }
    (lit > 0.0).then_some(0.06 * lit)
}

/// Where the pointer's light lies on a control at `r`. A tall row that runs to its card's edges (Relay's rows,
/// and History's in both looks) keeps 4 px clear of them.
fn highlight(relay: bool, has_head: bool, page: Page, s: f32, r: RectF) -> RectF {
    let tall = r.bottom - r.top >= 40.0 * s;
    let in_card = if relay {
        has_head
    } else {
        page == Page::Timeline
    };
    let d = if tall && in_card { SPACE[0] * s } else { 0.0 };
    rectf(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

fn draw(c: &mut Canvas, area: RectF, snap: &Snapshot) {
    // While the side bar slides, its glass and the page's change size in every frame.
    crate::still::moving(snap.side.width.is_some());
    let _fills = fluent::RecordFills::start();
    let (s, p) = (c.s, c.p);
    let f = frame_with(
        snap.look,
        area.right,
        area.bottom,
        s,
        snap.model.devices.devices.len(),
        snap.side,
        snap.page,
    );

    // Content layer: a rounded top-left corner and a hairline edge; its right
    // and bottom edges sit outside the window. Over Mica it is translucent. In the Relay look the page is a pane of
    // its own, whole and beside the side bar.
    let (over, round) = if f.bar.is_some() {
        (0.0, RADIUS[3])
    } else {
        (RADIUS[1] * s * 2.0, RADIUS[1])
    };
    let layer = rectf(
        f.pane.left,
        f.pane.top,
        f.pane.right + over,
        f.pane.bottom + over,
    );
    // The glass (Mica or Relay glass) shows behind the title bar and the rail; the pane is opaque, so
    // every page's text sits on a solid card.
    // In Relay's look every page lays its panes on the wallpaper; a pane over the whole page would hide it.
    if !p.relay {
        round_rect(
            c,
            &layer,
            Some((p.card, 1.0)),
            Some(p.stroke),
            round * s,
            false,
        );
    }

    // Title bar: app name and the caption buttons.
    let title_rgb = if snap.active { p.text } else { p.text2 };
    let tr = rectf(
        16.0 * s,
        f.cap.drag.top,
        f.cap.drag.right,
        f.cap.drag.bottom,
    );
    text(c, Font::Caption, APP_NAME, tr, title_rgb, Align::Left);
    titlebar::draw(
        c,
        &f.cap,
        snap.cap_hover,
        snap.cap_pressed,
        snap.maximized,
        snap.active,
    );

    draw_side_bar(c, &f, snap);

    // The page, clipped to the pane, with an overlay scrollbar.
    let mut pr = scrolled(f.content, s, &snap.scroll);
    pr.top += snap.enter.dy * s;
    pr.bottom += snap.enter.dy * s;
    let mut view = view_of(snap.page, &f);
    if snap.page == Page::Home {
        view.top += snap.enter.dy * s;
        view.bottom += snap.enter.dy * s;
    }
    let hits = pages::layout(snap.page, pr, view, s, &snap.model);
    // Home clips its own conversation; the rest of it never scrolls.
    let clipped = snap.page != Page::Home;
    // Relay's cards reach the page's side: their shadows go on to the side bar.
    let beside = if f.head.is_some() { MARGIN * s } else { 0.0 };
    let clip = rectf(
        f.pane.left - beside,
        f.pane.top,
        f.pane.right,
        f.pane.bottom,
    );
    // SAFETY: clip push/pop pair inside the surface's BeginDraw/EndDraw.
    unsafe {
        if clipped {
            c.dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED)
        }
    };
    // Fading in goes through a layer; the combined Home's lens reads the target, so it only slides.
    let fading = clipped && snap.enter.alpha < 1.0;
    if fading {
        let layer = D2D1_LAYER_PARAMETERS1 {
            contentBounds: clip,
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
            maskTransform: windows_numerics::Matrix3x2::identity(),
            opacity: snap.enter.alpha,
            ..Default::default()
        };
        // SAFETY: popped below, before the clip around it.
        unsafe { c.dc.PushLayer(&layer, None) };
    }
    pages::draw(snap.page, c, pr, view, &snap.model, &hits);
    if snap.page == Page::Home {
        draw_pictures(c, pr, view, &snap.model);
    }
    if fading {
        // SAFETY: pops the layer pushed above.
        unsafe { c.dc.PopLayer() };
    }
    // What is on the head is marked after it is drawn.
    let on_head = |h: &Hit| f.head.is_some() && pages::on_head(f.page, h.id);
    // Hover and pressed fill for any clickable row or button: a tint of the
    // text colour, so it reads on cards, buttons and the page alike; on an
    // accent fill, of its own ink, at a dialog button's strength.
    let hover = |c: &Canvas, head: bool| {
        for &(t, _) in &snap.glow {
            let Target::Hit(id) = t else {
                continue;
            };
            let Some(h) = hits.iter().find(|h| h.id == id && on_head(h) == head) else {
                continue;
            };
            let Some(a) = tint(snap, t) else {
                continue;
            };
            // The shape under it: a button's corner, or in Relay's look a tile's or a tall row's. A row of a card stays
            // clear of the card's round corners.
            let tall = p.relay && h.r.bottom - h.r.top >= 40.0 * s;
            let r = highlight(p.relay, f.head.is_some(), snap.page, s, h.r);
            let radius = if tall {
                fluent::row_radius(c)
            } else {
                fluent::shape_radius(c, &r)
            };
            let (rgb, a) = if fluent::is_filled(&h.r) {
                (p.on_primary, a * 2.0)
            } else {
                (p.text, a)
            };
            round_rect(c, &r, Some((rgb, a)), None, radius, false);
        }
    };
    let focus = |c: &Canvas, head: bool| {
        if let Some(id) = snap.focus.filter(|&id| id >= HIT_BASE) {
            let mut on = hits.iter().filter(|h| on_head(h) == head);
            if let Some(h) = on.find(|h| focus_id(Target::Hit(h.id)) == id) {
                focus_ring(c, highlight(p.relay, f.head.is_some(), snap.page, s, h.r));
            }
        }
    };
    // The History search is on its head; a name is typed in its row, and Transfers searches under the head.
    let field_on_head = f.head.is_some() && !matches!(f.page, Page::Devices | Page::Transfers);
    if let Some(field) = snap.search.as_ref().filter(|_| !field_on_head) {
        search_box::draw_field(c, field);
        if f.page == Page::Home {
            pages::combined::over_field(c, f.content, &snap.model.home);
        }
    }
    // After the field: a button inside it shows its hover.
    hover(c, false);
    if let Some(head) = f.head.filter(|_| p.frost.is_some()) {
        let gap = widgets::grid(true).first * s;
        crate::still::fade(
            c.dc,
            &rectf(clip.left, head.bottom, clip.right, head.bottom + gap),
        );
    }
    // The undo bar rises into place, and sinks back out below the page when its time is over.
    let going = snap.moving.iter().find_map(|&(what, t)| match what {
        Motion::Undo { count, leaving } => Some((count, leaving, t)),
        _ => None,
    });
    let count = match going {
        Some((count, true, _)) => count,
        _ => snap.undo,
    };
    if count > 0 {
        let (bar, button) = undo_rects(&f, s);
        // Right out of the window, shadow and all.
        let travel = area.bottom - bar.top + SPACE[5] * s;
        let dy = going.map_or(0.0, |(_, leaving, t)| {
            travel * if leaving { t } else { 1.0 - t }
        });
        let _moved = (dy != 0.0).then(|| fluent::moved(c, dy));
        let radius = if p.relay {
            fluent::pill(&bar)
        } else {
            fluent::row_radius(c)
        };
        round_rect(c, &bar, Some((p.card, 1.0)), Some(p.stroke), radius, false);
        let from_transfers = snap.from_transfers;
        let msg = if count == 1 {
            if from_transfers {
                "Removed from the list".to_owned()
            } else {
                "Removed from history".to_owned()
            }
        } else {
            format!(
                "{count} items removed from {}",
                if from_transfers {
                    "the list"
                } else {
                    "history"
                }
            )
        };
        let t = rectf(bar.left + SPACE[3] * s, bar.top, button.left, bar.bottom);
        text(c, Font::Body, &msg, t, p.text, Align::Left);
        fluent::button(c, button, "Undo", true);
        if snap.focus == Some(UNDO_FOCUS) {
            focus_ring(c, button);
        }
    }
    focus(c, false);
    draw_scrollbar(c, &f, snap);
    // SAFETY: pops the clip pushed above.
    unsafe {
        if clipped {
            c.dc.PopAxisAlignedClip()
        }
    };
    if let Some(head) = f.head {
        if !crate::lens::bar(c, head, RADIUS[3]) {
            widgets::card(c, head);
        }
        let line = widgets::title_line(f.content, f.pane, s, true);
        pages::draw_head(f.page, c, line, &snap.model);
        hover(c, true);
        if let Some(field) = snap.search.as_ref().filter(|_| field_on_head) {
            search_box::draw_field(c, field);
        }
        focus(c, true);
    }
}

/// The scrollbar: a thin track and thumb that widen on hover or drag. It is
/// always drawn when the page scrolls (lighter at rest).
fn draw_scrollbar(c: &Canvas, f: &Frame, snap: &Snapshot) {
    let (s, p) = (c.s, c.p);
    let (top, len) = track_of(f, s, snap.page, &snap.model);
    let bar = Bar {
        content: snap.scroll.content,
        view: snap.scroll.view,
        offset: snap.scroll.offset,
        top,
        len,
        s,
    };
    let Some((top, len)) = bar.thumb() else {
        return;
    };
    let (l, r) = bar.painted_x(bar_right(f, snap.page, s), snap.bar_t);
    let round = (r - l) / 2.0;
    let track = rectf(l, bar.top, r, bar.top + bar.len);
    round_rect(
        c,
        &track,
        Some((p.stroke, 0.5 + 0.5 * snap.bar_t)),
        None,
        round,
        false,
    );
    let (alpha, rgb) = scrollbar::thumb_color(snap.bar_look, p.text, p.text2);
    let thumb = rectf(l, bar.top + top, r, bar.top + top + len);
    round_rect(c, &thumb, Some((rgb, alpha)), None, round, false);
}

/// One arrow-key step, in logical px.
const LINE: f32 = 48.0;

/// Keys that scroll the page when the window (not the search box) has focus.
fn scroll_key(vk: u16) -> bool {
    [VK_PRIOR, VK_NEXT, VK_HOME, VK_END, VK_UP, VK_DOWN]
        .iter()
        .any(|k| k.0 == vk)
}

fn caption_button(ht: u32) -> bool {
    matches!(ht, HTMINBUTTON | HTMAXBUTTON | HTCLOSE)
}

fn track(hwnd: HWND, nonclient: bool) {
    let mut t = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: if nonclient {
            TME_LEAVE | TME_NONCLIENT
        } else {
            TME_LEAVE
        },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: valid struct for our own window.
    let _ = unsafe { TrackMouseEvent(&mut t) };
}

/// The resize frame Windows hangs outside the screen when maximized.
fn maximized_inset(hwnd: HWND) -> i32 {
    // SAFETY: plain metric queries.
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Remembers the window rect while it is neither maximized nor minimized.
fn note_normal(hwnd: HWND) {
    let mut r = RECT::default();
    // SAFETY: queries on our own window.
    let normal = unsafe {
        !IsZoomed(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetWindowRect(hwnd, &mut r).is_ok()
    };
    if normal {
        with(hwnd, |st| {
            st.normal = Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
        });
    }
}

/// Whether the window is maximised, or goes back to it from the taskbar.
fn is_maximized(hwnd: HWND) -> bool {
    let mut place = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: queries on our own window; `place` carries its size.
    unsafe {
        IsZoomed(hwnd).as_bool()
            || (IsIconic(hwnd).as_bool()
                && GetWindowPlacement(hwnd, &mut place).is_ok()
                && place.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0)
    }
}

/// Writes what the window comes back with to the settings file, if any of it changed.
fn save_rect(hwnd: HWND) {
    let (Some((rect, page, sub, open)), Some(host)) = (
        with(hwnd, |st| {
            (st.normal, st.page, st.sub, st.model.settings.open)
        }),
        HOST.get(),
    ) else {
        return;
    };
    // Not yet on screen, it is not yet maximised: what was saved stands.
    // SAFETY: plain query on our own window.
    let maximized = unsafe { IsWindowVisible(hwnd) }
        .as_bool()
        .then(|| is_maximized(hwnd));
    let moved = host.settings.lock().is_ok_and(|mut s| {
        let before = s.clone();
        s.main_window_rect = rect.or(s.main_window_rect);
        s.window_maximized = maximized.unwrap_or(s.window_maximized);
        s.last_page = format!("{page:?}");
        s.last_settings = format!("{sub:?}");
        s.settings_open = open;
        *s != before
    });
    if moved {
        crate::ui::save_or_tell(&host.settings, &host.settings_path, &host.log);
    }
}

fn lo(v: isize) -> i32 {
    (v & 0xffff) as i16 as i32
}

fn hi(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as i16 as i32
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let now = Instant::now();
    if crate::hint::handles(hwnd, msg, wparam) {
        return LRESULT(0);
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            sync_hint(hwnd);
            publish_tree(hwnd, false);
            LRESULT(0)
        }
        // A screen reader asks for the window's UI Automation tree.
        WM_GETOBJECT if lparam.0 as i32 == crate::uia::ROOT_OBJECT_ID => {
            publish_tree(hwnd, true);
            crate::uia::root_for(hwnd, wparam, lparam)
        }
        // A pattern call from UI Automation, run like a click or a Tab.
        crate::uia::WM_UIA_ACT => {
            uia_act(hwnd, wparam.0 as u32, lparam.0);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        // Right-click on a Timeline row, or the Menu key / Shift+F10 (the
        // point is -1 then: the focused row's "..." button).
        WM_CONTEXTMENU => {
            let (sx, sy) = (lo(lparam.0), hi(lparam.0));
            let from_key = lparam.0 == -1;
            // The search field: Relay's own Cut / Copy / Paste / Select all, at the pointer (or under
            // the field from the keyboard).
            let field_at = with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                let f = st.frame(w, h);
                let r = search_now(st, &f)?;
                let mut p = POINT { x: sx, y: sy };
                if from_key {
                    if !st.search_focused {
                        return None;
                    }
                    p = POINT {
                        x: r.left as i32,
                        y: r.bottom as i32,
                    };
                } else {
                    // SAFETY: screen to client for our window.
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut p);
                    }
                    if !(within(&r, p.x as f32, p.y as f32) && f.on_page(p.x as f32, p.y as f32)) {
                        return None;
                    }
                }
                Some(p)
            })
            .flatten();
            if let Some(mut p) = field_at {
                with(hwnd, |st| st.menu_row = None);
                let items = with_search(|sb| {
                    sb.focus();
                    let v = sb.view();
                    search_box::field_menu_items(
                        v.sel.0 != v.sel.1,
                        !v.text.is_empty(),
                        search_box::clipboard_has_text(),
                    )
                });
                if let Some(items) = items {
                    // SAFETY: client to screen for our window.
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
                    }
                    crate::menu::show_at(hwnd, items, crate::menu::Anchor::At(p), from_key);
                }
                return LRESULT(0);
            }
            let found = with(hwnd, |st| {
                let (f, hits) = layout_now(hwnd, st);
                if from_key {
                    let id = st.focus.and_then(target_of).and_then(|t| match t {
                        Target::Hit(id) => Some(id),
                        _ => None,
                    })?;
                    let h = hits.iter().find(|h| h.id == id)?;
                    return Some((id, h.r.left, h.r.bottom));
                }
                let mut p = POINT { x: sx, y: sy };
                // SAFETY: screen to client for our window.
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut p);
                }
                let (x, y) = (p.x as f32, p.y as f32);
                match target_at(&f, &hits, search_now(st, &f), x, y) {
                    Some(Target::Hit(id)) => Some((id, x, y)),
                    // A row's words are no control, but the row has a menu.
                    _ if f.on_page(x, y) => {
                        let sc = &st.scroll[st.page.index()];
                        let r = scrolled(f.content, st.scale, sc);
                        let view = view_of(st.page, &f);
                        let (s, m) = (st.scale, &st.model);
                        match st.page {
                            Page::Home => pages::combined::bubble_at(r, view, s, &m.home, (x, y)),
                            Page::Devices => pages::devices::row_at(r, view, s, &m.devices, (x, y)),
                            Page::Transfers => {
                                pages::transfers::row_at_point(r, view, s, &m.transfers, (x, y))
                                    .map(pages::transfers::check_id)
                            }
                            _ => None,
                        }
                        .map(|id| (id, x, y))
                    }
                    _ => None,
                }
            })
            .flatten();
            // Shift+F10 or the menu key: lparam is -1.
            let shown = found
                .is_some_and(|(id, x, y)| open_menu(hwnd, id, on_screen(hwnd, x, y), from_key));
            if !shown {
                // SAFETY: default handling.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            LRESULT(0)
        }
        // The client area covers the whole window (the title bar is ours).
        // Maximized, Windows hangs the frame off-screen: keep it out.
        WM_NCCALCSIZE => {
            // SAFETY: plain query on our own window.
            if wparam.0 != 0 && unsafe { IsZoomed(hwnd) }.as_bool() {
                let b = maximized_inset(hwnd);
                // SAFETY: with wParam TRUE, lParam is the NCCALCSIZE_PARAMS
                // Windows passes for this message.
                let p = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                let r = &mut p.rgrc[0];
                r.left += b;
                r.top += b;
                r.right -= b;
                r.bottom -= b;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: lo(lparam.0),
                y: hi(lparam.0),
            };
            // SAFETY: maps a screen point into our client area, which is
            // the window (or, maximized, its visible part).
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            let (w, h) = client_size(hwnd);
            let s = with(hwnd, |st| st.scale).unwrap_or_else(|| main_scale(hwnd));
            // SAFETY: plain query on our own window.
            let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
            let ht = titlebar::hit_test(pt.x as f32, pt.y as f32, w, h, s, maximized);
            LRESULT(ht as isize)
        }
        // Caption buttons: hover, press and click arrive as non-client
        // messages carrying the hit-test code. Windows must not handle them
        // (it would run its own modal button loop); everything else (drag,
        // edges, the system menu) goes to DefWindowProc.
        WM_NCMOUSEMOVE => {
            let ht = wparam.0 as u32;
            let button = caption_button(ht).then_some(ht);
            let changed = with(hwnd, |st| {
                let before = (st.cap_hover, st.cap_pressed);
                st.cap_hover = button;
                if st.cap_pressed.is_some() && st.cap_pressed != button {
                    st.cap_pressed = None;
                }
                let arm = !st.nc_tracking;
                st.nc_tracking = true;
                (before != (st.cap_hover, st.cap_pressed), arm)
            });
            if let Some((changed, arm)) = changed {
                if arm {
                    track(hwnd, true);
                }
                if changed {
                    repaint(hwnd);
                }
            }
            with(hwnd, |st| {
                st.keys_hint = false;
                st.pointer = None;
            });
            sync_hint(hwnd);
            if button.is_some() {
                LRESULT(0)
            } else {
                // SAFETY: default handling.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_NCMOUSELEAVE => {
            with(hwnd, |st| {
                st.cap_hover = None;
                st.cap_pressed = None;
                st.nc_tracking = false;
            });
            sync_hint(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        WM_NCLBUTTONDOWN if caption_button(wparam.0 as u32) => {
            with(hwnd, |st| st.cap_pressed = Some(wparam.0 as u32));
            repaint(hwnd);
            LRESULT(0)
        }
        WM_NCLBUTTONUP if caption_button(wparam.0 as u32) => {
            let ht = wparam.0 as u32;
            let clicked = with(hwnd, |st| st.cap_pressed.take() == Some(ht)).unwrap_or(false);
            repaint(hwnd);
            if clicked {
                caption_command(hwnd, ht);
            }
            LRESULT(0)
        }
        WM_NCLBUTTONDBLCLK if caption_button(wparam.0 as u32) => LRESULT(0),
        WM_TIMER if wparam.0 == AGO_TIMER => {
            keep_time(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            keep_time(hwnd);
            // SAFETY: default activation first (it focuses the window), then the field again if it
            // had the focus when a menu or dialog took the activation.
            let r = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            let active = (wparam.0 & 0xFFFF) != 0;
            if active {
                let back =
                    with(hwnd, |st| focus_on_activate(st.field_focus_saved)).unwrap_or(false);
                if back {
                    with_search(|sb| sb.focus());
                }
            } else {
                with(hwnd, |st| st.field_focus_saved = st.search_focused);
            }
            r
        }
        WM_NCACTIVATE => {
            with(hwnd, |st| st.active = wparam.0 != 0);
            repaint(hwnd);
            // lParam -1: there is no non-client area for Windows to repaint.
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(-1)) }
        }
        WM_GETMINMAXINFO => {
            let (w, h) = min_size(fluent::dpi_scale(hwnd));
            // SAFETY: lParam is the MINMAXINFO Windows passes for this message.
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMinTrackSize = POINT { x: w, y: h };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // SAFETY: lParam is the suggested RECT Windows passes for this message.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            let (r, s) = on_dpi(suggested, hi(wparam.0 as isize) as u32);
            // The scale first: SetWindowPos sends WM_SIZE, which repaints.
            with(hwnd, |st| st.scale = s);
            // SAFETY: moves our own window to the rect Windows suggested.
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            rescale(hwnd);
            fit_scroll(hwnd);
            sync_search(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        // Resize and present in the same message, so dragging an edge never
        // shows stale or black borders.
        WM_SIZE => {
            if wparam.0 == SIZE_RESTORED as usize {
                note_normal(hwnd);
            }
            // Maximised or back: kept at once. A drag of an edge sends the same, so only on a change.
            let kept = HOST
                .get()
                .and_then(|h| h.settings.lock().ok().map(|s| s.window_maximized));
            if kept.is_some_and(|k| k != is_maximized(hwnd)) {
                save_rect(hwnd);
            }
            // Back from the taskbar: the tray's one-second refresh stopped while it was minimized.
            if wparam.0 != windows::Win32::UI::WindowsAndMessaging::SIZE_MINIMIZED as usize {
                crate::ui::wake_timeline();
            }
            if wparam.0 == windows::Win32::UI::WindowsAndMessaging::SIZE_MINIMIZED as usize {
                hide_texts(hwnd);
            }
            // Stops the time-ago timer when minimised, starts it again when restored.
            keep_time(hwnd);
            if wparam.0 != windows::Win32::UI::WindowsAndMessaging::SIZE_MINIMIZED as usize {
                rescale(hwnd);
            }
            fit_scroll(hwnd);
            sync_search(hwnd);
            // SAFETY: synchronous repaint of our own window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
                let _ = UpdateWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            note_normal(hwnd);
            save_rect(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == UNDO_TIMER => {
            // SAFETY: our own window's timer, done with.
            let _ = unsafe { KillTimer(Some(hwnd), UNDO_TIMER) };
            commit_delete(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        crate::frame_clock::WM_FRAME => {
            take_input();
            let now = Instant::now();
            let mut slid = None;
            let scrolled = with(hwnd, |st| {
                if let Some(slide) = st.slide {
                    let done = !slide.running(now);
                    st.side.width = (!done).then(|| slide.value(now));
                    let early = st.slide_pace.frame(now);
                    let line = done.then(|| st.slide_pace.end_as("UI slide", 10));
                    if done {
                        st.slide = None;
                        st.slide_pace.rest();
                    }
                    slid = Some((done, early.or(line.flatten())));
                }
                // Gone before the frame that shows it arrived, so that frame is the settled one.
                st.moving.retain(|m| m.1.running(now));
                let before = st.scroll[st.page.index()].offset;
                for sc in &mut st.scroll {
                    sc.tick(now);
                }
                // A track held down keeps paging until the thumb is under
                // the pointer.
                if let Some(Drag::Track { y, next }) = st.drag {
                    if now >= next {
                        let (w, h) = client_size(hwnd);
                        let f = st.frame(w, h);
                        let hit = st.bar(&f).page_at(y);
                        if let Some(t) = hit {
                            st.scroll[st.page.index()].ease_to(t, now);
                        }
                        let next = now + Duration::from_millis(scrollbar::REPEAT_MS);
                        st.drag = Some(Drag::Track { y, next });
                    }
                }
                rehover(hwnd, st, now);
                let page = &st.scroll[st.page.index()];
                let (moved, rests) = (page.offset != before, !page.animating());
                let line = moved.then(|| st.pace.frame(now)).flatten();
                if rests {
                    st.pace.rest();
                }
                line
            });
            log_scroll(scrolled.flatten());
            // The message field rides on the page, and the page's length follows its width once the bar rests.
            if let Some((done, line)) = slid {
                log_scroll(line);
                if done {
                    fit_scroll(hwnd);
                }
                sync_search(hwnd);
            }
            // Drawn now, then the next frame is asked for: never one queued behind another.
            repaint(hwnd);
            // SAFETY: our own window; sends WM_PAINT at once.
            let _ = unsafe { UpdateWindow(hwnd) };
            sync_timer(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            // 1 is MK_LBUTTON.
            if drag_row(hwnd, lo(lparam.0), hi(lparam.0), wparam.0 & 1 != 0) {
                return LRESULT(0);
            }
            let (x, y) = (lo(lparam.0) as f32, hi(lparam.0) as f32);
            // Selecting in the search field: the selection follows the pointer (captured).
            let select = with(hwnd, |st| {
                if !matches!(st.drag, Some(Drag::Select)) {
                    return None;
                }
                let (w, h) = client_size(hwnd);
                search_now(st, &st.frame(w, h)).map(|r| search_box::edit_rect(r, st.scale).left)
            })
            .flatten();
            if let Some(left) = select {
                with_search(|sb| sb.drag_to(x - left));
                return LRESULT(0);
            }
            let widened = with(hwnd, |st| {
                if !matches!(st.drag, Some(Drag::Side)) {
                    return false;
                }
                let wide = (x / st.scale - MARGIN).round();
                let (from, to) = (
                    *crate::settings::SIDE_WIDTHS.start(),
                    *crate::settings::SIDE_WIDTHS.end(),
                );
                st.side.wide = wide.clamp(from as f32, to as f32);
                true
            });
            if widened == Some(true) {
                fit_scroll(hwnd);
                sync_search(hwnd);
                repaint(hwnd);
                return LRESULT(0);
            }
            with(hwnd, |st| {
                // Windows also sends a move when a window appears under a resting pointer.
                if st.pointer.replace((x, y)) != Some((x, y)) {
                    st.keys_hint = false;
                    st.wheeled = false;
                }
            });
            let r = with(hwnd, |st| {
                // Dragging the thumb: the pointer may be anywhere (captured).
                if let Some(Drag::Thumb { grab_y, start }) = st.drag {
                    let (w, h) = client_size(hwnd);
                    let f = st.frame(w, h);
                    let to = st.bar(&f).drag_to(start, grab_y, y);
                    st.scroll[st.page.index()].jump(to);
                    return (true, false);
                }
                if let Some(Drag::Track { next, .. }) = st.drag {
                    st.drag = Some(Drag::Track { y, next });
                    return (false, false);
                }
                // Back from the caption: its leave message may still be queued.
                let cap = st.cap_hover.take().is_some() | st.cap_pressed.take().is_some();
                let changed = point_at(hwnd, st, x, y, now) | cap;
                let arm = !std::mem::replace(&mut st.tracking, true);
                (changed, arm)
            });
            if let Some((changed, arm)) = r {
                if arm {
                    track(hwnd, false);
                }
                if changed {
                    sync_timer(hwnd);
                    repaint(hwnd);
                }
            }
            sync_hint(hwnd);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(hwnd, |st| {
                st.pointer = None;
                set_glow(&mut st.glow, None, now);
                if st.drag.is_none() {
                    set_bar_hover(st, false, now);
                }
                st.hover = None;
                st.tracking = false;
                st.pressed = None;
            });
            sync_hint(hwnd);
            sync_timer(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (px, py) = (lo(lparam.0), hi(lparam.0));
            with(hwnd, |st| {
                let (f, hits) = layout_now(hwnd, st);
                let file = file_at(st, &f, &hits, px as f32, py as f32);
                st.drag_file = file.map(|p| (p, (px, py)));
            });
            let (x, y) = (lo(lparam.0) as f32, hi(lparam.0) as f32);
            let edge = with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                let f = st.frame(w, h);
                let on = on_side_edge(&f, st.side, st.scale, x, y);
                if on {
                    st.drag = Some(Drag::Side);
                }
                on
            });
            if edge == Some(true) {
                // SAFETY: capture on our own window until the button comes up.
                unsafe {
                    SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            // The scrollbar first: its hit area is wider than what is drawn.
            let grabbed = with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                let f = st.frame(w, h);
                let bar = st.bar(&f);
                let sc = &mut st.scroll[st.page.index()];
                let part = bar.part_at(bar_right(&f, st.page, st.scale), x, y)?;
                st.drag = Some(match part {
                    Part::Thumb => Drag::Thumb {
                        grab_y: y,
                        start: sc.offset,
                    },
                    Part::Above | Part::Below => {
                        if let Some(t) = bar.page_at(y) {
                            sc.ease_to(t, now);
                        }
                        let first = Duration::from_millis(scrollbar::REPEAT_DELAY_MS);
                        Drag::Track {
                            y,
                            next: now + first,
                        }
                    }
                });
                st.pressed = None;
                st.focus = None;
                set_bar_hover(st, true, now);
                Some(())
            })
            .flatten()
            .is_some();
            if grabbed {
                // SAFETY: capture on our own window: the drag goes on
                // outside it, and WM_CAPTURECHANGED ends it.
                unsafe {
                    SetCapture(hwnd);
                    if GetFocus() != hwnd {
                        let _ = SetFocus(Some(hwnd));
                    }
                }
                sync_timer(hwnd);
                repaint(hwnd);
                return LRESULT(0);
            }
            // SAFETY: a plain query.
            let dbl = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
            let in_search = with(hwnd, |st| {
                let (f, hits) = layout_now(hwnd, st);
                let sr = search_now(st, &f);
                st.pressed = target_at(&f, &hits, sr, x, y)
                    .filter(|&t| !is_off(st.page, &hits, &st.model, t));
                st.pressed_does = st.pressed.and_then(|t| does(st.page, &hits, &st.model, t));
                // The pointer took over: hide the keyboard focus ring.
                st.focus = None;
                let r = sr.filter(|r| within(r, x, y) && f.on_page(x, y))?;
                // A second press soon at the same spot is a double click (the class has no CS_DBLCLKS).
                let double = st.box_click.is_some_and(|(t, px, py)| {
                    now.duration_since(t) <= dbl && (px - x).abs() <= 4.0 && (py - y).abs() <= 4.0
                });
                st.box_click = (!double).then_some((now, x, y));
                Some((r, st.scale, double))
            })
            .flatten();
            // The search frame focuses its edit and a press in its text places the caret (Shift extends,
            // a double click picks a word); any other click takes the keyboard back from it. After the
            // borrow: the edit notifies us of the focus change.
            let into_box = in_search.is_some_and(|(r, s, double)| {
                with_search(|sb| {
                    sb.focus();
                    let at = x - search_box::edit_rect(r, s).left;
                    if double {
                        sb.select_word(at);
                    } else {
                        sb.click(at, wparam.0 & 0x0004 != 0);
                    }
                })
                .is_some()
            });
            if into_box {
                with(hwnd, |st| st.drag = Some(Drag::Select));
                // SAFETY: capture on our own window until the button comes up.
                unsafe {
                    SetCapture(hwnd);
                }
            }
            // SAFETY: focus query and change on our own window.
            unsafe {
                if !into_box && GetFocus() != hwnd {
                    let _ = SetFocus(Some(hwnd));
                }
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with(hwnd, |st| st.drag_file = None);
            let (x, y) = (lo(lparam.0) as f32, hi(lparam.0) as f32);
            let wide = with(hwnd, |st| {
                matches!(st.drag, Some(Drag::Side)).then(|| st.side.open_width() as u32)
            });
            if let (Some(wide), Some(host)) = (wide.flatten(), HOST.get()) {
                if let Ok(mut s) = host.settings.lock() {
                    s.side_width = wide;
                }
                crate::ui::save_or_tell(&host.settings, &host.settings_path, &host.log);
            }
            if with(hwnd, |st| st.drag.is_some()).unwrap_or(false) {
                // After the borrow: this sends WM_CAPTURECHANGED.
                // SAFETY: releases our own capture.
                let _ = unsafe { ReleaseCapture() };
                with(hwnd, |st| {
                    st.drag = None;
                    point_at(hwnd, st, x, y, now);
                });
                sync_timer(hwnd);
                repaint(hwnd);
                return LRESULT(0);
            }
            let on_undo = with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                let f = st.frame(w, h);
                st.undo.is_some() && within(&undo_rects(&f, st.scale).1, x, y)
            })
            .unwrap_or(false);
            if on_undo {
                undo_delete(hwnd);
                return LRESULT(0);
            }
            // Ctrl or Shift on a transfer row's words, which are no control.
            let words = with(hwnd, |st| {
                let (f, hits) = layout_now(hwnd, st);
                let bare = st.page == Page::Transfers
                    && f.on_page(x, y)
                    && target_at(&f, &hits, search_now(st, &f), x, y).is_none();
                bare.then(|| {
                    let sc = &st.scroll[st.page.index()];
                    let r = scrolled(f.content, st.scale, sc);
                    let view = view_of(st.page, &f);
                    let m = &st.model.transfers;
                    pages::transfers::row_at_point(r, view, st.scale, m, (x, y))
                })?
            });
            if let Some(k) = words.flatten() {
                if tick_row(hwnd, pages::transfers::check_id(k)) {
                    return LRESULT(0);
                }
            }
            let t = with(hwnd, |st| {
                let (f, hits) = layout_now(hwnd, st);
                let up = target_at(&f, &hits, search_now(st, &f), x, y);
                let down = st.pressed.take();
                let same =
                    down.and_then(|t| does(st.page, &hits, &st.model, t)) == st.pressed_does.take();
                down.filter(|_| down == up && same)
            })
            .flatten();
            match t {
                Some(t) => activate(hwnd, t),
                None => repaint(hwnd),
            }
            LRESULT(0)
        }
        // Capture taken away (alt-tab, a dialog): the drag is over.
        WM_CAPTURECHANGED => {
            with(hwnd, |st| {
                st.drag = None;
                set_bar_hover(st, false, now);
            });
            sync_timer(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        // The pointer is a hand over anything clickable, an arrow elsewhere
        // (including the scrollbar).
        WM_SETCURSOR if lo(lparam.0) as u32 == HTCLIENT => {
            let sizing = with(hwnd, |st| {
                matches!(st.drag, Some(Drag::Side))
                    || cursor_client(hwnd).is_some_and(|(x, y)| {
                        let (w, h) = client_size(hwnd);
                        on_side_edge(&st.frame(w, h), st.side, st.scale, x, y)
                    })
            });
            let (hand, ibeam) = with(hwnd, |st| {
                let ibeam = cursor_client(hwnd).is_some_and(|(x, y)| {
                    let (w, h) = client_size(hwnd);
                    let f = st.frame(w, h);
                    search_now(st, &f).is_some_and(|r| {
                        f.on_page(x, y) && within(&search_box::edit_rect(r, st.scale), x, y)
                    })
                });
                (st.hover.is_some(), ibeam)
            })
            .unwrap_or((false, false));
            let shape = if sizing == Some(true) {
                IDC_SIZEWE
            } else if ibeam {
                IDC_IBEAM
            } else if hand {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            // SAFETY: loads a system cursor and sets it for this message.
            unsafe {
                if let Ok(c) = LoadCursorW(None, shape) {
                    SetCursor(Some(c));
                }
            }
            LRESULT(1)
        }
        // With the focus ring on something: arrows, Home and End move it
        // inside its group (the nav rail, or the page); Left / Right fold a
        // Timeline day; Esc drops the ring.
        // SAFETY: a plain keyboard state query.
        WM_KEYDOWN
            if !is_key_repeat(lparam.0)
                && list_key(hwnd, wparam.0 as u16, unsafe { GetKeyState(0x11) } < 0) =>
        {
            LRESULT(0)
        }
        WM_KEYDOWN if shortcut_key(hwnd, wparam.0 as u16, lparam.0) => LRESULT(0),
        // Alt+Left comes as a system key.
        WM_SYSKEYDOWN if shortcut_key(hwnd, wparam.0 as u16, lparam.0) => LRESULT(0),
        WM_KEYDOWN if arrow_key(hwnd, wparam.0 as u16) => LRESULT(0),
        WM_KEYDOWN if scroll_key(wparam.0 as u16) => {
            let key = wparam.0 as u16;
            with(hwnd, |st| {
                let sc = &mut st.scroll[st.page.index()];
                let to = match key {
                    k if k == VK_PRIOR.0 => {
                        scrollbar::page_by(sc.content, sc.view, sc.target(), -1.0)
                    }
                    k if k == VK_NEXT.0 => {
                        scrollbar::page_by(sc.content, sc.view, sc.target(), 1.0)
                    }
                    k if k == VK_HOME.0 => 0.0,
                    k if k == VK_END.0 => sc.content,
                    k if k == VK_UP.0 => sc.target() - LINE,
                    _ => sc.target() + LINE,
                };
                sc.ease_to(to, now);
                // What the keys slide under a resting pointer gets no card, as with the wheel.
                st.wheeled = true;
            });
            sync_timer(hwnd);
            repaint(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = hi(wparam.0 as isize);
            let moved = with(hwnd, |st| {
                st.wheeled = true;
                let sc = &mut st.scroll[st.page.index()];
                let before = sc.offset;
                sc.wheel(delta, now);
                sc.offset != before
            });
            // The next frame moves the page: a paint for each step would only take that frame's time.
            sync_timer(hwnd);
            if moved == Some(true) {
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_TAB.0 as usize => {
            // SAFETY: plain keyboard state query.
            let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            // The search box forwards Tab here too.
            let has_search = with_search(|_| ()).is_some();
            let with_fold = with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                st.frame(w, h).fold.is_some()
            })
            .unwrap_or(false);
            let moved = with(hwnd, |st| {
                let (_, hits) = layout_now(hwnd, st);
                let message = st.page == Page::Home
                    && st.model.home.phone.is_some()
                    && !st.model.home.panel_open;
                let search = has_search
                    && (message
                        || (st.page == Page::Transfers && st.model.transfers.searchable())
                        || st.page == Page::Settings
                        || (st.page == Page::Timeline
                            && (!st.tl_base.groups.is_empty() || !st.tquery.is_empty())));
                let (w, h) = client_size(hwnd);
                let nav: Vec<Page> = st.frame(w, h).nav.iter().map(|n| n.1).collect();
                let hits = usable(st.page, hits, &st.model);
                let mut order = focus_order(&nav, &hits, search);
                if with_fold {
                    order.insert(0, FOLD_FOCUS);
                }
                if st.undo.is_some() {
                    order.push(UNDO_FOCUS);
                }
                let next = tab(&order, st.focus, st.search_focused, back);
                let into = next == Some(SEARCH_FOCUS);
                if into && st.page == Page::Transfers {
                    st.scroll[Page::Transfers.index()].jump(0.0);
                }
                st.focus = if into { None } else { next };
                st.keys_hint = true;
                reveal_focus(hwnd, st, now);
                (into, st.search_focused, st.focus)
            });
            sync_timer(hwnd);
            // After the borrow: focus changes notify us.
            if let Some((_, _, Some(id))) = moved {
                crate::uia::raise_focus(hwnd, id);
            }
            match moved {
                Some((true, _, _)) => {
                    with_search(|sb| sb.focus());
                }
                Some((false, true, _)) => {
                    // SAFETY: focus change to our own window.
                    let _ = unsafe { SetFocus(Some(hwnd)) };
                }
                _ => {}
            }
            repaint(hwnd);
            LRESULT(0)
        }
        // Ctrl+B folds the side bar.
        WM_KEYDOWN
            if wparam.0 == 0x42
                // SAFETY: plain keyboard state query.
                && unsafe { GetKeyState(0x11) } < 0 =>
        {
            toggle_side(hwnd);
            LRESULT(0)
        }
        // Ctrl+V sends the clipboard, as the "Clipboard" button does.
        WM_KEYDOWN
            if wparam.0 == 0x56
                // SAFETY: plain keyboard state query.
                && unsafe { GetKeyState(0x11) } < 0
                && with(hwnd, |st| {
                    paste_sends(st.page, true, 0x56, st.search_focused, is_key_repeat(lparam.0))
                })
                .unwrap_or(false) =>
        {
            if let Some(host) = HOST.get() {
                (host.act)(pages::Action::SendClipboard);
            }
            LRESULT(0)
        }
        // Ctrl+Z takes back the last Timeline delete.
        WM_KEYDOWN
            if wparam.0 == 0x5A
                // SAFETY: plain keyboard state query.
                && unsafe { GetKeyState(0x11) } < 0
                && with(hwnd, |st| st.undo.is_some()).unwrap_or(false) =>
        {
            undo_delete(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize || wparam.0 == VK_SPACE.0 as usize => {
            // Held down: act once, not at the keyboard repeat rate.
            if is_key_repeat(lparam.0) {
                return LRESULT(0);
            }
            let t = with(hwnd, |st| st.focus.and_then(target_of)).flatten();
            if let Some(t) = t {
                activate(hwnd, t);
            }
            LRESULT(0)
        }
        // A choice in the search field's own menu (posted with lparam 0).
        WM_COMMAND if lparam.0 == 0 && search_box::field_cmd_of(wparam.0 & 0xFFFF).is_some() => {
            if let Some(c) = search_box::field_cmd_of(wparam.0 & 0xFFFF) {
                with_search(|sb| sb.command(c));
            }
            LRESULT(0)
        }
        // A choice in a phone's or a transfer's menu (posted with lparam 0).
        WM_COMMAND
            if lparam.0 == 0
                && (MENU_BASE..MENU_BASE + MENU_MAX).contains(&(wparam.0 & 0xFFFF)) =>
        {
            let k = (wparam.0 & 0xFFFF) - MENU_BASE;
            let acts = with(hwnd, |st| std::mem::take(&mut st.menu_acts)).unwrap_or_default();
            for a in acts.into_iter().nth(k).unwrap_or_default() {
                let a = match a {
                    pages::Action::Go(p) => {
                        with(hwnd, |st| switch(st, p));
                        None
                    }
                    a => Some(a),
                };
                perform(hwnd, a);
            }
            LRESULT(0)
        }
        // A choice in Relay's own row menu (posted with lparam 0).
        WM_COMMAND if lparam.0 == 0 && row_act_of(wparam.0 & 0xFFFF).is_some() => {
            let key = with(hwnd, |st| st.menu_row.take()).flatten();
            if let (Some(key), Some(act)) = (key, row_act_of(wparam.0 & 0xFFFF)) {
                row_act(hwnd, key, act);
            }
            LRESULT(0)
        }
        WM_COMMAND if lo(wparam.0 as isize) as u16 == ID_SEARCH && lparam.0 != 0 => {
            on_search(hwnd, hi(wparam.0 as isize) as u16 as u32);
            LRESULT(0)
        }
        WM_DROPFILES => {
            let files = dropped_files(HDROP(wparam.0 as *mut _));
            if let (false, Some(host)) = (files.is_empty(), HOST.get()) {
                (host.act)(pages::Action::DropFiles(files));
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::kept::with(|k| k.hide());
            log_scroll(with(hwnd, |st| st.pace.end()).flatten());
            pictures::clear();
            // An open Details closes with the window.
            DETAILS.clear();
            // A delete still waiting for its undo is final now.
            commit_delete(hwnd);
            // The edit goes first, outside every borrow (it may notify us).
            let search = SEARCH.with(|cell| cell.borrow_mut().take());
            drop(search);
            save_rect(hwnd);
            fluent::unregister_window(hwnd);
            // SAFETY: our own timer; harmless if it is not running.
            let _ = unsafe { KillTimer(Some(hwnd), UNDO_TIMER) };
            // The surface's composition target refers to this window.
            let surface = SURFACE.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.as_ref().is_some_and(|(h, _)| *h == hwnd.0 as isize) {
                    slot.take()
                } else {
                    None
                }
            });
            drop(surface);
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                if g.as_ref().is_some_and(|st| st.hwnd == hwnd.0 as isize) {
                    *g = None;
                }
            });
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Work areas of all monitors.
fn monitors() -> Vec<RECT> {
    unsafe extern "system" fn add(
        mon: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `data` is the Vec passed to EnumDisplayMonitors below,
        // alive for the whole (synchronous) enumeration.
        unsafe {
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                (*(data.0 as *mut Vec<RECT>)).push(mi.rcWork);
            }
        }
        true.into()
    }
    let mut out: Vec<RECT> = Vec::new();
    // SAFETY: synchronous enumeration writing into `out` through the callback.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

/// The default size, centred on the work area of the monitor under the
/// pointer, at that monitor's scale.
fn default_rect() -> SavedRect {
    let mut pt = POINT::default();
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: plain queries; failures leave the defaults above.
    let wa = unsafe {
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 800,
            }
        }
    };
    let s = dx.max(96) as f32 / 96.0;
    let w = ((DEFAULT_W * s) as i32).min(wa.right - wa.left);
    let h = ((DEFAULT_H * s) as i32).min(wa.bottom - wa.top);
    (
        wa.left + (wa.right - wa.left - w) / 2,
        wa.top + (wa.bottom - wa.top - h) / 2,
        w,
        h,
    )
}

/// How long making the window and its surface took (first-paint log).
#[derive(Clone, Copy, Debug, Default)]
struct Timing {
    window_ms: u128,
    surface_ms: u128,
}

/// Creates the window (hidden, title bar already dropped) and then its
/// surface at the final client size, Mica when `for_mica` and available
/// (`d2d::make_window` remakes it plain, with an opaque surface, otherwise).
/// The backdrop the main window is made for: glass-capable whatever the transparency setting is when it
/// opens (the window style is fixed at creation), so switching transparency on later shows glass at once.
/// While it is off, the surface's live material is Solid (`Surface::sync_material`).
fn open_backdrop(_transparency_on: bool) -> Backdrop {
    Backdrop::Mica
}

fn make_window(rect: SavedRect, for_mica: bool) -> Result<(HWND, Surface, Timing), String> {
    let t0 = Instant::now();
    let want = if for_mica {
        Backdrop::Mica
    } else {
        Backdrop::Opaque
    };
    let made = d2d::make_window(want, crate::look::SurfaceKind::MainWindow, |extra| {
        // SAFETY: class registration (a repeat fails harmlessly), window
        // creation on the UI thread, then a frame recalculation (our
        // WM_NCCALCSIZE drops the standard title bar) before the surface
        // measures the client area.
        unsafe {
            let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance.into(),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                // The app icon (resource 1) for the taskbar and Alt+Tab.
                hIcon: LoadIconW(
                    Some(hinstance.into()),
                    PCWSTR(std::ptr::without_provenance::<u16>(1)),
                )
                .unwrap_or_default(),
                // No background brush: every pixel is ours (WM_ERASEBKGND).
                ..Default::default()
            };
            RegisterClassW(&wc);
            let title: Vec<u16> = APP_NAME.encode_utf16().chain([0]).collect();
            let h = CreateWindowExW(
                WS_EX_APPWINDOW | extra,
                CLASS,
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            // Files dropped anywhere on the window are sent to a phone.
            windows::Win32::UI::Shell::DragAcceptFiles(h, true);
            let _ = SetWindowPos(
                h,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            Ok(h)
        }
    })?;
    // A discarded Mica attempt counts as window time.
    let window_ms = t0.elapsed().as_millis().saturating_sub(made.surface_ms);
    Ok((
        made.hwnd,
        made.surface,
        Timing {
            window_ms,
            surface_ms: made.surface_ms,
        },
    ))
}

/// Opens the main window where the person left it: `None` for the page is the one it showed last.
fn create(page: Option<Page>, opened: Instant) {
    let Some(host) = HOST.get() else {
        return;
    };
    // The tray idles under EcoQoS (efficient cores, low clock). Full speed already while the window is made;
    // `register_window` keeps it and the last window to close gives it back.
    let _ = pb_platform_win::power::set_thread_eco_exempt(true);
    let mut model = (host.model)();
    model.fill_home();
    let tl_base = model.timeline.clone();
    // The days the user opened or closed last time.
    let days = host
        .settings
        .lock()
        .map(|s| s.timeline_days.clone())
        .unwrap_or_default();
    if !days.is_empty() {
        let exp = pages::timeline_view::Expansion::decode(&days);
        model.timeline = Arc::new(tl_base.with_expansion(&exp));
    }
    let back = {
        let monitors = monitors();
        let s = host.settings.lock().map(|s| s.clone()).unwrap_or_default();
        comes_back(&s, &monitors)
    };
    let page = page.unwrap_or(back.page);
    let rect = back.rect.unwrap_or_else(default_rect);
    let glass = open_backdrop(fluent::transparency_on()) == Backdrop::Mica;
    let (hwnd, surface, timing) = match make_window(rect, glass) {
        Ok(v) => v,
        Err(e) => {
            host.log.line(&format!("UI main window failed: {e}"));
            fluent::follow_windows();
            return;
        }
    };
    fluent::frame(hwnd, false);
    SURFACE.with(|cell| *cell.borrow_mut() = Some((hwnd.0 as isize, surface)));
    let mut state = State::new(hwnd, page, model, tl_base, rect, opened, timing);
    state.sub = back.sub;
    state.model.settings.sub = back.sub;
    // Asked for Settings by name, its list comes first; coming back to it, the page that was open.
    state.model.settings.open = back.open && back.page == page;
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
    match SearchBox::new(hwnd, ID_SEARCH) {
        Ok(sb) => {
            // UTF-16 units: never more characters than the query keeps.
            sb.limit(settings::QUERY_MAX);
            SEARCH.with(|cell| *cell.borrow_mut() = Some(sb));
        }
        Err(e) => host.log.line(&format!("UI search box failed: {e}")),
    }
    {
        let mut r = RECT::default();
        // SAFETY: reads our own window's client rect.
        let _ = unsafe { GetClientRect(hwnd, &mut r) };
    }
    sync_search(hwnd);
    // Before the first paint: Settings needs its rows built.
    note_page(hwnd);
    fluent::register_window(hwnd);
    // SAFETY: show and raise our own window.
    unsafe {
        let show = if back.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(hwnd, show);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The tray's "Open Relay": the open window as it is, or a new one where it was left.
pub fn open_last() {
    match current() {
        Some(hwnd) => {
            let page = with(hwnd, |st| st.page).unwrap_or(Page::Home);
            // Settings stays on its open page; `open` would go back to its list.
            if page == Page::Settings {
                // SAFETY: restore and raise our own window.
                unsafe {
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
            } else {
                open(page);
            }
        }
        None => create(None, Instant::now()),
    }
}

/// Opens the main window on `page`, or brings the open one forward (restored
/// if minimized) and switches it to `page`. UI thread only.
pub fn open(page: Page) {
    let opened = Instant::now();
    crate::timeline::with(|t| t.expire(crate::timeline::now_unix()));
    let Some(hwnd) = current() else {
        create(Some(page), opened);
        return;
    };
    with(hwnd, |st| switch(st, page));
    sync_search(hwnd);
    note_page(hwnd);
    // SAFETY: restore and raise our own window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    repaint(hwnd);
}

/// Repaints the open window without rebuilding the model (a Timeline file
/// check came back). UI thread only.
pub fn repaint_page() {
    if let Some(hwnd) = current() {
        repaint(hwnd);
    }
}

/// The model changed: rebuild it and repaint. UI thread only.
pub fn refresh() {
    let Some(hwnd) = current() else {
        return;
    };
    let mut model = HOST.get().map(|h| (h.model)()).unwrap_or_default();
    model.fill_home();
    // Called every second by the tray: repaint only on a real change.
    let mut said = None;
    let changed = with(hwnd, |st| {
        // Another phone's conversation opens at its newest entry.
        if st.model.home.phone.as_ref().map(|p| p.id) != model.home.phone.as_ref().map(|p| p.id) {
            st.scroll[Page::Home.index()] = Scroll::new(0.0, 0.0);
        }
        (model.home.beside, model.home.panel_open) =
            (st.model.home.beside, st.model.home.panel_open);
        model.home.open_texts = st.model.home.open_texts.clone();
        // The Settings sub-page, whether it is open and the query are the window's own.
        model.settings.open = st.model.settings.open;
        model.settings.sub = st.sub;
        model.settings.query = st.query.clone();
        // The Timeline's open days are the window's own too: the host's
        // model is rebuilt only when its entries changed, and then the
        // user's choices are applied to it and the view is held.
        let ix = Page::Timeline.index();
        let mut anchor = None;
        let base = model.timeline.clone();
        if st.tl_base.groups != base.groups || st.tl_base.history_on != base.history_on {
            anchor = st.model.timeline.anchor(st.scroll[ix].offset);
            st.tl_base = base;
            // Rows the host really dropped no longer wait to be hidden.
            let keys: std::collections::HashSet<u32> = st
                .tl_base
                .groups
                .iter()
                .flat_map(|g| g.rows.iter().map(|r| r.key))
                .collect();
            st.hidden.retain(|k| keys.contains(k));
            let exp = st.model.timeline.exp.clone();
            rebuild_timeline(st, &exp);
            model.timeline = st.model.timeline.clone();
        } else {
            model.timeline = st.model.timeline.clone();
        }
        model.transfers = model.transfers.filtered(&st.xquery);
        if !st.xquery.is_empty() {
            pages::transfers::set_selection(model.transfers.selected.clone());
        }
        let changed = st.model != model;
        // Another phone's conversation coming into view is nothing that arrived.
        let shown = |m: &Model| m.home.phone.as_ref().and_then(|p| p.id);
        if st.page == Page::Home && shown(&st.model) == shown(&model) {
            let now = crate::timeline::now_unix();
            said = arrived(&st.model.home.recent, &model.home.recent, now);
        }
        // A file that left or joined the list: the others move up or down to their places.
        if st.page == Page::Transfers && st.model.transfers.keys() != model.transfers.keys() {
            let was = pages::Was {
                timeline: None,
                transfers: Some(std::sync::Arc::new(st.model.transfers.clone())),
                shift: 0.0,
                t: 0.0,
            };
            cross(st, was);
        }
        // Switches that changed cross over, whoever changed them.
        let showing = st.page == Page::Settings;
        let rows = (&st.model.settings.rows, &model.settings.rows);
        for what in flips(&mut st.rows_live, showing, rows.0, rows.1) {
            let reduced = fluent::reduced_motion();
            start_moving(&mut st.moving, what, reduced, Instant::now());
        }
        // The keyboard stays on the same file when the transfer list moves under it.
        if st.page == Page::Transfers {
            if let Some(Target::Hit(id)) = st.focus.and_then(target_of) {
                st.focus = pages::transfers::follow(id, &st.model.transfers, &model.transfers)
                    .map(|id| focus_id(Target::Hit(id)));
            }
        }
        st.model = model;
        (changed, anchor)
    });
    if let Some(words) = said {
        crate::uia::announce(hwnd, &words);
    }
    if let Some((true, anchor)) = changed {
        fit_scroll(hwnd);
        // A new entry above the view must not push what is being read away.
        with(hwnd, |st| {
            if let Some(o) = anchor.and_then(|a| st.model.timeline.restore(&a)) {
                st.scroll[Page::Timeline.index()].jump(o);
            }
        });
        repaint(hwnd);
        // A switch that changed under the user's eyes asks for its frames.
        sync_timer(hwnd);
        // A list that grew long enough gets its search field.
        sync_search(hwnd);
    }
}

#[cfg(test)]
#[path = "main_window_ux.rs"]
mod ux;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_contrast_uses_only_windows_colours() {
        let mut shots: Vec<(Page, Option<settings::Page>)> =
            Page::ALL.into_iter().map(|p| (p, None)).collect();
        for (sub, _) in crate::settings_groups::pages() {
            shots.push((Page::Settings, Some(sub)));
        }
        for (page, sub) in shots {
            let mut snap = review_snapshot(page, crate::look::Look::Relay);
            snap.model.home.relay = false;
            if let Some(sub) = sub {
                (snap.model.settings.sub, snap.model.settings.open) = (sub, true);
            }
            // The title bar's Close under the pointer, and held, on the first two pictures.
            (snap.cap_hover, snap.cap_pressed) = match page {
                Page::Home => (Some(HTCLOSE), None),
                Page::Devices => (Some(HTCLOSE), Some(HTCLOSE)),
                _ => (None, None),
            };
            let name = match sub {
                Some(s) => format!("main-settings-{s:?}"),
                None => format!("main-{page:?}"),
            };
            crate::d2d::assert_windows_colours(
                crate::look::SurfaceKind::MainWindow,
                &name,
                (1000, 700),
                |c, area| draw(c, area, &snap),
            );
        }
    }
    use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, HTCAPTION, HTCLIENT};

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn the_window_comes_back_as_it_was() {
        let monitors = [rect(0, 0, 1920, 1040), rect(1920, 0, 3840, 1040)];
        let saved = crate::settings::Settings {
            main_window_rect: Some((2000, 100, 1000, 700)),
            window_maximized: true,
            last_page: "Timeline".into(),
            last_settings: "Camera".into(),
            settings_open: true,
            ..Default::default()
        };
        // Through the file and back, as after a restart.
        let dir = std::env::temp_dir().join(format!("pb-comeback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("settings.txt");
        saved.save(&file).expect("saved");
        let read = crate::settings::Settings::load(&file);
        let _ = std::fs::remove_dir_all(&dir);
        let c = comes_back(&read, &monitors);
        assert_eq!(c.rect, Some((2000, 100, 1000, 700)));
        assert!(c.maximized);
        assert_eq!(c.page, Page::Timeline);
        assert_eq!(c.sub, settings::Page::Camera);
        assert!(c.open);
        // Its monitor is gone: the default place, and everything else as it was.
        let c = comes_back(&read, &monitors[..1]);
        assert_eq!(c.rect, None);
        assert!(c.maximized);
        assert_eq!((c.page, c.sub), (Page::Timeline, settings::Page::Camera));
        // Nothing saved, or a name a newer Relay wrote: Home and the first Settings page.
        for last in ["", "Nowhere"] {
            let c = comes_back(
                &crate::settings::Settings {
                    last_page: last.into(),
                    last_settings: last.into(),
                    ..Default::default()
                },
                &monitors,
            );
            assert_eq!(
                (c.rect, c.maximized, c.page, c.sub, c.open),
                (None, false, Page::Home, settings::Page::Devices, false)
            );
        }
    }

    #[test]
    fn a_new_message_from_the_phone_is_announced_once_without_its_words() {
        use crate::timeline::{clip_text_entry, notification_entry, Dir};
        let old = clip_text_entry("Pixel 8", Dir::ToPc, "before", false);
        let now = old.at;
        let new = clip_text_entry("Pixel 8", Dir::ToPc, "the door code", false);
        let said = arrived(std::slice::from_ref(&old), &[new.clone(), old.clone()], now);
        assert_eq!(said.as_deref(), Some("Text from Pixel 8"));
        // The same list again, an own send, a notification (Windows reads its toast) and an old row say nothing.
        let same = [new.clone(), old.clone()];
        assert_eq!(arrived(&same, &same, now), None);
        let own = clip_text_entry("Pixel 8", Dir::ToPhone, "mine", false);
        let note = notification_entry("Pixel 8", "Messages");
        assert_eq!(arrived(&[], &[own, note], now), None);
        assert_eq!(arrived(&[], &[old], now + 3600), None);
    }

    #[test]
    fn saved_rect_off_every_monitor_is_ignored() {
        let monitors = [rect(0, 0, 1920, 1040), rect(1920, 0, 3840, 1040)];
        // On the second monitor: kept.
        assert_eq!(
            restore_rect(Some((2000, 100, 1000, 700)), &monitors),
            Some((2000, 100, 1000, 700))
        );
        // A monitor that was unplugged: dropped.
        assert_eq!(restore_rect(Some((4000, 100, 1000, 700)), &monitors), None);
        // Only a sliver on screen (the caption cannot be grabbed): dropped.
        assert_eq!(restore_rect(Some((-995, 100, 1000, 700)), &monitors), None);
        assert_eq!(restore_rect(Some((100, 1035, 1000, 700)), &monitors), None);
        // Degenerate sizes and nothing saved.
        assert_eq!(restore_rect(Some((100, 100, 0, 700)), &monitors), None);
        assert_eq!(restore_rect(None, &monitors), None);
    }

    #[test]
    fn a_crafted_saved_rect_is_ignored_without_overflow() {
        let monitors = [rect(0, 0, 1920, 1040), rect(1920, 0, 3840, 1040)];
        for r in [
            (i32::MAX, 0, 10, 10),
            (0, i32::MAX, 10, 10),
            (0, 0, i32::MAX, 10),
            (0, 0, 10, i32::MAX),
            (i32::MAX, i32::MAX, i32::MAX, i32::MAX),
            (i32::MIN, 0, 10, 10),
            (0, i32::MIN, 10, 10),
            (i32::MIN, i32::MIN, i32::MAX, i32::MAX),
        ] {
            assert_eq!(restore_rect(Some(r), &monitors), None, "{r:?}");
        }
        let far = [rect(i32::MIN, i32::MIN, i32::MAX, i32::MAX)];
        assert_eq!(restore_rect(Some((i32::MIN, 0, 10, 10)), &far), None);
    }

    /// Ctrl+V on Home or Transfers sends what is on the clipboard, like "Send clipboard now"; nowhere else, never
    /// while a text field has the keyboard, and not at the auto-repeat rate.
    #[test]
    fn ctrl_v_on_home_sends_the_clipboard() {
        const V: u16 = 0x56;
        assert!(paste_sends(Page::Home, true, V, false, false));
        assert!(paste_sends(Page::Transfers, true, V, false, false));
        for page in [Page::Devices, Page::Timeline, Page::Settings] {
            assert!(!paste_sends(page, true, V, false, false), "{page:?}");
        }
        assert!(!paste_sends(Page::Home, false, V, false, false), "no Ctrl");
        assert!(!paste_sends(Page::Home, true, 0x43, false, false), "Ctrl+C");
        assert!(
            !paste_sends(Page::Home, true, V, true, false),
            "search field"
        );
        assert!(
            !paste_sends(Page::Home, true, V, false, true),
            "auto-repeat"
        );
    }

    #[test]
    fn enter_held_down_activates_once() {
        // First press: bit 30 clear (repeat count 1).
        assert!(!is_key_repeat(0x0000_0001));
        assert!(!is_key_repeat(0x001C_0001));
        // Auto-repeat: bit 30 set.
        assert!(is_key_repeat(0x4000_0001));
        assert!(is_key_repeat(0x401C_0001));
    }

    #[test]
    fn dpi_change_uses_the_suggested_rect_and_new_scale() {
        let suggested = rect(10, 20, 1510, 1070);
        assert_eq!(on_dpi(suggested, 144), (suggested, 1.5));
        assert_eq!(on_dpi(suggested, 96).1, 1.0);
        // A bogus 0 never yields a zero scale.
        assert_eq!(on_dpi(suggested, 0).1, 1.0);
    }

    #[test]
    fn minimum_size_scales() {
        assert_eq!(min_size(1.0), (640, 480));
        assert_eq!(min_size(1.5), (960, 720));
    }

    fn near(got: f32, want: f32) -> bool {
        (got - want).abs() < 0.05
    }

    /// Relay's frame at a logical window size.
    fn relay(w: f32, h: f32, s: f32, phones: usize) -> Frame {
        frame_for(crate::look::Look::Relay, w * s, h * s, s, phones)
    }

    #[test]
    fn the_side_bar_and_the_page_share_their_edges_and_one_margin() {
        let f = relay(1000.0, 700.0, 1.0, 1);
        assert_eq!(f.bar, Some(rectf(12.0, 40.0, 212.0, 688.0)));
        assert_eq!(f.pane, rectf(224.0, 40.0, 988.0, 688.0));
        let f = relay(640.0, 480.0, 1.0, 1);
        assert_eq!(f.bar, Some(rectf(12.0, 40.0, 76.0, 468.0)));
        assert_eq!(f.pane, rectf(88.0, 40.0, 628.0, 468.0));
        for s in [1.0, 1.25, 1.5, 1.75] {
            for (w, h) in [
                (640.0, 480.0),
                (979.0, 700.0),
                (980.0, 480.0),
                (1000.0, 700.0),
                (1920.0, 1040.0),
            ] {
                for phones in 0..=3 {
                    let (f, at) = (
                        relay(w, h, s, phones),
                        format!("{w}x{h}@{s}, {phones} phones"),
                    );
                    let bar = f.bar.expect("a side bar");
                    assert_eq!((bar.top, bar.bottom), (f.pane.top, f.pane.bottom), "{at}");
                    assert_eq!(bar.top, f.cap.close.bottom, "{at}");
                    for margin in [
                        bar.left,
                        f.pane.left - bar.right,
                        w * s - f.pane.right,
                        h * s - f.pane.bottom,
                    ] {
                        assert!(near(margin, 12.0 * s), "{at}: a margin of {margin}");
                    }
                    assert_eq!(f.content, f.pane, "{at}: each page has its own padding");
                }
            }
        }
    }

    #[test]
    fn the_side_bar_folds_and_pushes_the_page_aside() {
        let side = |w: f32, folded, over| {
            let chosen = SideBar {
                folded,
                over,
                width: None,
                wide: 0.0,
            };
            frame_with(
                crate::look::Look::Relay,
                w,
                480.0,
                1.0,
                2,
                chosen,
                Page::Home,
            )
        };
        let width = |f: &Frame| f.bar.map(|b| b.right - b.left).unwrap();
        // Wide: open unless folded by hand, and the page follows.
        for (folded, bar, pane) in [(false, 200.0, 224.0), (true, 64.0, 88.0)] {
            let f = side(1000.0, folded, false);
            assert_eq!((width(&f), f.pane.left), (bar, pane), "folded {folded}");
        }
        // Narrow: folded whatever was chosen; opened, it moves the page aside and never covers it (owner, 26 December).
        for (over, bar, pane) in [(false, 64.0, 88.0), (true, 184.0, 208.0)] {
            let f = side(640.0, false, over);
            assert_eq!((width(&f), f.pane.left), (bar, pane), "over {over}");
            assert!(f.content.left >= f.bar.unwrap().right);
        }
        // Folded or not: a fold button on top, then the phones, then the pages, none overlapping or cut off.
        for f in [side(640.0, false, false), side(1000.0, false, false)] {
            let fold = f.fold.expect("a fold button");
            let (bar, block) = (f.bar.unwrap(), f.side.expect("the phones"));
            assert!(fold.top >= bar.top && fold.bottom <= block.top);
            assert!(fold.right - fold.left >= 32.0 && fold.bottom - fold.top >= 32.0);
            let mut last = block.bottom;
            for (r, page) in &f.nav {
                assert!(r.top >= last && r.bottom <= bar.bottom, "{page:?}");
                last = r.bottom;
            }
        }
    }

    /// Owner, 2026-12-24: the fold button lights up only around its icon, as Task Manager's does.
    #[test]
    fn the_fold_button_is_as_wide_as_it_is_tall_and_sits_on_the_icons() {
        for s in [1.0, 1.25, 1.5, 1.75] {
            for folded in [false, true] {
                let chosen = SideBar {
                    folded,
                    over: false,
                    width: None,
                    wide: 0.0,
                };
                let look = crate::look::Look::Relay;
                let f = frame_with(look, 1000.0 * s, 700.0 * s, s, 2, chosen, Page::Home);
                let (fold, side) = (f.fold.unwrap(), f.side.unwrap());
                assert_eq!(
                    fold.right - fold.left,
                    fold.bottom - fold.top,
                    "at {s}, folded {folded}"
                );
                assert_eq!(
                    (fold.left + fold.right) / 2.0,
                    side.left + 24.0 * s,
                    "at {s}"
                );
            }
        }
    }

    /// Owner, 2026-12-24: folding and opening glide. Mid-way the page follows the bar's edge; in a narrow window the
    /// bar passes over a page that stands still.
    #[test]
    fn the_side_bar_slides_between_its_two_widths() {
        let mid = |w: f32| {
            let chosen = SideBar {
                folded: true,
                over: false,
                width: Some(120.0),
                wide: 0.0,
            };
            let look = crate::look::Look::Relay;
            let f = frame_with(look, w, 480.0, 1.0, 2, chosen, Page::Home);
            let bar = f.bar.unwrap();
            (bar.right - bar.left, f.pane.left)
        };
        assert_eq!(mid(1000.0), (120.0, 144.0));
        assert_eq!(mid(640.0), (120.0, 144.0));
    }

    /// The menu glyph and every open row's icon stand 24 px from the row's start; a folded row centres its icon.
    #[test]
    fn folding_the_side_bar_moves_no_icon() {
        for s in [1.0, 1.25, 1.5, 1.75] {
            let chosen = SideBar {
                folded: true,
                over: false,
                width: None,
                wide: 0.0,
            };
            let look = crate::look::Look::Relay;
            let f = frame_with(look, 1000.0 * s, 700.0 * s, s, 2, chosen, Page::Home);
            for r in f.nav.iter().map(|n| n.0).chain(f.side) {
                assert_eq!((r.left + r.right) / 2.0 - r.left, 24.0 * s, "at {s}");
            }
        }
    }

    #[test]
    fn the_side_bar_rows_are_evenly_spaced_for_any_number_of_phones() {
        for s in [1.0, 1.25, 1.5, 1.75] {
            for (w, h) in [(640.0, 480.0), (980.0, 480.0), (1000.0, 700.0)] {
                for phones in 0..=3 {
                    let (f, at) = (
                        relay(w, h, s, phones),
                        format!("{w}x{h}@{s}, {phones} phones"),
                    );
                    let bar = f.bar.expect("a side bar");
                    let m = pages::devices::DevicesModel {
                        devices: (0..phones)
                            .map(|k| (format!("Phone {k}"), String::new(), false))
                            .collect(),
                        default: None,
                        relay: true,
                        ..Default::default()
                    };
                    let block: Vec<RectF> = f
                        .side
                        .map_or_else(Vec::new, |r| pages::combined::side_layout(r, s, &m))
                        .iter()
                        .map(|h| h.r)
                        .collect();
                    assert_eq!(
                        block.len(),
                        phones.min(2) + 1,
                        "{at}: two phones and Pair a phone at most"
                    );
                    let nav: Vec<RectF> = f.nav.iter().map(|(r, _)| *r).collect();
                    let (settings, pages) = nav.split_last().expect("pages");
                    for r in block.iter().chain(&nav) {
                        assert!(
                            near(r.left - bar.left, 8.0 * s) && near(bar.right - r.right, 8.0 * s),
                            "{at}: a row is off its inset"
                        );
                        assert!(r.bottom - r.top >= 36.0 * s - 0.05, "{at}: a small target");
                    }
                    for rows in [&block[..], pages] {
                        for two in rows.windows(2) {
                            assert!(
                                near(two[1].top - two[0].bottom, 4.0 * s),
                                "{at}: uneven rows"
                            );
                        }
                    }
                    // The fold button is on top, the phones right under it.
                    let fold = f.fold.expect("a fold button");
                    assert!(
                        near(fold.top - bar.top, 14.0 * s),
                        "{at}: the fold button off the head's middle"
                    );
                    let first = block.first().expect("Pair a phone at least");
                    assert!(
                        near(first.top - fold.bottom, 4.0 * s),
                        "{at}: a hole under the button"
                    );
                    if let Some(pair) = block.last() {
                        // 8 px, the rule, 8 px.
                        assert!(
                            near(pages[0].top - pair.bottom, 17.0 * s),
                            "{at}: a hole above Home"
                        );
                    }
                    assert!(near(bar.bottom - settings.bottom, 8.0 * s), "{at}");
                    assert!(
                        settings.top >= pages.last().expect("pages").bottom + 4.0 * s - 0.05,
                        "{at}: Settings runs into the pages"
                    );
                    // With a phone, its row is Home and Home's own button is Devices.
                    let listed: Vec<Page> = f.nav.iter().map(|n| n.1).collect();
                    assert_eq!(listed, bar_pages(phones), "{at}");
                    assert_eq!(listed.contains(&Page::Home), phones == 0, "{at}");
                    assert!(!listed.contains(&Page::Devices), "{at}");
                    assert_eq!(listed.last(), Some(&Page::Settings), "{at}");
                }
            }
        }
    }

    #[test]
    fn the_undo_bar_sits_on_the_page_edges() {
        for s in [1.0, 1.25, 2.0] {
            for look in [crate::look::Look::Relay, crate::look::Look::Native] {
                let phones = 1;
                let side = SideBar::default();
                let (w, h) = (1000.0 * s, 700.0 * s);
                for page in [Page::Home, Page::Timeline] {
                    let f = frame_with(look, w, h, s, phones, side, page);
                    let (bar, button) = undo_rects(&f, s);
                    assert_eq!(
                        (bar.left, bar.right),
                        (f.content.left, f.content.right),
                        "{look:?} {page:?}@{s}"
                    );
                    assert!(button.right < bar.right && button.left > bar.left);
                    if page == Page::Home {
                        let mut m = crate::review_samples::main_model();
                        m.fill_home();
                        let area = pages::combined::scroll_area(f.content, s, &m.home);
                        let field = pages::combined::field(f.content, s, &m.home).expect("field");
                        assert!(bar.bottom <= area.bottom + SPACE[3] * s + 1.0);
                        assert!(
                            bar.bottom <= field.top,
                            "{look:?}@{s}: over the message box"
                        );
                    } else {
                        assert_eq!(bar.bottom, f.content.bottom);
                    }
                }
            }
        }
    }

    #[test]
    fn at_most_twelve_pictures_stay_in_memory() {
        let mut held = pictures::Cache::default();
        for k in 0..20 {
            let path = format!("picture-{k}.jpg");
            assert!(held.take(&path).is_err(), "new, so it is made");
            held.put(
                &path,
                Some(pictures::Picture {
                    w: 1,
                    h: 1,
                    bgra: vec![0; 4],
                }),
            );
        }
        assert_eq!(held.len(), pictures::HELD);
        assert_eq!(pictures::HELD, 12);
        // The one used last stays; one pushed out is made again, and what arrives for a gone one is dropped.
        assert!(held.take("picture-19.jpg").is_ok_and(|p| p.is_some()));
        held.put("picture-0.jpg", None);
        assert!(held.take("picture-0.jpg").is_err());
        assert_eq!(held.len(), 12);
    }

    #[test]
    fn dragging_the_side_bar_wider_never_folds_it() {
        for wide in [200.0, 260.0, 320.0] {
            let side = SideBar {
                wide,
                ..Default::default()
            };
            let relay = crate::look::Look::Relay;
            let f = frame_with(relay, 996.0, 700.0, 1.0, 1, side, Page::Home);
            let bar = f.bar.expect("a bar");
            assert_eq!(bar.right - bar.left, wide, "{wide}");
            assert_eq!(f.pane.left, bar.right + MARGIN);
        }
    }

    #[test]
    fn homes_scroll_bar_stands_in_the_margin() {
        for s in [1.0, 1.25, 2.0] {
            let f = relay(1000.0, 700.0, s, 1);
            let bar = Bar {
                content: 900.0,
                view: 300.0,
                offset: 0.0,
                top: 100.0 * s,
                len: 300.0 * s,
                s,
            };
            let (l, r) = bar.painted_x(bar_right(&f, Page::Home, s), 1.0);
            assert!(l >= f.content.right && r <= 1000.0 * s, "@{s}: {l}..{r}");
        }
    }

    #[test]
    fn tab_and_esc_reach_everything() {
        let mut m = crate::review_samples::main_model();
        m.set_relay(true);
        m.fill_home();
        let f = relay(1000.0, 700.0, 1.0, 2);
        let mut hits = side_hits(&f, 1.0, &m);
        hits.extend(pages::layout(Page::Home, f.content, f.content, 1.0, &m));
        let nav: Vec<Page> = f.nav.iter().map(|n| n.1).collect();
        // As the Tab key builds it: the message box, every control that is on, then Undo.
        let mut order = focus_order(&nav, &usable(Page::Home, hits, &m), true);
        order.push(UNDO_FOCUS);
        assert!(order.contains(&SEARCH_FOCUS));
        let mut at = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..order.len() + 1 {
            at = tab(&order, at, at == Some(SEARCH_FOCUS), false);
            seen.extend(at);
        }
        assert_eq!(seen.len(), order.len());
        assert_eq!(target_of(UNDO_FOCUS), Some(Target::Undo));
        assert_eq!(focus_id(Target::Undo), UNDO_FOCUS);
    }

    #[test]
    fn home_opens_at_the_newest_and_stays_where_the_person_scrolled() {
        let mut sc = Scroll::new(0.0, 0.0);
        follow_end(&mut sc, 400.0, 900.0);
        assert_eq!(sc.offset, 500.0);
        follow_end(&mut sc, 400.0, 1000.0);
        assert_eq!(sc.offset, 600.0);
        sc.jump(100.0);
        follow_end(&mut sc, 400.0, 1100.0);
        assert_eq!(sc.offset, 100.0);
    }

    /// The search box and the page list of Settings do not scroll, so they work out their own top: it must be where the
    /// first row starts from. In the Relay look the search stands on the head.
    #[test]
    fn the_fixed_part_of_settings_starts_at_the_page_padding() {
        for s in [1.0, 1.25, 1.5] {
            let native = crate::look::Look::Native;
            let f = frame_for(native, 1000.0 * s, 700.0 * s, s, 1);
            let search = settings::search_rect(f.content, f.pane, s, false);
            let top = search.top - f.content.top;
            assert!(near(top, 26.0 * s), "Native@{s}: {top}");
            let (head, content, pane) = relay_list(1000.0, 700.0, s);
            let search = settings::search_rect(content, pane, s, true);
            assert!(near(search.top - head.top, 16.0 * s), "Relay@{s}");
            assert!(near(head.bottom - search.bottom, 16.0 * s), "Relay@{s}");
            assert!(near(head.right - search.right, 16.0 * s), "Relay@{s}");
        }
    }

    #[test]
    fn a_list_pages_head_lines_up_with_homes_and_its_rows_run_to_the_windows_edge() {
        for s in [1.0, 1.25, 1.5] {
            for (w, h) in [(640.0, 480.0), (1000.0, 700.0), (1920.0, 1040.0)] {
                let home = relay(w, h, s, 1).pane;
                let (head, content, pane) = relay_list(w, h, s);
                let at = format!("{w}x{h}@{s}");
                assert_eq!(
                    (head.left, head.top, head.right),
                    (home.left, home.top, home.right),
                    "{at}"
                );
                assert!(near(head.bottom - head.top, 64.0 * s), "{at}");
                // The cards are as wide as the head; what they show through goes on to the window's edges.
                assert_eq!(
                    (content.left, content.right),
                    (head.left, head.right),
                    "{at}"
                );
                assert_eq!((content.top, pane.top), (head.bottom, head.bottom), "{at}");
                assert_eq!((pane.right, pane.bottom), (w * s, h * s), "{at}");
            }
        }
    }

    #[test]
    fn a_row_under_the_head_takes_no_click_and_the_heads_button_does() {
        let mut m = crate::review_samples::main_model();
        m.set_relay(true);
        let side = SideBar::default();
        let relay = crate::look::Look::Relay;
        let f = frame_with(relay, 1000.0, 700.0, 1.0, 1, side, Page::Timeline);
        // Scrolled so far that the first rows lie under the head.
        let mut r = f.content;
        r.top -= 90.0;
        let hits = pages::layout(Page::Timeline, r, f.pane, 1.0, &m);
        let head = f.head.expect("a head");
        let under = |h: &&Hit| h.r.top < head.bottom && h.r.bottom > head.top + 4.0;
        let row = hits
            .iter()
            .filter(|h| !pages::on_head(Page::Timeline, h.id))
            .find(under)
            .expect("a row under the head");
        let y = (row.r.top.max(head.top) + row.r.bottom.min(head.bottom)) / 2.0;
        assert_eq!(target_at(&f, &hits, None, row.r.left + 4.0, y), None);
        let all = hits
            .iter()
            .find(|h| pages::on_head(Page::Timeline, h.id))
            .expect("Collapse all");
        let (x, y) = (
            (all.r.left + all.r.right) / 2.0,
            (all.r.top + all.r.bottom) / 2.0,
        );
        assert_eq!(target_at(&f, &hits, None, x, y), Some(Target::Hit(all.id)));
        // In the open a row takes its click.
        let row = hits.iter().find(|h| h.r.top > f.pane.top).expect("a row");
        let at = (row.r.left + 4.0, row.r.top + 4.0);
        assert_eq!(
            target_at(&f, &hits, None, at.0, at.1),
            Some(Target::Hit(row.id))
        );
    }

    #[test]
    fn the_scroll_bar_stays_clear_of_the_panes_round_corners() {
        for s in [1.0, 1.25, 1.5] {
            let f = relay(1000.0, 700.0, s, 1);
            let (top, len) = f.track(s);
            assert!(near(top - f.pane.top, 20.0 * s));
            assert!(near(f.pane.bottom - top - len, 20.0 * s));
            let f = frame_for(crate::look::Look::Native, 1000.0 * s, 700.0 * s, s, 1);
            assert_eq!(
                f.track(s),
                (f.content.top, f.content.bottom - f.content.top)
            );
        }
    }

    #[test]
    fn the_native_look_keeps_its_rail_at_every_width() {
        for s in [1.0, 1.25, 1.5, 1.75] {
            for phones in 0..=2 {
                let f = frame_for(crate::look::Look::Native, 1600.0 * s, 700.0 * s, s, phones);
                assert_eq!(f.pane.left, RAIL_W * s, "scale {s}");
                assert!(f.bar.is_none() && f.side.is_none());
            }
        }
    }

    #[test]
    fn frame_has_rail_left_of_pane_under_caption() {
        let f = frame_for(crate::look::Look::Native, 1000.0, 700.0, 1.0, 1);
        assert_eq!(f.pane.top, f.cap.close.bottom);
        assert_eq!(f.pane.left, RAIL_W);
        assert_eq!(f.nav.len(), Page::ALL.len());
        assert!(f
            .nav
            .iter()
            .all(|(r, _)| r.right <= f.pane.left && r.top >= f.pane.top));
        assert!(f.content.left > f.pane.left && f.content.bottom < f.pane.bottom);
        // The nav area is client area, not caption.
        let (r, _) = f.nav[0];
        let ht = titlebar::hit_test(r.left + 5.0, r.top + 5.0, 1000.0, 700.0, 1.0, false);
        assert_eq!(ht, HTCLIENT);
        assert_eq!(
            titlebar::hit_test(300.0, 10.0, 1000.0, 700.0, 1.0, false),
            HTCAPTION
        );
    }

    /// The main window drawn offscreen (no window, no screen capture) for page `page`.
    fn render_main(
        w: u32,
        h: u32,
        page: Page,
        search: Option<search_box::FieldSnap>,
        p: fluent::Palette,
    ) -> Vec<u8> {
        render_of(w, h, page, search, crate::ease::Fx::REST, p)
    }

    fn render_entering(
        w: u32,
        h: u32,
        page: Page,
        enter: crate::ease::Fx,
        p: fluent::Palette,
    ) -> Vec<u8> {
        render_of(w, h, page, None, enter, p)
    }

    fn render_of(
        w: u32,
        h: u32,
        page: Page,
        search: Option<search_box::FieldSnap>,
        enter: crate::ease::Fx,
        p: fluent::Palette,
    ) -> Vec<u8> {
        let mut off = crate::d2d::Offscreen::new(w, h).expect("offscreen");
        let snap = Snapshot {
            enter,
            side: Default::default(),
            look: crate::look::Look::Native,
            page,
            model: Model::default(),
            active: true,
            maximized: false,
            cap_hover: None,
            cap_pressed: None,
            glow: Vec::new(),
            focus: None,
            scroll: Scroll::new(0.0, 0.0),
            bar_t: 0.0,
            bar_look: Look::Idle,
            pressed: None,
            undo: 0,
            from_transfers: false,
            search,
            moving: Vec::new(),
            mark: None,
        };
        off.render(|dc| {
            // SAFETY: a clear inside the render's BeginDraw/EndDraw.
            unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
            let mut c = Canvas { dc, s: 1.0, p };
            draw(&mut c, rectf(0.0, 0.0, w as f32, h as f32), &snap);
        })
        .expect("render")
    }

    /// A page arriving starts unseen and a little low; a still one is drawn as it always was.
    #[test]
    fn a_page_on_its_way_in_is_not_yet_where_it_ends() {
        let p = fluent::palette_for(crate::look::Look::Native, false);
        let at = |fx| render_entering(900, 520, Page::Timeline, fx, p);
        let still = at(crate::ease::Fx::REST);
        assert!(still == render_main(900, 520, Page::Timeline, None, p));
        let start = at(crate::ease::Fx {
            alpha: 0.0,
            dy: 12.0,
        });
        assert!(start != still, "the page was there before it arrived");
    }

    /// Light falls on every pane from the same side: its edge is brightest at two corners, equally on each.
    #[test]
    fn a_big_pane_is_lit_at_its_corner_like_a_small_one() {
        for dark in [false, true] {
            let shot = crate::d2d::Shot {
                look: crate::look::Look::Relay,
                dark,
                high_contrast: false,
                s: 1.0,
            };
            let (big, small) = (
                rectf(300.0, 20.0, 980.0, 680.0),
                rectf(20.0, 20.0, 280.0, 680.0),
            );
            let kind = crate::look::SurfaceKind::MainWindow;
            let px = crate::d2d::render_surface(kind, shot, 1000, 700, |c, _| {
                for r in [big, small] {
                    let fill = Some((c.p.card, 1.0));
                    round_rect(c, &r, fill, Some(c.p.stroke), 12.0, false);
                }
            });
            // How far the left edge stands out from the pane behind it, over 20 rows (one row is grain).
            let step = |x: usize, from: usize| {
                let sum = |x: usize| -> i32 {
                    (from..from + 20)
                        .map(|y| i32::from(px[(y * 1000 + x) * 4 + 1]))
                        .sum()
                };
                (sum(x) - sum(x + 3)) / 20
            };
            let (b, s) = (step(300, 34), step(20, 34));
            assert!(
                (b - s).abs() <= 8 && b > 0,
                "dark={dark}: the big pane's corner {b}, a small one's {s}"
            );
            for (x, corner) in [(300, b), (20, s)] {
                let middle = step(x, 340);
                assert!(middle < corner, "dark={dark}: {middle} against {corner}");
            }
        }
    }

    fn field_with(
        outer: RectF,
        text: &str,
        sel: (u32, u32),
        focused: bool,
    ) -> search_box::FieldSnap {
        search_box::FieldSnap::measure(
            outer,
            1.0,
            crate::search_view::SearchView {
                text: text.into(),
                sel,
                caret: sel.1,
                focused,
                caret_on: true,
            },
            "Search settings",
            0.0,
        )
    }

    /// The owner's report: text typed into the search field was invisible. In a render of the
    /// Settings page, the field's text box holds pixels in the text colour once something is typed.
    #[test]
    fn a_typed_query_is_visible_in_the_render() {
        let (w, h) = (1000u32, 700u32);
        let f = frame_for(crate::look::Look::Native, w as f32, h as f32, 1.0, 0);
        let outer = settings::search_rect(f.content, f.pane, 1.0, false);
        let tr = search_box::edit_rect(outer, 1.0);
        for dark in [false, true] {
            let p = fluent::palette_for(crate::look::Look::Native, dark);
            let typed = render_main(
                w,
                h,
                Page::Settings,
                Some(field_with(outer, "camera", (6, 6), false)),
                p,
            );
            let empty = render_main(
                w,
                h,
                Page::Settings,
                Some(field_with(outer, "", (0, 0), false)),
                p,
            );
            let near = |px: &[u8], rgb: u32| {
                let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
                (px[2] as i32 - r as i32).abs() < 48
                    && (px[1] as i32 - g as i32).abs() < 48
                    && (px[0] as i32 - b as i32).abs() < 48
            };
            let in_box = |img: &[u8], rgb: u32| {
                let mut n = 0;
                for y in tr.top as usize..tr.bottom as usize {
                    for x in tr.left as usize..(tr.left as usize + 120) {
                        let i = (y * w as usize + x) * 4;
                        if near(&img[i..i + 4], rgb) {
                            n += 1;
                        }
                    }
                }
                n
            };
            assert!(
                in_box(&typed, p.text) > 20,
                "dark={dark}: typed text has {} text-coloured pixels",
                in_box(&typed, p.text)
            );
            assert!(
                in_box(&empty, p.text) < in_box(&typed, p.text) / 4,
                "dark={dark}: the empty field shows the placeholder, not text"
            );
        }
    }

    /// Review renders of the search field for a person (and Claude) to look at, without capturing any
    /// screen: `cargo test -p pb-tray -- --ignored write_search_review_pngs`. Written to
    /// `PB_SNAPSHOT_OUT` or `local/test-pc/out/eyes/pc`. The backdrop is the page colour, not real glass.
    #[test]
    #[ignore]
    fn write_search_review_pngs() {
        let dir = crate::d2d::eyes_dir();
        let (w, h) = (900u32, 520u32);
        let f = frame_for(crate::look::Look::Native, w as f32, h as f32, 1.0, 0);
        let outer = settings::search_rect(f.content, f.pane, 1.0, false);
        let long = "a very long query that does not fit in the field at all, typed to the end";
        let n = long.encode_utf16().count() as u32;
        for dark in [false, true] {
            let p = fluent::palette_for(crate::look::Look::Native, dark);
            let mode = if dark { "dark" } else { "light" };
            for (name, field) in [
                ("empty", field_with(outer, "", (0, 0), false)),
                ("typed-focused", field_with(outer, "camera", (6, 6), true)),
                ("selected", field_with(outer, "camera", (0, 3), true)),
                ("long", field_with(outer, long, (n, n), true)),
            ] {
                let img = render_main(w, h, Page::Settings, Some(field), p);
                crate::d2d::write_png(&dir.join(format!("search-{name}-{mode}.png")), w, h, &img);
            }
        }
    }

    /// The narrowest window's pages, for a person to look at: `cargo test -p pb-tray -- --ignored narrow_review`.
    #[test]
    #[ignore]
    fn write_narrow_review_pngs() {
        let kind = crate::look::SurfaceKind::MainWindow;
        let size = |s: f32| ((640.0 * s) as u32, (480.0 * s) as u32);
        let shots = [
            ("list", Page::Settings, settings::Page::Devices, false),
            ("general", Page::Settings, settings::Page::General, true),
            ("apps-empty", Page::Settings, settings::Page::Apps, true),
            (
                "appearance",
                Page::Settings,
                settings::Page::Appearance,
                true,
            ),
            ("transfers", Page::Transfers, settings::Page::Devices, true),
        ];
        for (name, page, sub, open) in shots {
            let stem = format!("narrow-{name}");
            crate::d2d::write_review(kind, &stem, size, |c, area, shot| {
                let mut snap = review_snapshot(page, shot.look);
                (snap.model.settings.sub, snap.model.settings.open) = (sub, open);
                if name == "apps-empty" {
                    snap.model.settings.rows.apps.clear();
                }
                draw(c, area, &snap);
            });
        }
    }

    /// Review renders of every main-window page, both looks, light and dark, over the simulated backdrop:
    /// `cargo test -p pb-tray -- --ignored review_pngs`. Nothing reads the screen or the real install.
    #[test]
    #[ignore]
    fn write_main_review_pngs() {
        let kind = crate::look::SurfaceKind::MainWindow;
        let size = |s: f32| ((1000.0 * s) as u32, (700.0 * s) as u32);
        for page in Page::ALL {
            let stem = format!("main-{}", format!("{page:?}").to_lowercase());
            crate::d2d::write_review(kind, &stem, size, |c, area, shot| {
                draw(c, area, &review_snapshot(page, shot.look));
            });
        }
        // Many rows, scrolled under the head, with the pointer on one and a search typed.
        let now = crate::review_samples::NOW;
        let many: Vec<_> = (0..40u64)
            .map(|k| {
                let mut e = crate::review_samples::history_entries()[(k % 3) as usize].clone();
                e.at = now - k * 9_000;
                e
            })
            .collect();
        crate::d2d::write_review(kind, "main-scrolled", size, |c, area, shot| {
            let (s, relay) = (shot.s, shot.look == crate::look::Look::Relay);
            let mut snap = review_snapshot(Page::Timeline, shot.look);
            let mut t = timeline::build(&many, true, now, 0);
            t.exp.set_all(&t.days(), true);
            snap.model.timeline = Arc::new(t.with_expansion(&t.exp));
            snap.model.set_relay(relay);
            let f = frame_with(
                shot.look,
                area.right,
                area.bottom,
                s,
                2,
                snap.side,
                snap.page,
            );
            snap.scroll.view = (f.content.bottom - f.content.top) / s;
            snap.scroll.content = pages::content_height(Page::Timeline, 0.0, s, &snap.model);
            snap.scroll.jump(131.0);
            let r = search_frame(snap.page, &f, s, &snap.scroll, true).expect("a search box");
            snap.search = Some(field_with(r, "img", (3, 3), true));
            let page = scrolled(f.content, s, &snap.scroll);
            let hits = pages::layout(snap.page, page, f.pane, s, &snap.model);
            let row = hits
                .iter()
                .filter(|h| h.r.right - h.r.left > 400.0 * s)
                .find(|h| h.r.top > f.pane.top + 150.0 * s);
            snap.glow.extend(row.map(|h| (Target::Hit(h.id), 1.0)));
            draw(c, area, &snap);
        });
        // Relay's look with Windows' transparency off: solid panes on a plain ground.
        let dir = crate::d2d::eyes_dir();
        for dark in [false, true] {
            let shot = crate::d2d::Shot {
                look: crate::look::Look::Relay,
                dark,
                high_contrast: true,
                s: 1.0,
            };
            let px = crate::d2d::render_surface(kind, shot, 1000, 700, |c, area| {
                draw(c, area, &review_snapshot(Page::Settings, shot.look));
            });
            let mode = if dark { "dark" } else { "light" };
            let name = format!("main-solid-relay-{mode}.png");
            crate::d2d::write_png(&dir.join(name), 1000, 700, &px);
        }
    }

    /// A wash of the text colour over an accent fill could not be seen: white on lavender in the dark, black on deep
    /// blue in the light.
    #[test]
    fn a_filled_control_shows_the_pointer_and_the_press() {
        let kind = crate::look::SurfaceKind::MainWindow;
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let mut seen = 0;
            use settings::Page as P;
            let subs = [
                P::Devices,
                P::Clipboard,
                P::Notifications,
                P::Camera,
                P::Apps,
                P::Files,
                P::Appearance,
                P::General,
            ];
            let pages = Page::ALL
                .iter()
                .filter(|&&p| p != Page::Settings)
                .map(|&p| (p, None))
                .chain(subs.map(|sub| (Page::Settings, Some(sub))));
            for (page, sub) in pages {
                let shot = crate::d2d::Shot {
                    look,
                    dark,
                    high_contrast: false,
                    s: 1.0,
                };
                let make = || {
                    let mut snap = review_snapshot(page, look);
                    if let Some(sub) = sub {
                        snap.model.settings.sub = sub;
                    }
                    snap
                };
                let render = |snap: &Snapshot| {
                    crate::d2d::render_surface(kind, shot, 1000, 700, |c, area| draw(c, area, snap))
                };
                let base = make();
                let f = frame_with(look, 1000.0, 700.0, 1.0, 2, base.side, page);
                let inner = scrolled(f.content, 1.0, &base.scroll);
                let rest = render(&base);
                let primary = fluent::palette_for(look, dark).primary;
                // The picture is BGRA, so byte 0 is blue.
                let want = primary.to_le_bytes();
                for hit in pages::layout(page, inner, f.pane, 1.0, &base.model) {
                    let r = hit.r;
                    let (x, y) = (r.left as usize + 6, ((r.top + r.bottom) / 2.0) as usize);
                    let at = (y * 1000 + x) * 4;
                    let filled =
                        y < 700 && x < 1000 && (0..3).all(|k| rest[at + k].abs_diff(want[k]) <= 8);
                    if !filled || r.right - r.left < 24.0 {
                        continue;
                    }
                    seen += 1;
                    let mut snap = make();
                    snap.glow = vec![(Target::Hit(hit.id), 1.0)];
                    let hover = render(&snap);
                    snap.pressed = Some(Target::Hit(hit.id));
                    let press = render(&snap);
                    let half = ((r.right - r.left) * (r.bottom - r.top) / 2.0) as usize;
                    for (state, a, b) in [("hover", &rest, &hover), ("press", &hover, &press)] {
                        let n = crate::d2d::seen_changes(a, b, 1000).len();
                        assert!(
                            n >= half,
                            "{look:?} dark {dark} {page:?} {r:?}: {state} changes {n} of {half}"
                        );
                    }
                }
            }
            assert!(
                seen >= 2,
                "{look:?} dark {dark}: {seen} filled controls found"
            );
        }
    }

    /// Every control of the main window drawn hovered, pressed and focused, and compared with its drawing at rest.
    /// Writes what each state changes to `control-states.tsv` and a picture of each hovered and focused control
    /// into `PB_SNAPSHOT_OUT`. `cargo test -p pb-tray -- --ignored control_states`.
    #[test]
    #[ignore]
    fn control_states() {
        use std::fmt::Write as _;
        let dir = crate::d2d::eyes_dir();
        let kind = crate::look::SurfaceKind::MainWindow;
        let mut out = String::from("look\twidth\tpage\ttarget\tstate\tcontrol\tchanged\n");
        let subs = {
            use settings::Page as P;
            [
                P::Devices,
                P::Clipboard,
                P::Notifications,
                P::Camera,
                P::Apps,
                P::Files,
                P::Appearance,
                P::General,
            ]
        };
        for (look, dark) in [crate::look::Look::Relay, crate::look::Look::Native]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            for w in [1000u32, 640] {
                let h = 700u32;
                let pages = Page::ALL.iter().flat_map(|&p| {
                    let n = if p == Page::Settings { subs.len() } else { 1 };
                    (0..n).map(move |k| (p, k))
                });
                for (page, k) in pages {
                    let shot = crate::d2d::Shot {
                        look,
                        dark,
                        high_contrast: false,
                        s: 1.0,
                    };
                    let make = || {
                        let mut snap = review_snapshot(page, look);
                        if page == Page::Settings {
                            snap.model.settings.sub = subs[k];
                        }
                        snap
                    };
                    let render = |snap: &Snapshot| {
                        crate::d2d::render_surface(kind, shot, w, h, |c, area| draw(c, area, snap))
                    };
                    let base = make();
                    let f = frame_with(look, w as f32, h as f32, 1.0, 2, base.side, page);
                    let mut targets: Vec<(Target, RectF)> = Vec::new();
                    targets.extend(f.fold.map(|r| (Target::Fold, r)));
                    targets.extend(f.nav.iter().map(|&(r, p)| (Target::Nav(p), r)));
                    let mut hits = side_hits(&f, 1.0, &base.model);
                    let inner = scrolled(f.content, 1.0, &base.scroll);
                    hits.extend(pages::layout(page, inner, f.pane, 1.0, &base.model));
                    targets.extend(hits.iter().map(|h| (Target::Hit(h.id), h.r)));
                    let rest = render(&base);
                    for (t, r) in targets {
                        let with = |hover: bool, pressed: bool, focus: bool| {
                            let mut snap = make();
                            if hover {
                                snap.glow.push((t, 1.0));
                            }
                            if pressed {
                                snap.pressed = Some(t);
                            }
                            if focus {
                                snap.focus = Some(focus_id(t));
                            }
                            render(&snap)
                        };
                        let hover = with(true, false, false);
                        let press = with(true, true, false);
                        let focus = with(false, false, true);
                        let name = format!("{look:?}-{dark}-{w}-{page:?}{k}-{}", focus_id(t));
                        let states = [
                            ("hover", &rest, &hover),
                            ("press", &hover, &press),
                            ("focus", &rest, &focus),
                        ];
                        for (state, a, b) in states {
                            // Only what an eye can see counts.
                            let seen = crate::d2d::seen_changes(a, b, w as i32);
                            let changed = seen.iter().fold(None, |m, &(x, y)| {
                                let (l, t, r, b) = m.unwrap_or((x, y, x, y));
                                Some((l.min(x), t.min(y), r.max(x), b.max(y)))
                            });
                            let changed = changed.map_or("none".to_owned(), |(l, t, r, b)| {
                                format!("{l},{t},{},{}", r + 1, b + 1)
                            });
                            let _ = writeln!(
                                out,
                                "{look:?}-{dark}\t{w}\t{page:?}{k}\t{t:?}\t{state}\t{},{},{},{}\t{changed}",
                                r.left, r.top, r.right, r.bottom
                            );
                        }
                        for (state, px) in [("hover", &hover), ("focus", &focus)] {
                            let l = (r.left - 14.0).max(0.0) as usize;
                            let t = (r.top - 10.0).clamp(0.0, h as f32 - 1.0) as usize;
                            let rr = (r.right + 14.0).min(w as f32) as usize;
                            let b = (r.bottom + 10.0).min(h as f32) as usize;
                            if rr <= l || b <= t {
                                continue;
                            }
                            let crop: Vec<u8> = (t..b)
                                .flat_map(|y| {
                                    px[(y * w as usize + l) * 4..(y * w as usize + rr) * 4]
                                        .iter()
                                        .copied()
                                })
                                .collect();
                            let file = dir.join(format!("{name}-{state}.png"));
                            crate::d2d::write_png(&file, (rr - l) as u32, (b - t) as u32, &crop);
                        }
                    }
                }
            }
        }
        std::fs::write(dir.join("control-states.tsv"), out).expect("report");
    }

    #[test]
    fn the_light_under_the_pointer_fades_out_where_it_was() {
        let now = Instant::now();
        let later = |ms| now + Duration::from_millis(ms);
        let mut glow = Vec::new();
        assert!(set_glow(&mut glow, Some(Target::Fold), now));
        assert!(
            !set_glow(&mut glow, Some(Target::Fold), later(10)),
            "nothing new"
        );
        assert!(set_glow(&mut glow, Some(Target::Hit(3)), later(500)));
        let at = |glow: &[(Target, Anim)], t: Target, ms| {
            glow.iter().find(|g| g.0 == t).map(|g| g.1.value(later(ms)))
        };
        let mid = 500 + u64::from(motion::FAST_MS) / 2;
        assert!(at(&glow, Target::Fold, mid).is_some_and(|v| v > 0.0 && v < 1.0));
        assert!(at(&glow, Target::Hit(3), mid).is_some_and(|v| v > 0.0 && v < 1.0));
        // Once it is dark it is forgotten.
        assert!(set_glow(&mut glow, None, later(1000)));
        set_glow(&mut glow, None, later(2000));
        assert!(glow.is_empty(), "{}", glow.len());
    }

    /// Owner, 2026-12-24: only page buttons answered a press; the side bar's did not.
    #[test]
    fn a_press_shows_on_every_side_bar_control() {
        let look = crate::look::Look::Relay;
        let shot = crate::d2d::Shot {
            look,
            dark: false,
            high_contrast: false,
            s: 1.0,
        };
        let f = frame_with(look, 1000.0, 700.0, 1.0, 2, SideBar::default(), Page::Home);
        let base = review_snapshot(Page::Home, look);
        let pair = side_hits(&f, 1.0, &base.model);
        let other = f
            .nav
            .iter()
            .map(|n| n.1)
            .find(|p| *p != Page::Home)
            .expect("a page");
        let targets = [Target::Fold, Target::Nav(other), Target::Hit(pair[0].id)];
        for t in targets {
            let render = |pressed| {
                let mut snap = review_snapshot(Page::Home, look);
                snap.glow = vec![(t, 1.0)];
                snap.pressed = pressed;
                let kind = crate::look::SurfaceKind::MainWindow;
                crate::d2d::render_surface(kind, shot, 1000, 700, |c, area| draw(c, area, &snap))
            };
            assert!(
                changed_box(&render(None), &render(Some(t)), 1000).is_some(),
                "{t:?}"
            );
        }
    }

    /// Owner, 2026-12-24: folded, the chosen phone and the open page were both lit, in tiles of two sizes.
    #[test]
    fn folded_only_where_you_are_is_filled() {
        let look = crate::look::Look::Relay;
        let shot = crate::d2d::Shot {
            look,
            dark: false,
            high_contrast: false,
            s: 1.0,
        };
        let side = SideBar {
            folded: true,
            over: false,
            width: None,
            wide: 0.0,
        };
        let render = |chosen| {
            let mut snap = review_snapshot(Page::Transfers, look);
            snap.side = side;
            snap.model.devices.default = Some(chosen);
            let kind = crate::look::SurfaceKind::MainWindow;
            crate::d2d::render_surface(kind, shot, 1000, 700, |c, area| draw(c, area, &snap))
        };
        let (l, _, r, _) =
            changed_box(&render(0), &render(1), 1000).expect("the chosen phone is marked");
        // Only the two icons differ: a filled tile would change the whole 48 px row.
        assert!(r - l <= 28, "changed {l}..{r}");
        // And every mark on the folded bar is one size.
        let f = frame_with(look, 1000.0, 700.0, 1.0, 2, side, Page::Transfers);
        let base = review_snapshot(Page::Transfers, look);
        for h in side_hits(&f, 1.0, &base.model) {
            let mark = pages::combined::mark_of(h.r, 1.0);
            assert_eq!(mark.bottom - mark.top, f.nav[0].0.bottom - f.nav[0].0.top);
        }
    }

    /// The smallest box of pixels that differ between two pictures of the same size.
    fn changed_box(a: &[u8], b: &[u8], w: usize) -> Option<(usize, usize, usize, usize)> {
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for (i, (p, q)) in a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .enumerate()
        {
            if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 2) {
                let (x, y) = (i % w, i / w);
                let f = found.get_or_insert((x, y, x + 1, y + 1));
                *f = (f.0.min(x), f.1.min(y), f.2.max(x + 1), f.3.max(y + 1));
            }
        }
        found
    }

    /// `snap` as a picture of the window at its usual size, in Relay's light look.
    fn picture(snap: &Snapshot) -> Vec<u8> {
        let shot = crate::d2d::Shot {
            look: crate::look::Look::Relay,
            dark: false,
            high_contrast: false,
            s: 1.0,
        };
        let kind = crate::look::SurfaceKind::MainWindow;
        crate::d2d::render_surface(kind, shot, 1000, 700, |c, area| draw(c, area, snap))
    }

    /// Where the side bar marks `page` in the window `picture` draws.
    fn mark_rect(snap: &Snapshot, page: Page) -> RectF {
        let devices = snap.model.devices.devices.len();
        let f = frame_with(snap.look, 1000.0, 700.0, 1.0, devices, snap.side, snap.page);
        page_mark(&f, page, 1.0, &snap.model).expect("marked")
    }

    /// Owner, 2026-12-24: things jumped. A thing on its way is drawn between where it was and where it is going,
    /// and arrives exactly as it is drawn at rest.
    #[test]
    fn what_changes_crosses_instead_of_jumping() {
        let look = crate::look::Look::Relay;
        let settings_on = |sub| {
            let mut snap = review_snapshot(Page::Settings, look);
            snap.model.settings.sub = sub;
            snap
        };
        let general = settings::place_of(settings::Page::General).expect("listed") as f32;
        let cases: [(&str, Snapshot, Option<Page>, Option<Motion>); 4] = [
            (
                "side mark",
                review_snapshot(Page::Transfers, look),
                Some(Page::Timeline),
                None,
            ),
            (
                "side mark from a phone",
                review_snapshot(Page::Transfers, look),
                Some(Page::Home),
                None,
            ),
            (
                "settings page",
                settings_on(settings::Page::Clipboard),
                None,
                Some(Motion::Sub(general)),
            ),
            (
                "switch",
                settings_on(settings::Page::Clipboard),
                None,
                Some(Motion::Knob(Key::Share)),
            ),
        ];
        for (name, mut snap, mark_from, what) in cases {
            let rest = picture(&snap);
            let glide = mark_from.map(|from| (mark_rect(&snap, from), mark_rect(&snap, snap.page)));
            let mut at = |t| {
                snap.mark = glide.map(|(a, b)| settings::between(a, b, t));
                snap.moving = what.map(|w| (w, t)).into_iter().collect();
                snap.model.settings.motion = settings_motion(&snap.moving);
                picture(&snap)
            };
            let (start, mid, end) = (at(0.0), at(0.5), at(1.0));
            assert_eq!(changed_box(&rest, &end, 1000), None, "{name} arrives");
            assert!(changed_box(&start, &mid, 1000).is_some(), "{name} left");
            assert!(
                changed_box(&mid, &end, 1000).is_some(),
                "{name} is on its way"
            );
        }
    }

    /// A day closing, a day opening and a removed file: the rows below go there, they are not just there.
    #[test]
    fn list_rows_glide_to_their_new_places() {
        use crate::look::Look;
        for (look, arrows, title) in [(Look::Relay, 232..268, 100), (Look::Native, 125..170, 130)] {
            let history = review_snapshot(Page::Timeline, look).model.timeline;
            let mut exp = history.exp.clone();
            exp.toggle(&history.days(), history.groups[0].day);
            let closed = std::sync::Arc::new(history.with_expansion(&exp));
            let files = review_snapshot(Page::Transfers, look).model.transfers;
            for (name, was_history, now_history) in [
                ("a day closing", Some(&history), &closed),
                ("a day opening", Some(&closed), &history),
                ("a file removed", None, &history),
            ] {
                let mut snap = review_snapshot(Page::Timeline, look);
                snap.model.timeline = now_history.clone();
                if was_history.is_none() {
                    snap = review_snapshot(Page::Transfers, look);
                    snap.model.transfers.rows.remove(0);
                }
                let rest = picture(&snap);
                // The list as it stood: what the first frame of the glide has to look like, below the page's title.
                let mut old = review_snapshot(Page::Timeline, look);
                if let Some(was) = was_history {
                    old.model.timeline = was.clone();
                } else {
                    old = review_snapshot(Page::Transfers, look);
                }
                let old = picture(&old);
                let mut at = |t| {
                    snap.model.was = Some(pages::Was {
                        timeline: was_history.cloned(),
                        transfers: was_history
                            .is_none()
                            .then(|| std::sync::Arc::new(files.clone())),
                        shift: 0.0,
                        t,
                    });
                    picture(&snap)
                };
                let (start, mid, end) = (at(0.0), at(0.5), at(1.0));
                assert_eq!(
                    changed_box(&rest, &end, 1000),
                    None,
                    "{look:?}: {name} arrives"
                );
                // Not the title's button, which says what it will do next, nor the arrow, which turns.
                let list_only = |p: &[u8]| {
                    let mut p = p.to_vec();
                    for (i, px) in p.chunks_mut(4).enumerate() {
                        if i / 1000 < title || arrows.contains(&(i % 1000)) {
                            px.fill(0);
                        }
                    }
                    p
                };
                let off = changed_box(&list_only(&old), &list_only(&start), 1000);
                assert_eq!(
                    off, None,
                    "{look:?}: {name} sets off from the list as it was"
                );
                assert!(changed_box(&start, &mid, 1000).is_some(), "{name} left");
                assert!(
                    changed_box(&mid, &end, 1000).is_some(),
                    "{name} is on its way"
                );
            }
        }
    }

    #[test]
    fn a_list_or_the_undo_bar_turned_back_on_its_way_does_not_jump() {
        let (now, later) = (
            Instant::now(),
            Duration::from_millis(u64::from(motion::NORMAL_MS) / 4),
        );
        for (first, then) in [
            (Motion::List { back: false }, Motion::List { back: true }),
            (
                Motion::Undo {
                    count: 1,
                    leaving: false,
                },
                Motion::Undo {
                    count: 1,
                    leaving: true,
                },
            ),
        ] {
            let mut moving = Vec::new();
            start_moving(&mut moving, first, false, now);
            let got_to = moving[0].1.value(now + later);
            start_moving(&mut moving, then, false, now + later);
            let from = moving[0].1.value(now + later);
            assert!(
                (from - (1.0 - got_to)).abs() < 0.01,
                "{then:?}: {from} after {got_to}"
            );
        }
        let look = crate::look::Look::Relay;
        let model = review_snapshot(Page::Timeline, look).model;
        let was = |timeline| pages::Was {
            timeline: Some(timeline),
            transfers: None,
            shift: 0.0,
            t: 0.0,
        };
        assert!(returns_to(&was(model.timeline.clone()), &model));
        let mut exp = model.timeline.exp.clone();
        exp.toggle(&model.timeline.days(), model.timeline.groups[0].day);
        let closed = std::sync::Arc::new(model.timeline.with_expansion(&exp));
        assert!(!returns_to(&was(closed), &model));
    }

    #[test]
    fn the_undo_bar_rises_and_sinks_instead_of_blinking() {
        let mut snap = review_snapshot(Page::Timeline, crate::look::Look::Relay);
        let none = picture(&snap);
        snap.undo = 1;
        let up = picture(&snap);
        for (leaving, from, to) in [(false, &none, &up), (true, &up, &none)] {
            snap.undo = usize::from(!leaving);
            let mut at = |t| {
                snap.moving = vec![(Motion::Undo { count: 1, leaving }, t)];
                picture(&snap)
            };
            let (start, mid, end) = (at(0.0), at(0.5), at(1.0));
            assert_eq!(changed_box(from, &start, 1000), None, "starts where it was");
            assert_eq!(changed_box(to, &end, 1000), None, "arrives");
            assert!(
                changed_box(&start, &mid, 1000).is_some()
                    && changed_box(&mid, &end, 1000).is_some()
            );
        }
        let (now, mut was, mut moving) = (Instant::now(), 0, Vec::new());
        let mut follow = |count| {
            follow_undo(&mut was, &mut moving, count, false, now);
            moving.iter().map(|m| m.0).collect::<Vec<_>>()
        };
        let up = |count| Motion::Undo {
            count,
            leaving: false,
        };
        assert_eq!(follow(1), vec![up(1)]);
        assert_eq!(follow(2), vec![up(1)], "a second delete moves nothing");
        assert_eq!(
            follow(0),
            vec![Motion::Undo {
                count: 2,
                leaving: true
            }]
        );
    }

    #[test]
    fn a_second_click_while_the_mark_glides_does_not_make_it_jump() {
        let row = |y: f32| rectf(0.0, y, 100.0, y + 36.0);
        let (now, mut shown, mut moving) = (Instant::now(), None, Vec::new());
        let mut follow = |page, y, t: u64| {
            let at = now + Duration::from_millis(t);
            moving.retain(|m: &(Motion, Anim)| m.1.running(at));
            let to = Some(row(y));
            follow_mark(&mut shown, &mut moving, (page, 0), to, false, at).map(|r| r.top)
        };
        assert_eq!(
            follow(Page::Home, 0.0, 0),
            Some(0.0),
            "the first is just there"
        );
        assert_eq!(follow(Page::Transfers, 100.0, 10), Some(0.0), "it sets off");
        let on_the_way = follow(Page::Transfers, 100.0, 60).expect("drawn");
        assert!(on_the_way > 0.0 && on_the_way < 100.0, "{on_the_way}");
        assert_eq!(follow(Page::Timeline, 200.0, 60), Some(on_the_way));
        assert_eq!(follow(Page::Timeline, 200.0, 2_000), Some(200.0));
    }

    /// History with its first day opening, a frame at a time.
    #[test]
    #[ignore]
    fn write_list_motion_pngs() {
        for (what, t) in ["open", "close", "remove"]
            .into_iter()
            .flat_map(|w| [0.25_f32, 0.5, 0.75].map(|t| (w, t)))
        {
            crate::d2d::write_review(
                crate::look::SurfaceKind::MainWindow,
                &format!("list-{what}-{:03}", (t * 100.0) as u32),
                |s| ((1000.0 * s) as u32, (700.0 * s) as u32),
                |c, area, shot| {
                    let mut snap = review_snapshot(Page::Timeline, shot.look);
                    let open = snap.model.timeline.clone();
                    let mut exp = open.exp.clone();
                    exp.toggle(&open.days(), open.groups[0].day);
                    let closed = std::sync::Arc::new(open.with_expansion(&exp));
                    let (mut was_history, mut was_files) = (None, None);
                    match what {
                        "open" => was_history = Some(closed),
                        "close" => {
                            snap.model.timeline = closed;
                            was_history = Some(open);
                        }
                        _ => {
                            snap = review_snapshot(Page::Transfers, shot.look);
                            was_files = Some(std::sync::Arc::new(snap.model.transfers.clone()));
                            snap.model.transfers.rows.remove(0);
                        }
                    }
                    snap.model.was = Some(pages::Was {
                        timeline: was_history,
                        transfers: was_files,
                        shift: 0.0,
                        t,
                    });
                    draw(c, area, &snap);
                },
            );
        }
    }

    /// The movements a frame at a time, for eyes: a quarter, a half and three quarters of the way, and arrived.
    /// `cargo test -p pb-tray -- --ignored write_motion_pngs`.
    #[test]
    #[ignore]
    fn write_motion_pngs() {
        let folded = SideBar {
            folded: true,
            over: false,
            width: None,
            wide: 0.0,
        };
        let general = settings::place_of(settings::Page::General).expect("listed") as f32;
        let sub = Some(Motion::Sub(general));
        let knob = Some(Motion::Knob(Key::Share));
        for (name, page, mark_from, what, side) in [
            (
                "mark",
                Page::Transfers,
                Some(Page::Timeline),
                None,
                SideBar::default(),
            ),
            (
                "mark-phone",
                Page::Transfers,
                Some(Page::Home),
                None,
                SideBar::default(),
            ),
            (
                "mark-folded",
                Page::Transfers,
                Some(Page::Home),
                None,
                folded,
            ),
            ("sub", Page::Settings, None, sub, SideBar::default()),
            ("knob", Page::Settings, None, knob, SideBar::default()),
        ] {
            for t in [0.25_f32, 0.5, 0.75, 1.0] {
                crate::d2d::write_review(
                    crate::look::SurfaceKind::MainWindow,
                    &format!("move-{name}-{:03}", (t * 100.0) as u32),
                    |s| ((1000.0 * s) as u32, (700.0 * s) as u32),
                    |c, area, shot| {
                        let mut snap = review_snapshot(page, shot.look);
                        snap.side = side;
                        snap.model.settings.sub = settings::Page::Clipboard;
                        snap.mark = mark_from
                            .filter(|_| shot.look == crate::look::Look::Relay)
                            .map(|from| {
                                let devices = snap.model.devices.devices.len();
                                let (w, h) = (area.right, area.bottom);
                                let f = frame_with(snap.look, w, h, c.s, devices, side, page);
                                let at = |p| page_mark(&f, p, c.s, &snap.model).expect("marked");
                                settings::between(at(from), at(page), t)
                            });
                        snap.moving = what.map(|w| (w, t)).into_iter().collect();
                        snap.model.settings.motion = settings_motion(&snap.moving);
                        draw(c, area, &snap);
                    },
                );
            }
        }
    }

    #[test]
    fn only_what_was_switched_crosses_and_not_under_reduced_motion() {
        let old = settings_rows::Model {
            apps: vec![("Mail".into(), true), ("Chat".into(), true)],
            ..Default::default()
        };
        let mut new = old.clone();
        new.notify = !new.notify;
        new.apps[1].1 = false;
        let both = vec![Motion::Knob(Key::Notify), Motion::App(1)];
        // Arriving at the page, the rows held before were never built: nothing has flipped.
        let mut live = false;
        assert_eq!(flips(&mut live, true, &old, &new), vec![]);
        assert_eq!(flips(&mut live, true, &old, &new), both);
        assert_eq!(flips(&mut live, false, &old, &new), vec![]);
        assert_eq!(flips(&mut live, true, &old, &new), vec![]);

        let (now, mut moving) = (Instant::now(), Vec::new());
        let knob = Motion::Knob(Key::Notify);
        start_moving(&mut moving, knob, false, now);
        // Turned back half way, the knob goes back from where it is.
        let later = now + Duration::from_millis(40);
        let gone = moving[0].1.value(later);
        start_moving(&mut moving, knob, false, later);
        assert!((moving[0].1.value(later) - (1.0 - gone)).abs() < 0.01);
        assert_eq!(moving.len(), 1);
        start_moving(&mut moving, knob, true, later);
        assert!(moving.is_empty(), "there at once");
    }

    /// The main window on `page` with the review samples, at rest.
    pub(super) fn review_snapshot(page: Page, look: crate::look::Look) -> Snapshot {
        let mut model = crate::review_samples::main_model();
        model.set_relay(look == crate::look::Look::Relay);
        Snapshot {
            enter: crate::ease::Fx::REST,
            side: Default::default(),
            look,
            page,
            model,
            active: true,
            maximized: false,
            cap_hover: None,
            cap_pressed: None,
            glow: Vec::new(),
            focus: None,
            scroll: Scroll::new(0.0, 0.0),
            bar_t: 0.0,
            bar_look: Look::Idle,
            pressed: None,
            undo: 0,
            from_transfers: false,
            search: None,
            moving: Vec::new(),
            mark: None,
        }
    }

    /// What a frame costs on this PC's own GPU, without a window: this thread's time and the time until the GPU
    /// is done, at the default size and maximised on the owner's screen, while the page scrolls.
    /// `cargo test -p pb-tray --profile spike -- --ignored frame_cost --nocapture`.
    #[test]
    #[ignore]
    fn frame_cost() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        let now = crate::timeline::now_unix();
        let many: Vec<_> = (0..420u64)
            .map(|k| {
                let mut e = crate::timeline::clip_text_entry(
                    "Pixel 8",
                    crate::timeline::Dir::ToPc,
                    "A line of text that was copied on the phone",
                    false,
                );
                e.at = now - k * 5_000;
                e
            })
            .collect();
        let s = 1.25f32;
        for (w, h) in [(1250u32, 875u32), (2560, 1528)] {
            for look in [crate::look::Look::Relay, crate::look::Look::Native] {
                let mut p = fluent::palette_for(look, false);
                let relay = look == crate::look::Look::Relay;
                p.frost = relay.then_some(false);
                let sys = crate::look::SysState {
                    dark: false,
                    transparency_on: true,
                    high_contrast: false,
                    animations_on: true,
                    dwm_backdrop_ok: true,
                };
                let kind = crate::look::SurfaceKind::MainWindow;
                let glass = crate::look::surface_glass(kind, look, sys);
                let start = fluent::FrameStart {
                    w: w as f32,
                    h: h as f32,
                    translucent: !relay,
                    cleartype: relay,
                    relay_glass: false,
                    bg: p.bg,
                    glass: &glass,
                    light: fluent::light_for(look, sys, crate::frost::Mood::On),
                    s,
                    soft: false,
                };
                let mut model = crate::review_samples::main_model();
                model.timeline = std::sync::Arc::new(timeline::build(&many, true, now, 0));
                model.set_relay(relay);
                let mut off =
                    crate::d2d::Offscreen::on(D3D_DRIVER_TYPE_HARDWARE, w, h).expect("gpu");
                // `slimmer`: how many pixels narrower each frame is than the one before.
                let mut run = |name: &str, slimmer: f32, f: &dyn Fn(&mut Canvas, f32)| {
                    let mut t: Vec<(f64, f64)> = (0..70)
                        .map(|k| {
                            let k = k as f32;
                            let start = fluent::FrameStart {
                                w: start.w - k * slimmer,
                                ..start
                            };
                            let (cpu, all) = off.time(|dc| {
                                fluent::begin_frame(dc, &start);
                                f(&mut Canvas { dc, s, p }, k * 7.0);
                            });
                            (cpu.as_secs_f64() * 1e3, all.as_secs_f64() * 1e3)
                        })
                        .skip(10)
                        .collect();
                    t.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let cpu = (t[30].0, t[57].0);
                    t.sort_by(|a, b| a.1.total_cmp(&b.1));
                    println!(
                        "COST {w}x{h} {look:?} {name}: thread {:.2} (p95 {:.2}), until shown {:.2} (p95 {:.2}) ms",
                        cpu.0, cpu.1, t[30].1, t[57].1
                    );
                };
                run("background only", 0.0, &|_, _| {});
                run("side bar's glass", 0.0, &|c, _| {
                    crate::lens::bar(c, rectf(10.0, 50.0, 320.0, h as f32 - 10.0), RADIUS[2]);
                });
                for page in [Page::Home, Page::Timeline, Page::Settings] {
                    let snap = |at: f32| {
                        let mut snap = review_snapshot(page, look);
                        snap.model = model.clone();
                        (snap.scroll.view, snap.scroll.content) = (600.0, 40_000.0);
                        snap.scroll.jump(at);
                        snap
                    };
                    let area = rectf(0.0, 0.0, w as f32, h as f32);
                    run(&format!("{page:?}"), 0.0, &|c, at| draw(c, area, &snap(at)));
                }
                // A new Settings page: the mark glides and the rows rise.
                run("Settings, its page changing", 0.0, &|c, at| {
                    let area = rectf(0.0, 0.0, w as f32, h as f32);
                    let mut snap = review_snapshot(Page::Settings, look);
                    snap.model = model.clone();
                    let t = at / 7.0 / 69.0;
                    snap.moving = vec![(Motion::Sub(6.0), t)];
                    snap.model.settings.motion = settings_motion(&snap.moving);
                    snap.mark = Some(rectf(16.0, 300.0 - 80.0 * t, 190.0, 336.0 - 80.0 * t));
                    draw(c, area, &snap);
                });
                // A day opening: the rows on the way are drawn under cuts. The list is History's newest day.
                let mut exp = model.timeline.exp.clone();
                exp.toggle(&model.timeline.days(), model.timeline.groups[0].day);
                let closed = std::sync::Arc::new(model.timeline.with_expansion(&exp));
                run("History, a day opening", 0.0, &|c, at| {
                    let area = rectf(0.0, 0.0, w as f32, h as f32);
                    let mut snap = review_snapshot(Page::Timeline, look);
                    snap.model = model.clone();
                    snap.model.was = Some(pages::Was {
                        timeline: Some(closed.clone()),
                        transfers: None,
                        shift: 0.0,
                        t: at / 7.0 / 69.0,
                    });
                    draw(c, area, &snap);
                });
                run("History, the undo bar rising", 0.0, &|c, at| {
                    let area = rectf(0.0, 0.0, w as f32, h as f32);
                    let mut snap = review_snapshot(Page::Timeline, look);
                    snap.model = model.clone();
                    snap.undo = 1;
                    let rising = Motion::Undo {
                        count: 1,
                        leaving: false,
                    };
                    snap.moving = vec![(rising, at / 7.0 / 69.0)];
                    draw(c, area, &snap);
                });
                run("a new width in every frame", 1.0, &|_, _| {});
                // The side bar's slide: the lens over it is made anew at every width.
                if relay {
                    for page in [Page::Home, Page::Timeline] {
                        let area = rectf(0.0, 0.0, w as f32, h as f32);
                        run(&format!("{page:?}, the side bar sliding"), 0.0, &|c, at| {
                            let mut snap = review_snapshot(page, look);
                            snap.model = model.clone();
                            snap.side.width = Some(64.0 + at / 7.0 * 128.0 / 69.0);
                            draw(c, area, &snap);
                        });
                    }
                }
            }
        }
    }

    /// The private memory of a window of our own, never shown: at the default size, while its edge is dragged and
    /// maximised on the owner's screen. `cargo test -p pb-tray --profile spike -- --ignored window_memory --nocapture`.
    #[test]
    #[ignore]
    fn window_memory() {
        let s = 1.25f32;
        // Relay first: its figures then start from a process that has drawn nothing.
        for look in [crate::look::Look::Relay, crate::look::Look::Native] {
            let hwnd = crate::d2d::test_window();
            let mut surface = crate::d2d::Surface::new(
                hwnd,
                crate::d2d::Backdrop::Opaque,
                crate::look::SurfaceKind::MainWindow,
            )
            .expect("surface");
            let mut p = fluent::palette_for(look, false);
            let relay = look == crate::look::Look::Relay;
            p.frost = relay.then_some(false);
            let sys = crate::look::SysState {
                dark: false,
                transparency_on: true,
                high_contrast: false,
                animations_on: true,
                dwm_backdrop_ok: true,
            };
            let glass = crate::look::surface_glass(crate::look::SurfaceKind::MainWindow, look, sys);
            let mut frames = |sizes: &mut dyn Iterator<Item = (u32, u32)>| {
                let mut most = 0.0f64;
                for (k, (w, h)) in sizes.enumerate() {
                    surface.resize(w, h);
                    let start = fluent::FrameStart {
                        w: w as f32,
                        h: h as f32,
                        translucent: false,
                        cleartype: relay,
                        relay_glass: false,
                        bg: p.bg,
                        glass: &glass,
                        light: fluent::light_for(look, sys, crate::frost::Mood::On),
                        s,
                        soft: false,
                    };
                    let page = Page::ALL[k % Page::ALL.len()];
                    surface
                        .draw(|dc| {
                            fluent::begin_frame(dc, &start);
                            let area = rectf(0.0, 0.0, start.w, start.h);
                            draw(&mut Canvas { dc, s, p }, area, &review_snapshot(page, look));
                        })
                        .expect("frame");
                    most = most.max(private_mb());
                }
                // At rest. The driver frees what a resize left behind on its own time: read after 1.5 s it showed up
                // to 60 MB that were gone within a few seconds.
                let end = Instant::now() + Duration::from_secs(6);
                while Instant::now() < end {
                    let mut m = windows::Win32::UI::WindowsAndMessaging::MSG::default();
                    // SAFETY: this thread's own message queue.
                    unsafe {
                        use windows::Win32::UI::WindowsAndMessaging::*;
                        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&m);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                format!("{most:.1} at most, {:.1} at rest", private_mb())
            };
            let before = private_mb();
            let first = frames(&mut (0..60).map(|_| (1250, 875)));
            let drag = frames(&mut (0..120).map(|k| (1250 + 10 * k, 875 + 4 * k)));
            let large = frames(&mut (0..60).map(|_| (2560, 1528)));
            let back = frames(&mut (0..60).map(|_| (1250, 875)));
            println!("MEMORY {look:?}, MB: {before:.1} before; default size {first}; drag {drag}; maximised {large}; back {back}");
            drop(surface);
            crate::d2d::release_if_unused();
            // SAFETY: our own test window, made above on this thread.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            }
        }
    }

    /// This process's private memory, as Task Manager and `scripts/pc-budget.ps1` count it.
    fn private_mb() -> f64 {
        use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        // SAFETY: `c` is a valid out-struct of the size given.
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, size_of_val(&c) as u32) }
            .expect("memory");
        c.PagefileUsage as f64 / 1_048_576.0
    }

    /// The side bar folded, and open over a narrow page: `side-*.png`.
    /// `cargo test -p pb-tray -- --ignored write_side_bar_pngs`.
    #[test]
    #[ignore]
    fn write_side_bar_pngs() {
        for (name, w, side) in [
            ("open", 1000.0, SideBar::default()),
            (
                "folded",
                1000.0,
                SideBar {
                    folded: true,
                    over: false,
                    width: None,
                    wide: 0.0,
                },
            ),
            (
                "sliding",
                1000.0,
                SideBar {
                    folded: true,
                    over: false,
                    width: Some(120.0),
                    wide: 0.0,
                },
            ),
            ("narrow", 640.0, SideBar::default()),
            (
                "over",
                640.0,
                SideBar {
                    folded: false,
                    over: true,
                    width: None,
                    wide: 0.0,
                },
            ),
        ] {
            crate::d2d::write_review(
                crate::look::SurfaceKind::MainWindow,
                &format!("side-{name}"),
                |s| ((w * s) as u32, (560.0 * s) as u32),
                |c, area, shot| {
                    let mut model = crate::review_samples::main_model();
                    model.set_relay(shot.look == crate::look::Look::Relay);
                    let snap = Snapshot {
                        enter: crate::ease::Fx::REST,
                        side,
                        look: shot.look,
                        page: Page::Transfers,
                        model,
                        active: true,
                        maximized: false,
                        cap_hover: None,
                        cap_pressed: None,
                        glow: Vec::new(),
                        focus: None,
                        scroll: Scroll::new(0.0, 0.0),
                        bar_t: 0.0,
                        bar_look: Look::Idle,
                        pressed: None,
                        undo: 0,
                        from_transfers: false,
                        search: None,
                        moving: Vec::new(),
                        mark: None,
                    };
                    draw(c, area, &snap);
                },
            );
        }
    }

    /// Home's states in both looks, light and dark: `home-*.png` (`PB_SNAPSHOT_OUT`).
    /// `cargo test -p pb-tray -- --ignored write_home_states`.
    #[test]
    #[ignore]
    fn write_home_states() {
        use crate::look::Look as Ui;
        use crate::pages::home::{Failed, Moving, NoteRow, Session, SessionKind, Way};
        type Change = fn(&mut pages::Model);
        let states: [(&str, Change); 16] = [
            ("on", |_| {}),
            ("no-phone", |m| {
                m.home.phone = None;
                m.devices = Default::default();
            }),
            ("own-vpn", |m| {
                let p = m.home.phone.as_mut().expect("phone");
                p.connected = false;
                p.link = Some(pb_transport::presence::Link::CantReach);
                p.own_vpn = true;
            }),
            ("empty", |m| m.home.recent.clear()),
            ("moving", |m| {
                m.home.moving = vec![Moving {
                    id: 1,
                    name: "holiday.mp4".into(),
                    way: Way::Sending,
                    percent: Some(42),
                }];
                m.home.queued = vec![(9, "notes.zip".into(), "Waiting for Pixel 8".into())];
            }),
            ("failed", |m| {
                m.home.failed = vec![Failed {
                    id: 3,
                    name: "holiday.mp4".into(),
                    reason: "Pixel 8 isn't reachable".into(),
                    can_retry: true,
                    retry_files: 0,
                }];
            }),
            ("connecting", |m| {
                let p = m.home.phone.as_mut().expect("phone");
                p.connected = false;
                p.link = Some(pb_transport::presence::Link::Connecting);
            }),
            ("out-of-reach", |m| {
                let p = m.home.phone.as_mut().expect("phone");
                p.connected = false;
                p.link = Some(pb_transport::presence::Link::CantReach);
                p.here = true;
            }),
            ("reset", |m| {
                let p = m.home.phone.as_mut().expect("phone");
                p.connected = false;
                p.changed = true;
            }),
            ("asking", |m| m.home.screen_pending = true),
            ("declined", |m| {
                m.home.declined = Some((SessionKind::Screen, m.home.now + 5));
            }),
            ("running", |m| {
                m.home.sessions = vec![Session {
                    kind: SessionKind::Screen,
                    stop: pages::Action::Stop(SessionKind::Screen),
                    live: true,
                    since: m.home.now - 240,
                }];
                m.home.notes = vec![NoteRow {
                    app: "Messages".into(),
                    title: "Messages".into(),
                    line: "See you at six".into(),
                }];
            }),
            ("notes-off", |m| m.home.notes_off = true),
            ("paused", |m| m.home.paused = true),
            ("picture", |m| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../docs/v2/design/review/first-pass/kit-relay-light.jpg");
                let path = path.canonicalize().expect("a picture in the tree");
                let path = path
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_owned();
                pictures::load_now(&path);
                m.home.recent[0].path = Some(path);
            }),
            ("stopped", |m| m.home.error = Some("no network".into())),
        ];
        let dir = crate::d2d::eyes_dir();
        let shoot = |look: Ui, dark: bool| {
            for (name, change) in states {
                for (w, h, sc) in [
                    (640, 480, 1.0f32),
                    (1000, 700, 1.0),
                    (1280, 800, 1.0),
                    (1000, 700, 1.25),
                ] {
                    let mut model = crate::review_samples::main_model();
                    model.set_relay(look == Ui::Relay);
                    model.fill_home();
                    change(&mut model);
                    let (pw, ph) = ((w as f32 * sc) as u32, (h as f32 * sc) as u32);
                    let open = name == "running" && w < 1180;
                    home_flags(pw as f32, sc, open, &mut model);
                    let shot = crate::d2d::Shot {
                        look,
                        dark,
                        high_contrast: false,
                        s: sc,
                    };
                    let f = frame_for(look, pw as f32, ph as f32, sc, 2);
                    let area = pages::combined::scroll_area(f.content, sc, &model.home);
                    let mut scroll = Scroll::new(0.0, 0.0);
                    follow_end(
                        &mut scroll,
                        (area.bottom - area.top) / sc,
                        pages::combined::content_height(pw as f32, sc, &model.home),
                    );
                    let px = crate::d2d::render_surface(
                        crate::look::SurfaceKind::MainWindow,
                        shot,
                        pw,
                        ph,
                        |c, area| {
                            let snap = Snapshot {
                                enter: crate::ease::Fx::REST,
                                side: Default::default(),
                                look,
                                page: Page::Home,
                                model: model.clone(),
                                active: true,
                                maximized: false,
                                cap_hover: None,
                                cap_pressed: None,
                                glow: Vec::new(),
                                focus: None,
                                scroll: scroll.clone(),
                                bar_t: 0.0,
                                bar_look: Look::Idle,
                                pressed: None,
                                undo: 0,
                                from_transfers: false,
                                search: None,
                                moving: Vec::new(),
                                mark: None,
                            };
                            draw(c, area, &snap);
                        },
                    );
                    let theme = if dark { "dark" } else { "light" };
                    let file = format!("home-{name}-{look:?}-{theme}-{w}x{h}-x{sc}.png");
                    crate::d2d::write_png(&dir.join(file), pw, ph, &px);
                }
            }
        };
        // The theme is one for the whole process.
        for dark in [false, true] {
            for look in [Ui::Relay, Ui::Native] {
                shoot(look, dark);
            }
        }
    }

    #[test]
    fn the_row_menu_is_relays_own_with_fixed_ids() {
        use pages::timeline::RowAct;
        let ids = |acts: &[RowAct]| -> Vec<(String, usize)> {
            row_menu_items(acts)
                .into_iter()
                .map(|i| (i.label, i.id))
                .collect()
        };
        assert_eq!(
            ids(&[RowAct::CopyPath, RowAct::Details, RowAct::Delete]),
            [
                ("Copy path".to_owned(), 0x5201),
                ("Details".to_owned(), 0x5202),
                ("Delete from History".to_owned(), 0x5203),
            ]
        );
        assert_eq!(row_act_of(0x5202), Some(RowAct::Details));
        assert_eq!(row_act_of(0x5204), None);
        assert_eq!(row_act_of(24), None, "a tray id is not a row action");
    }

    #[test]
    fn right_click_menu_key_and_dots_open_the_same_menu() {
        let mut m = crate::review_samples::main_model();
        let file = crate::timeline::file_entry(
            "Pixel 8",
            crate::timeline::Dir::ToPc,
            "a.pdf",
            10,
            Some(std::path::Path::new(r"C:\x\a.pdf")),
        );
        let now = file.at;
        let sent_file = file.clone();
        m.timeline = std::sync::Arc::new(timeline::build(&[file], true, now, 0));
        let present = |_: &str| false;
        let of = |m: &pages::Model, page, id| {
            let menu = menu_of(page, id, m, &present).expect("a menu");
            let items = menu.items.iter();
            let items: Vec<_> = items
                .map(|i| (i.label.clone(), i.id, i.clickable()))
                .collect();
            (items, menu.row, menu.acts.len())
        };
        let labels = |v: &[(String, usize, bool)]| -> Vec<String> {
            v.iter().map(|i| i.0.clone()).collect()
        };
        // A History row: right click and the Menu key land on the row, "..." on its button.
        let key = m
            .timeline
            .items
            .iter()
            .find_map(|i| match i {
                timeline::Item::Row(x) if x.file.is_some() => Some(x.key),
                _ => None,
            })
            .expect("a file row");
        let [row, .., more] = timeline::hit_ids(key);
        let history = of(&m, Page::Timeline, row);
        assert_eq!(history, of(&m, Page::Timeline, more));
        assert_eq!(
            labels(&history.0),
            [
                "Open",
                "Show in folder",
                "Copy path",
                "Details",
                "Delete from History"
            ]
        );
        // A phone: its side bar row, and Home's "..." for the phone shown there.
        let at = m.devices.default.unwrap_or(0);
        let side = pages::combined::side_layout(rectf(0.0, 0.0, 200.0, 400.0), 1.0, &m.devices);
        let dots = pages::combined::layout(
            rectf(0.0, 0.0, 900.0, 700.0),
            rectf(0.0, 0.0, 900.0, 700.0),
            1.0,
            &m.home,
        )
        .into_iter()
        .find(|h| pages::combined::menu_phone(Page::Home, h.id, &m.devices).is_some())
        .expect("Home's dots");
        let phone = of(&m, Page::Home, dots.id);
        assert_eq!(phone, of(&m, Page::Home, side[at].id));
        assert_eq!(
            labels(&phone.0),
            [
                "Send files",
                "Send a folder",
                "Send clipboard",
                "Screen",
                "Rename",
                "Send here first",
                "Phone's page"
            ]
        );
        // A missing file cannot be opened or shown.
        let gone = menu_of(Page::Timeline, row, &m, &|_| true).expect("a menu");
        let can: Vec<bool> = gone.items.iter().map(|i| i.clickable()).collect();
        assert_eq!(can, [false, false, true, true, true]);
        // Home's conversation and the Devices page have the same menus.
        let kept = m.timeline.clone();
        m.home.recent = vec![sent_file];
        let area = rectf(0.0, 0.0, 900.0, 700.0);
        let bubble = pages::combined::layout(area, area, 1.0, &m.home)
            .into_iter()
            .find(|h| pages::combined::entry_of_hit(h.id, &m.home).is_some())
            .expect("a bubble's button");
        let home = menu_of(Page::Home, bubble.id, &m, &present).expect("Home's row menu");
        assert_eq!(home.row, Some(key));
        assert_eq!(home.items.len(), 5);
        let row_of_phone = pages::devices::layout(area, area, 1.0, &m.devices)[0].id;
        let devices = menu_of(Page::Devices, row_of_phone, &m, &present).expect("a phone's menu");
        assert_eq!(devices.items.len(), 7);
        m.timeline = kept;
        // A transfer row: a moving file can be cancelled.
        let moving = pages::transfers::menu_of(&m.transfers, 0);
        assert_eq!(moving.iter().map(|e| e.0).collect::<Vec<_>>(), ["Cancel"]);
        // A link Relay still holds, and a failed file.
        let link = crate::timeline::clip_text_entry(
            "Pixel 8",
            crate::timeline::Dir::ToPc,
            "https://example.com",
            false,
        )
        .saying("https://example.com");
        let now = link.at;
        m.timeline = std::sync::Arc::new(timeline::build(&[link], true, now, 0));
        let k = m.timeline.groups[0].rows[0].key;
        let text = of(&m, Page::Timeline, timeline::more_id(k));
        assert_eq!(
            labels(&text.0),
            [
                "Copy",
                "Send again",
                "Open link",
                "Details",
                "Delete from History"
            ]
        );
        let failed = m.transfers.rows.first_mut().expect("a sample transfer");
        failed.kind = pages::transfers::Kind::Failed;
        failed.can_retry = true;
        assert_eq!(
            pages::transfers::menu_of(&m.transfers, 0)
                .iter()
                .map(|e| e.0)
                .collect::<Vec<_>>(),
            ["Retry", "Remove from the list"]
        );
    }

    #[test]
    fn the_title_bars_buttons_have_their_own_ids_and_actions() {
        let cap = titlebar::layout(900.0, 1.0);
        let nodes = caption_nodes(&cap, false);
        let does: Vec<_> = nodes.iter().map(|n| (n.name.as_str(), n.rect)).collect();
        assert_eq!(
            does,
            [
                ("Minimise", cap.min),
                ("Maximise", cap.max),
                ("Close", cap.close)
            ]
        );
        let ht: Vec<_> = nodes.iter().filter_map(|n| caption_of(n.id)).collect();
        assert_eq!(ht, [HTMINBUTTON, HTMAXBUTTON, HTCLOSE]);
        for n in &nodes {
            assert_eq!(target_of(n.id), None, "{} is a page control too", n.name);
        }
        assert_eq!(caption_nodes(&cap, true)[1].name, "Restore");
    }

    /// "Send again" goes to the row's own phone, default or not, and never changes which one is the default.
    #[test]
    fn send_again_goes_to_the_rows_phone_and_keeps_the_default() {
        let m = crate::review_samples::main_model();
        let live = &m.devices.live;
        assert!(live.len() >= 2, "two phones");
        for phone in live {
            let id = phone.id.to_string();
            let send = pages::Action::OnPhone(id.clone(), pages::PhoneDo::Text("hi".into()));
            assert_eq!(send_again("hi", Some(&id), live), Some(vec![send]));
        }
        assert_eq!(send_again("hi", Some("gone"), live), None);
        assert_eq!(send_again("hi", None, live), None);
    }

    #[test]
    fn every_shortcut_in_a_hint_does_that_action() {
        // The words, as a key press.
        let press = |words: &str| {
            let (mods, key) = words.rsplit_once('+').unwrap_or(("", words));
            let vk = match key {
                "," => 0xBC,
                "Left" => 0x25,
                "F2" => 0x71,
                "Delete" => 0x2E,
                c => u16::from(c.as_bytes()[0]),
            };
            (vk, mods == "Ctrl", mods == "Alt")
        };
        for key in Shortcut::ALL {
            let (vk, ctrl, alt) = press(key.words());
            assert_eq!(Shortcut::of(vk, ctrl, alt), Some(key), "{}", key.words());
        }
        // AltGr is Ctrl and Alt together: it types.
        assert_eq!(Shortcut::of(0x34, true, true), None);
        // Every hint that names one of them.
        for page in Page::ALL {
            assert_eq!(nav_hint(page, false).keys, Shortcut::Go(page).words());
        }
        let m = crate::review_samples::main_model();
        assert!(field_desc(Page::Timeline, &m).keys.starts_with("Ctrl+F;"));
        assert!(field_desc(Page::Settings, &m).keys.starts_with("Ctrl+F;"));
        let area = rectf(0.0, 0.0, 900.0, 3000.0);
        let keys_of = |page, name: &str| {
            pages::layout(page, area, area, 1.0, &m)
                .iter()
                .filter_map(|h| pages::describe(page, h, &m))
                .find(|d| d.name.starts_with(name))
                .unwrap_or_else(|| panic!("{name}"))
                .keys
        };
        assert_eq!(keys_of(Page::Home, "Send files"), "Ctrl+O");
        assert_eq!(keys_of(Page::Devices, "Rename"), "F2");
    }

    #[test]
    fn f2_renames_the_phone_that_has_the_focus() {
        let m = crate::review_samples::main_model();
        let side = pages::combined::side_layout(rectf(0.0, 0.0, 200.0, 400.0), 1.0, &m.devices);
        let default = m.devices.default.unwrap_or(0);
        let other = 1 - default;
        assert_eq!(
            rename_of(Page::Home, Some(side[other].id), &m.devices),
            Some(other)
        );
        assert_eq!(rename_of(Page::Timeline, None, &m.devices), Some(default));
    }

    #[test]
    fn files_dropped_anywhere_on_the_window_are_read() {
        std::thread::spawn(|| {
            // SAFETY: OLE on this test's own thread.
            unsafe { windows::Win32::System::Ole::OleInitialize(None) }.expect("OLE");
            let file = concat!(env!("CARGO_MANIFEST_DIR"), "\\Cargo.toml");
            let dropped = crate::drag_out::tests_hdrop(file);
            assert_eq!(dropped_files(dropped), [std::path::PathBuf::from(file)]);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_double_click_opens_one_details_and_another_row_replaces_it() {
        let slot = DetailsSlot::new();
        assert!(slot.open(7));
        assert!(
            !slot.open(7),
            "the second click of a double-click opens nothing"
        );
        assert!(slot.shows(7));
        assert!(slot.open(9), "another row's Details replaces it");
        assert!(!slot.shows(7), "so the first one closes itself");
        slot.closed(7);
        assert!(slot.shows(9), "a late close of the old one changes nothing");
        slot.closed(9);
        assert!(slot.open(9), "after it closed it opens again");
    }

    #[test]
    fn details_close_when_their_row_is_deleted_but_not_when_filtered() {
        let entries = [crate::timeline::clip_text_entry(
            "Pixel 8",
            crate::timeline::Dir::ToPc,
            "hello",
            false,
        )];
        let m = timeline::build(&entries, true, 1_799_971_200, 0);
        let key = m.groups[0].rows[0].key;
        let mut hidden = std::collections::HashSet::new();
        let filtered = m.filtered("no such words", &hidden);
        assert!(row_by_key(&filtered, key).is_none());
        assert!(
            history_has(&m, &hidden, key),
            "filtered out is still in the History"
        );
        let slot = DetailsSlot::new();
        assert!(slot.open(key));
        slot.drop_unless(|k| history_has(&m, &hidden, k));
        assert!(slot.shows(key));
        hidden.insert(key);
        slot.drop_unless(|k| history_has(&m, &hidden, k));
        assert!(!slot.shows(key), "deleted: its Details closes");
    }

    #[test]
    fn the_row_menu_closes_when_its_row_is_no_longer_drawn() {
        assert!(menu_row_gone(Some(3), |_| false));
        assert!(!menu_row_gone(Some(3), |k| k == 3));
        assert!(
            !menu_row_gone(None, |_| false),
            "no row menu open: nothing to close"
        );
    }

    #[test]
    fn closing_a_menu_gives_the_field_its_focus_back() {
        assert!(focus_on_activate(true));
        assert!(!focus_on_activate(false));
    }

    #[test]
    fn a_choice_for_a_row_that_went_away_does_nothing() {
        let entries = [crate::timeline::clip_text_entry(
            "Pixel 8",
            crate::timeline::Dir::ToPc,
            "hello",
            false,
        )];
        let m = timeline::build(&entries, true, 1_799_971_200, 0);
        let key = match m.items.iter().find(|i| matches!(i, timeline::Item::Row(_))) {
            Some(timeline::Item::Row(x)) => x.key,
            _ => panic!("a row"),
        };
        assert!(row_by_key(&m, key).is_some());
        assert!(
            row_by_key(&m, key ^ 1).is_none(),
            "gone: the choice acts on nothing"
        );
    }

    #[test]
    fn the_history_search_box_scrolls_with_its_page() {
        let f = frame_for(crate::look::Look::Native, 1000.0, 700.0, 1.0, 0);
        let mut sc = Scroll::new(3000.0, 500.0);
        let top0 = search_frame(Page::Timeline, &f, 1.0, &sc, true)
            .expect("History with rows has a search box")
            .top;
        sc.offset = 200.0;
        let top1 = search_frame(Page::Timeline, &f, 1.0, &sc, true)
            .expect("box")
            .top;
        assert!((top1 - (top0 - 200.0)).abs() < 0.01, "{top0} -> {top1}");
        // Settings keeps its box fixed above the rows.
        assert_eq!(
            search_frame(Page::Settings, &f, 1.0, &sc, false),
            search_frame(Page::Settings, &f, 1.0, &Scroll::new(3000.0, 500.0), false)
        );
        assert!(search_frame(Page::Settings, &f, 1.0, &sc, false).is_some());
        // History with nothing in it, and pages without a search: none.
        assert_eq!(search_frame(Page::Timeline, &f, 1.0, &sc, false), None);
        assert_eq!(search_frame(Page::Home, &f, 1.0, &sc, true), None);
    }

    #[test]
    fn rows_under_the_search_box_take_no_clicks() {
        for s in [1.0, 1.5] {
            let f = frame_for(crate::look::Look::Native, 1200.0, 800.0, s, 0);
            let mut scrolled_down = Scroll::new(3000.0, 500.0);
            scrolled_down.offset = 10.0;
            for (page, sc) in [
                (Page::Settings, Scroll::new(0.0, 0.0)),
                (Page::Timeline, Scroll::new(0.0, 0.0)),
                (Page::Timeline, scrolled_down.clone()),
            ] {
                let sb = search_frame(page, &f, s, &sc, true).expect("box");
                let row = Hit {
                    id: 9,
                    r: rectf(f.pane.left, sb.top - 20.0, f.pane.right, sb.bottom + 20.0),
                };
                let (cx, cy) = ((sb.left + sb.right) / 2.0, (sb.top + sb.bottom) / 2.0);
                assert_eq!(
                    target_at(&f, &[row], Some(sb), cx, cy),
                    None,
                    "{page:?} at {s}"
                );
                assert_eq!(
                    target_at(&f, &[row], Some(sb), cx, sb.bottom + 10.0),
                    Some(Target::Hit(9))
                );
            }
        }
    }

    #[test]
    fn both_pages_use_one_search_box_height() {
        for s in [1.0, 1.5] {
            let f = frame_for(crate::look::Look::Native, 1200.0, 800.0, s, 0);
            let sc = Scroll::new(0.0, 0.0);
            for page in [Page::Settings, Page::Timeline] {
                let r = search_frame(page, &f, s, &sc, true).expect("box");
                assert!(
                    ((r.bottom - r.top) - search_box::HEIGHT * s).abs() < 0.01,
                    "{page:?} at {s}: {}",
                    r.bottom - r.top
                );
            }
        }
    }

    #[test]
    fn clicks_map_to_nav_items_and_page_hits() {
        let f = frame_for(crate::look::Look::Native, 1000.0, 700.0, 1.5, 0);
        let (r, _) = f.nav[1];
        assert_eq!(
            target_at(&f, &[], None, r.left + 2.0, r.top + 2.0),
            Some(Target::Nav(Page::Devices))
        );
        let hit = Hit {
            id: 7,
            r: rectf(400.0, 300.0, 500.0, 340.0),
        };
        assert_eq!(
            target_at(&f, &[hit], None, 450.0, 320.0),
            Some(Target::Hit(7))
        );
        assert_eq!(target_at(&f, &[hit], None, 600.0, 600.0), None);
    }

    #[test]
    fn the_search_box_sits_between_the_rail_and_the_page() {
        let hit = |id| Hit {
            id,
            r: rectf(0.0, 0.0, 1.0, 1.0),
        };
        let order = focus_order(&Page::ALL, &[hit(1), hit(2)], true);
        assert_eq!(
            order,
            [1, 2, 3, 4, 5, SEARCH_FOCUS, HIT_BASE + 1, HIT_BASE + 2]
        );
        assert_eq!(target_of(SEARCH_FOCUS), None, "not a click target");
        // Tab from the last nav item enters the box; from the box, the
        // first page link; Shift+Tab from that link goes back to the box.
        assert_eq!(tab(&order, Some(5), false, false), Some(SEARCH_FOCUS));
        assert_eq!(tab(&order, None, true, false), Some(HIT_BASE + 1));
        assert_eq!(tab(&order, None, true, true), Some(5));
        assert_eq!(
            tab(&order, Some(HIT_BASE + 1), false, true),
            Some(SEARCH_FOCUS)
        );
        // Keys in the box win over a stale ring.
        assert_eq!(tab(&order, Some(2), true, false), Some(HIT_BASE + 1));
    }

    #[test]
    fn rail_has_five_pages_in_order() {
        assert_eq!(
            Page::ALL.map(Page::label),
            ["Home", "Devices", "Transfers", "History", "Settings"]
        );
        // The rail's ids and the scroll and fade arrays line up with the pages.
        for (i, p) in Page::ALL.into_iter().enumerate() {
            assert_eq!(p.index(), i);
            assert_eq!(target_of(i as u32 + 1), Some(Target::Nav(p)));
        }
        assert_eq!(target_of(SEARCH_FOCUS), None);
    }

    #[test]
    fn tab_order_is_the_rail_then_the_page() {
        let hit = |id| Hit {
            id,
            r: rectf(0.0, 0.0, 1.0, 1.0),
        };
        let order = focus_order(&Page::ALL, &[hit(0), hit(3)], false);
        assert_eq!(order, [1, 2, 3, 4, 5, HIT_BASE, HIT_BASE + 3]);
        assert_eq!(target_of(2), Some(Target::Nav(Page::Devices)));
        assert_eq!(target_of(HIT_BASE + 3), Some(Target::Hit(3)));
        assert_eq!(target_of(0), None);
        // Shift+Tab from nothing lands on the page's last hit.
        assert_eq!(focus::next(&order, None, true), Some(HIT_BASE + 3));
    }

    #[test]
    fn scrolled_content_moves_up_by_the_offset() {
        let mut sc = Scroll::new(1000.0, 400.0);
        sc.offset = 100.0;
        let r = scrolled(rectf(0.0, 50.0, 300.0, 450.0), 2.0, &sc);
        assert_eq!((r.top, r.bottom), (50.0 - 200.0, 50.0 - 200.0 + 2000.0));
    }

    /// Finding PC-6: a window opened with transparency off must still be able to show glass when it is
    /// switched on (the window style cannot change later); the live material picks solid meanwhile.
    #[test]
    fn the_main_window_is_glass_capable_with_transparency_off_at_open() {
        assert_eq!(open_backdrop(false), Backdrop::Mica);
        assert_eq!(open_backdrop(true), Backdrop::Mica);
    }

    #[test]
    fn window_and_surface_are_made_hidden_either_way() {
        for for_mica in [true, false] {
            let (hwnd, mut surface, _) = make_window((0, 0, 800, 600), for_mica).expect("window");
            println!("for_mica {for_mica}: got {:?}", surface.backdrop());
            if !for_mica {
                assert_eq!(surface.backdrop(), Backdrop::Opaque);
            }
            surface.resize(900, 650);
            surface.draw(|_| {}).expect("draw");
            drop(surface);
            // SAFETY: our own hidden test window.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    /// Cost of opening the window, split like the first-paint log line; the
    /// second round shows what the shared device and caches save. Run with
    /// `cargo test -p pb-tray -- --ignored first_paint_timing --nocapture`.
    #[test]
    #[ignore]
    fn first_paint_timing() {
        for round in 1..=2 {
            let t0 = Instant::now();
            let (hwnd, mut surface, t) = make_window((100, 100, 1000, 700), false).expect("window");
            let (window_ms, surface_ms) = (t.window_ms, t.surface_ms);
            let t1 = Instant::now();
            let (w, h) = client_size(hwnd);
            let snap = Snapshot {
                enter: crate::ease::Fx::REST,
                side: Default::default(),
                look: crate::look::Look::Native,
                page: Page::Home,
                model: Model::default(),
                active: true,
                maximized: false,
                cap_hover: None,
                cap_pressed: None,
                glow: Vec::new(),
                focus: None,
                scroll: Scroll::new(0.0, 0.0),
                bar_t: 0.0,
                bar_look: Look::Idle,
                pressed: None,
                undo: 0,
                from_transfers: false,
                search: None,
                moving: Vec::new(),
                mark: None,
            };
            surface.resize(w as u32, h as u32);
            surface
                .draw(|dc| {
                    let mut c = Canvas {
                        dc,
                        s: 1.0,
                        p: fluent::palette(),
                    };
                    draw(&mut c, rectf(0.0, 0.0, w, h), &snap);
                })
                .expect("draw");
            let draw_ms = t1.elapsed().as_millis();
            println!(
                "round {round}: total {} ms (window {window_ms} ms, surface {surface_ms} ms, draw {draw_ms} ms)",
                t0.elapsed().as_millis()
            );
            drop(surface);
            // SAFETY: our own hidden test window.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
    #[test]
    fn the_hovered_scroll_bar_stays_off_the_cards() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let (_, content, pane) = relay_list(1000.0, 700.0, s);
            let bar = Bar {
                content: 2000.0,
                view: 600.0,
                offset: 0.0,
                top: content.top,
                len: 600.0 * s,
                s,
            };
            let (left, _) = bar.painted_x(pane.right, 1.0);
            assert!(
                left > content.right,
                "{s}: bar at {left}, cards end at {}",
                content.right
            );
        }
    }

    #[test]
    fn scrollbar_pages_and_hover_draw_in_a_hidden_window() {
        let (hwnd, mut surface, _) = make_window((100, 100, 1000, 700), false).expect("window");
        let (w, h) = client_size(hwnd);
        surface.resize(w as u32, h as u32);
        let mut sc = Scroll::new(3000.0, 500.0);
        sc.offset = 700.0;
        for (t, look) in [(0.0, Look::Idle), (1.0, Look::Hover), (1.0, Look::Pressed)] {
            let snap = Snapshot {
                enter: crate::ease::Fx::REST,
                side: Default::default(),
                look: crate::look::Look::Native,
                page: Page::Timeline,
                model: Model::default(),
                active: true,
                maximized: false,
                cap_hover: None,
                cap_pressed: None,
                glow: vec![(Target::Hit(1), 1.0)],
                focus: None,
                scroll: sc.clone(),
                bar_t: t,
                bar_look: look,

                pressed: None,
                undo: 0,
                from_transfers: false,
                search: None,
                moving: Vec::new(),
                mark: None,
            };
            surface
                .draw(|dc| {
                    let mut c = Canvas {
                        dc,
                        s: 1.0,
                        p: fluent::palette(),
                    };
                    draw(&mut c, rectf(0.0, 0.0, w, h), &snap);
                })
                .expect("draw");
        }
        drop(surface);
        // SAFETY: our own hidden test window.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn a_narrow_window_lists_settings_and_esc_or_the_side_bar_goes_back() {
        let rect = (100, 100, 800, 700);
        let (hwnd, surface, timing) = make_window(rect, false).expect("window");
        drop(surface);
        let model = Model::default();
        let tl = model.timeline.clone();
        let st = State::new(
            hwnd,
            Page::Settings,
            model,
            tl,
            rect,
            Instant::now(),
            timing,
        );
        STATE.with(|c| *c.borrow_mut() = Some(st));
        let open = || with(hwnd, |st| st.model.settings.open).unwrap();
        let hit = |want: &pages::Action| {
            with(hwnd, |st| {
                let (_, hits) = layout_now(hwnd, st);
                hits.iter()
                    .find(|h| pages::click(st.page, h, &st.model).as_ref() == Some(want))
                    .map(|h| Target::Hit(h.id))
            })
            .unwrap()
        };
        let pick = pages::Action::SettingsPage(settings::Page::Devices);
        let back = pages::Action::Go(Page::Settings);
        assert!(!open(), "the list first");
        assert_eq!(hit(&back), None);
        // The page that was already picked opens too.
        activate(hwnd, hit(&pick).expect("its link"));
        assert!(open());
        assert_eq!(hit(&pick), None, "the page stands alone");
        activate(hwnd, hit(&back).expect("a way back"));
        assert!(!open());
        activate(hwnd, hit(&pick).expect("its link"));
        wndproc(hwnd, WM_KEYDOWN, WPARAM(0x1B), LPARAM(0));
        assert!(!open(), "Esc goes back");
        activate(hwnd, hit(&pick).expect("its link"));
        activate(hwnd, Target::Nav(Page::Settings));
        assert!(!open(), "the side bar's Settings goes back");
        // The list scrolls as far as the list goes, not as far as the page left behind.
        let long = pages::Action::SettingsPage(settings::Page::General);
        let measured = || {
            with(hwnd, |st| {
                let (w, h) = client_size(hwnd);
                let f = st.frame(w, h);
                let width = f.content.right - f.content.left;
                let want = pages::content_height(st.page, width, st.scale, &st.model);
                (st.scroll[Page::Settings.index()].content, want)
            })
            .unwrap()
        };
        for way in ["Back", "Esc", "side bar"] {
            activate(hwnd, hit(&long).expect("its link"));
            match way {
                "Back" => activate(hwnd, hit(&back).expect("a way back")),
                "Esc" => {
                    wndproc(hwnd, WM_KEYDOWN, WPARAM(0x1B), LPARAM(0));
                }
                _ => activate(hwnd, Target::Nav(Page::Settings)),
            }
            let (got, want) = measured();
            assert_eq!(got, want, "{way}");
        }
        STATE.with(|c| c.borrow_mut().take());
        // SAFETY: our own hidden test window.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    /// A wheel scroll puts another row under a still pointer: it gets no card until the mouse really moves.
    #[test]
    fn a_wheel_under_a_resting_pointer_leaves_no_hint_until_the_mouse_moves() {
        let rect = (100, 100, 1000, 700);
        let (hwnd, surface, timing) = make_window(rect, false).expect("window");
        drop(surface);
        let model = Model::default();
        let tl = model.timeline.clone();
        let st = State::new(hwnd, Page::Home, model, tl, rect, Instant::now(), timing);
        STATE.with(|c| *c.borrow_mut() = Some(st));
        let target = || with(hwnd, |st| hint_target(hwnd, st, true).map(|t| t.0)).unwrap();
        let send = |msg, w: usize, x: i32, y: i32| {
            let l = LPARAM(((y << 16) | x) as isize);
            wndproc(hwnd, msg, WPARAM(w), l);
        };
        let r = with(hwnd, |st| layout_now(hwnd, st).0.nav[0].0).unwrap();
        let (x, y) = (r.left as i32 + 4, r.top as i32 + 4);
        send(WM_MOUSEMOVE, 0, x, y);
        assert!(target().is_some(), "the pointer is on a side bar row");
        let down = (-120i16 as u16 as usize) << 16;
        send(WM_MOUSEWHEEL, down, x, y);
        assert_eq!(target(), None, "after the wheel");
        // Windows also sends a move to the same place when a window appears or goes under the pointer.
        send(WM_MOUSEMOVE, 0, x, y);
        assert_eq!(target(), None, "a move that goes nowhere");
        send(WM_MOUSEMOVE, 0, x + 1, y);
        assert!(target().is_some(), "a real move");
        // Page Down and the arrows slide other controls under the pointer, like the wheel.
        send(WM_KEYDOWN, usize::from(VK_NEXT.0), 0, 0);
        assert_eq!(target(), None, "after a scroll key");
        send(WM_MOUSEMOVE, 0, x + 2, y);
        assert!(target().is_some(), "a real move after the keys");
        // The focus ring's card does not depend on the pointer.
        with(hwnd, |st| {
            st.focus = Some(focus_id(Target::Nav(Page::Devices)));
            st.keys_hint = true;
        });
        send(WM_MOUSEWHEEL, down, x, y);
        assert!(target().is_some(), "the keyboard's card");
        with(hwnd, |st| {
            let now = Instant::now();
            st.scroll = std::array::from_fn(|_| Scroll::new(0.0, 0.0));
            assert!(!st.in_motion(now), "at rest");
            st.drag = Some(Drag::Thumb {
                grab_y: 0.0,
                start: 0.0,
            });
            assert!(st.in_motion(now), "the thumb is held");
            st.drag = None;
            st.slide = Some(Anim::new(0.0, 1.0, now, motion::NORMAL_MS));
            assert!(st.in_motion(now), "the side bar slides");
            st.slide = None;
            st.enter = Some(crate::ease::Enter::start_with(
                false,
                now,
                motion::NORMAL_MS,
                PAGE_TRAVEL,
            ));
            assert!(st.in_motion(now), "the page comes in");
            st.enter = None;
            let sc = &mut st.scroll[st.page.index()];
            *sc = Scroll::new(3000.0, 500.0);
            sc.ease_to(500.0, now);
            let gliding = sc.animating();
            assert_eq!(st.in_motion(now), gliding, "the page scrolls");
        });
        STATE.with(|c| *c.borrow_mut() = None);
        // SAFETY: our own hidden test window.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn scroll_keys_are_recognised() {
        for k in [VK_PRIOR, VK_NEXT, VK_HOME, VK_END, VK_UP, VK_DOWN] {
            assert!(scroll_key(k.0));
        }
        assert!(!scroll_key(VK_TAB.0) && !scroll_key(VK_RETURN.0));
    }

    #[test]
    fn a_hints_id_stays_with_a_control_that_stays() {
        let ids = |side, t| Page::ALL.map(|p| hint_id(p, t, side));
        for (side, t) in [
            (false, Target::Nav(Page::Settings)),
            (false, Target::Fold),
            (true, Target::Hit(7)),
        ] {
            let got = ids(side, t);
            assert!(got.iter().all(|&i| i == got[0]), "{t:?}: {got:?}");
        }
        // A page's own control is another control on another page.
        let got = ids(false, Target::Hit(7));
        assert!(got.windows(2).all(|w| w[0] != w[1]));
        // No page's hit reaches the ids of the caption, Undo and the field.
        let top = hint_id(Page::Settings, Target::Hit(u32::MAX - HIT_BASE), false);
        assert!(top < HINT_CAP, "{top:#x}");
    }

    #[test]
    fn a_control_that_is_off_takes_no_tab_and_no_wash() {
        let mut m = crate::review_samples::main_model();
        m.home.paused = true;
        let r = rectf(0.0, 0.0, 900.0, 1400.0);
        let hits = pages::layout(Page::Home, r, r, 1.0, &m);
        let off: Vec<Hit> = hits
            .iter()
            .filter(|h| is_off(Page::Home, &hits, &m, Target::Hit(h.id)))
            .copied()
            .collect();
        assert!(!off.is_empty());
        let reach = usable(Page::Home, hits.clone(), &m);
        assert_eq!(reach.len() + off.len(), hits.len());
        assert!(off.iter().all(|h| !reach.contains(h)));
    }

    #[test]
    fn the_caption_undo_and_field_hints_are_said_like_the_rest() {
        let m = crate::review_samples::main_model();
        let mut all: Vec<pages::Desc> = [HTMINBUTTON, HTCLOSE]
            .into_iter()
            .filter_map(caption_desc)
            .collect();
        assert_eq!(all.len(), 2);
        all.push(undo_desc());
        all.extend(Page::ALL.map(|p| field_desc(p, &m)));
        for d in all {
            assert!(
                !d.hint.is_empty()
                    && d.hint != d.name
                    && !d.hint.ends_with('.')
                    && d.hint.chars().count() <= 90,
                "{d:?}"
            );
        }
    }
}

#[cfg(test)]
mod looked_at_tests {
    /// A minimized window kept a one-second timer running and dialled an absent phone every 30 s, all day.
    #[test]
    fn a_minimized_window_is_not_looked_at() {
        assert!(super::looked_at(true, false));
        assert!(!super::looked_at(true, true));
        assert!(!super::looked_at(false, false));
    }
}
