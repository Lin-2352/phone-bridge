//! Fluent-style flyout opened by left-clicking the tray icon: a header with
//! the phone's name and status (the Home hero card's builder), a drop zone
//! for files, Quick Settings style toggle tiles (Camera, Phone screen,
//! Phone audio, Clipboard, Send files, Control phone or Pair a phone) in one even grid,
//! a status line with "Open Relay", plus settings and close.
//! Drawn with Direct2D over Mica (opaque token surface when Mica is
//! unavailable). Hover and press fade in and out (`ease`). It stays open
//! when another window is clicked, so files can be dragged in from
//! Explorer; it closes with Esc, the close button, the tray icon, or after
//! a drop.
#![allow(unsafe_code)]

use std::{cell::RefCell, sync::Mutex, time::Instant};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ScreenToClient, UpdateWindow,
            ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE},
            Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect,
                LoadCursorW, RegisterClassW, SetForegroundWindow, SetWindowPos, ShowWindow,
                HTCLIENT, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
                SW_SHOW, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETOBJECT,
                WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR,
                WM_SIZE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use crate::{
    d2d::{self, Backdrop, Surface},
    ease,
    fluent::{
        self, from_rect, glyph, px, rectf, round_rect, text, text_wrapped, Align, Canvas, Font,
        RectF,
    },
    flyout_tiles::{release_target, status_line, tiles, TileKind},
    pages::{
        home::{self, PhoneCard},
        Desc, Role,
    },
    tokens::RADIUS,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const CLASS: PCWSTR = w!("PhoneBridgeFlyout");
/// Logical (96-dpi) size of the flyout.
use crate::pages::home::Quick;
const W: i32 = 360;
const H: i32 = 360;
/// Logical width of the "Open Relay" button.
const OPEN_W: i32 = 112;
/// Characters the status line keeps before it is clipped with an ellipsis.
const STATUS_CHARS: usize = 56;
const CHEVRON: char = '\u{E76C}';

/// What the flyout shows; filled in by the UI before opening and again
/// while it is open (`update`).
#[derive(Clone, Default, PartialEq)]
pub struct Model {
    pub peer: Option<String>,
    /// The paired phone as Home's hero card shows it (`home::phone_card`).
    pub phone: Option<PhoneCard>,
    /// Unix seconds (whole minutes) for "Last seen 5 min ago".
    pub now: u64,
    pub clipboard_on: bool,
    /// Sharing runs, but a paired phone is left out.
    pub clipboard_some: bool,
    /// The phone-screen window is open.
    pub screen_on: bool,
    /// The phone camera is streaming, and its frames per second.
    pub camera_on: bool,
    pub camera_fps: u32,
    /// A camera request waits for the phone (not streaming yet).
    pub camera_pending: bool,
    /// A phone-screen request waits for the phone (no window yet).
    pub screen_pending: bool,
    /// What each audio direction is doing (`Dir::index`).
    pub audio: [crate::audio_state::Phase; 2],
    /// Phone audio is running but no frame has arrived for `audio_state::STALL_MS`.
    pub audio_stalled: bool,
    pub last: String,
    /// Relay is paused: tiles and the drop zone are disabled, the header says so.
    pub paused: bool,
    /// The core stopped: nothing works until Relay restarts.
    pub stopped: bool,
}

/// User actions the flyout reports back to the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Start Relay again after its core stopped.
    Restart,
    ToggleClipboard,
    SendFiles,
    Pair,
    ControlPhone,
    ShowScreen,
    ToggleCamera,
    TogglePhoneAudio,
    CameraWindow,
    Settings,
    /// The main window on Home.
    OpenRelay,
    Dropped(Vec<std::path::PathBuf>),
}

struct State {
    hwnd: isize,
    model: Model,
    hover: Option<Hit>,
    /// Where the left button went down, until it is released or leaves.
    pressed: Option<Hit>,
    /// Keyboard focus (Tab, arrows), shown as a ring.
    focus: Option<Hit>,
    /// The hint follows the focus ring until the pointer moves.
    keys_hint: bool,
    /// Where the pointer last was, to tell a real move.
    pointer: (i32, i32),
    tracking: bool,
    /// Eased hover and press amounts (0..=1), one per `Hit::slot`.
    hover_t: [f32; SLOTS],
    press_t: [f32; SLOTS],
    /// The animation timer runs; `last_tick` is its previous step.
    animating: bool,
    last_tick: Instant,
    /// While it slides up into place after opening.
    slide: Option<ease::Slide>,
    on_action: Box<dyn Fn(Action) + Send>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Drop,
    Tile(TileKind),
    /// The chevron on the camera tile: the camera status window.
    CameraInfo,
    Settings,
    Close,
    OpenRelay,
}

const SLOTS: usize = 11;

impl Hit {
    fn slot(self) -> usize {
        match self {
            Hit::Drop => 0,
            Hit::Tile(TileKind::Camera) => 1,
            Hit::Tile(TileKind::Screen) => 2,
            Hit::Tile(TileKind::Audio) => 3,
            Hit::Tile(TileKind::Clipboard) => 4,
            Hit::Tile(TileKind::SendFile) => 5,
            Hit::Tile(TileKind::Pair) => 6,
            Hit::CameraInfo => 7,
            Hit::Settings => 8,
            Hit::Close => 9,
            Hit::OpenRelay => 10,
        }
    }
}

/// False for a dimmed tile, which neither highlights nor reacts to clicks.
fn clickable(m: &Model, h: Hit) -> bool {
    match h {
        Hit::Tile(k) => tiles(m).iter().any(|t| t.kind == k && t.enabled),
        // Like the dimmed Send files tile: nothing to send to without a phone.
        // Stopped, it is the Restart button.
        Hit::Drop => m.stopped || (m.peer.is_some() && !m.paused),
        _ => true,
    }
}

static CURRENT: Mutex<Option<State>> = Mutex::new(None);
/// Where the user last dragged the flyout (this session); it reopens there.
static LAST_POS: Mutex<Option<(i32, i32)>> = Mutex::new(None);
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const HTCAPTION: isize = 2;

thread_local! {
    /// The Direct2D surface (UI thread), keyed by the window it draws.
    static SURFACE: RefCell<Option<(isize, Surface)>> = const { RefCell::new(None) };
}

/// Layout rectangles in physical pixels for a given DPI scale.
struct Layout {
    /// Phone badge, name and status; not a hit, so it drags the flyout.
    header: RECT,
    badge: RECT,
    settings: RECT,
    close: RECT,
    drop: RECT,
    /// The rule above the status line (Native).
    divider: RECT,
    /// Indexed like `Hit::slot` minus one: Camera, Screen, Audio, Clipboard,
    /// SendFile, Pair.
    tiles: [RECT; 6],
    camera_info: RECT,
    status: RECT,
    open_relay: RECT,
}

fn tile_index(k: TileKind) -> usize {
    Hit::Tile(k).slot() - 1
}

/// The flyout's lines from top to bottom, logical px: header, header buttons, drop zone, tiles, tiles, footer.
/// Relay: 16 all round, 12 between the parts, 8 between the tiles both ways, nothing ruled off.
const fn lines(relay: bool) -> [i32; 6] {
    if relay {
        [16, 28, 84, 148, 228, 312]
    } else {
        [16, 20, 72, 136, 220, 312]
    }
}

fn layout(s: f32, relay: bool) -> Layout {
    let [head, head_btn, drop, row1, row2, foot] = lines(relay);
    // A tile, and how far the header's own content stands in from its edge.
    let (tile_h, pad) = if relay { (72, 8) } else { (76, 0) };
    let p = |v: i32| px(s, v);
    let sq = |l: i32, t: i32, n: i32| RECT {
        left: p(l),
        top: p(t),
        right: p(l + n),
        bottom: p(t + n),
    };
    let row = |t: i32, b: i32| RECT {
        left: p(16),
        top: p(t),
        right: p(W - 16),
        bottom: p(b),
    };
    // Three columns: Camera, Screen, Audio on the first row; Clipboard, Send
    // files | Pair on the second.
    let tw = (p(W) - 2 * p(16) - 2 * p(8)) / 3;
    let col = |c: i32| p(16) + c * (tw + p(8));
    let cell = |c: i32, top: i32| RECT {
        left: col(c),
        top: p(top),
        right: col(c) + tw,
        bottom: p(top + tile_h),
    };
    let camera = cell(0, row1);
    let settings = sq(W - 16 - pad - 32 - 36, head_btn, 32);
    let open_relay = RECT {
        left: p(W - 16 - OPEN_W),
        ..row(foot, foot + 32)
    };
    Layout {
        header: RECT {
            left: p(16),
            top: p(head + pad),
            right: settings.left - p(4),
            bottom: p(head + pad + 40),
        },
        badge: sq(16 + pad, head + pad, 40),
        settings,
        close: sq(W - 16 - pad - 32, head_btn, 32),
        drop: row(drop, drop + 52),
        divider: row(304, 305),
        tiles: [
            camera,
            cell(1, row1),
            cell(2, row1),
            cell(0, row2),
            cell(1, row2),
            cell(2, row2),
        ],
        camera_info: RECT {
            left: camera.right - p(32),
            top: camera.top + p(4),
            right: camera.right - p(4),
            bottom: camera.top + p(32),
        },
        status: RECT {
            right: open_relay.left - p(8),
            ..row(foot, foot + 32)
        },
        open_relay,
    }
}

/// Where a tile's icon and label go. Native keeps its corner layout; the Relay look centres both on the
/// tile's centre line, as Home's quick tiles do.
fn tile_content(r: RectF, s: f32, relay: bool) -> (RectF, RectF) {
    if !relay {
        return (
            rectf(
                r.left + 12.0 * s,
                r.top + 10.0 * s,
                r.left + 36.0 * s,
                r.top + 34.0 * s,
            ),
            rectf(
                r.left + 12.0 * s,
                r.top + 38.0 * s,
                r.right - 6.0 * s,
                r.bottom - 4.0 * s,
            ),
        );
    }
    let cx = (r.left + r.right) / 2.0;
    (
        rectf(
            cx - 12.0 * s,
            r.top + 12.0 * s,
            cx + 12.0 * s,
            r.top + 36.0 * s,
        ),
        rectf(
            r.left + 4.0 * s,
            r.top + 40.0 * s,
            r.right - 4.0 * s,
            r.bottom - 12.0 * s,
        ),
    )
}

/// The drop zone's icon and hint. Native: the icon at the left, the hint after it. Relay: the two are one
/// group, with a hint `text_w` wide, centred in the zone.
fn drop_content(drop: RectF, s: f32, relay: bool, text_w: f32) -> (RectF, RectF) {
    if !relay {
        let ic = rectf(
            drop.left + 16.0 * s,
            drop.top,
            drop.left + 44.0 * s,
            drop.bottom,
        );
        return (
            ic,
            rectf(
                ic.right + 8.0 * s,
                drop.top,
                drop.right - 12.0 * s,
                drop.bottom,
            ),
        );
    }
    let room = (drop.right - drop.left) - 2.0 * 16.0 * s - 36.0 * s;
    let group = 28.0 * s + 8.0 * s + text_w.min(room.max(0.0));
    let start = (drop.left + drop.right) / 2.0 - group / 2.0;
    let ic = rectf(start, drop.top, start + 28.0 * s, drop.bottom);
    (
        ic,
        // A little slack past the measured width, so the last letter is never trimmed.
        rectf(
            ic.right + 8.0 * s,
            drop.top,
            start + group + 2.0 * s,
            drop.bottom,
        ),
    )
}

/// What `paint` needs, copied out of the state.
struct Snapshot {
    /// The Relay look: its tiles and drop zone centre their content.
    relay: bool,
    model: Model,
    focus: Option<Hit>,
    hover_t: [f32; SLOTS],
    press_t: [f32; SLOTS],
}

/// Whether the flyout is drawn and laid out in the Relay look.
fn relay_now() -> bool {
    crate::frost::lit(fluent::look(), false)
}

fn paint(hwnd: HWND) {
    let snap = CURRENT.lock().ok().and_then(|g| {
        g.as_ref()
            .filter(|st| st.hwnd == hwnd.0 as isize)
            .map(|st| Snapshot {
                relay: relay_now(),
                model: st.model.clone(),
                focus: st.focus,
                hover_t: st.hover_t,
                press_t: st.press_t,
            })
    });
    let painted = SURFACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        match (snap.as_ref(), slot.as_mut()) {
            (Some(snap), Some((h, surface))) if *h == hwnd.0 as isize => {
                // Sync first: the backdrop decides how the cards are drawn.
                surface.sync_material(fluent::look(), fluent::sys_cached());
                let mica = surface.translucent();
                fluent::paint_with(surface, hwnd, |c, _| {
                    draw(c, snap, if mica { glass_alpha() } else { 1.0 })
                });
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

/// Hover and press as translucent layers over whatever is below, so the
/// same drawing works opaque and over Mica.
fn states(c: &Canvas, r: &RectF, hov: f32, prs: f32, radius: f32, over: (u32, u32)) {
    if hov > 0.0 {
        round_rect(c, r, Some((over.0, hov)), None, radius, false);
    }
    if prs > 0.0 {
        round_rect(c, r, Some((over.1, prs)), None, radius, false);
    }
}

/// How opaque the cards and tiles are over the backdrop: the flyout material's opacity, which is 1.0
/// whenever the surface is solid and otherwise above the text floor.
fn card_alpha(look: crate::look::Look, sys: crate::look::SysState) -> f32 {
    crate::look::surface_glass(crate::look::SurfaceKind::Flyout, look, sys).opacity
}

fn glass_alpha() -> f32 {
    card_alpha(fluent::look(), fluent::sys_cached())
}

/// The band behind the header: status words are only AA on an opaque card, never on bare glass.
fn header_fill(p: &fluent::Palette) -> (u32, f32) {
    (p.card, 1.0)
}

/// A tile's boundary: the control boundary colour (3:1) while it can be used, the divider colour once it
/// is disabled.
fn tile_edge(p: &fluent::Palette, enabled: bool) -> u32 {
    if enabled {
        p.outline_strong
    } else {
        p.stroke
    }
}

/// `a`: how opaque the cards are over the backdrop (`card_alpha`; 1.0 on a solid surface).
fn draw(c: &mut Canvas, snap: &Snapshot, a: f32) {
    let (s, p) = (c.s, c.p);
    let l = layout(s, snap.relay);
    let m = &snap.model;
    let hov = |h: Hit| snap.hover_t[h.slot()];
    let prs = |h: Hit| snap.press_t[h.slot()];
    let (small, big) = (RADIUS[0] * s, RADIUS[1] * s);
    // The Relay look's one family of corners: capsules for buttons, 12 for tiles and the panes of this small window.
    let tile_r = if snap.relay { RADIUS[2] * s } else { small };
    let big = if snap.relay { tile_r } else { big };
    let button_r = |r: &RectF| if snap.relay { fluent::pill(r) } else { small };

    // Header: the phone as Home's hero card shows it, settings and close.
    let badge = from_rect(l.badge);
    let (title, sub, sub_rgb, tint) = match m.phone.as_ref().filter(|_| !m.stopped) {
        Some(card) => {
            let tint = if card.connected { p.primary } else { p.text2 };
            // Only the reinstalled-phone note replaces the status line here; Home shows the other notes under it.
            match home::warning(card).filter(|_| card.changed) {
                Some(w) => (card.name.clone(), w, p.warning, tint),
                None => (
                    card.name.clone(),
                    home::status_text(card, m.now, m.paused),
                    p.text2,
                    tint,
                ),
            }
        }
        None => {
            let (title, sub) = header_words(m).unwrap_or_default();
            (title.to_owned(), sub.to_owned(), p.text2, p.text2)
        }
    };
    let (band_rgb, band_alpha) = header_fill(&p);
    let band = if snap.relay {
        let d = from_rect(l.drop);
        rectf(d.left, 16.0 * s, d.right, 72.0 * s)
    } else {
        rectf(8.0 * s, 8.0 * s, px(s, W - 8) as f32, 64.0 * s)
    };
    round_rect(c, &band, Some((band_rgb, band_alpha)), None, big, false);
    round_rect(
        c,
        &badge,
        Some((tint, 0.14)),
        None,
        fluent::pill(&badge),
        false,
    );
    fluent::icon_sized(c, Font::IconLarge, glyph::PHONE, badge, tint);
    let h = from_rect(l.header);
    let tx = badge.right + 12.0 * s;
    let mid = (h.top + h.bottom) / 2.0;
    text(
        c,
        Font::Subtitle,
        &title,
        rectf(tx, h.top, h.right, mid),
        p.text,
        Align::Left,
    );
    text(
        c,
        Font::Caption,
        &sub,
        rectf(tx, mid, h.right, h.bottom),
        sub_rgb,
        Align::Left,
    );
    for (r, g, hit) in [
        (l.settings, glyph::SETTINGS, Hit::Settings),
        (l.close, glyph::CLOSE, Hit::Close),
    ] {
        let r = from_rect(r);
        states(c, &r, hov(hit), prs(hit), button_r(&r), (p.hover, p.held()));
        fluent::icon(c, g, r, p.text2);
    }

    // Drop zone: icon and hint on one line.
    let drop = from_rect(l.drop);
    round_rect(c, &drop, Some((p.card, a)), None, big, false);
    states(
        c,
        &drop,
        hov(Hit::Drop),
        prs(Hit::Drop),
        big,
        (p.hover, p.held()),
    );
    round_rect(c, &drop, None, Some(p.text2), big, true);
    let label = drop_label(m);
    let width = fluent::text_width(c, Font::Caption, &label);
    let (ic, lr) = drop_content(drop, s, snap.relay, width);
    fluent::icon_sized(c, Font::IconLarge, glyph::UPLOAD, ic, p.text2);
    text(c, Font::Caption, &label, lr, p.text2, Align::Left);

    if !snap.relay {
        round_rect(
            c,
            &from_rect(l.divider),
            Some((p.stroke, 1.0)),
            None,
            0.0,
            false,
        );
    }

    // Tiles.
    for t in tiles(m) {
        let hit = Hit::Tile(t.kind);
        let r = from_rect(l.tiles[tile_index(t.kind)]);
        let fg = if !t.enabled {
            round_rect(
                c,
                &r,
                Some((p.card, a)),
                Some(tile_edge(&p, false)),
                tile_r,
                false,
            );
            mix(p.text, p.card, 0.6)
        } else if t.on {
            round_rect(c, &r, Some((p.primary, 1.0)), None, tile_r, false);
            states(
                c,
                &r,
                0.12 * hov(hit),
                0.25 * prs(hit),
                tile_r,
                (p.bg, p.bg),
            );
            p.on_primary
        } else {
            round_rect(
                c,
                &r,
                Some((p.card, a)),
                Some(tile_edge(&p, true)),
                tile_r,
                false,
            );
            states(c, &r, hov(hit), prs(hit), tile_r, (p.hover, p.held()));
            p.text
        };
        let g = match t.kind {
            TileKind::Camera => Quick::Camera.glyph(),
            TileKind::Screen => Quick::Screen.glyph(),
            TileKind::Audio => Quick::PhoneAudio.glyph(),
            TileKind::Clipboard => glyph::CLIPBOARD,
            TileKind::SendFile => glyph::SEND,
            TileKind::Pair if m.peer.is_some() => Quick::Control.glyph(),
            TileKind::Pair => glyph::ADD,
        };
        let (ir, tr) = tile_content(r, s, snap.relay);
        fluent::icon(c, g, ir, fg);
        if t.kind == TileKind::Camera {
            // The camera status window stays reachable even while the
            // tile itself is dimmed.
            let ci = from_rect(l.camera_info);
            let over = if t.on { p.on_primary } else { p.text };
            let k = 0.12 * hov(Hit::CameraInfo) + 0.18 * prs(Hit::CameraInfo);
            if k > 0.0 {
                round_rect(c, &ci, Some((over, k)), None, button_r(&ci), false);
            }
            let cf = if t.enabled { fg } else { p.text2 };
            fluent::icon_sized(c, Font::IconSmall, CHEVRON, ci, cf);
        }
        if snap.relay {
            text(c, Font::Caption, &t.label, tr, fg, Align::Center);
        } else {
            text_wrapped(c, Font::Caption, &t.label, tr, fg, Align::Left);
        }
    }

    // Footer: the phone and the last activity, and "Open Relay".
    text(
        c,
        Font::Caption,
        &status_line(m, STATUS_CHARS),
        from_rect(l.status),
        p.text2,
        Align::Left,
    );
    let o = from_rect(l.open_relay);
    round_rect(
        c,
        &o,
        Some((p.card, a)),
        Some(fluent::button_edge(&p)),
        button_r(&o),
        false,
    );
    states(
        c,
        &o,
        hov(Hit::OpenRelay),
        prs(Hit::OpenRelay),
        button_r(&o),
        (p.hover, p.held()),
    );
    text(c, Font::Body, "Open Relay", o, p.text, Align::Center);
    // Last, so no tile or button covers it.
    if let Some(h) = snap.focus {
        fluent::focus_ring(c, from_rect(rect_of(&l, h)));
    }
}

/// The header's two lines when they are not the phone's: Relay stopped, or no phone.
fn header_words(m: &Model) -> Option<(&'static str, &'static str)> {
    if m.stopped {
        Some(("Relay stopped", "Nothing works until it restarts"))
    } else if m.phone.is_none() {
        Some(("No phone paired", "Pair a phone to start"))
    } else {
        None
    }
}

/// The drop zone's hint.
fn drop_label(m: &Model) -> String {
    if m.stopped {
        return "Restart Relay".to_owned();
    }
    if m.paused {
        return "Relay is paused".to_owned();
    }
    match &m.peer {
        Some(n) => format!("Drop files here to send to {n}"),
        None => "Pair a phone to send files".to_owned(),
    }
}

/// Blend two 0xRRGGBB colours: `t` = 0 gives `a`, 1 gives `b`.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << sh
    };
    ch(0) | ch(8) | ch(16)
}

/// What is under client point (`x`, `y`); `None` is drag area.
/// Runs what a click or Enter on `target` asks for.
fn activate(hwnd: HWND, target: Option<Hit>, paired: bool) {
    let stopped = CURRENT
        .lock()
        .is_ok_and(|g| g.as_ref().is_some_and(|st| st.model.stopped));
    match target {
        Some(Hit::Drop) if stopped => {
            act(Action::Restart);
            close();
        }
        Some(Hit::Tile(TileKind::Clipboard)) => {
            act(Action::ToggleClipboard);
            animate(hwnd);
        }
        Some(Hit::Tile(TileKind::SendFile) | Hit::Drop) => {
            act(Action::SendFiles);
            close();
        }
        Some(Hit::Tile(TileKind::Pair)) => {
            act(if paired {
                Action::ControlPhone
            } else {
                Action::Pair
            });
            close();
        }
        Some(Hit::Tile(TileKind::Screen)) => {
            act(Action::ShowScreen);
            close();
        }
        Some(Hit::Tile(TileKind::Audio)) => {
            act(Action::TogglePhoneAudio);
            close();
        }
        Some(Hit::Tile(TileKind::Camera)) => {
            act(Action::ToggleCamera);
            close();
        }
        Some(Hit::CameraInfo) => {
            act(Action::CameraWindow);
            close();
        }
        Some(Hit::Settings) => {
            act(Action::Settings);
            close();
        }
        Some(Hit::OpenRelay) => {
            act(Action::OpenRelay);
            close();
        }
        Some(Hit::Close) => close(),
        None => {}
    }
}

/// The keyboard order: the tiles, the camera chevron, the drop zone, Open
/// Relay, then settings and close; only what takes clicks right now.
fn tab_order(m: &Model) -> Vec<Hit> {
    [
        Hit::Tile(TileKind::Camera),
        Hit::CameraInfo,
        Hit::Tile(TileKind::Screen),
        Hit::Tile(TileKind::Audio),
        Hit::Tile(TileKind::Clipboard),
        Hit::Tile(TileKind::SendFile),
        Hit::Tile(TileKind::Pair),
        Hit::Drop,
        Hit::OpenRelay,
        Hit::Settings,
        Hit::Close,
    ]
    .into_iter()
    .filter(|&h| clickable(m, h))
    .collect()
}

/// Where Tab (Shift+Tab when `back`) goes from `cur`, wrapping.
fn tab_from(order: &[Hit], cur: Option<Hit>, back: bool) -> Option<Hit> {
    let ids: Vec<u32> = (0..order.len() as u32).collect();
    let at = cur
        .and_then(|c| order.iter().position(|&h| h == c))
        .map(|i| i as u32);
    crate::focus::next(&ids, at, back).map(|i| order[i as usize])
}

fn rect_of(l: &Layout, h: Hit) -> RECT {
    match h {
        Hit::Drop => l.drop,
        Hit::Tile(k) => l.tiles[tile_index(k)],
        Hit::CameraInfo => l.camera_info,
        Hit::Settings => l.settings,
        Hit::Close => l.close,
        Hit::OpenRelay => l.open_relay,
    }
}

fn hit_at(l: &Layout, x: i32, y: i32) -> Option<Hit> {
    let t = |k: TileKind| (l.tiles[tile_index(k)], Hit::Tile(k));
    [
        (l.settings, Hit::Settings),
        (l.close, Hit::Close),
        (l.drop, Hit::Drop),
        // Before the camera tile, which it sits on.
        (l.camera_info, Hit::CameraInfo),
        t(TileKind::Camera),
        t(TileKind::Screen),
        t(TileKind::Audio),
        t(TileKind::Clipboard),
        t(TileKind::SendFile),
        t(TileKind::Pair),
        (l.open_relay, Hit::OpenRelay),
    ]
    .into_iter()
    .find(|(r, _)| fluent::inside(r, x, y))
    .map(|(_, h)| h)
}

fn hit(hwnd: HWND, x: i32, y: i32) -> Option<Hit> {
    hit_at(&layout(fluent::scale(hwnd), relay_now()), x, y)
}

/// Where each eased value is heading: hovered and pressed targets are 1.
fn targets(st: &State) -> ([f32; SLOTS], [f32; SLOTS]) {
    let mut hover = [0.0; SLOTS];
    let mut press = [0.0; SLOTS];
    for (h, out) in [(st.hover, &mut hover), (st.pressed, &mut press)] {
        if let Some(h) = h.filter(|&h| clickable(&st.model, h)) {
            out[h.slot()] = 1.0;
        }
    }
    (hover, press)
}

/// Start the animation timer (if it is not running) after a hover or press
/// change, and repaint.
fn animate(hwnd: HWND) {
    if let Ok(mut g) = CURRENT.lock() {
        if let Some(st) = g.as_mut() {
            if !st.animating {
                st.animating = true;
                st.last_tick = Instant::now();
                crate::frame_clock::request(hwnd);
            }
        }
    }
    repaint(hwnd);
}

/// One step of the slide into place.
fn slide_on(hwnd: HWND) {
    let step = CURRENT.lock().ok().and_then(|mut g| {
        let st = g.as_mut()?;
        let (x, y, running) = st.slide?.at(Instant::now());
        if !running {
            st.slide = None;
        }
        Some((x, y, running))
    });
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
}

/// One animation step, drawn at once; asks for the next frame until every value is settled.
fn tick(hwnd: HWND) {
    slide_on(hwnd);
    let mut moving = false;
    if let Ok(mut g) = CURRENT.lock() {
        if let Some(st) = g.as_mut() {
            let now = Instant::now();
            let dt = now.duration_since(st.last_tick).as_millis().clamp(1, 100) as u32;
            st.last_tick = now;
            let (hover, press) = targets(st);
            let mut settled = true;
            for i in 0..SLOTS {
                st.hover_t[i] = ease::approach(st.hover_t[i], hover[i], dt);
                st.press_t[i] = ease::approach(st.press_t[i], press[i], dt);
                settled &= ease::settled(st.hover_t[i], hover[i])
                    && ease::settled(st.press_t[i], press[i]);
            }
            if settled {
                st.animating = false;
            }
            moving = !settled;
        }
    }
    repaint(hwnd);
    // SAFETY: our own window; sends WM_PAINT at once.
    let _ = unsafe { windows::Win32::Graphics::Gdi::UpdateWindow(hwnd) };
    if moving {
        crate::frame_clock::request(hwnd);
    }
}

fn act(a: Action) {
    if let Ok(g) = CURRENT.lock() {
        if let Some(st) = g.as_ref() {
            (st.on_action)(a);
        }
    }
}

fn repaint(hwnd: HWND) {
    // SAFETY: repaint our own window.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// What a screen reader and the hint card say about `h`.
fn desc(m: &Model, h: Hit) -> Desc {
    let button = |name: &str, hint: &'static str| Desc::new(name, Role::Button).hint(hint);
    match h {
        Hit::Tile(k) => tiles(m)
            .iter()
            .find(|t| t.kind == k)
            .map_or_else(|| button("", ""), crate::flyout_tiles::desc),
        Hit::CameraInfo => {
            button("Camera window", "Shows preview, checks and camera buttons").icon_only()
        }
        Hit::Settings => button("Settings", "Opens Settings").icon_only(),
        Hit::Close => button("Close", "Closes this window; Relay keeps running")
            .keys("Esc")
            .icon_only(),
        Hit::Drop => button(
            "Send files",
            "Drop or pick files; restarts Relay if it stopped",
        )
        .off((!clickable(m, h)).then_some(if m.paused {
            "Resume Relay first"
        } else {
            "Pair a phone first"
        })),
        Hit::OpenRelay => button("Open Relay", "Opens the main window"),
    }
}

/// Tells the hint what the pointer or the keyboard is on now.
fn sync_hint(hwnd: HWND) {
    let on = crate::main_window::hints_on();
    let target = CURRENT.lock().ok().and_then(|g| {
        let st = g.as_ref().filter(|s| s.hwnd == hwnd.0 as isize)?;
        let h = if st.keys_hint { st.focus } else { st.hover }?;
        Some((h, crate::hint::card(&desc(&st.model, h), on, None)?))
    });
    let over = target.map(|(h, hint)| {
        let r = rect_of(&layout(fluent::scale(hwnd), relay_now()), h);
        let mut a = POINT {
            x: r.left,
            y: r.top,
        };
        // SAFETY: client to screen for our own window.
        let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut a) };
        let screen = RECT {
            left: a.x,
            top: a.y,
            right: a.x + r.right - r.left,
            bottom: a.y + r.bottom - r.top,
        };
        (h.slot() as u64, screen, hint)
    });
    crate::hint::point(hwnd, over);
}

/// Publishes the flyout's tiles as its UI Automation tree, when a screen reader is listening. Each tile
/// is a toggle named by its label, with its on state.
fn publish_tree(hwnd: HWND) {
    if !crate::uia::listening() {
        return;
    }
    let nodes = match CURRENT.lock() {
        Ok(g) => match g.as_ref() {
            Some(st) => crate::a11y::flyout_tree(&tiles(&st.model)),
            None => return,
        },
        Err(_) => return,
    };
    crate::uia::publish(hwnd.0 as isize, crate::uia::Snapshot { nodes, focus: None });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let xy = || {
        (
            (lparam.0 & 0xffff) as i16 as i32,
            ((lparam.0 >> 16) & 0xffff) as i16 as i32,
        )
    };
    // Esc takes an open hint away first; only the next one closes the window.
    if crate::hint::handles(hwnd, msg, wparam) {
        return LRESULT(0);
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            publish_tree(hwnd);
            sync_hint(hwnd);
            LRESULT(0)
        }
        // Screen readers ask for the flyout's tree through UI Automation.
        WM_GETOBJECT => crate::uia::root_for(hwnd, wparam, lparam),
        WM_ERASEBKGND => LRESULT(1),
        // Resize and present in the same message: no stale or black edges.
        WM_SIZE => {
            // SAFETY: synchronous repaint of our own window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
                let _ = UpdateWindow(hwnd);
            }
            LRESULT(0)
        }
        // Dragged onto a monitor with another scale: take the size Windows
        // suggests, so the scaled layout fits the window.
        WM_DPICHANGED => {
            // SAFETY: lParam is the suggested RECT Windows passes for this message.
            let r = unsafe { *(lparam.0 as *const RECT) };
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            // Still fully on the work area at the new size.
            let (x, y) = match work_area(r.left + w / 2, r.top + h / 2) {
                Some(wa) => clamp_to(wa, r.left, r.top, w, h),
                None => (r.left, r.top),
            };
            // SAFETY: moves our own window to the (clamped) suggested rect.
            let _ = unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
            repaint(hwnd);
            LRESULT(0)
        }
        // Empty areas act as a title bar: drag the flyout anywhere.
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xffff) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
            };
            // SAFETY: maps a screen point into our client area.
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            if hit(hwnd, pt.x, pt.y).is_some() {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTCAPTION)
            }
        }
        // A popup must not maximise on a double-click of its drag area.
        WM_NCLBUTTONDBLCLK => LRESULT(0),
        WM_EXITSIZEMOVE => {
            let mut r = RECT::default();
            // SAFETY: our own window.
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
                if let Ok(mut p) = LAST_POS.lock() {
                    *p = Some((r.left, r.top));
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR if (lparam.0 & 0xffff) as u32 == HTCLIENT => {
            let mut pt = POINT::default();
            // SAFETY: cursor position mapped into our client area.
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let h = hit(hwnd, pt.x, pt.y);
            let hand = h.is_some_and(|h| {
                CURRENT
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| clickable(&s.model, h)))
                    .unwrap_or(false)
            });
            fluent::set_cursor(hand);
            LRESULT(1)
        }
        crate::frame_clock::WM_FRAME => {
            tick(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            let h = hit(hwnd, x, y);
            let mut changed = false;
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    changed = st.hover != h;
                    st.hover = h;
                    if std::mem::replace(&mut st.pointer, (x, y)) != (x, y) {
                        st.keys_hint = false;
                    }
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
            if changed {
                animate(hwnd);
            }
            sync_hint(hwnd);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    st.hover = None;
                    st.pressed = None;
                    st.tracking = false;
                }
            }
            sync_hint(hwnd);
            animate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            let h = hit(hwnd, x, y);
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    st.pressed = h;
                }
            }
            animate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            let mut paired = false;
            let mut target = None;
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    let pressed = st.pressed.take();
                    paired = st.model.peer.is_some();
                    // A dimmed tile ignores the click, and so does a release
                    // away from where the press started.
                    target = release_target(pressed, hit(hwnd, x, y))
                        .filter(|&h| clickable(&st.model, h));
                }
            }
            animate(hwnd);
            activate(hwnd, target, paired);
            LRESULT(0)
        }
        // Tab / Shift+Tab and the arrows move the ring, Enter and Space press.
        WM_KEYDOWN
            if matches!(
                wparam.0 as u16,
                0x09 | 0x25 | 0x26 | 0x27 | 0x28 | 0x0D | 0x20
            ) =>
        {
            let vk = wparam.0 as u16;
            let mut run = None;
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    let order = tab_order(&st.model);
                    match vk {
                        0x0D | 0x20 if crate::dialog_window::presses(vk, lparam.0) => {
                            run = st
                                .focus
                                .filter(|&h| clickable(&st.model, h))
                                .map(|h| (h, st.model.peer.is_some()))
                        }
                        _ => {
                            // SAFETY: plain keyboard state query.
                            let shift = unsafe {
                                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10)
                            } < 0;
                            let back = (vk == 0x09 && shift) || vk == 0x25 || vk == 0x26;
                            st.focus = tab_from(&order, st.focus, back);
                            st.keys_hint = true;
                        }
                    }
                }
            }
            match run {
                Some((h, paired)) => activate(hwnd, Some(h), paired),
                None => {
                    animate(hwnd);
                    sync_hint(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
            close();
            LRESULT(0)
        }
        WM_DROPFILES => {
            let drop = HDROP(wparam.0 as *mut _);
            let mut files = Vec::new();
            // SAFETY: the HDROP comes from the shell for this message; we query
            // each name into a sized buffer and release it with DragFinish.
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
            if !files.is_empty() {
                act(Action::Dropped(files));
            }
            close();
            LRESULT(0)
        }
        WM_DESTROY => {
            fluent::unregister_window(hwnd);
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

/// Open the flyout near the cursor (the tray icon), or close it if open.
pub fn toggle(model: Model, on_action: Box<dyn Fn(Action) + Send>) {
    if is_open() {
        close();
        return;
    }
    let made = d2d::make_window(
        Backdrop::Acrylic,
        crate::look::SurfaceKind::Flyout,
        |extra| {
            // SAFETY: class registration (a repeat fails harmlessly) and window
            // creation on the UI thread; the window stays hidden.
            unsafe {
                let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinstance.into(),
                    lpszClassName: CLASS,
                    // Without a class cursor Windows keeps showing the busy cursor.
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    // No background brush: every pixel is ours (WM_ERASEBKGND).
                    ..Default::default()
                };
                RegisterClassW(&wc);
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | extra,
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
                )
                .map_err(|e| e.to_string())
            }
        },
    );
    // Nothing can draw (no Direct2D at all): no flyout.
    let Ok(d2d::Made { hwnd, surface, .. }) = made else {
        return;
    };
    // Only the final window: a discarded Mica attempt never gets here.
    SURFACE.with(|cell| *cell.borrow_mut() = Some((hwnd.0 as isize, surface)));
    if let Ok(mut g) = CURRENT.lock() {
        *g = Some(State {
            hwnd: hwnd.0 as isize,
            model,
            hover: None,
            pressed: None,
            keys_hint: false,
            pointer: (-1, -1),
            focus: None,
            tracking: false,
            hover_t: [0.0; SLOTS],
            press_t: [0.0; SLOTS],
            animating: false,
            last_tick: Instant::now(),
            slide: None,
            on_action,
        });
    }
    // SAFETY: positioning and showing our own window on the UI thread.
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let last = LAST_POS.lock().ok().and_then(|p| *p);
        // Sized at the scale of the monitor it opens on (the tray icon's,
        // or where it was dragged), not the one Windows made it on.
        let anchor = last.map_or(pt, |(x, y)| POINT { x, y });
        let s = monitor_scale(anchor).unwrap_or_else(|| fluent::scale(hwnd));
        let (w, h) = (px(s, W), px(s, H));
        // Above-left of the tray icon, like Windows' own flyouts, unless the
        // user dragged it somewhere this session.
        let (mut x, mut y) = last.unwrap_or((pt.x - w + px(s, 24), pt.y - h - px(s, 16)));
        // Keep it fully on the monitor's work area (taskbar excluded).
        if let Some(wa) = work_area(x + w / 2, y + h / 2) {
            (x, y) = clamp_to(wa, x, y, w, h);
        }
        // It comes up out of the tray icon (or down from above it).
        let from = crate::menu::rise(y, pt.y, px(s, 8));
        let slide = ease::Slide::new(fluent::reduced_motion(), x, y, from, Instant::now());
        let start = slide.map_or(y, |sl| sl.start());
        if let Ok(mut g) = CURRENT.lock() {
            if let Some(st) = g.as_mut() {
                st.slide = slide;
            }
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, start, w, h, SWP_NOACTIVATE);
        fluent::frame(hwnd, false);
        DragAcceptFiles(hwnd, true);
        fluent::register_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        crate::frame_clock::request(hwnd);
    }
}

/// The top-left that keeps a `w` x `h` window fully inside `work` (or at
/// its top-left corner when it is bigger than the work area).
fn clamp_to(work: RECT, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (
        x.clamp(work.left, (work.right - w).max(work.left)),
        y.clamp(work.top, (work.bottom - h).max(work.top)),
    )
}

/// The work area (taskbar excluded) of the monitor nearest (`x`, `y`).
pub(crate) fn work_area(x: i32, y: i32) -> Option<RECT> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain monitor queries into a local struct.
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(mon, &mut mi).as_bool().then_some(mi.rcWork)
    }
}

/// The DPI scale of the monitor nearest `pt`.
pub(crate) fn monitor_scale(pt: POINT) -> Option<f32> {
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: plain monitor queries into locals.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).ok()?;
    }
    Some(dx.max(96) as f32 / 96.0)
}

/// Where keyboard focus is (debug text), for the scripted window run.
#[cfg(test)]
pub fn focus_for_test() -> String {
    CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| format!("{:?}", s.focus)))
        .unwrap_or_default()
}

/// The open flyout's window, for the scripted window run.
#[cfg(test)]
pub fn hwnd_for_test() -> Option<HWND> {
    CURRENT
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| HWND(s.hwnd as *mut _)))
}

pub fn is_open() -> bool {
    CURRENT.lock().map(|g| g.is_some()).unwrap_or(false)
}

/// Takes `new` as the open flyout's model; true if anything shown changed.
fn apply(model: &mut Model, new: Model) -> bool {
    let changed = *model != new;
    *model = new;
    changed
}

/// The phone, the sessions or the clipboard changed while the flyout is
/// open: take the fresh model (header, tiles, drop zone and footer all
/// from the same look) and redraw, only when it really changed. UI thread
/// only.
pub fn update(model: Model) {
    let changed = CURRENT.lock().ok().and_then(|mut g| {
        let st = g.as_mut()?;
        apply(&mut st.model, model).then_some(st.hwnd)
    });
    if let Some(h) = changed {
        // A tile that went dim must not stay highlighted.
        animate(HWND(h as *mut _));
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
    use super::*;
    use crate::look::{Look, SysState};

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

    fn palettes() -> Vec<crate::fluent::Palette> {
        use crate::{fluent::palette_for, look::Look};
        vec![
            palette_for(Look::Native, false),
            palette_for(Look::Native, true),
            palette_for(Look::Relay, false),
            palette_for(Look::Relay, true),
        ]
    }

    #[test]
    fn status_text_sits_on_an_opaque_layer() {
        // The warning line and the status words are only AA on an opaque card, never on bare glass.
        for p in palettes() {
            let (fill, alpha) = header_fill(&p);
            assert_eq!(fill, p.card);
            assert_eq!(alpha, 1.0);
            assert!(contrast(p.warning, fill) >= 3.0 || contrast(p.text2, fill) >= 4.5);
            assert!(contrast(p.text2, fill) >= 4.5);
        }
    }

    #[test]
    fn flyout_text_sits_on_an_opaque_layer_or_meets_the_floor() {
        for look in [Look::Native, Look::Relay] {
            for dark in [false, true] {
                for transparency_on in [false, true] {
                    for high_contrast in [false, true] {
                        for dwm_backdrop_ok in [false, true] {
                            let sys = SysState {
                                dark,
                                transparency_on,
                                high_contrast,
                                animations_on: true,
                                dwm_backdrop_ok,
                            };
                            let a = card_alpha(look, sys);
                            let solid = !transparency_on || high_contrast || !dwm_backdrop_ok;
                            if solid {
                                assert_eq!(a, 1.0, "{look:?} {sys:?}");
                            } else {
                                assert!(
                                    a >= crate::look::TEXT_GLASS_MIN_ALPHA,
                                    "{look:?} {sys:?}: {a}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_buttons_edge_reaches_three_to_one() {
        for p in palettes() {
            let edge = fluent::button_edge(&p);
            for under in [p.card, p.bg, p.control] {
                assert!(
                    contrast(edge, under) >= 3.0,
                    "{edge:06x} on {under:06x}: {}",
                    contrast(edge, under)
                );
            }
        }
    }

    #[test]
    fn tile_boundaries_are_3_to_1() {
        for p in palettes() {
            assert_eq!(tile_edge(&p, true), p.outline_strong);
            assert!(contrast(tile_edge(&p, true), p.card) >= 3.0);
            assert!(contrast(tile_edge(&p, true), p.bg) >= 3.0);
            assert_eq!(tile_edge(&p, false), p.stroke, "a disabled tile is exempt");
        }
    }

    #[test]
    fn the_relay_flyout_keeps_one_margin_and_even_gaps() {
        for s in [1.0f32, 1.25, 1.5] {
            let l = layout(s, true);
            let near = |a: i32, b: i32| (a - px(s, b)).abs() <= 1;
            let (left, right) = (px(s, 16), px(s, W - 16));
            for r in [l.drop, l.tiles[0], l.tiles[3]] {
                assert_eq!(r.left, left, "{s}");
            }
            for r in [l.drop, l.tiles[2], l.tiles[5], l.open_relay] {
                assert!((r.right - right).abs() <= 2, "{s}: {} vs {right}", r.right);
            }
            assert!(near(l.badge.top - px(s, 16), 8) && near(l.badge.left - left, 8));
            assert!(near(right - l.close.right, 8));
            for (above, below) in [
                (l.badge.bottom + px(s, 8), l.drop.top),
                (l.drop.bottom, l.tiles[0].top),
                (l.tiles[3].bottom, l.open_relay.top),
            ] {
                assert!(near(below - above, 12), "{s}: {}", below - above);
            }
            // The two rows of tiles stand as far apart as the columns: one even grid, no headings.
            assert!(near(l.tiles[3].top - l.tiles[0].bottom, 8), "{s}");
            assert!(near(l.tiles[1].left - l.tiles[0].right, 8), "{s}");
            assert!(near(px(s, H) - l.open_relay.bottom, 16));
        }
    }

    fn overlaps(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn flyout_has_open_relay_and_header() {
        for (s, relay) in [1.0, 1.5, 2.0].map(|s| [(s, false), (s, true)]).concat() {
            let l = layout(s, relay);
            let (h, o) = (l.header, l.open_relay);
            assert!(h.right > h.left && h.bottom > h.top, "header at {s}");
            assert!(o.right > o.left && o.bottom > o.top, "Open Relay at {s}");
            let (w, ht) = (px(s, W), px(s, H));
            for r in [h, o] {
                assert!(r.left >= 0 && r.right <= w, "{r:?} fits the width at {s}");
                assert!(r.top >= 0 && r.bottom <= ht, "{r:?} fits the height at {s}");
                for t in l.tiles.iter().chain([&l.drop, &l.settings, &l.close]) {
                    assert!(!overlaps(&r, t), "{r:?} overlaps {t:?} at {s}");
                }
            }
            assert!(
                !overlaps(&o, &l.status),
                "Open Relay beside the status line"
            );
            assert!(!overlaps(&h, &o));
            assert!(l.tiles.iter().all(|t| t.bottom <= ht));
            // The button is a hit; the header stays a drag area.
            let (x, y) = ((o.left + o.right) / 2, (o.top + o.bottom) / 2);
            assert!(matches!(hit_at(&l, x, y), Some(Hit::OpenRelay)));
            let (x, y) = (l.badge.right + px(s, 20), (h.top + h.bottom) / 2);
            assert!(fluent::inside(&h, x, y));
            assert!(hit_at(&l, x, y).is_none(), "header text drags the flyout");
        }
    }

    #[test]
    fn every_hit_has_its_own_slot() {
        let hits = [
            Hit::Drop,
            Hit::Tile(TileKind::Camera),
            Hit::Tile(TileKind::Screen),
            Hit::Tile(TileKind::Audio),
            Hit::Tile(TileKind::Clipboard),
            Hit::Tile(TileKind::SendFile),
            Hit::Tile(TileKind::Pair),
            Hit::CameraInfo,
            Hit::Settings,
            Hit::Close,
            Hit::OpenRelay,
        ];
        let mut slots: Vec<usize> = hits.iter().map(|h| h.slot()).collect();
        slots.sort();
        slots.dedup();
        assert_eq!(slots.len(), SLOTS);
        assert!(slots.iter().all(|&i| i < SLOTS));
    }

    #[test]
    fn hit_testing_finds_tiles_and_the_camera_chevron() {
        let l = layout(1.5, false);
        let cam = l.tiles[tile_index(TileKind::Camera)];
        assert!(matches!(
            hit_at(&l, cam.left + 2, cam.bottom - 2),
            Some(Hit::Tile(TileKind::Camera))
        ));
        let ci = l.camera_info;
        assert!(matches!(
            hit_at(&l, ci.left + 2, ci.top + 2),
            Some(Hit::CameraInfo)
        ));
        assert!(hit_at(&l, 1, 1).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn flyout_draws_into_a_hidden_window_with_and_without_a_phone() {
        use crate::pages::home::Path;
        let hwnd = crate::d2d::test_window();
        let mut surface = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Flyout)
            .expect("surface");
        let card = PhoneCard {
            name: "RMX3561".into(),
            fingerprint: "abcd 1234".into(),
            connected: true,
            last_seen: None,
            path: Path::Usb,
            changed: false,
            link: None,
            here: false,
            own_vpn: false,
            id: None,
            battery: None,
        };
        let phones = [
            None,
            Some(card.clone()),
            Some(PhoneCard {
                changed: true,
                connected: false,
                ..card
            }),
        ];
        for phone in phones {
            let snap = Snapshot {
                relay: false,
                model: Model {
                    peer: phone.as_ref().map(|c| c.name.clone()),
                    phone,
                    camera_on: true,
                    camera_fps: 30,
                    ..Default::default()
                },
                focus: Some(Hit::Tile(TileKind::Screen)),
                hover_t: [0.5; SLOTS],
                press_t: [0.25; SLOTS],
            };
            for mica in [false, true] {
                surface
                    .draw(|dc| {
                        let mut c = Canvas {
                            dc,
                            s: 1.5,
                            p: fluent::palette(),
                        };
                        draw(&mut c, &snap, if mica { glass_alpha() } else { 1.0 });
                    })
                    .expect("draw");
            }
        }
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    /// Review renders of the flyout for a connected phone, both looks, light and dark:
    /// `cargo test -p pb-tray -- --ignored review_pngs`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_flyout_review_pngs() {
        use crate::pages::home::Path;
        let model = Model {
            peer: Some("Pixel 8".into()),
            phone: Some(PhoneCard {
                name: "Pixel 8".into(),
                fingerprint: "18CF-F6D8".into(),
                connected: true,
                last_seen: Some(crate::review_samples::NOW - 5),
                path: Path::Wifi(String::new()),
                changed: false,
                link: None,
                here: false,
                own_vpn: false,
                id: None,
                battery: None,
            }),
            now: crate::review_samples::NOW,
            clipboard_on: true,
            last: "IMG_2041.jpg".into(),
            ..Default::default()
        };
        crate::d2d::write_review(
            crate::look::SurfaceKind::Flyout,
            "flyout",
            |s| (px(s, W) as u32, px(s, H) as u32),
            |c, _, shot| {
                let sys = crate::look::SysState {
                    dark: shot.dark,
                    transparency_on: true,
                    high_contrast: shot.high_contrast,
                    animations_on: true,
                    dwm_backdrop_ok: true,
                };
                let snap = Snapshot {
                    relay: shot.look == crate::look::Look::Relay,
                    model: model.clone(),
                    focus: None,
                    hover_t: [0.0; SLOTS],
                    press_t: [0.0; SLOTS],
                };
                draw(c, &snap, card_alpha(shot.look, sys));
            },
        );
    }

    /// Native keeps today's numbers; the Relay look puts a tile's icon and label on the tile's centre line.
    #[test]
    fn a_tiles_icon_and_label_share_the_tiles_centre_in_relay_only() {
        for s in [1.0, 1.25, 1.5] {
            let r = rectf(16.0 * s, 158.0 * s, 120.0 * s, 234.0 * s);
            let (icon, label) = tile_content(r, s, false);
            assert_eq!(icon.left, r.left + 12.0 * s);
            assert_eq!(label.left, r.left + 12.0 * s);
            let (icon, label) = tile_content(r, s, true);
            let cx = (r.left + r.right) / 2.0;
            assert!(
                ((icon.left + icon.right) / 2.0 - cx).abs() <= 0.5,
                "scale {s}"
            );
            assert!(
                ((label.left + label.right) / 2.0 - cx).abs() <= 0.5,
                "scale {s}"
            );
            assert!(
                label.top >= icon.bottom - 1.0 && label.bottom <= r.bottom,
                "scale {s}"
            );
            // The group sits level: what is above the icon is about what is below the label's line.
            assert!(((icon.top - r.top) - (r.bottom - label.bottom - 2.0 * s)).abs() <= 8.0 * s);
        }
    }

    /// Every label a tile can show fits its centred box on one line, at every scale (the Relay look draws
    /// the label on one line, centred).
    #[cfg(windows)]
    #[test]
    fn every_tile_label_fits_its_centred_box_on_one_line() {
        use crate::{
            d2d::{render_surface, Shot},
            look::{Look, SurfaceKind},
        };
        let labels = [
            "Camera, 99 fps",
            "Camera on",
            "Cancel start",
            "Screen",
            "Phone audio",
            "Reconnecting\u{2026}",
            "Stop audio",
            "Clipboard",
            "Some phones",
            "No phone",
            "Send files",
            "Control",
            "Pair a phone",
        ];
        for s in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let l = layout(s, true);
            let shot = Shot {
                look: Look::Relay,
                dark: false,
                high_contrast: false,
                s,
            };
            for t in &l.tiles {
                let (_, label) = tile_content(from_rect(*t), s, true);
                render_surface(SurfaceKind::Flyout, shot, 8, 8, |c, _| {
                    for text in labels {
                        let w = fluent::text_width(c, Font::Caption, text);
                        assert!(
                            w <= label.right - label.left,
                            "{text:?} is {w} px at scale {s}"
                        );
                    }
                });
            }
        }
    }

    /// The camera tile's chevron stays clear of the centred icon.
    #[test]
    fn the_camera_chevron_does_not_touch_the_centred_icon() {
        let s = 1.0;
        let l = layout(s, true);
        let cam = from_rect(l.tiles[0]);
        let (icon, _) = tile_content(cam, s, true);
        let ci = from_rect(l.camera_info);
        assert!(icon.right < ci.left, "{} vs {}", icon.right, ci.left);
    }

    /// The drop zone's icon and hint are one group, centred in the zone in Relay and unchanged in Native.
    #[test]
    fn the_drop_zones_icon_and_hint_are_centred_together_in_relay() {
        for s in [1.0, 1.25] {
            let drop = from_rect(layout(s, false).drop);
            let (ic, lr) = drop_content(drop, s, false, 120.0 * s);
            assert_eq!(ic.left, drop.left + 16.0 * s);
            assert_eq!(lr.right, drop.right - 12.0 * s);
            let (ic, lr) = drop_content(drop, s, true, 120.0 * s);
            // The box has 2 px of slack past the text; the visible group ends before it.
            let (before, after) = (ic.left - drop.left, drop.right - (lr.right - 2.0 * s));
            assert!(
                (before - after).abs() <= 1.0,
                "scale {s}: {before} vs {after}"
            );
            assert!(lr.left >= ic.right);
        }
    }

    #[test]
    fn tab_visits_what_takes_clicks_and_wraps() {
        let m = paired("Pixel 8");
        let order = tab_order(&m);
        assert_eq!(order.first(), Some(&Hit::Tile(TileKind::Camera)));
        assert_eq!(order.last(), Some(&Hit::Close));
        let after_last = tab_from(&order, order.last().copied(), false);
        assert_eq!(after_last, order.first().copied(), "wraps");
        assert_eq!(
            tab_from(&order, order.first().copied(), true),
            order.last().copied()
        );
        // Paused: no tile or drop zone takes clicks, so Tab skips them.
        let paused = Model { paused: true, ..m };
        let order = tab_order(&paused);
        assert!(order.iter().all(|h| !matches!(h, Hit::Tile(_) | Hit::Drop)));
        assert!(order.contains(&Hit::Close));
    }

    /// Every control of the flyout answers the pointer, the press and the keyboard, on itself only.
    #[test]
    fn each_control_shows_hover_press_and_focus_on_itself() {
        for relay in [true, false] {
            let look = if relay {
                crate::look::Look::Relay
            } else {
                crate::look::Look::Native
            };
            let (w, h) = (W as u32, H as u32);
            let mut off = crate::d2d::Offscreen::new(w, h).expect("offscreen");
            let l = layout(1.0, relay);
            for dark in [false, true] {
                let mut picture =
                    |focus: Option<Hit>, hover_t: [f32; SLOTS], press_t: [f32; SLOTS]| {
                        let p = fluent::palette_for(look, dark);
                        let snap = Snapshot {
                            relay,
                            model: paired("Pixel 8"),
                            focus,
                            hover_t,
                            press_t,
                        };
                        off.render(|dc| {
                            // SAFETY: a clear inside the render's BeginDraw/EndDraw.
                            unsafe { dc.Clear(Some(&crate::d2d::color(p.bg, 1.0))) };
                            let mut c = fluent::Canvas { dc, s: 1.0, p };
                            draw(&mut c, &snap, 1.0);
                        })
                        .expect("render")
                    };
                let rest = picture(None, [0.0; SLOTS], [0.0; SLOTS]);
                for hit in tab_order(&paired("Pixel 8")) {
                    let mut on = [0.0; SLOTS];
                    on[hit.slot()] = 1.0;
                    // A press comes over a hover, so that is what it has to show against.
                    let hovered = picture(None, on, [0.0; SLOTS]);
                    for (state, seen) in [
                        ("hover", picture(None, on, [0.0; SLOTS])),
                        ("press", picture(None, on, on)),
                        ("focus", picture(Some(hit), [0.0; SLOTS], [0.0; SLOTS])),
                    ] {
                        let before = if state == "press" { &hovered } else { &rest };
                        let changed = crate::d2d::seen_changes(before, &seen, W);
                        let r = rect_of(&l, hit);
                        // A fill covers most of its control; a ring runs at least half way round it.
                        let (bw, bh) = (r.right - r.left, r.bottom - r.top);
                        let wanted = if state == "focus" {
                            bw + bh
                        } else {
                            bw * bh / 2
                        };
                        assert!(
                        changed.len() >= wanted as usize,
                        "{hit:?} {state} (relay {relay}, dark {dark}) barely shows: {} of {wanted}",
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
                        assert_eq!(out, 0, "{hit:?} {state} (relay {relay}) spills past {r:?}");
                    }
                }
            }
        }
    }

    fn paired(name: &str) -> Model {
        Model {
            peer: Some(name.into()),
            ..Default::default()
        }
    }

    #[test]
    fn unpairing_while_open_dims_the_drop_zone_and_tiles() {
        let mut m = paired("RMX3561");
        assert!(clickable(&m, Hit::Drop));
        assert!(drop_label(&m).contains("RMX3561"));
        assert!(apply(&mut m, Model::default()));
        assert!(!clickable(&m, Hit::Drop));
        assert!(!clickable(&m, Hit::Tile(TileKind::SendFile)));
        assert_eq!(drop_label(&m), "Pair a phone to send files");
        assert!(!status_line(&m, STATUS_CHARS).contains("RMX3561"));
        // The same model again changes nothing (no repaint).
        assert!(!apply(&mut m, Model::default()));
    }

    #[test]
    fn a_stopped_relay_says_so_and_offers_the_restart() {
        let m = Model {
            stopped: true,
            ..Default::default()
        };
        assert_eq!(header_words(&m).map(|w| w.0), Some("Relay stopped"));
        assert_eq!(drop_label(&m), "Restart Relay");
        assert!(clickable(&m, Hit::Drop), "the one thing left to do");
        assert!(!clickable(&m, Hit::Tile(TileKind::Pair)));
        assert!(header_words(&Model::default()).is_none_or(|w| w.0 == "No phone paired"));
    }

    #[test]
    fn pairing_while_open_enables_the_drop_zone_and_tiles() {
        let mut m = Model::default();
        assert!(!clickable(&m, Hit::Tile(TileKind::Screen)));
        assert!(apply(&mut m, paired("Pixel 8")));
        assert!(clickable(&m, Hit::Drop));
        assert!(clickable(&m, Hit::Tile(TileKind::Screen)));
        assert!(drop_label(&m).contains("Pixel 8"));
        let pair = tiles(&m)
            .into_iter()
            .find(|t| t.kind == TileKind::Pair)
            .unwrap();
        assert_eq!(pair.label, "Control");
    }

    #[test]
    fn the_flyout_is_clamped_into_the_work_area() {
        let wa = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1040,
        };
        // Past the bottom-right (a suggested rect after a DPI change).
        assert_eq!(clamp_to(wa, 3700, 900, 540, 618), (3300, 422));
        // Left of and above the monitor.
        assert_eq!(clamp_to(wa, 1000, -50, 540, 618), (1920, 0));
        // Already inside: unchanged.
        assert_eq!(clamp_to(wa, 2000, 100, 540, 618), (2000, 100));
        // Bigger than the work area: pinned to its top-left.
        assert_eq!(clamp_to(wa, 2500, 500, 4000, 2000), (1920, 0));
    }

    #[test]
    fn every_control_in_the_tray_window_has_a_hint() {
        let paired = Model {
            peer: Some("Pixel 8".into()),
            ..Default::default()
        };
        for m in [Model::default(), paired] {
            let kinds = tiles(&m).into_iter().map(|t| Hit::Tile(t.kind));
            let rest = [
                Hit::Drop,
                Hit::CameraInfo,
                Hit::Settings,
                Hit::Close,
                Hit::OpenRelay,
            ];
            for h in kinds.chain(rest) {
                let d = desc(&m, h);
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
}
