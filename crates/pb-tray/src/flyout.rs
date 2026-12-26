//! The tray window, opened by left-clicking the tray icon: the phone's name
//! and state with "Open Relay", six tiles (the five starts and Clipboard),
//! "Send files" and "Send clipboard" side by side, and the last transfer in
//! one line. A box to drop into covers it only while files are dragged over
//! it (`drop_target`).
//! Drawn with Direct2D over Mica (opaque token surface when Mica is
//! unavailable). Hover and press fade in and out (`ease`). It stays open
//! when another window is clicked, so files can be dragged in from
//! Explorer; it closes with Esc, the close button, the tray icon, or after
//! a drop.
#![allow(unsafe_code)]

use crate::{
    a11y::{Node, Tree},
    uia::WM_UIA_ACT,
};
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
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect,
                LoadCursorW, PostMessageW, RegisterClassW, SetForegroundWindow, SetWindowPos,
                ShowWindow, HTCLIENT, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOSIZE,
                SWP_NOZORDER, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
                WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
                WM_SETCURSOR, WM_SIZE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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
const H: i32 = 308;

/// Windows' text size grows this window while it still fits on its screen.
fn own_scale(hwnd: HWND) -> f32 {
    fluent::scale_on_screen(hwnd, (W, H))
}
/// Logical width of the "Open Relay" button.
const OPEN_W: i32 = 88;
/// A tile; three make the 328 between the margins with 8 px gaps.
const TILE_W: i32 = 104;
const TILE_H: i32 = 64;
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
    /// This PC is driving the phone.
    pub control_on: bool,
    /// Starts that are busy with a phone other than the one shown.
    pub elsewhere: Vec<crate::pages::home::SessionKind>,
    /// The last transfer, verb first, and the file's name inside it.
    pub last: String,
    pub last_file: Option<String>,
    /// Relay is paused: tiles and the send buttons are disabled, the header says so.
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
    TogglePcAudio,
    SendClipboard,
    CameraWindow,
    /// The main window on Home.
    OpenRelay,
    Dropped(Vec<std::path::PathBuf>),
    /// Windows refused the drop target: files cannot be dragged in.
    DropsOff(String),
}

struct State {
    hwnd: isize,
    model: Model,
    hover: Option<Hit>,
    /// Where the left button went down, until it is released or leaves.
    pressed: Option<Hit>,
    /// Files are being dragged over the window.
    dragging: bool,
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
    Tile(TileKind),
    /// The chevron on the camera tile: the camera status window.
    CameraInfo,
    SendFiles,
    SendClipboard,
    /// The one button that replaces the two sends when there is nothing to send to.
    Wide,
    Close,
    OpenRelay,
}

const SLOTS: usize = 12;

impl Hit {
    fn slot(self) -> usize {
        match self {
            Hit::Tile(TileKind::Screen) => 0,
            Hit::Tile(TileKind::Control) => 1,
            Hit::Tile(TileKind::Camera) => 2,
            Hit::Tile(TileKind::Audio) => 3,
            Hit::Tile(TileKind::PcAudio) => 4,
            Hit::Tile(TileKind::Clipboard) => 5,
            Hit::CameraInfo => 6,
            Hit::SendFiles => 7,
            Hit::SendClipboard => 8,
            Hit::Wide => 9,
            Hit::Close => 10,
            Hit::OpenRelay => 11,
        }
    }
}

/// What the one wide button does, when it takes the place of the two sends: nothing can be sent with
/// Relay stopped or with no phone.
fn wide(m: &Model) -> Option<&'static str> {
    if m.stopped {
        Some("Restart Relay")
    } else if m.peer.is_none() {
        Some("Pair a phone")
    } else {
        None
    }
}

/// Whether `h` is in the window right now.
fn present(m: &Model, h: Hit) -> bool {
    match h {
        Hit::Wide => wide(m).is_some(),
        Hit::SendFiles | Hit::SendClipboard => wide(m).is_none(),
        _ => true,
    }
}

/// False for a dimmed tile or button, which neither highlights nor reacts to clicks.
fn clickable(m: &Model, h: Hit) -> bool {
    present(m, h)
        && match h {
            Hit::Tile(k) => tiles(m).iter().any(|t| t.kind == k && t.enabled),
            Hit::SendFiles | Hit::SendClipboard => !m.paused,
            Hit::Wide => m.stopped || !m.paused,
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
    /// The card behind the name, state and header buttons.
    header: RECT,
    /// The name and state; not a hit, so it drags the window.
    words: RECT,
    open_relay: RECT,
    close: RECT,
    /// Indexed like `Hit::slot`: Screen, Control, Camera, Audio, PcAudio, Clipboard.
    tiles: [RECT; 6],
    camera_info: RECT,
    send_files: RECT,
    send_clipboard: RECT,
    wide: RECT,
    status: RECT,
    /// Where the drop box goes: everything between the margins.
    drop: RECT,
}

fn tile_index(k: TileKind) -> usize {
    Hit::Tile(k).slot()
}

/// One geometry for both looks: 16 all round, 12 between the parts, 8 between the tiles both ways.
/// Header 16 to 72, tiles 84 to 220, buttons 232 to 264, the last transfer 276 to 292.
fn layout(s: f32) -> Layout {
    let p = |v: i32| px(s, v);
    let rect = |l: i32, t: i32, r: i32, b: i32| RECT {
        left: p(l),
        top: p(t),
        right: p(r),
        bottom: p(b),
    };
    let cell = |c: i32, r: i32| {
        let (l, t) = (16 + c * (TILE_W + 8), 84 + r * (TILE_H + 8));
        rect(l, t, l + TILE_W, t + TILE_H)
    };
    // The card's buttons stand 12 in from its edges, as its words do.
    let close = rect(W - 16 - 12 - 32, 28, W - 16 - 12, 60);
    let open_relay = rect(W - 60 - 4 - OPEN_W, 28, W - 60 - 4, 60);
    let camera = cell(2, 0);
    let half = (W - 32 - 8) / 2;
    Layout {
        header: rect(16, 16, W - 16, 72),
        words: RECT {
            right: open_relay.left - p(8),
            ..rect(28, 24, 0, 64)
        },
        open_relay,
        close,
        tiles: [
            cell(0, 0),
            cell(1, 0),
            camera,
            cell(0, 1),
            cell(1, 1),
            cell(2, 1),
        ],
        camera_info: RECT {
            left: camera.right - p(32),
            top: camera.top + p(4),
            right: camera.right - p(4),
            bottom: camera.top + p(32),
        },
        send_files: rect(16, 232, 16 + half, 264),
        send_clipboard: rect(W - 16 - half, 232, W - 16, 264),
        wide: rect(16, 232, W - 16, 264),
        status: rect(16, 276, W - 16, 292),
        drop: rect(16, 16, W - 16, H - 16),
    }
}

/// The drop box, while there is one.
fn drop_box(l: &Layout, dragging: bool) -> Option<RECT> {
    dragging.then_some(l.drop)
}

/// Where a tile's icon and label go: both on the tile's centre line, as Home's quick tiles are.
fn tile_content(r: RectF, s: f32) -> (RectF, RectF) {
    let cx = (r.left + r.right) / 2.0;
    (
        rectf(
            cx - 12.0 * s,
            r.top + 10.0 * s,
            cx + 12.0 * s,
            r.top + 34.0 * s,
        ),
        rectf(
            r.left + 4.0 * s,
            r.top + 38.0 * s,
            r.right - 4.0 * s,
            r.bottom - 10.0 * s,
        ),
    )
}

/// The drop box's icon over its hint, both centred in the box.
fn drop_content(drop: RectF, s: f32) -> (RectF, RectF) {
    let (cx, cy) = (
        (drop.left + drop.right) / 2.0,
        (drop.top + drop.bottom) / 2.0,
    );
    (
        rectf(cx - 16.0 * s, cy - 36.0 * s, cx + 16.0 * s, cy - 4.0 * s),
        rectf(
            drop.left + 16.0 * s,
            cy + 4.0 * s,
            drop.right - 16.0 * s,
            cy + 44.0 * s,
        ),
    )
}

/// What `paint` needs, copied out of the state.
struct Snapshot {
    /// The Relay look: its buttons are capsules.
    relay: bool,
    /// Files are being dragged over the window.
    dragging: bool,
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
                dragging: st.dragging,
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
    let l = layout(s);
    let m = &snap.model;
    let hov = |h: Hit| snap.hover_t[h.slot()];
    let prs = |h: Hit| snap.press_t[h.slot()];
    let small = RADIUS[0] * s;
    // One family of corners: capsules (Native 4) for buttons, the row radius for tiles and panes.
    let tile_r = fluent::row_radius(c);
    let button_r = |r: &RectF| if snap.relay { fluent::pill(r) } else { small };

    if let Some(drop) = drop_box(&l, snap.dragging) {
        let drop = from_rect(drop);
        round_rect(c, &drop, Some((p.card, 1.0)), None, tile_r, false);
        round_rect(c, &drop, None, Some(p.outline_strong), tile_r, true);
        let (ic, lr) = drop_content(drop, s);
        fluent::icon_sized(c, Font::IconLarge, glyph::UPLOAD, ic, p.text);
        text_wrapped(c, Font::Body, &drop_label(m), lr, p.text, Align::Center);
        return;
    }

    // Header: the phone as Home's hero card shows it, "Open Relay" and close.
    let (title, sub, sub_rgb) = match m.phone.as_ref().filter(|_| !m.stopped) {
        Some(card) => {
            // Only the reinstalled-phone note replaces the status line here; Home shows the other notes under it.
            match reinstalled(m) {
                Some(_) => (card.name.clone(), CHANGED.to_owned(), p.warning),
                None => (
                    card.name.clone(),
                    home::status_text(card, m.now, m.paused),
                    p.text2,
                ),
            }
        }
        None => {
            let (title, sub) = header_words(m).unwrap_or_default();
            (title.to_owned(), sub.to_owned(), p.text2)
        }
    };
    let (band_rgb, band_alpha) = header_fill(&p);
    round_rect(
        c,
        &from_rect(l.header),
        Some((band_rgb, band_alpha)),
        None,
        tile_r,
        false,
    );
    let h = from_rect(l.words);
    let mid = (h.top + h.bottom) / 2.0;
    text(
        c,
        Font::Subtitle,
        &title,
        rectf(h.left, h.top, h.right, mid),
        p.text,
        Align::Left,
    );
    text(
        c,
        Font::Caption,
        &sub,
        rectf(h.left, mid, h.right, h.bottom),
        sub_rgb,
        Align::Left,
    );
    let close = from_rect(l.close);
    states(
        c,
        &close,
        hov(Hit::Close),
        prs(Hit::Close),
        button_r(&close),
        (p.hover, p.held()),
    );
    fluent::icon(c, glyph::CLOSE, close, p.text2);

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
        let g = t.kind.quick().map_or(glyph::CLIPBOARD, Quick::glyph);
        let (ir, tr) = tile_content(r, s);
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
        text(c, Font::Caption, &t.label, tr, fg, Align::Center);
    }

    // The buttons: "Open Relay", then the two sends or the one that replaces them.
    let buttons = [
        (l.open_relay, Hit::OpenRelay, "Open Relay"),
        (l.send_files, Hit::SendFiles, Quick::SendFile.label()),
        (
            l.send_clipboard,
            Hit::SendClipboard,
            Quick::Clipboard.label(),
        ),
        (l.wide, Hit::Wide, wide(m).unwrap_or_default()),
    ];
    for (r, hit, label) in buttons {
        if !present(m, hit) {
            continue;
        }
        let r = from_rect(r);
        let on = clickable(m, hit);
        round_rect(
            c,
            &r,
            Some((p.card, a)),
            Some(if on {
                fluent::button_edge(&p)
            } else {
                p.stroke
            }),
            button_r(&r),
            false,
        );
        states(c, &r, hov(hit), prs(hit), button_r(&r), (p.hover, p.held()));
        let ink = if on { p.text } else { p.off() };
        text(c, Font::Body, label, r, ink, Align::Center);
    }

    let status = from_rect(l.status);
    if let Some(w) = reinstalled(m) {
        // In place of the last transfer: this has to be read whole, on an opaque ground.
        round_rect(
            c,
            &status,
            Some((p.card, 1.0)),
            None,
            button_r(&status),
            false,
        );
        text(c, Font::Caption, &w, status, p.warning, Align::Center);
    } else {
        let line = status_line(m, |t| {
            fluent::text_width(c, Font::Caption, t) <= status.right - status.left
        });
        text(c, Font::Caption, &line, status, p.text2, Align::Center);
    }
    // Last, so no tile or button covers it.
    if let Some(h) = snap.focus {
        fluent::focus_ring(c, from_rect(rect_of(&l, h)));
    }
}

/// The header's short words for a phone that answers with another identity.
const CHANGED: &str = "This phone was reset";

/// The whole warning for such a phone, which the header has no room for.
fn reinstalled(m: &Model) -> Option<String> {
    let card = m.phone.as_ref().filter(|c| c.changed && !m.stopped)?;
    home::warning(card)
}

/// The header's two lines when they are not the phone's: Relay stopped, or no phone.
fn header_words(m: &Model) -> Option<(&'static str, &'static str)> {
    if m.stopped {
        Some(("Relay stopped", "Restart it below"))
    } else if m.phone.is_none() {
        Some(("No phone paired", "Pair a phone to start"))
    } else {
        None
    }
}

/// What the drop box says.
fn drop_label(m: &Model) -> String {
    if m.stopped {
        return "Restart Relay first".to_owned();
    }
    if m.paused {
        return "Relay is paused".to_owned();
    }
    match &m.peer {
        Some(n) => format!("Drop to send to {n}"),
        None => "Pair a phone to send files".to_owned(),
    }
}

/// Files are over the window (`on`) or have left it; true when a drop would send them.
fn drag(hwnd: HWND, on: bool) -> bool {
    let mut sends = false;
    if let Ok(mut g) = CURRENT.lock() {
        if let Some(st) = g.as_mut() {
            sends = st.model.peer.is_some() && !st.model.paused && !st.model.stopped;
            st.dragging = on;
            st.hover = None;
            st.pressed = None;
        }
    }
    if on {
        crate::hint::close(hwnd);
    }
    repaint(hwnd);
    sends
}

/// The files were dropped: hand them on and close. The close is posted, because this runs inside the
/// drop target that closing releases.
fn dropped(hwnd: HWND, files: Vec<std::path::PathBuf>) {
    drag(hwnd, false);
    act(Action::Dropped(files));
    // SAFETY: a posted close to our own window.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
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
fn activate(hwnd: HWND, target: Option<Hit>) {
    let Some(target) = target else { return };
    let stopped = CURRENT
        .lock()
        .is_ok_and(|g| g.as_ref().is_some_and(|st| st.model.stopped));
    let action = match target {
        Hit::Tile(TileKind::Clipboard) => {
            act(Action::ToggleClipboard);
            animate(hwnd);
            return;
        }
        Hit::Tile(TileKind::Screen) => Some(Action::ShowScreen),
        Hit::Tile(TileKind::Control) => Some(Action::ControlPhone),
        Hit::Tile(TileKind::Camera) => Some(Action::ToggleCamera),
        Hit::Tile(TileKind::Audio) => Some(Action::TogglePhoneAudio),
        Hit::Tile(TileKind::PcAudio) => Some(Action::TogglePcAudio),
        Hit::CameraInfo => Some(Action::CameraWindow),
        Hit::SendFiles => Some(Action::SendFiles),
        Hit::SendClipboard => Some(Action::SendClipboard),
        Hit::Wide if stopped => Some(Action::Restart),
        Hit::Wide => Some(Action::Pair),
        Hit::OpenRelay => Some(Action::OpenRelay),
        Hit::Close => None,
    };
    if let Some(a) = action {
        act(a);
    }
    close();
}

/// The keyboard order: the tiles with the camera chevron, the buttons under them, then the header's;
/// only what takes clicks right now.
fn tab_order(m: &Model) -> Vec<Hit> {
    [
        Hit::Tile(TileKind::Screen),
        Hit::Tile(TileKind::Control),
        Hit::Tile(TileKind::Camera),
        Hit::CameraInfo,
        Hit::Tile(TileKind::Audio),
        Hit::Tile(TileKind::PcAudio),
        Hit::Tile(TileKind::Clipboard),
        Hit::SendFiles,
        Hit::SendClipboard,
        Hit::Wide,
        Hit::OpenRelay,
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
        Hit::Tile(k) => l.tiles[tile_index(k)],
        Hit::CameraInfo => l.camera_info,
        Hit::SendFiles => l.send_files,
        Hit::SendClipboard => l.send_clipboard,
        Hit::Wide => l.wide,
        Hit::Close => l.close,
        Hit::OpenRelay => l.open_relay,
    }
}

fn hit_at(l: &Layout, m: &Model, x: i32, y: i32) -> Option<Hit> {
    let t = Hit::Tile;
    [
        Hit::Close,
        Hit::OpenRelay,
        // Before the camera tile, which it sits on.
        Hit::CameraInfo,
        t(TileKind::Screen),
        t(TileKind::Control),
        t(TileKind::Camera),
        t(TileKind::Audio),
        t(TileKind::PcAudio),
        t(TileKind::Clipboard),
        Hit::SendFiles,
        Hit::SendClipboard,
        Hit::Wide,
    ]
    .into_iter()
    .find(|&h| present(m, h) && fluent::inside(&rect_of(l, h), x, y))
}

fn hit(hwnd: HWND, x: i32, y: i32) -> Option<Hit> {
    let g = CURRENT.lock().ok()?;
    let m = &g.as_ref()?.model;
    hit_at(&layout(own_scale(hwnd)), m, x, y)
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
    let paused = (!clickable(m, h)).then_some("Resume Relay first");
    match h {
        Hit::Tile(k) => tiles(m)
            .iter()
            .find(|t| t.kind == k)
            .map_or_else(|| button("", ""), crate::flyout_tiles::desc),
        Hit::CameraInfo => {
            button("Camera window", "Shows preview, checks and camera buttons").icon_only()
        }
        Hit::SendFiles => {
            button(Quick::SendFile.label(), "Pick files to send to the phone").off(paused)
        }
        Hit::SendClipboard => button(
            Quick::Clipboard.label(),
            "Sends what you copied to the phone",
        )
        .off(paused),
        Hit::Wide if m.stopped => button("Restart Relay", "Starts Relay again"),
        Hit::Wide => button("Pair a phone", "Shows the code to scan with your phone").off(paused),
        Hit::Close => button("Close", "Closes this window; Relay keeps running")
            .keys("Esc")
            .icon_only(),
        Hit::OpenRelay => button("Open Relay", "Opens the main window"),
    }
}

/// Tells the hint what the pointer or the keyboard is on now.
fn sync_hint(hwnd: HWND) {
    let target = CURRENT.lock().ok().and_then(|g| {
        let st = g.as_ref().filter(|s| s.hwnd == hwnd.0 as isize)?;
        // The drop box covers the controls.
        if st.dragging {
            return None;
        }
        let h = if st.keys_hint { st.focus } else { st.hover }?;
        Some((h, desc(&st.model, h)))
    });
    crate::hint::over(
        hwnd,
        target.map(|(h, d)| (h.slot() as u64, rect_of(&layout(own_scale(hwnd)), h), d)),
    );
}

/// The screen reader's tree: the tiles, then the buttons that are in the window now.
fn tree(m: &Model) -> Vec<crate::a11y::Node> {
    let mut nodes = crate::a11y::flyout_tree(&tiles(m));
    let buttons = [
        Hit::CameraInfo,
        Hit::SendFiles,
        Hit::SendClipboard,
        Hit::Wide,
        Hit::OpenRelay,
        Hit::Close,
    ];
    for h in buttons.into_iter().filter(|&h| present(m, h)) {
        let d = desc(m, h);
        nodes.push(crate::a11y::Node {
            id: 100 + h.slot() as u32,
            name: d.name,
            role: d.role,
            rect: rectf(0.0, 0.0, 0.0, 0.0),
            toggled: None,
            expanded: None,
            selected: false,
            hint: d.off.map_or_else(|| d.hint.to_string(), str::to_owned),
            keys: d.keys,
            enabled: d.off.is_none(),
            text: false,
        });
    }
    nodes
}

/// The tree's ids: the tiles 1 to 6 in order, the other buttons 100 and their slot.
fn hit_of(m: &Model, id: u32) -> Option<Hit> {
    let tile = (id as usize)
        .checked_sub(1)
        .and_then(|i| tiles(m).get(i).map(|t| Hit::Tile(t.kind)));
    tile.or_else(|| {
        [
            Hit::CameraInfo,
            Hit::SendFiles,
            Hit::SendClipboard,
            Hit::Wide,
            Hit::OpenRelay,
            Hit::Close,
        ]
        .into_iter()
        .find(|h| 100 + h.slot() as u32 == id && present(m, *h))
    })
}

fn id_of(m: &Model, h: Hit) -> Option<u32> {
    match h {
        Hit::Tile(k) => tiles(m)
            .iter()
            .position(|t| t.kind == k)
            .map(|i| i as u32 + 1),
        _ => Some(100 + h.slot() as u32),
    }
}

/// The tray window as a screen reader has it, with where each control is drawn.
struct Spoken {
    model: Model,
    s: f32,
    hwnd: isize,
}

impl Spoken {
    fn now(hwnd: HWND) -> Option<Spoken> {
        let g = CURRENT.lock().ok()?;
        let st = g.as_ref().filter(|s| s.hwnd == hwnd.0 as isize)?;
        Some(Spoken {
            model: st.model.clone(),
            s: own_scale(hwnd),
            hwnd: st.hwnd,
        })
    }
}

impl Tree for Spoken {
    fn nodes(&self) -> Vec<Node> {
        let l = layout(self.s);
        let mut nodes = tree(&self.model);
        for n in &mut nodes {
            if let Some(h) = hit_of(&self.model, n.id) {
                n.rect = fluent::from_rect(rect_of(&l, h));
            }
        }
        nodes
    }

    fn act(&self, id: u32) {
        if let Some(h) = hit_of(&self.model, id).filter(|&h| clickable(&self.model, h)) {
            activate(HWND(self.hwnd as *mut _), Some(h));
        }
    }
}

#[cfg(test)]
pub(crate) fn sample_nodes() -> Vec<Node> {
    Spoken {
        model: Model {
            peer: Some("Pixel 8".into()),
            ..Default::default()
        },
        s: 1.0,
        hwnd: 0,
    }
    .nodes()
}

/// Publishes the flyout's tree, with the control the keyboard is on.
fn publish_tree(hwnd: HWND) {
    let focus = CURRENT.lock().ok().and_then(|g| {
        let st = g.as_ref()?;
        id_of(&st.model, st.focus?)
    });
    if let Some(tree) = Spoken::now(hwnd) {
        crate::uia::refresh(hwnd, &tree, focus);
    }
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
            publish_tree(hwnd);
            sync_hint(hwnd);
            LRESULT(0)
        }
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
            let (w, h) = moved_size((wparam.0 & 0xffff) as u32);
            // Still fully on the work area at the new size.
            let (x, y) = match work_area(r.left + w / 2, r.top + h / 2) {
                Some(wa) => clamp_to(wa, r.left, r.top, w, h),
                None => (r.left, r.top),
            };
            // SAFETY: moves our own window to the (clamped) place.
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
            let mut target = None;
            if let Ok(mut g) = CURRENT.lock() {
                if let Some(st) = g.as_mut() {
                    let pressed = st.pressed.take();
                    // A dimmed tile ignores the click, and so does a release
                    // away from where the press started.
                    target =
                        release_target(pressed, hit_at(&layout(own_scale(hwnd)), &st.model, x, y))
                            .filter(|&h| clickable(&st.model, h));
                }
            }
            animate(hwnd);
            activate(hwnd, target);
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
                            run = st.focus.filter(|&h| clickable(&st.model, h))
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
                Some(h) => activate(hwnd, Some(h)),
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
        WM_DESTROY => {
            // Before anything else goes: Windows holds the target until it is revoked.
            crate::drop_target::revoke(hwnd);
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
            dragging: false,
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
    let raw = hwnd.0 as isize;
    // SAFETY: positioning and showing our own window on the UI thread.
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let last = LAST_POS.lock().ok().and_then(|p| *p);
        // Sized at the scale of the monitor it opens on (the tray icon's,
        // or where it was dragged), not the one Windows made it on.
        let anchor = last.map_or(pt, |(x, y)| POINT { x, y });
        let s = monitor_scale(anchor).map_or_else(
            || own_scale(hwnd),
            |d| match work_area(anchor.x, anchor.y) {
                Some(wa) => fluent::zoomed(
                    d,
                    fluent::text_scale(),
                    (W as f32, H as f32),
                    ((wa.right - wa.left) as f32, (wa.bottom - wa.top) as f32),
                ),
                None => d,
            },
        );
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
        let target = crate::drop_target::register(
            hwnd,
            Box::new(move |on| drag(HWND(raw as *mut _), on)),
            Box::new(move |files| dropped(HWND(raw as *mut _), files)),
        );
        if let Err(e) = target {
            act(Action::DropsOff(e.to_string()));
        }
        fluent::register_window(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        crate::frame_clock::request(hwnd);
    }
}

/// The window's size on a monitor of `dpi`, from its own logical size. The size in the rect Windows
/// suggests is no good here: it scales the window's current size, which `toggle` had already scaled for
/// the monitor it moves to.
fn moved_size(dpi: u32) -> (i32, i32) {
    let s = dpi.max(96) as f32 / 96.0;
    (px(s, W), px(s, H))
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
    #[test]
    fn high_contrast_uses_only_windows_colours() {
        let snap = super::Snapshot {
            relay: true,
            dragging: false,
            model: paired("Pixel 8"),
            focus: None,
            hover_t: [1.0; super::SLOTS],
            press_t: [0.0; super::SLOTS],
        };
        crate::d2d::assert_windows_colours(
            crate::look::SurfaceKind::Flyout,
            "tray-window",
            (super::W as u32, super::H as u32),
            |c, _| super::draw(c, &snap, 1.0),
        );
    }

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
    fn the_tray_window_keeps_one_margin_and_even_gaps() {
        for s in [1.0f32, 1.25, 1.5] {
            let l = layout(s);
            let near = |a: i32, b: i32| (a - px(s, b)).abs() <= 1;
            let (left, right) = (px(s, 16), px(s, W - 16));
            for r in [
                l.header,
                l.tiles[0],
                l.tiles[3],
                l.send_files,
                l.wide,
                l.status,
                l.drop,
            ] {
                assert_eq!(r.left, left, "{s}");
            }
            for r in [
                l.header,
                l.tiles[2],
                l.tiles[5],
                l.send_clipboard,
                l.wide,
                l.status,
                l.drop,
            ] {
                assert!((r.right - right).abs() <= 1, "{s}: {} vs {right}", r.right);
            }
            for t in l.tiles {
                assert!(near(t.right - t.left, TILE_W) && near(t.bottom - t.top, TILE_H));
            }
            for (above, below) in [
                (l.header.bottom, l.tiles[0].top),
                (l.tiles[3].bottom, l.send_files.top),
                (l.send_files.bottom, l.status.top),
            ] {
                assert!(near(below - above, 12), "{s}: {}", below - above);
            }
            assert!(near(l.tiles[3].top - l.tiles[0].bottom, 8), "{s}");
            assert!(near(l.tiles[1].left - l.tiles[0].right, 8), "{s}");
            assert!(near(l.send_clipboard.left - l.send_files.right, 8), "{s}");
            // The header's words and buttons stand the same 12 inside its card.
            assert!(near(l.words.left - l.header.left, 12), "{s}");
            assert!(near(l.header.right - l.close.right, 12), "{s}");
            assert!(near(l.close.top - l.header.top, 12), "{s}");
            assert!(near(px(s, H) - l.status.bottom, 16), "{s}");
        }
    }

    fn overlaps(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn flyout_has_open_relay_and_header() {
        for s in [1.0, 1.5, 2.0] {
            let l = layout(s);
            let (words, o) = (l.words, l.open_relay);
            assert!(words.right > words.left && o.right > o.left);
            for r in [words, l.close] {
                assert!(!overlaps(&o, &r), "{r:?} at {s}");
            }
            for t in l.tiles.iter().chain([&l.send_files, &l.status]) {
                assert!(!overlaps(&o, t) && !overlaps(&words, t), "{t:?} at {s}");
            }
            // The button is a hit; the words stay a drag area.
            let m = paired("Pixel 8");
            let (x, y) = ((o.left + o.right) / 2, (o.top + o.bottom) / 2);
            assert!(matches!(hit_at(&l, &m, x, y), Some(Hit::OpenRelay)));
            let (x, y) = (words.left + px(s, 4), (words.top + words.bottom) / 2);
            assert!(
                hit_at(&l, &m, x, y).is_none(),
                "header text drags the window"
            );
        }
    }

    /// A click goes through the window procedure and acts. On its own thread, so a lock taken twice
    /// fails the test instead of hanging the run.
    #[cfg(windows)]
    #[test]
    fn a_click_on_a_tile_acts() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let hwnd = crate::d2d::test_window();
            let acted = tx.clone();
            *CURRENT.lock().expect("state") = Some(State {
                hwnd: hwnd.0 as isize,
                model: paired("Pixel 8"),
                hover: None,
                pressed: None,
                dragging: false,
                focus: None,
                keys_hint: false,
                pointer: (-1, -1),
                tracking: false,
                hover_t: [0.0; SLOTS],
                press_t: [0.0; SLOTS],
                animating: false,
                last_tick: Instant::now(),
                slide: None,
                on_action: Box::new(move |a| {
                    let _ = acted.send(a);
                }),
            });
            let l = layout(own_scale(hwnd));
            let r = l.tiles[tile_index(TileKind::Clipboard)];
            let at = LPARAM((((r.top + 4) as isize) << 16) | (r.left + 4) as isize);
            wndproc(hwnd, WM_LBUTTONDOWN, WPARAM(0), at);
            wndproc(hwnd, WM_LBUTTONUP, WPARAM(0), at);
            *CURRENT.lock().expect("state") = None;
            // SAFETY: our own test window, made above on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(Action::ToggleClipboard)
        );
    }

    #[test]
    fn every_hit_has_its_own_slot() {
        let hits = [
            Hit::Tile(TileKind::Screen),
            Hit::Tile(TileKind::Control),
            Hit::Tile(TileKind::Camera),
            Hit::Tile(TileKind::Audio),
            Hit::Tile(TileKind::PcAudio),
            Hit::Tile(TileKind::Clipboard),
            Hit::CameraInfo,
            Hit::SendFiles,
            Hit::SendClipboard,
            Hit::Wide,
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
        let l = layout(1.5);
        let m = paired("Pixel 8");
        let cam = l.tiles[tile_index(TileKind::Camera)];
        assert!(matches!(
            hit_at(&l, &m, cam.left + 2, cam.bottom - 2),
            Some(Hit::Tile(TileKind::Camera))
        ));
        let ci = l.camera_info;
        assert!(matches!(
            hit_at(&l, &m, ci.left + 2, ci.top + 2),
            Some(Hit::CameraInfo)
        ));
        assert!(hit_at(&l, &m, 1, 1).is_none());
    }

    #[test]
    fn the_drop_box_shows_only_while_files_are_dragged() {
        for s in [1.0, 1.5] {
            let l = layout(s);
            assert!(drop_box(&l, false).is_none(), "nothing is dragged");
            let b = drop_box(&l, true).expect("files over the window");
            // It fills the window between the margins.
            assert_eq!((b.left, b.top), (px(s, 16), px(s, 16)));
            assert_eq!((b.right, b.bottom), (px(s, W - 16), px(s, H - 16)));
        }
        assert_eq!(drop_label(&paired("Pixel 8")), "Drop to send to Pixel 8");
    }

    #[test]
    fn the_size_is_scaled_once_on_another_monitor() {
        assert_eq!(moved_size(192), (2 * W, 2 * H));
        assert_eq!(moved_size(96), (W, H));
    }

    #[test]
    fn with_no_phone_or_relay_stopped_one_button_takes_the_place_of_the_sends() {
        let none = Model::default();
        assert_eq!(wide(&none), Some("Pair a phone"));
        assert!(clickable(&none, Hit::Wide) && !present(&none, Hit::SendFiles));
        let stopped = Model {
            stopped: true,
            ..paired("Pixel 8")
        };
        assert_eq!(wide(&stopped), Some("Restart Relay"));
        assert!(clickable(&stopped, Hit::Wide), "the one thing left to do");
        assert!(!clickable(&stopped, Hit::Tile(TileKind::Screen)));
        let m = paired("Pixel 8");
        assert!(clickable(&m, Hit::SendFiles) && clickable(&m, Hit::SendClipboard));
        assert!(!present(&m, Hit::Wide));
        let paused = Model { paused: true, ..m };
        assert!(!clickable(&paused, Hit::SendFiles));
        assert_eq!(
            desc(&paused, Hit::SendFiles).off,
            Some("Resume Relay first")
        );
    }

    #[test]
    fn the_screen_reader_hears_every_button() {
        let names: Vec<String> = tree(&paired("Pixel 8"))
            .into_iter()
            .map(|n| n.name)
            .collect();
        for n in [
            "Send files",
            "Send clipboard",
            "Open Relay",
            "Close",
            "PC audio",
        ] {
            assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn flyout_draws_into_a_hidden_window_with_and_without_a_phone() {
        use crate::pages::home::Path;
        let hwnd = crate::d2d::test_window();
        let mut surface = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::Flyout)
            .expect("surface");
        let card = PhoneCard {
            name: "Galaxy".into(),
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
                dragging: false,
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
    /// Every control of the tray window hovered and focused: `flyout-every-*.png`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_every_flyout_control() {
        let model = paired("Pixel 8");
        for (i, hit) in tab_order(&model).into_iter().enumerate() {
            for (state, focused) in [("hover", false), ("focus", true)] {
                crate::d2d::write_review(
                    crate::look::SurfaceKind::Flyout,
                    &format!("flyout-every-{i}-{state}"),
                    |s| (px(s, W) as u32, px(s, H) as u32),
                    |c, _, shot| {
                        let mut hover_t = [0.0; SLOTS];
                        if !focused {
                            hover_t[hit.slot()] = 1.0;
                        }
                        let snap = Snapshot {
                            relay: shot.look == crate::look::Look::Relay,
                            dragging: false,
                            model: model.clone(),
                            focus: focused.then_some(hit),
                            hover_t,
                            press_t: [0.0; SLOTS],
                        };
                        draw(c, &snap, 1.0);
                    },
                );
            }
        }
    }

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
            last: "Received IMG_2041.jpg".into(),
            ..Default::default()
        };
        use crate::audio_state::Phase;
        let long = "holiday-in-the-mountains-second-day-0042.jpeg";
        let mut changed = model.clone();
        if let Some(card) = changed.phone.as_mut() {
            card.name = "Pixel 8 Pro on the kitchen table".into();
            card.changed = true;
        }
        let scenes = [
            ("flyout", model.clone(), false),
            ("flyout-reinstalled", changed, false),
            (
                "flyout-running",
                Model {
                    screen_on: true,
                    camera_on: true,
                    camera_fps: 30,
                    control_on: true,
                    audio: [Phase::Running; 2],
                    ..model.clone()
                },
                false,
            ),
            ("flyout-no-phone", Model::default(), false),
            (
                "flyout-paused",
                Model {
                    paused: true,
                    ..model.clone()
                },
                false,
            ),
            (
                "flyout-stopped",
                Model {
                    stopped: true,
                    ..model.clone()
                },
                false,
            ),
            ("flyout-drag", model.clone(), true),
            (
                "flyout-long",
                Model {
                    last: format!("Sent {long} to Pixel 8"),
                    last_file: Some(long.into()),
                    ..model.clone()
                },
                false,
            ),
        ];
        for (stem, model, dragging) in scenes {
            crate::d2d::write_review(
                crate::look::SurfaceKind::Flyout,
                stem,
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
                        dragging,
                        model: model.clone(),
                        focus: None,
                        hover_t: [0.0; SLOTS],
                        press_t: [0.0; SLOTS],
                    };
                    // The pictures have no backdrop, so the window's own ground stands in for it.
                    let area = rectf(0.0, 0.0, W as f32 * c.s, H as f32 * c.s);
                    round_rect(c, &area, Some((c.p.bg, 1.0)), None, 0.0, false);
                    draw(c, &snap, card_alpha(shot.look, sys));
                },
            );
        }
    }

    #[test]
    fn a_tiles_icon_and_label_share_the_tiles_centre() {
        for s in [1.0, 1.25, 1.5] {
            let r = from_rect(layout(s).tiles[0]);
            let (icon, label) = tile_content(r, s);
            let cx = (r.left + r.right) / 2.0;
            for part in [icon, label] {
                assert!(((part.left + part.right) / 2.0 - cx).abs() <= 0.5, "{s}");
            }
            assert!(label.top >= icon.bottom && label.bottom <= r.bottom, "{s}");
            assert!(((icon.top - r.top) - (r.bottom - label.bottom)).abs() <= 0.5);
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
            "Stop phone audio",
            "Stop PC audio",
            "Stop control",
            "Camera on",
            "Cancel start",
            "Screen",
            "Phone audio",
            "Reconnecting\u{2026}",
            "Clipboard",
            "Some phones",
            "No phone",
            "PC audio",
            "Control",
        ];
        for s in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let l = layout(s);
            let shot = Shot {
                look: Look::Relay,
                dark: false,
                high_contrast: false,
                s,
            };
            for t in &l.tiles {
                let (_, label) = tile_content(from_rect(*t), s);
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

    #[cfg(windows)]
    #[test]
    fn the_reinstalled_phone_warning_shows_whole() {
        use crate::{
            d2d::{render_surface, Shot},
            look::{Look, SurfaceKind},
        };
        let whole = crate::settings_rows::device_note("18CF-F6D8", true);
        assert!(whole.starts_with(CHANGED), "{whole}");
        for s in [1.0, 1.25, 1.5, 2.0] {
            let l = layout(s);
            let shot = Shot {
                look: Look::Relay,
                dark: false,
                high_contrast: false,
                s,
            };
            render_surface(SurfaceKind::Flyout, shot, 8, 8, |c, _| {
                for (text, r) in [(CHANGED, l.words), (whole.as_str(), l.status)] {
                    let w = fluent::text_width(c, Font::Caption, text);
                    assert!(w <= (r.right - r.left) as f32, "{text:?} is {w} px at {s}");
                }
            });
        }
    }

    /// The camera tile's chevron stays clear of the centred icon.
    #[test]
    fn the_camera_chevron_does_not_touch_the_centred_icon() {
        let s = 1.0;
        let l = layout(s);
        let cam = from_rect(l.tiles[tile_index(TileKind::Camera)]);
        let (icon, _) = tile_content(cam, s);
        let ci = from_rect(l.camera_info);
        assert!(icon.right < ci.left, "{} vs {}", icon.right, ci.left);
    }

    #[test]
    fn tab_visits_what_takes_clicks_and_wraps() {
        let m = paired("Pixel 8");
        let order = tab_order(&m);
        assert_eq!(order.first(), Some(&Hit::Tile(TileKind::Screen)));
        assert_eq!(order.last(), Some(&Hit::Close));
        let after_last = tab_from(&order, order.last().copied(), false);
        assert_eq!(after_last, order.first().copied(), "wraps");
        assert_eq!(
            tab_from(&order, order.first().copied(), true),
            order.last().copied()
        );
        // Paused: no tile or send takes clicks, so Tab skips them.
        let paused = Model { paused: true, ..m };
        let order = tab_order(&paused);
        assert!(order
            .iter()
            .all(|h| !matches!(h, Hit::Tile(_) | Hit::SendFiles | Hit::SendClipboard)));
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
            let l = layout(1.0);
            for dark in [false, true] {
                let mut picture =
                    |focus: Option<Hit>, hover_t: [f32; SLOTS], press_t: [f32; SLOTS]| {
                        let p = fluent::palette_for(look, dark);
                        let snap = Snapshot {
                            relay,
                            dragging: false,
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
    fn unpairing_while_open_dims_the_tiles_and_offers_pairing() {
        let mut m = paired("Galaxy");
        assert!(clickable(&m, Hit::SendFiles));
        assert!(drop_label(&m).contains("Galaxy"));
        assert!(apply(&mut m, Model::default()));
        assert!(!clickable(&m, Hit::SendFiles));
        assert!(!clickable(&m, Hit::Tile(TileKind::Screen)));
        assert!(clickable(&m, Hit::Wide));
        assert_eq!(drop_label(&m), "Pair a phone to send files");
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
        assert_eq!(wide(&m), Some("Restart Relay"));
        assert!(clickable(&m, Hit::Wide), "the one thing left to do");
        assert!(header_words(&Model::default()).is_none_or(|w| w.0 == "No phone paired"));
    }

    #[test]
    fn pairing_while_open_enables_the_tiles_and_sends() {
        let mut m = Model::default();
        assert!(!clickable(&m, Hit::Tile(TileKind::Screen)));
        assert!(apply(&mut m, paired("Pixel 8")));
        assert!(clickable(&m, Hit::SendFiles));
        assert!(clickable(&m, Hit::Tile(TileKind::Screen)));
        assert!(drop_label(&m).contains("Pixel 8"));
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
                Hit::CameraInfo,
                Hit::SendFiles,
                Hit::SendClipboard,
                Hit::Wide,
                Hit::Close,
                Hit::OpenRelay,
            ]
            .into_iter()
            .filter(|&h| present(&m, h));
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

#[cfg(test)]
mod offline_tests {
    /// basics: the tray window, offline. Its header is `home::status_text`.
    #[test]
    fn the_tray_window_says_when_the_phone_is_not_connected() {
        let card = crate::pages::home::PhoneCard {
            name: "Galaxy".into(),
            fingerprint: "abcd 1234".into(),
            connected: false,
            last_seen: None,
            path: Default::default(),
            changed: false,
            link: Some(pb_transport::presence::Link::CantReach),
            here: false,
            own_vpn: false,
            id: None,
            battery: None,
        };
        let said = crate::pages::home::status_text(&card, 0, false);
        assert!(said.starts_with("Not connected"), "{said}");
    }
}
