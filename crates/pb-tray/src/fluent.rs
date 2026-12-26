//! Small Fluent (Windows 11) drawing kit shared by the tray windows: theme,
//! token palette, fonts, Segoe Fluent Icons glyphs, toggles and buttons, DWM
//! window frame. Every window draws through a Direct2D `Canvas` (`paint_with`).
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        atomic::{AtomicU8, Ordering},
        Mutex,
    },
};

use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_LAYER_PARAMETERS1};
use windows::{
    core::{w, Interface, PCWSTR},
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct2D::{
                Common::D2D_RECT_F, ID2D1DeviceContext, ID2D1Factory, ID2D1StrokeStyle,
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_CUSTOM,
                D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                D2D1_LINE_JOIN_MITER, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
                D2D1_TEXT_ANTIALIAS_MODE_DEFAULT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            },
            DirectWrite::{
                IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout1,
                DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
                DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT,
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
                DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
            },
            Dwm::{
                DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
                DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
                DWM_SYSTEMBACKDROP_TYPE,
            },
            Gdi::{BeginPaint, EndPaint, PAINTSTRUCT},
        },
        System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{GetClientRect, LoadCursorW, SetCursor, IDC_ARROW, IDC_HAND},
        },
    },
};

use crate::{
    d2d::{self, color, Surface},
    tokens::{self, ty},
};

/// Segoe Fluent Icons code points used across the tray UI.
pub mod glyph {
    pub const SEND: char = '\u{E724}';
    pub const DOWNLOAD: char = '\u{E896}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const TRANSFERS: char = '\u{E8AB}';
    pub const MESSAGE: char = '\u{E8BD}';
    pub const MORE: char = '\u{E712}';
    pub const RENAME: char = '\u{E70F}';
    pub const CLOCK: char = '\u{E121}';
    pub const SETTINGS: char = '\u{E713}';
    pub const POWER: char = '\u{E7E8}';
    pub const PHONE: char = '\u{E8EA}';
    pub const CLIPBOARD: char = '\u{E77F}';
    pub const ADD: char = '\u{E710}';
    pub const CLOSE: char = '\u{E711}';
    pub const UPLOAD: char = '\u{E898}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const SEARCH: char = '\u{E721}';
    pub const CHECK: char = '\u{E73E}';
}

/// 0 = follow Windows, 1 = light, 2 = dark (from settings).
static THEME: AtomicU8 = AtomicU8::new(0);

pub fn set_theme(mode: u8) {
    THEME.store(mode.min(2), Ordering::Relaxed);
    refresh_sys();
}

/// 0 = native glass (Mica, Acrylic), 1 = Relay glass (from settings).
static LOOK: AtomicU8 = AtomicU8::new(0);

pub fn set_look(look: u8) {
    LOOK.store(look.min(1), Ordering::Relaxed);
    refresh_sys();
}

/// The glass look the user chose.
pub fn look() -> crate::look::Look {
    if LOOK.load(Ordering::Relaxed) == 1 {
        crate::look::Look::Relay
    } else {
        crate::look::Look::Native
    }
}

/// One DWORD from the user's Themes\Personalize key, if it is set.
fn personalize(name: PCWSTR) -> Option<u32> {
    let mut v: u32 = 0;
    let mut size = 4u32;
    // SAFETY: reads one DWORD into `v`; failure leaves it unused.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

fn windows_dark() -> bool {
    personalize(w!("AppsUseLightTheme")) == Some(0)
}

/// Windows "Transparency effects" (on unless explicitly turned off).
pub fn transparency_on() -> bool {
    personalize(w!("EnableTransparency")) != Some(0)
}

pub fn dark() -> bool {
    match THEME.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => windows_dark(),
    }
}

/// Theme colours as 0xRRGGBB, from the design tokens (or the system colours in high contrast).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u32,
    pub card: u32,
    /// Hover fill: the text colour at 0.06 over `card` (COMPONENTS C6.2).
    pub hover: u32,
    /// A divider.
    pub stroke: u32,
    /// The boundary of a control (3:1 against its surface).
    #[allow(dead_code)]
    pub outline_strong: u32,
    pub text: u32,
    pub text2: u32,
    /// The fill of a button that is not the accent one.
    pub control: u32,
    /// The one accent: selection, the primary button, the focus ring.
    pub primary: u32,
    pub on_primary: u32,
    pub danger: u32,
    // Used from the widgets and the main window (Tasks 4 on).
    #[allow(dead_code)]
    pub success: u32,
    #[allow(dead_code)]
    pub warning: u32,
    /// The amber status colour: always drawn with an icon and words.
    #[allow(dead_code)]
    pub attention: u32,
    /// Relay's frost: panes (`card` fills) are translucent over the window's light, in the dark or the light
    /// theme. None: solid (Native, high contrast, transparency off).
    pub frost: Option<bool>,
    /// Relay's own look (solid or frosted). Native and high contrast keep their own control colours.
    pub relay: bool,
    /// A high-contrast theme: Windows' colours only, opaque. A see-through fill becomes an outline.
    pub hc: bool,
}

// GetSysColor indices (winuser.h).
pub(crate) const SYS_WINDOW: i32 = 5;
pub(crate) const SYS_WINDOWTEXT: i32 = 8;
pub(crate) const SYS_BTNFACE: i32 = 15;
pub(crate) const SYS_HIGHLIGHT: i32 = 13;
pub(crate) const SYS_HIGHLIGHTTEXT: i32 = 14;
pub(crate) const SYS_GRAYTEXT: i32 = 17;

/// The high-contrast palette: only the system's own colours, so the user's theme decides. `get` returns a
/// COLORREF (0x00BBGGRR) for a `GetSysColor` index. Boundaries are the text colour and status colours are
/// the text colour too (words and icons carry the meaning).
pub fn hc_palette(get: impl Fn(i32) -> u32) -> Palette {
    let rgb = |i: i32| colorref(get(i));
    Palette {
        bg: rgb(SYS_WINDOW),
        card: rgb(SYS_WINDOW),
        hover: rgb(SYS_BTNFACE),
        stroke: rgb(SYS_WINDOWTEXT),
        outline_strong: rgb(SYS_WINDOWTEXT),
        text: rgb(SYS_WINDOWTEXT),
        text2: rgb(SYS_GRAYTEXT),
        control: rgb(SYS_WINDOW),
        primary: rgb(SYS_HIGHLIGHT),
        on_primary: rgb(SYS_HIGHLIGHTTEXT),
        danger: rgb(SYS_WINDOWTEXT),
        success: rgb(SYS_WINDOWTEXT),
        warning: rgb(SYS_WINDOWTEXT),
        attention: rgb(SYS_WINDOWTEXT),
        frost: None,
        relay: false,
        hc: true,
    }
}

pub fn palette() -> Palette {
    if high_contrast() {
        use windows::Win32::Graphics::Gdi::{GetSysColor, SYS_COLOR_INDEX};
        // SAFETY: GetSysColor reads a system colour; any index is accepted.
        return hc_palette(|i| unsafe { GetSysColor(SYS_COLOR_INDEX(i)) });
    }
    let mut p = palette_for(look(), dark());
    if crate::frost::lit(look(), false) && sys_cached().transparency_on {
        p.frost = Some(dark());
    }
    p
}

/// `over` laid on `base` at `alpha` (0xRRGGBB, straight per channel).
pub fn mix(base: u32, over: u32, alpha: f32) -> u32 {
    let ch = |c: u32, sh: u32| ((c >> sh) & 0xFF) as f32;
    let one = |sh: u32| {
        let v = ch(base, sh) + (ch(over, sh) - ch(base, sh)) * alpha;
        (v.round().clamp(0.0, 255.0) as u32) << sh
    };
    one(16) | one(8) | one(0)
}

impl Palette {
    /// The fill of something held down: a step past hover, which shows in light and dark. (The divider colour,
    /// used before, is the same as the hover in Relay's dark.)
    pub fn held(&self) -> u32 {
        if self.hc {
            return self.hover;
        }
        mix(self.hover, self.text, 0.10)
    }
}

/// COMPONENTS C6.2: hover is the text colour at this alpha over the control's fill.
pub const HOVER_ALPHA: f32 = 0.06;

/// The token palette for a look and light or dark, whatever the system and the settings say (also what tests
/// use, so they never touch the global theme).
pub fn palette_for(look: crate::look::Look, dark: bool) -> Palette {
    use crate::look::Look;
    let t = match (look, dark) {
        (Look::Native, false) => &tokens::LIGHT,
        (Look::Native, true) => &tokens::DARK,
        (Look::Relay, false) => &tokens::RELAY_LIGHT_COLORS,
        (Look::Relay, true) => &tokens::RELAY_DARK_COLORS,
    };
    let hover = mix(t.surface_variant, t.text, HOVER_ALPHA);
    let relay = look == Look::Relay;
    Palette {
        bg: t.surface,
        card: t.surface_variant,
        hover,
        stroke: t.outline,
        outline_strong: t.outline_strong,
        text: t.text,
        text2: t.text_muted,
        control: if relay {
            crate::frost::control_fill(dark)
        } else {
            t.surface_variant
        },
        primary: t.primary,
        on_primary: t.on_primary,
        // Relay writes them on glass, where they need the darker tones made for words.
        danger: if relay { t.danger_text } else { t.danger },
        success: if relay { t.success_text } else { t.success },
        warning: if relay { t.warning_text } else { t.warning },
        attention: if relay { t.warning_text } else { t.attention },
        frost: None,
        relay,
        hc: false,
    }
}

impl Palette {
    /// The words and icons of a control that is off now. Relay's muted text is nearly as dark as its text, so there it
    /// is lighter still; it keeps 4.5:1 on a card.
    pub fn off(&self) -> u32 {
        if self.relay {
            mix(self.card, self.text2, 0.7)
        } else {
            self.text2
        }
    }
}

/// Windows "Show animations" aside, this is the system's high-contrast switch (a High contrast theme).
pub fn high_contrast() -> bool {
    use windows::Win32::UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        },
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: SPI_GETHIGHCONTRAST fills the HIGHCONTRASTW whose size is in `cbSize`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(std::ptr::addr_of_mut!(hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && (hc.dwFlags.0 & HCF_HIGHCONTRASTON.0) != 0
}

/// System backdrops (Mica, Acrylic) need Windows 11 22H2 (build 22621) and a local session; over Remote
/// Desktop the surfaces are drawn solid.
pub fn backdrop_supported(build: u32, remote_session: bool) -> bool {
    build >= 22621 && !remote_session
}

/// The Windows build number ("CurrentBuildNumber"), or 0 when it cannot be read.
pub(crate) fn os_build() -> u32 {
    let mut buf = [0u16; 16];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: reads one registry string into `buf`; `size` is its size in bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return 0;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim()
        .parse()
        .unwrap_or(0)
}

pub(crate) fn remote_session() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

static SYS: Mutex<Option<crate::look::SysState>> = Mutex::new(None);

/// The system state as of the last change notification (and the first use): painting asks for it every
/// frame, so it must not read the registry each time.
pub fn sys_cached() -> crate::look::SysState {
    let Ok(mut g) = SYS.lock() else {
        return sys_state();
    };
    *g.get_or_insert_with(sys_state)
}

/// Re-reads the system state (theme, transparency, high contrast, animations, backdrop support).
pub fn refresh_sys() {
    let s = sys_state();
    if let Ok(mut g) = SYS.lock() {
        *g = Some(s);
    }
}

/// Everything the material rules need to know about the system right now.
pub fn sys_state() -> crate::look::SysState {
    crate::look::SysState {
        dark: dark(),
        transparency_on: transparency_on(),
        high_contrast: high_contrast(),
        animations_on: !reduced_motion(),
        dwm_backdrop_ok: backdrop_supported(os_build(), remote_session()),
    }
}

/// 0xRRGGBB to a GDI COLORREF value (0x00BBGGRR), for the native EDIT
/// control's colours.
pub fn colorref(rgb: u32) -> u32 {
    (rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16) & 0xff
}

/// Gap between groups and the window margin, in logical px.
pub const GROUP_GAP: i32 = 16;
/// Padding inside a row, in logical px.
pub const ROW_PAD: i32 = 12;

/// The monitor's scaling alone: what window frames and smallest sizes are measured in.
pub fn dpi_scale(hwnd: HWND) -> f32 {
    // SAFETY: plain query on our window.
    (unsafe { GetDpiForWindow(hwnd) }.max(96)) as f32 / 96.0
}

/// What a window lays itself out with: the monitor's scaling times Windows' text size, so words, rows and buttons
/// grow together.
pub fn scale(hwnd: HWND) -> f32 {
    dpi_scale(hwnd) * text_scale()
}

/// `dpi` grown by the text size `text`, as far as `room` pixels still hold a window of `needs` logical px, and never
/// less than `dpi`.
// shortcut: a window with no room keeps smaller text; the pages need narrow layouts before it can grow there.
pub fn zoomed(dpi: f32, text: f32, needs: (f32, f32), room: (f32, f32)) -> f32 {
    (dpi * text)
        .min(room.0 / needs.0)
        .min(room.1 / needs.1)
        .max(dpi)
}

/// `scale` for a window of a fixed size `needs`, which must stay on its monitor's work area.
pub fn scale_on_screen(hwnd: HWND, needs: (i32, i32)) -> f32 {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries; `mi` carries its size.
    let known = unsafe {
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
    };
    if !known {
        return dpi_scale(hwnd);
    }
    let work = mi.rcWork;
    zoomed(
        dpi_scale(hwnd),
        text_scale(),
        (needs.0 as f32, needs.1 as f32),
        (
            (work.right - work.left) as f32,
            (work.bottom - work.top) as f32,
        ),
    )
}

/// Windows' text size, 1.0 to 2.25 (bits of an `f32`). 1.0 until `watch_text_scale`, so tests never see this PC's.
static TEXT_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub fn text_scale() -> f32 {
    f32::from_bits(TEXT_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// Reads Windows' text size and keeps reading it; `changed` is called, on another thread, after each change. The
/// returned object must be kept for the changes to arrive.
pub fn watch_text_scale(
    changed: impl Fn() + Send + 'static,
) -> windows::core::Result<windows::UI::ViewManagement::UISettings> {
    use windows::UI::ViewManagement::UISettings;
    fn read(s: &UISettings) {
        if let Ok(t) = s.TextScaleFactor() {
            let t = (t as f32).clamp(1.0, 2.25);
            TEXT_SCALE.store(t.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
    }
    let settings = UISettings::new()?;
    read(&settings);
    settings.TextScaleFactorChanged(&windows::Foundation::TypedEventHandler::new(
        move |s: windows::core::Ref<'_, UISettings>, _| {
            if let Some(s) = s.as_ref() {
                read(s);
                changed();
            }
            Ok(())
        },
    ))?;
    Ok(settings)
}

pub fn px(s: f32, v: i32) -> i32 {
    (v as f32 * s).round() as i32
}

pub fn inside(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

// ---------------------------------------------------------------------------
// Direct2D canvas
// ---------------------------------------------------------------------------

/// A rectangle in pixels (Direct2D draws at 96 DPI, so DIPs are pixels).
pub type RectF = D2D_RECT_F;

pub fn rectf(left: f32, top: f32, right: f32, bottom: f32) -> RectF {
    RectF {
        left,
        top,
        right,
        bottom,
    }
}

/// A pixel-snapped GDI-style `RECT` (as the pure layouts make) as a `RectF`.
pub fn from_rect(r: RECT) -> RectF {
    rectf(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
}

/// One paint pass: the window's device context, its DPI scale and the
/// palette of the current theme.
pub struct Canvas<'a> {
    pub dc: &'a ID2D1DeviceContext,
    pub s: f32,
    pub p: Palette,
}

impl Canvas<'_> {
    /// Logical px to pixels at this canvas's scale.
    #[allow(dead_code)] // used by the widgets (pages use them from Task 8 on)
    pub fn px(&self, v: f32) -> f32 {
        v * self.s
    }
}

/// Type ramp of the tray UI, sizes from the tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)] // the main window and widgets use the rest (Tasks 4 on)
pub enum Font {
    Caption,
    Body,
    BodyStrong,
    Subtitle,
    Title,
    Display,
    Icon,
    /// 20 px glyphs: empty states and the nav rail.
    IconLarge,
    /// 10 px glyphs: the caption buttons (the size Windows draws them at).
    IconSmall,
    /// 32 px monospaced: the pairing code in its dialog card.
    Code,
}

impl Font {
    /// Face, size in logical px and weight.
    fn spec(self) -> (PCWSTR, f32, i32) {
        let text = w!("Segoe UI Variable Text");
        let display = w!("Segoe UI Variable Display");
        match self {
            Font::Caption => (text, ty::CAPTION, 400),
            Font::Body => (text, ty::BODY, 400),
            Font::BodyStrong => (text, ty::BODY, 600),
            Font::Subtitle => (text, ty::SUBTITLE, 600),
            Font::Title => (display, ty::TITLE, 600),
            Font::Display => (display, ty::DISPLAY, 600),
            Font::Icon => (w!("Segoe Fluent Icons"), 16.0, 400),
            Font::IconLarge => (w!("Segoe Fluent Icons"), 20.0, 400),
            Font::IconSmall => (w!("Segoe Fluent Icons"), 10.0, 400),
            Font::Code => (w!("Consolas"), 32.0, 600),
        }
    }
}

/// Horizontal placement of a line of text; it is always centred vertically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)] // Right is used by the widgets (pages use them from Task 8 on)
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn dwrite(self) -> DWRITE_TEXT_ALIGNMENT {
        match self {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        }
    }
}

type FormatKey = (Font, u32, Align);

thread_local! {
    /// Text formats per (font, scale, alignment). DirectWrite formats are
    /// device independent, so they survive device loss.
    static FORMATS: RefCell<HashMap<FormatKey, IDWriteTextFormat>> =
        RefCell::new(HashMap::new());
    /// The dashed outline style per scale.
    static DASHES: RefCell<HashMap<u32, ID2D1StrokeStyle>> = RefCell::new(HashMap::new());
    /// Word-wrapping, top-aligned formats per (font, scale).
    static WRAPPED: RefCell<HashMap<FormatKey, IDWriteTextFormat>> =
        RefCell::new(HashMap::new());
}

/// A single-line format: no wrapping, ellipsis trimming, centred vertically.
fn make_format(font: Font, s: f32, align: Align) -> windows::core::Result<IDWriteTextFormat> {
    let (face, size, weight) = font.spec();
    let (_, dwrite) = d2d::factories();
    // SAFETY: DirectWrite calls on objects owned here; the trimming sign is
    // kept alive by the format it is set on.
    unsafe {
        let f = dwrite.CreateTextFormat(
            face,
            None::<&IDWriteFontCollection>,
            DWRITE_FONT_WEIGHT(weight),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size * s,
            w!(""),
        )?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetTextAlignment(align.dwrite())?;
        let sign = dwrite.CreateEllipsisTrimmingSign(&f)?;
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        f.SetTrimming(&trim, &sign)?;
        Ok(f)
    }
}

fn format(font: Font, s: f32, align: Align) -> Option<IDWriteTextFormat> {
    let key = (font, s.to_bits(), align);
    FORMATS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(f) = m.get(&key) {
            return Some(f.clone());
        }
        let f = make_format(font, s, align).ok()?;
        m.insert(key, f.clone());
        Some(f)
    })
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// What a test sees of a frame: where each string's ink landed and whether it was cut, and where the cards are.
#[cfg(test)]
pub(crate) mod seen {
    use super::RectF;
    #[derive(Clone, Debug)]
    pub enum Ink {
        Text {
            r: RectF,
            s: String,
            cut: bool,
        },
        Card(RectF),
        /// The outer edge of a focus ring.
        Ring(RectF),
    }
    thread_local!(pub static SEEN: std::cell::RefCell<Option<Vec<Ink>>> = const { std::cell::RefCell::new(None) });
    thread_local!(pub static CLIPS: std::cell::RefCell<Vec<RectF>> = const { std::cell::RefCell::new(Vec::new()) });
    pub fn push(mut i: Ink) {
        if let Ink::Text { r, .. } = &mut i {
            for c in CLIPS.with(|c| c.borrow().clone()) {
                (r.left, r.right) = (r.left.max(c.left), r.right.min(c.right));
                (r.top, r.bottom) = (r.top.max(c.top), r.bottom.min(c.bottom));
            }
            if r.right <= r.left || r.bottom <= r.top {
                return;
            }
        }
        SEEN.with(|s| {
            if let Some(v) = s.borrow_mut().as_mut() {
                v.push(i);
            }
        });
    }
    /// Records what `draw` puts down.
    pub fn record(draw: impl FnOnce()) -> Vec<Ink> {
        SEEN.with(|s| *s.borrow_mut() = Some(Vec::new()));
        draw();
        SEEN.with(|s| s.borrow_mut().take()).unwrap_or_default()
    }
}

#[cfg(test)]
fn saw_text(c: &Canvas, font: Font, s: &str, r: RectF, align: Align) {
    let Some(f) = format(font, c.s, align) else {
        return;
    };
    let (_, dwrite) = d2d::factories();
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: a text layout made and measured here.
    let over = unsafe {
        dwrite
            .CreateTextLayout(&utf16(s), &f, w, h)
            .and_then(|l| l.GetOverhangMetrics())
    };
    let Ok(o) = over else { return };
    let ink = rectf(
        (r.left - o.left).max(r.left),
        r.top - o.top,
        (r.right + o.right).min(r.right),
        r.bottom + o.bottom,
    );
    seen::push(seen::Ink::Text {
        r: ink,
        s: s.to_owned(),
        cut: text_width(c, font, s) > w + 0.5,
    });
}

/// One line of `s` in `r`, centred vertically, cut with "…" if it does not fit.
pub fn text(c: &Canvas, font: Font, s: &str, r: RectF, rgb: u32, align: Align) {
    if s.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let Some(f) = format(font, c.s, align) else {
        return;
    };
    #[cfg(test)]
    saw_text(c, font, s, r, align);
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) else {
            return;
        };
        // Colour fonts so emoji draw in colour; clipped to the box.
        c.dc.DrawText(
            &utf16(s),
            &f,
            &r,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

/// A text layout of `s` in `font` (box `w` by `h`) with tabular figures: every digit takes one width.
fn figures_layout(
    font: Font,
    s: f32,
    t: &str,
    align: Align,
    w: f32,
    h: f32,
) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout> {
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    };
    let f = format(font, s, align)?;
    let (_, dwrite) = d2d::factories();
    let chars = utf16(t);
    // SAFETY: a text layout and a typography made here and owned by the returned layout.
    unsafe {
        let layout = dwrite.CreateTextLayout(&chars, &f, w, h).ok()?;
        let typo = dwrite.CreateTypography().ok()?;
        typo.AddFontFeature(DWRITE_FONT_FEATURE {
            nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
            parameter: 1,
        })
        .ok()?;
        let all = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: chars.len() as u32,
        };
        layout.SetTypography(&typo, all).ok()?;
        Some(layout)
    }
}

/// One line of `s` in `r` like `text`, with tabular figures, for a live counter (a size, a percentage): the digits
/// keep one width, so the line does not jitter as it counts.
pub fn text_figures(c: &Canvas, font: Font, s: &str, r: RectF, rgb: u32, align: Align) {
    if s.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let Some(layout) = figures_layout(font, c.s, s, align, r.right - r.left, r.bottom - r.top)
    else {
        return text(c, font, s, r, rgb, align);
    };
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) else {
            return;
        };
        c.dc.DrawTextLayout(
            windows_numerics::Vector2 {
                X: r.left,
                Y: r.top,
            },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

/// The width `text_figures` gives `s`.
#[cfg(test)]
pub fn figures_width(c: &Canvas, font: Font, s: &str) -> f32 {
    let Some(layout) = figures_layout(font, c.s, s, Align::Left, f32::MAX / 4.0, f32::MAX / 4.0)
    else {
        return 0.0;
    };
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: a metrics query on the layout made above.
    unsafe { layout.GetMetrics(&mut m) }.map_or(0.0, |()| m.widthIncludingTrailingWhitespace)
}

/// One line of `s` in `r` like `text`, with `trailing` extra pixels after
/// every character (letter spacing, e.g. for a code to compare).
pub fn text_spaced(
    c: &Canvas,
    font: Font,
    s: &str,
    r: RectF,
    rgb: u32,
    align: Align,
    trailing: f32,
) {
    if s.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let Some(f) = format(font, c.s, align) else {
        return;
    };
    let (_, dwrite) = d2d::factories();
    let chars = utf16(s);
    // SAFETY: a text layout made here and drawn inside the surface's
    // BeginDraw/EndDraw.
    unsafe {
        let Ok(layout) = dwrite.CreateTextLayout(&chars, &f, r.right - r.left, r.bottom - r.top)
        else {
            return;
        };
        if let Ok(l1) = layout.cast::<IDWriteTextLayout1>() {
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: chars.len() as u32,
            };
            let _ = l1.SetCharacterSpacing(0.0, trailing, 0.0, all);
        }
        let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) else {
            return;
        };
        c.dc.DrawTextLayout(
            windows_numerics::Vector2 {
                X: r.left,
                Y: r.top,
            },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

/// The width `s` takes laid out with `trailing` letter spacing.
#[cfg(test)]
fn spaced_width(font: Font, s: f32, t: &str, trailing: f32) -> f32 {
    let Some(f) = format(font, s, Align::Left) else {
        return 0.0;
    };
    let (_, dwrite) = d2d::factories();
    let chars = utf16(t);
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: a text layout made and measured here.
    unsafe {
        let Ok(layout) = dwrite.CreateTextLayout(&chars, &f, 10_000.0, 1_000.0) else {
            return 0.0;
        };
        if let Ok(l1) = layout.cast::<IDWriteTextLayout1>() {
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: chars.len() as u32,
            };
            let _ = l1.SetCharacterSpacing(0.0, trailing, 0.0, all);
        }
        let _ = layout.GetMetrics(&mut m);
    }
    m.widthIncludingTrailingWhitespace
}

/// The word-wrapping, top-aligned format for `font` at scale `s`.
fn wrapped_format(font: Font, s: f32, align: Align) -> Option<IDWriteTextFormat> {
    let key = (font, s.to_bits(), align);
    WRAPPED.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(f) = m.get(&key) {
            return Some(f.clone());
        }
        let f = make_format(font, s, align).ok()?;
        // SAFETY: setters on the fresh format made above (not shared yet).
        unsafe {
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP).ok()?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
                .ok()?;
        }
        m.insert(key, f.clone());
        Some(f)
    })
}

/// Height in pixels `text_wrapped` needs for `s` at `width`, and the
/// height of one line (to cap a box at whole lines). Zero for empty text.
/// Call only once a `Surface` exists (it needs the DirectWrite factory).
pub fn wrapped_height(font: Font, s: f32, text: &str, width: f32) -> (f32, f32) {
    let Some(f) = wrapped_format(font, s, Align::Left) else {
        return (0.0, 0.0);
    };
    let (_, dwrite) = d2d::factories();
    let measure = |t: &str| {
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a text layout made and measured here.
        unsafe {
            let layout = dwrite
                .CreateTextLayout(&utf16(t), &f, width.max(1.0), f32::MAX / 4.0)
                .ok()?;
            layout.GetMetrics(&mut m).ok()?;
        }
        Some(m.height)
    };
    let line = measure("X").unwrap_or(0.0);
    if text.is_empty() {
        return (0.0, line);
    }
    (measure(text).unwrap_or(0.0), line)
}

/// `s` wrapped onto as many lines as fit in `r`, from its top; what does
/// not fit is clipped.
pub fn text_wrapped(c: &Canvas, font: Font, s: &str, r: RectF, rgb: u32, align: Align) {
    if s.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let Some(f) = wrapped_format(font, c.s, align) else {
        return;
    };
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) else {
            return;
        };
        c.dc.DrawText(
            &utf16(s),
            &f,
            &r,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

/// Laid-out metrics of `s` in a `w` x `h` box (`None` if DirectWrite fails).
#[allow(dead_code)] // used by the widgets, and by the tests
fn metrics(
    c: &Canvas,
    font: Font,
    s: &str,
    w: f32,
    h: f32,
    align: Align,
) -> Option<DWRITE_TEXT_METRICS> {
    let f = format(font, c.s, align)?;
    let (_, dwrite) = d2d::factories();
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: a text layout made and measured here.
    unsafe {
        let layout = dwrite.CreateTextLayout(&utf16(s), &f, w, h).ok()?;
        layout.GetMetrics(&mut m).ok()?;
    }
    Some(m)
}

/// Windows' "lines to scroll at a time" (3 unless changed; `u32::MAX` means one screen at a time).
pub fn wheel_lines() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut lines = 3u32;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one UINT through the pointer.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(std::ptr::addr_of_mut!(lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    lines
}

/// Width in pixels `s` takes in `font` on one line.
#[allow(dead_code)] // used by the widgets, and by the tests
/// Windows' "Show animations" setting is off (Settings > Accessibility >
/// Visual effects): animations should jump to their end. Asked each time
/// (a cheap system call), so a change applies at once.
pub fn reduced_motion() -> bool {
    // Tests must not depend on this machine's setting (CI runners have it off); they pass the flag in.
    if cfg!(test) {
        return false;
    }
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut on = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL through the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::addr_of_mut!(on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !on.as_bool()
}

/// WM_DPICHANGED for a window that lays itself out from `scale(hwnd)` when it paints: take the rect
/// Windows suggests for the new scale (same place, new size) and draw again.
pub fn take_dpi_rect(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::{
        Foundation::RECT,
        Graphics::Gdi::InvalidateRect,
        UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER},
    };
    // SAFETY: lParam is the suggested RECT Windows passes with WM_DPICHANGED; the move and the
    // repaint are on our own window.
    unsafe {
        let r = *(lparam.0 as *const RECT);
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    windows::Win32::Foundation::LRESULT(0)
}

/// `r` kept inside `work`: no bigger than it, and moved in where it sticks out. Windows' suggested
/// rect on a scale change scales the whole window, which can outgrow a smaller work area.
pub fn fit_in(
    r: windows::Win32::Foundation::RECT,
    work: windows::Win32::Foundation::RECT,
) -> windows::Win32::Foundation::RECT {
    let w = (r.right - r.left).min(work.right - work.left);
    let h = (r.bottom - r.top).min(work.bottom - work.top);
    let left = r.left.clamp(work.left, work.right - w);
    let top = r.top.clamp(work.top, work.bottom - h);
    windows::Win32::Foundation::RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// `take_dpi_rect` for a window that can be as tall as its monitor (the phone screen): the suggested
/// rect is kept inside that monitor's work area.
pub fn take_dpi_rect_within_work(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{
            GetMonitorInfoW, InvalidateRect, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        },
        UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER},
    };
    // SAFETY: lParam is the suggested RECT Windows passes with WM_DPICHANGED; plain monitor queries
    // into locals; the move and the repaint are on our own window.
    unsafe {
        let mut r = *(lparam.0 as *const RECT);
        let mon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            r = fit_in(r, mi.rcWork);
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    windows::Win32::Foundation::LRESULT(0)
}

/// The keyboard focus ring: two accent outlines just outside `r` (a card or row, radius 8).
pub fn focus_ring(c: &Canvas, r: RectF) {
    let radius = if c.p.relay {
        shape_radius(c, &r)
    } else {
        row_radius(c)
    };
    focus_ring_around(c, r, radius);
}

/// The one focus ring (COMPONENTS C6) around a control whose corners have `radius`: 2 px of accent with a
/// 1 px gap, so it also shows around an accent-filled button.
pub fn focus_ring_around(c: &Canvas, r: RectF, radius: f32) {
    #[cfg(test)]
    seen::push(seen::Ink::Ring(rectf(
        r.left - 3.0,
        r.top - 3.0,
        r.right + 3.0,
        r.bottom + 3.0,
    )));
    for grow in [3.0, 2.0] {
        let o = rectf(r.left - grow, r.top - grow, r.right + grow, r.bottom + grow);
        round_rect(c, &o, None, Some(c.p.primary), radius + grow, false);
    }
}

pub fn text_width(c: &Canvas, font: Font, s: &str) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    metrics(c, font, s, f32::MAX / 4.0, f32::MAX / 4.0, Align::Left)
        .map_or(0.0, |m| m.widthIncludingTrailingWhitespace)
}

/// One line of text laid out for hit-testing, in the same format `text` draws with: the x of a position
/// and the position at an x. No wrapping and no trimming, so positions past the visible box still measure.
pub struct LineLayout {
    layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    len: u32,
}

/// `t` in `font` at scale `s`, left-aligned, for hit-testing (positions are UTF-16 units).
pub fn line_layout(font: Font, s: f32, t: &str) -> Option<LineLayout> {
    let f = format(font, s, Align::Left)?;
    let (_, dwrite) = d2d::factories();
    let chars = utf16(t);
    // SAFETY: a text layout made here and owned by the returned value.
    let layout = unsafe { dwrite.CreateTextLayout(&chars, &f, 100_000.0, 1_000.0) }.ok()?;
    Some(LineLayout {
        layout,
        len: chars.len() as u32,
    })
}

impl LineLayout {
    /// The x of the boundary before UTF-16 position `pos` (the end of the text past its last unit).
    pub fn x_of(&self, pos: u32) -> f32 {
        use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
        if self.len == 0 {
            return 0.0;
        }
        let (at, trailing) = if pos >= self.len {
            (self.len - 1, true)
        } else {
            (pos, false)
        };
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: a query on our own layout with out-params owned here.
        let ok = unsafe {
            self.layout
                .HitTestTextPosition(at, trailing, &mut x, &mut y, &mut m)
        };
        if ok.is_ok() {
            x
        } else {
            0.0
        }
    }

    /// The nearest position to `x` (a cluster boundary, so never inside a surrogate pair).
    pub fn pos_at(&self, x: f32) -> u32 {
        use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: a query on our own layout with out-params owned here.
        let ok = unsafe {
            self.layout
                .HitTestPoint(x, 1.0, &mut trailing, &mut inside, &mut m)
        };
        if ok.is_err() {
            return 0;
        }
        let p = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
        p.min(self.len)
    }

    /// The width of the whole line.
    pub fn width(&self) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a query on our own layout.
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        m.widthIncludingTrailingWhitespace
    }
}

/// Width `s` actually takes when laid out (and trimmed) in `r`.
#[cfg(test)]
pub(crate) fn laid_out_width(c: &Canvas, font: Font, s: &str, r: RectF, align: Align) -> f32 {
    metrics(c, font, s, r.right - r.left, r.bottom - r.top, align).map_or(0.0, |m| m.width)
}

/// A Segoe Fluent Icons glyph centred in `r`.
#[allow(dead_code)] // used by the widgets (pages use them from Task 8 on)
pub fn icon(c: &Canvas, g: char, r: RectF, rgb: u32) {
    icon_sized(c, Font::Icon, g, r, rgb);
}

/// Draws with everything outside `r` cut off.
pub fn clipped(c: &Canvas, r: RectF, draw: impl FnOnce()) {
    // SAFETY: a clip pushed and popped round `draw`, inside the surface's BeginDraw/EndDraw.
    unsafe { c.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
    #[cfg(test)]
    seen::CLIPS.with(|k| k.borrow_mut().push(r));
    draw();
    #[cfg(test)]
    seen::CLIPS.with(|k| k.borrow_mut().pop());
    // SAFETY: pops the clip pushed above.
    unsafe { c.dc.PopAxisAlignedClip() };
}

/// A glyph in `font` whose drawn shape, not its advance box, stands in the middle of `r`.
pub fn icon_sized(c: &Canvas, font: Font, g: char, r: RectF, rgb: u32) {
    let (dx, dy) = ink_shift(font, c.s, g);
    let r = rectf(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
    text(c, font, &g.to_string(), r, rgb, Align::Center);
}

/// The send plane points right and carries most of its ink on the left: the eye wants it this much further right.
pub const SEND_LEAN: f32 = 1.0;

/// How far a glyph moves for its ink to be centred, in whole pixels (so its thin strokes stay crisp).
fn ink_shift(font: Font, s: f32, g: char) -> (f32, f32) {
    type Shifts = HashMap<(Font, u32, char), (f32, f32)>;
    thread_local! {
        static SHIFTS: RefCell<Shifts> = RefCell::new(HashMap::new());
    }
    SHIFTS.with(|m| {
        *m.borrow_mut()
            .entry((font, s.to_bits(), g))
            .or_insert_with(|| {
                let side = 100.0 * s;
                let Some(f) = format(font, s, Align::Center) else {
                    return (0.0, 0.0);
                };
                let (_, dwrite) = d2d::factories();
                // SAFETY: a text layout made and measured here.
                let over = unsafe {
                    dwrite
                        .CreateTextLayout(&utf16(&g.to_string()), &f, side, side)
                        .and_then(|layout| layout.GetOverhangMetrics())
                };
                let lean = if g == glyph::SEND { SEND_LEAN * s } else { 0.0 };
                // The ink reaches from -left to side + right, and likewise down.
                over.map_or((0.0, 0.0), |o| {
                    (
                        ((o.left - o.right) / 2.0 + lean).round(),
                        ((o.top - o.bottom) / 2.0).round(),
                    )
                })
            })
    })
}

fn dash_style(s: f32) -> Option<ID2D1StrokeStyle> {
    DASHES.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(d) = m.get(&s.to_bits()) {
            return Some(d.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_FLAT,
            endCap: D2D1_CAP_STYLE_FLAT,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: D2D1_LINE_JOIN_MITER,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            dashOffset: 0.0,
        };
        // In stroke widths (1 px): 4 logical px on, 3 off.
        let dashes = [4.0 * s, 3.0 * s];
        let (d2d, _) = d2d::factories();
        // The Direct2D 1.0 call: a plain `ID2D1StrokeStyle` is all we need.
        let base: &ID2D1Factory = d2d;
        // SAFETY: a device-independent stroke style made here.
        let d = unsafe { base.CreateStrokeStyle(&props, Some(&dashes)) }.ok()?;
        m.insert(s.to_bits(), d.clone());
        Some(d)
    })
}

/// The text colour laid over `r` at `alpha`: what the pointer does to a surface without changing it.
pub fn wash(c: &Canvas, r: &RectF, radius: f32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    if c.p.hc {
        // A second line inside the edge: it shows on any of the theme's fills, outlined or not.
        let d = 2.0 * c.s;
        let inner = rectf(r.left + d, r.top + d, r.right - d, r.bottom - d);
        return round_rect(c, &inner, None, Some(c.p.text), radius, false);
    }
    let q = D2D1_ROUNDED_RECT {
        rect: *r,
        radiusX: radius.min(pill(r)),
        radiusY: radius.min(pill(r)),
    };
    // SAFETY: one brush inside the surface's BeginDraw/EndDraw.
    unsafe {
        if let Ok(b) = c.dc.CreateSolidColorBrush(&color(c.p.text, alpha), None) {
            c.dc.FillRoundedRectangle(&q, &b);
        }
    }
}

thread_local! {
    /// What the frame being recorded filled with the accent, for [`is_filled`]. Nothing is kept between frames.
    static FILLED: std::cell::RefCell<Option<Vec<RectF>>> = const { std::cell::RefCell::new(None) };
}

/// Records one frame's accent fills, for as long as it lives.
pub struct RecordFills;

impl RecordFills {
    pub fn start() -> Self {
        FILLED.with(|f| *f.borrow_mut() = Some(Vec::new()));
        Self
    }
}

impl Drop for RecordFills {
    fn drop(&mut self) {
        FILLED.with(|f| *f.borrow_mut() = None);
    }
}

/// Whether `r` is an accent-filled control of this frame. What the pointer lays on one has to be the control's own
/// ink: the text colour cannot be seen on the accent.
pub fn is_filled(r: &RectF) -> bool {
    let area = |x: &RectF| (x.right - x.left) * (x.bottom - x.top);
    FILLED.with(|f| {
        f.borrow().iter().flatten().any(|a| {
            let w = (a.right.min(r.right) - a.left.max(r.left)).max(0.0);
            let h = (a.bottom.min(r.bottom) - a.top.max(r.top)).max(0.0);
            w * h >= 0.8 * area(r) && area(a) <= 1.25 * area(r)
        })
    })
}

/// Rounded rectangle, anti-aliased. `fill` is a colour with its alpha
/// (0..=1), `stroke` a 1 px outline drawn inside the edge. `radius` is the
/// corner radius in pixels.
pub fn round_rect(
    c: &Canvas,
    r: &RectF,
    fill: Option<(u32, f32)>,
    stroke: Option<u32>,
    radius: f32,
    dashed: bool,
) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    if fill.is_some_and(|(rgb, alpha)| rgb == c.p.primary && alpha >= 1.0) {
        FILLED.with(|f| {
            if let Some(kept) = f.borrow_mut().as_mut() {
                kept.push(*r);
            }
        });
    }
    let rounded = |inset: f32| {
        let rad = radius
            .min((w - 2.0 * inset).min(h - 2.0 * inset) / 2.0)
            .max(0.0);
        D2D1_ROUNDED_RECT {
            rect: rectf(
                r.left + inset,
                r.top + inset,
                r.right - inset,
                r.bottom - inset,
            ),
            radiusX: rad,
            radiusY: rad,
        }
    };
    // A high-contrast theme has no tints: the shape's edge stands for one.
    // And a theme may give its button face the window's own colour, so what is filled with it has an edge.
    let (fill, stroke) = match fill {
        Some((rgb, alpha)) if c.p.hc && alpha < 1.0 => (None, stroke.or(Some(rgb))),
        Some((rgb, _)) if c.p.hc && rgb == c.p.hover => (fill, stroke.or(Some(c.p.text))),
        _ => (fill, stroke),
    };
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw.
    unsafe {
        // A card is frosted glass in the Relay look: its colour lets the light through, and its edge catches it.
        let frost =
            c.p.frost
                .filter(|_| fill.is_some_and(|(rgb, _)| rgb == c.p.card));
        if let Some(dark) = frost {
            if w.min(h) >= 28.0 * c.s && !dashed {
                // A small one is a secondary control (Remove, Make default): one opaque tonal fill, whatever it lies on.
                let small = w.min(h) < 56.0 * c.s && !(w.min(h) >= 36.0 * c.s && w > 120.0 * c.s);
                if !small {
                    return pane(c, r, radius);
                }
                let (hair, a) = crate::frost::hairline(dark);
                let (tone, edge) = (
                    color(crate::frost::control_fill(dark), 1.0),
                    color(hair, a * 1.5),
                );
                if let Ok(brush) = c.dc.CreateSolidColorBrush(&tone, None) {
                    c.dc.FillRoundedRectangle(&rounded(0.0), &brush);
                }
                if let Ok(brush) = c.dc.CreateSolidColorBrush(&edge, None) {
                    c.dc.DrawRoundedRectangle(&rounded(0.5), &brush, 1.0, None);
                }
                return;
            }
        }
        if let Some((rgb, alpha)) = fill {
            let alpha = frost.map_or(alpha, |dark| alpha * crate::frost::glass_tint(dark).1);
            if let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, alpha), None) {
                c.dc.FillRoundedRectangle(&rounded(0.0), &brush);
            }
        }
        if let Some(dark) = frost.filter(|_| stroke.is_none()) {
            let (rgb, a) = crate::frost::hairline(dark);
            if let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, a), None) {
                c.dc.DrawRoundedRectangle(&rounded(0.5), &brush, 1.0, None);
            }
        }
        if let Some(rgb) = stroke {
            if let Ok(brush) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) {
                // A 1 px line centred half a pixel in stays crisp.
                let style = if dashed { dash_style(c.s) } else { None };
                c.dc.DrawRoundedRectangle(&rounded(0.5), &brush, 1.0, style.as_ref());
            }
        }
    }
}

/// A pane of frosted glass: its shadow, the wallpaper blurred behind it, the tint its words need, and the light on it.
/// Inside the surface's BeginDraw/EndDraw.
pub fn pane(c: &Canvas, r: &RectF, radius: f32) {
    let radius = radius.min(pill(r));
    let shape = D2D1_ROUNDED_RECT {
        rect: *r,
        radiusX: radius,
        radiusY: radius,
    };
    let kit = crate::still::kit();
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw, with brushes of the same device.
    unsafe {
        let Some(kit) = kit else {
            // No picture of the wallpaper: a solid pane keeps the words readable.
            if let Ok(brush) = c.dc.CreateSolidColorBrush(&color(c.p.card, 1.0), None) {
                c.dc.FillRoundedRectangle(&shape, &brush);
            }
            return;
        };
        crate::still::shadow(c.dc, r, radius);
        c.dc.FillRoundedRectangle(&shape, &kit.back);
        c.dc.FillRoundedRectangle(&shape, &kit.tint);
        crate::still::shine(c.dc, &kit, r, radius, c.s);
    }
}

/// The track, edge and knob colours of a toggle. An enabled "off" toggle draws its edge and knob in the
/// muted text colour, which is 3:1 against the track and the page (a disabled one is exempt).
pub fn toggle_colors(p: &Palette, on: bool, enabled: bool) -> (u32, Option<u32>, u32) {
    if p.relay {
        // On glass a `card` track is see-through and a `stroke` edge vanishes: the off track is its own solid
        // fill, and a disabled toggle stays at 3:1 too.
        let off = mix(p.card, p.text, 0.10);
        let dim = mix(p.card, p.text2, 0.62);
        return match (on, enabled) {
            (true, true) => (p.primary, None, p.on_primary),
            (true, false) => (dim, None, p.card),
            (false, true) => (off, Some(p.text2), p.text2),
            (false, false) => (off, Some(dim), dim),
        };
    }
    match (on, enabled) {
        (true, true) => (p.primary, None, p.on_primary),
        (false, true) => (p.card, Some(p.text2), p.text2),
        (_, false) => (p.card, Some(p.stroke), p.stroke),
    }
}

/// Windows 11 toggle switch (40x20 logical) whose right edge is at `right`,
/// vertically centred on `cy`. Returns its rectangle for hit-testing.
#[allow(dead_code)] // used by the widgets (pages use them from Task 8 on)
pub fn toggle(c: &Canvas, right: f32, cy: f32, on: bool, enabled: bool) -> RectF {
    toggle_at(c, right, cy, f32::from(u8::from(on)), enabled)
}

/// Fades what is drawn inside `area` to `opacity` until `pop_faded`.
pub fn push_faded(c: &Canvas, area: RectF, opacity: f32) {
    let layer = D2D1_LAYER_PARAMETERS1 {
        contentBounds: area,
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
        maskTransform: windows_numerics::Matrix3x2::identity(),
        opacity,
        ..Default::default()
    };
    // SAFETY: inside the surface's BeginDraw/EndDraw; the caller pops it.
    unsafe { c.dc.PushLayer(&layer, None) };
}

pub fn pop_faded(c: &Canvas) {
    // SAFETY: pops the layer `push_faded` pushed.
    unsafe { c.dc.PopLayer() };
}

/// Draws moved `dy` pixels down until dropped.
pub struct Moved(ID2D1DeviceContext, windows_numerics::Matrix3x2);

pub fn moved(c: &Canvas, dy: f32) -> Moved {
    let mut was = windows_numerics::Matrix3x2::identity();
    // SAFETY: the transform is read and changed inside the surface's BeginDraw/EndDraw; `drop` puts it back.
    unsafe {
        c.dc.GetTransform(&mut was);
        c.dc.SetTransform(&(windows_numerics::Matrix3x2::translation(0.0, dy) * was));
    }
    Moved(c.dc.clone(), was)
}

impl Drop for Moved {
    fn drop(&mut self) {
        // SAFETY: as in `moved`.
        unsafe { self.0.SetTransform(&self.1) };
    }
}

/// Draws turned `degrees` clockwise about the middle of `r` until dropped.
pub fn turned(c: &Canvas, r: &RectF, degrees: f32) -> Moved {
    let guard = moved(c, 0.0);
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (sin, cos) = degrees.to_radians().sin_cos();
    let about = windows_numerics::Matrix3x2 {
        M11: cos,
        M12: sin,
        M21: -sin,
        M22: cos,
        M31: x - x * cos + y * sin,
        M32: y - x * sin - y * cos,
    };
    // SAFETY: as in `moved`; the guard puts the transform back.
    unsafe { c.dc.SetTransform(&(about * guard.1)) };
    guard
}

/// Cuts off everything outside `r` until dropped.
pub struct Cut(ID2D1DeviceContext);

pub fn cut(c: &Canvas, r: RectF) -> Cut {
    // SAFETY: a clip inside the surface's BeginDraw/EndDraw; `drop` pops it.
    unsafe { c.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
    Cut(c.dc.clone())
}

impl Drop for Cut {
    fn drop(&mut self) {
        // SAFETY: pops the clip `cut` pushed.
        unsafe { self.0.PopAxisAlignedClip() };
    }
}

/// A toggle whose knob is `at` of the way from off (0) to on (1): the track's colour follows it.
pub fn toggle_at(c: &Canvas, right: f32, cy: f32, at: f32, enabled: bool) -> RectF {
    let (w, h) = (40.0 * c.s, 20.0 * c.s);
    let r = rectf(right - w, cy - h / 2.0, right, cy + h / 2.0);
    let knob = 12.0 * c.s;
    let inset = (h - knob) / 2.0;
    let (off_track, off_edge, off_dot) = toggle_colors(&c.p, false, enabled);
    let (on_track, _, on_dot) = toggle_colors(&c.p, true, enabled);
    let edge = off_edge.filter(|_| at < 0.5);
    round_rect(
        c,
        &r,
        Some((mix(off_track, on_track, at), 1.0)),
        edge,
        h / 2.0,
        false,
    );
    let from = r.left + inset;
    let kx = from + (r.right - inset - knob - from) * at;
    let k = rectf(kx, r.top + inset, kx + knob, r.top + inset + knob);
    // Changed over at once, not blended: half way, a blend of knob and track hides the knob.
    let dot = if at < 0.5 { off_dot } else { on_dot };
    round_rect(c, &k, Some((dot, 1.0)), None, knob / 2.0, false);
    r
}

/// What a button is: the page's main action, any other, or one that takes no clicks now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Accent,
    Plain,
    Off,
}

/// Standard button (accent or neutral) with a centred label.
pub fn button(c: &Canvas, r: RectF, label: &str, accent: bool) {
    let kind = if accent {
        ButtonKind::Accent
    } else {
        ButtonKind::Plain
    };
    button_of(c, r, None, label, kind);
}

/// The edge of every button that can be pressed: the control boundary colour.
pub fn button_edge(p: &Palette) -> u32 {
    p.outline_strong
}

/// The one painter of a button, with an icon before the label if it has one.
pub fn button_of(c: &Canvas, r: RectF, glyph: Option<char>, label: &str, kind: ButtonKind) {
    let p = c.p;
    let (fill, stroke, ink) = match kind {
        ButtonKind::Accent => (Some((p.primary, 1.0)), None, p.on_primary),
        ButtonKind::Plain => (Some((p.control, 1.0)), Some(button_edge(&p)), p.text),
        ButtonKind::Off => (None, Some(p.stroke), p.off()),
    };
    paint_button(c, r, glyph, label, (fill, stroke, ink, 0.0));
}

/// A button's shape and words in the colours given.
pub fn paint_button(
    c: &Canvas,
    r: RectF,
    glyph: Option<char>,
    label: &str,
    (fill, stroke, ink, tint): (Option<(u32, f32)>, Option<u32>, u32, f32),
) {
    let radius = control_radius(c, &r);
    round_rect(c, &r, fill, stroke, radius, false);
    wash(c, &r, radius, tint);
    let Some(glyph) = glyph else {
        return text(c, Font::Body, label, r, ink, Align::Center);
    };
    if label.is_empty() {
        return icon(c, glyph, r, ink);
    }
    // The icon (16), 8 px and the label are centred as one.
    let (size, gap) = (16.0 * c.s, tokens::SPACE[1] * c.s);
    let w = size + gap + text_width(c, Font::Body, label);
    let x = ((r.left + r.right - w) / 2.0).max(r.left);
    icon(c, glyph, rectf(x, r.top, x + size, r.bottom), ink);
    let l = rectf(x + size + gap, r.top, r.right, r.bottom);
    text(c, Font::Body, label, l, ink, Align::Left);
}

/// The radius that makes `r` a pill (or a circle when it is square): half its shorter side.
pub fn pill(r: &RectF) -> f32 {
    ((r.right - r.left).min(r.bottom - r.top) / 2.0).max(0.0)
}

// One family of corners (owner, 2026-12-24: no mix of boxy and round). In the Relay look what is pressed or typed in
// is a capsule (a circle when square), panes are wide and round, and the rows and tiles on them lie between. The
// Native look keeps Windows' own.

/// A button or a field.
pub fn control_radius(c: &Canvas, r: &RectF) -> f32 {
    if c.p.relay {
        pill(r)
    } else {
        tokens::RADIUS[0] * c.s
    }
}

/// The shape of a hover or a focus ring: a thing no taller than a button is one (a side link, 36 px, is a row).
pub fn shape_radius(c: &Canvas, r: &RectF) -> f32 {
    if r.bottom - r.top <= 33.0 * c.s {
        control_radius(c, r)
    } else {
        row_radius(c)
    }
}

/// A row, a tile, a bubble, a message strip.
pub fn row_radius(c: &Canvas) -> f32 {
    tokens::RADIUS[if c.p.relay { 2 } else { 1 }] * c.s
}

/// A pane of the page.
pub fn pane_radius(c: &Canvas) -> f32 {
    tokens::RADIUS[if c.p.relay { 3 } else { 2 }] * c.s
}

/// WM_PAINT through Direct2D: validates the window, sizes the surface to the
/// client area, clears it (opaque: the token background; Mica: transparent)
/// and hands `draw` a canvas and the client rectangle.
pub fn paint_with(surface: &mut Surface, hwnd: HWND, draw: impl FnOnce(&mut Canvas, RectF)) {
    let mut ps = PAINTSTRUCT::default();
    let mut client = RECT::default();
    // SAFETY: BeginPaint/EndPaint pair on our own window, on its thread.
    unsafe {
        BeginPaint(hwnd, &mut ps);
        let _ = GetClientRect(hwnd, &mut client);
    }
    let (w, h) = (client.right - client.left, client.bottom - client.top);
    surface.resize(w.max(1) as u32, h.max(1) as u32);
    let s = scale(hwnd);
    let p = palette();
    // Match the DWM backdrop to the look and the system before the frame; never rebuilds the window.
    // The theme read now, not the cached one, so the tint and the text palette are the same theme.
    let sys = crate::look::SysState {
        dark: dark(),
        ..sys_cached()
    };
    surface.sync_material(look(), sys);
    let translucent = surface.translucent();
    let cleartype = crate::look::uses_cleartype(surface.material(), false);
    let glass = crate::look::surface_glass(surface.kind(), look(), sys);
    let relay_glass = surface.material() == crate::look::Material::RelayGlass;
    let area = rectf(0.0, 0.0, w as f32, h as f32);
    // A failed frame leaves the old one on screen; device loss is handled
    // (and the window invalidated) by the surface itself.
    let start = FrameStart {
        w: w as f32,
        h: h as f32,
        translucent,
        cleartype,
        relay_glass,
        bg: p.bg,
        glass: &glass,
        light: light_for(look(), sys, crate::frost::mood()),
        s,
        soft: surface.kind() != crate::look::SurfaceKind::MainWindow,
    };
    let _ = surface.draw(|dc| {
        begin_frame(dc, &start);
        let mut canvas = Canvas { dc, s, p };
        draw(&mut canvas, area);
    });
    // SAFETY: ends the paint begun above.
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

/// The light this frame paints behind everything, in its theme; none outside the Relay look.
pub(crate) fn light_for(
    look: crate::look::Look,
    sys: crate::look::SysState,
    mood: crate::frost::Mood,
) -> Option<(crate::frost::Light, bool)> {
    crate::frost::lit(look, sys.high_contrast)
        .then(|| (crate::frost::light(mood, sys.dark), sys.dark))
}

/// What a frame needs before its screen's own painter runs.
pub(crate) struct FrameStart<'a> {
    pub w: f32,
    pub h: f32,
    /// Over a backdrop (Mica, Acrylic): the frame starts transparent.
    pub translucent: bool,
    pub cleartype: bool,
    pub relay_glass: bool,
    pub bg: u32,
    pub glass: &'a tokens::Material,
    /// Relay's light (and whether the theme is dark). It replaces the backdrop and the glass wash.
    pub light: Option<(crate::frost::Light, bool)>,
    pub s: f32,
    /// The wallpaper is frosted all over (`still::Ground`).
    pub soft: bool,
}

/// The start of every frame, on a window and in an offscreen review render alike: the clear (transparent over
/// a backdrop; otherwise the palette's background, which is the look's page colour or the system's in high
/// contrast), the antialiasing modes and the Relay glass wash. Inside the surface's BeginDraw/EndDraw.
pub(crate) fn begin_frame(dc: &ID2D1DeviceContext, f: &FrameStart) {
    // SAFETY: state calls inside the caller's BeginDraw/EndDraw.
    unsafe {
        if let Some((light, _)) = &f.light {
            dc.Clear(Some(&color(light.base, 1.0)));
        } else if f.translucent {
            dc.Clear(Some(&color(f.bg, 0.0)));
        } else {
            dc.Clear(Some(&color(f.bg, 1.0)));
        }
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        // ClearType needs an opaque target; over a translucent backdrop it fringes.
        dc.SetTextAntialiasMode(if f.cleartype {
            D2D1_TEXT_ANTIALIAS_MODE_DEFAULT
        } else {
            D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
        });
        if let Some((light, dark)) = f.light {
            let ground = crate::still::Ground {
                size: (f.w as u32, f.h as u32),
                light,
                dark,
                s: f.s,
                soft: f.soft,
            };
            let paint = |dc: &ID2D1DeviceContext| {
                paint_wallpaper(dc, &ground);
                // The grain and the top highlight stay; the flat tint would wash the light out.
                let grain = tokens::Material {
                    opacity: 0.0,
                    ..*f.glass
                };
                glass_extras(dc, f.w, f.h, &grain);
            };
            if crate::still::light(dc, ground, paint).is_err() {
                paint(dc);
            }
        } else if f.relay_glass {
            glass_extras(dc, f.w, f.h, f.glass);
        }
    }
}

/// The alpha the Relay glass tint is drawn with. Text sits on it, so it must meet the text-bearing glass
/// floor (PRINCIPLES: 0.70) by itself, whatever DWM's own Acrylic layer adds (finding PC-5).
pub fn glass_tint_alpha(g: &tokens::Material) -> f32 {
    g.opacity
}

/// What Relay glass adds over the DWM Acrylic base: a tint wash, the cached grain tile and a 1 px top
/// highlight. Inside the surface's BeginDraw/EndDraw.
fn glass_extras(dc: &ID2D1DeviceContext, w: f32, h: f32, g: &tokens::Material) {
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_EXTEND_MODE_WRAP,
        D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    };
    let whole = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: w,
        bottom: h,
    };
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw; brushes are created and dropped here.
    unsafe {
        if let Ok(brush) = dc.CreateSolidColorBrush(&color(g.tint, glass_tint_alpha(g)), None) {
            dc.FillRectangle(&whole, &brush);
        }
        if g.grain > 0.0 {
            if let Some(bmp) = d2d::grain_bitmap(dc) {
                let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_WRAP,
                    extendModeY: D2D1_EXTEND_MODE_WRAP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                };
                if let Ok(brush) = dc.CreateBitmapBrush(&bmp, Some(&props), None) {
                    brush.SetOpacity(g.grain);
                    dc.FillRectangle(&whole, &brush);
                }
            }
        }
        if g.highlight > 0.0 {
            if let Ok(brush) = dc.CreateSolidColorBrush(&color(0xFFFFFF, g.highlight), None) {
                let line = D2D_RECT_F {
                    bottom: 1.0,
                    ..whole
                };
                dc.FillRectangle(&line, &brush);
            }
        }
    }
}

/// The sheets of the wallpaper, lowest first: each throws a soft shadow on the ones below, and its edge catches the
/// light. Inside the surface's BeginDraw/EndDraw.
fn paint_wallpaper(dc: &ID2D1DeviceContext, g: &crate::still::Ground) {
    use windows::Win32::Graphics::Direct2D::{
        Common::D2D1_GRADIENT_STOP, ID2D1RenderTarget, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    };
    use windows_numerics::Vector2;
    let (w, h) = (g.size.0 as f32, g.size.1 as f32);
    let rt: &ID2D1RenderTarget = dc;
    // The ground is part of the picture: where it were clear, a pane's frosted copy would be too.
    // SAFETY: inside the surface's BeginDraw/EndDraw.
    unsafe { dc.Clear(Some(&color(g.light.base, 1.0))) };
    for d in &g.light.discs {
        let (mid, r) = (
            Vector2 {
                X: d.x * w,
                Y: d.y * h,
            },
            d.r * w.max(h),
        );
        let below = Vector2 {
            Y: mid.Y + 5.0 * g.s,
            ..mid
        };
        let lit = mix(d.rgb, 0xFFFFFF, crate::frost::rim_light(g.dark));
        let stops =
            [(0.0, d.rgb), (crate::frost::RIM_FROM, d.rgb), (1.0, lit)].map(|(position, rgb)| {
                D2D1_GRADIENT_STOP {
                    position,
                    color: color(rgb, 1.0),
                }
            });
        let shade = crate::frost::sheet_shadow(g.dark);
        let _ = crate::still::halo(dc, below, r, r + 26.0 * g.s, shade);
        // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw; the brush is created and dropped here.
        unsafe {
            if let Ok(stops) =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            {
                let _ = crate::still::disc(dc, mid, r, &stops);
            }
        }
    }
}

/// Windows that repaint (and re-theme their frame) when the theme changes.
static THEMED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

thread_local! {
    /// This thread's registered windows.
    static OPEN: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether this thread is out of the process's EcoQoS, which makes drawing about 4.6 times slower.
pub fn full_speed() -> bool {
    OPEN.with(|o| !o.borrow().is_empty())
}

/// Puts this thread where its windows say: full speed with any open, else back under the process's EcoQoS.
pub fn follow_windows() {
    let _ = pb_platform_win::power::set_thread_eco_exempt(full_speed());
}

/// Repaint `hwnd` on every theme change, until `unregister_window`.
pub fn register_window(hwnd: HWND) {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        if !o.contains(&(hwnd.0 as isize)) {
            o.push(hwnd.0 as isize);
        }
    });
    follow_windows();
    if let Ok(mut v) = THEMED.lock() {
        if !v.contains(&(hwnd.0 as isize)) {
            v.push(hwnd.0 as isize);
        }
    }
}

pub fn unregister_window(hwnd: HWND) {
    OPEN.with(|o| o.borrow_mut().retain(|&h| h != hwnd.0 as isize));
    follow_windows();
    if let Ok(mut v) = THEMED.lock() {
        v.retain(|&h| h != hwnd.0 as isize);
    }
}

/// Repaints every themed window (the light changed colour). Call from the UI thread.
pub fn repaint_themed() {
    let windows = THEMED.lock().map(|v| v.clone()).unwrap_or_default();
    for h in windows {
        // SAFETY: invalidating a window handle; a stale one is refused by the system.
        let _ = unsafe {
            windows::Win32::Graphics::Gdi::InvalidateRect(Some(HWND(h as *mut _)), None, false)
        };
    }
}

#[cfg(test)]
static INVALIDATED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Test hook: the windows `on_theme_change` repainted since the last call.
#[cfg(test)]
fn invalidations() -> Vec<isize> {
    INVALIDATED
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default()
}

/// The Windows or Relay theme changed: re-read `dark()`, match each
/// registered window's frame to it and repaint the window.
pub fn on_theme_change() {
    refresh_sys();
    let windows = THEMED.lock().map(|v| v.clone()).unwrap_or_default();
    let d = dark() as i32;
    for h in windows {
        #[cfg(test)]
        {
            // Test handles are fake; record instead of touching windows.
            let _ = d;
            if let Ok(mut v) = INVALIDATED.lock() {
                v.push(h);
            }
        }
        #[cfg(not(test))]
        // SAFETY: attribute write and repaint request on a registered
        // window (unregistered in its WM_DESTROY); failures are harmless.
        unsafe {
            let hwnd = HWND(h as *mut _);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &d as *const _ as *const _,
                4,
            );
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Rounded corners, dark title/frame to match the theme, optional Mica.
pub fn frame(hwnd: HWND, mica: bool) {
    // SAFETY: attribute writes on our own window; failures are cosmetic.
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const _,
            4,
        );
        let d: i32 = dark() as i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &d as *const _ as *const _,
            4,
        );
    }
    if mica {
        set_backdrop(hwnd, DWMSBT_MAINWINDOW);
    }
}

/// Sets the DWM system backdrop; false where DWM refuses it (before
/// Windows 11 22H2), so the caller knows Mica is unavailable.
pub fn set_backdrop(hwnd: HWND, kind: DWM_SYSTEMBACKDROP_TYPE) -> bool {
    // SAFETY: one attribute write on the caller's window.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &kind as *const _ as *const _,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok()
    }
}

/// Arrow normally, hand over something clickable (WM_SETCURSOR helper).
pub fn set_cursor(hand: bool) {
    // SAFETY: system cursors are shared and never freed.
    unsafe {
        if let Ok(c) = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }) {
            SetCursor(Some(c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::d2d::Backdrop;

    #[test]
    fn caption_glyphs_are_ten_px_like_windows() {
        let (face, size, _) = Font::IconSmall.spec();
        assert_eq!(size, 10.0);
        // SAFETY: a static wide string literal.
        assert_eq!(unsafe { face.to_string() }.unwrap(), "Segoe Fluent Icons");
    }

    #[test]
    fn palette_comes_from_tokens() {
        set_theme(1);
        assert_eq!(palette().primary, tokens::LIGHT.primary);
        assert_eq!(palette().attention, tokens::LIGHT.attention);
        assert_eq!(palette().outline_strong, tokens::LIGHT.outline_strong);
        set_theme(2);
        assert_eq!(palette().bg, tokens::DARK.surface);
        assert_eq!(palette().text2, tokens::DARK.text_muted);
        set_theme(0);
    }

    #[test]
    fn each_look_and_mode_has_its_own_token_table() {
        use crate::look::Look;
        for (look, dark, t) in [
            (Look::Native, false, tokens::LIGHT),
            (Look::Native, true, tokens::DARK),
            (Look::Relay, false, tokens::RELAY_LIGHT_COLORS),
            (Look::Relay, true, tokens::RELAY_DARK_COLORS),
        ] {
            let p = palette_for(look, dark);
            assert_eq!(
                (p.bg, p.card, p.text, p.primary),
                (t.surface, t.surface_variant, t.text, t.primary),
                "{look:?} dark={dark}"
            );
        }
    }

    #[test]
    fn high_contrast_palette_uses_system_colours() {
        // GetSysColor returns 0x00BBGGRR; give every index a distinct value.
        let get = |i: i32| -> u32 { 0x0001_0203 + (i as u32) * 0x0001_0101 };
        let rgb = |i: i32| colorref(get(i));
        let p = hc_palette(get);
        assert_eq!((p.bg, p.card), (rgb(SYS_WINDOW), rgb(SYS_WINDOW)));
        assert_eq!(p.text, rgb(SYS_WINDOWTEXT));
        assert_eq!(p.text2, rgb(SYS_GRAYTEXT));
        assert_eq!(p.primary, rgb(SYS_HIGHLIGHT));
        assert_eq!(p.on_primary, rgb(SYS_HIGHLIGHTTEXT));
        assert_eq!(p.hover, rgb(SYS_BTNFACE));
        // In high contrast every boundary is the text colour, so boundaries are as strong as text.
        assert_eq!(p.stroke, rgb(SYS_WINDOWTEXT));
        assert_eq!(p.outline_strong, rgb(SYS_WINDOWTEXT));
    }

    #[test]
    fn backdrop_support_needs_22621_and_a_local_session() {
        assert!(backdrop_supported(22621, false));
        assert!(backdrop_supported(26100, false));
        assert!(!backdrop_supported(22620, false), "before 22H2");
        assert!(!backdrop_supported(19045, false), "Windows 10");
        assert!(!backdrop_supported(26100, true), "Remote Desktop");
    }

    #[test]
    fn sys_state_reads_the_system_without_panicking() {
        let s = sys_state();
        // Whatever this machine says, the pieces must agree with the single-value readers.
        assert_eq!(s.transparency_on, transparency_on());
        assert_eq!(s.high_contrast, high_contrast());
        assert_eq!(s.animations_on, !reduced_motion());
    }

    #[test]
    fn off_toggle_has_a_3_to_1_boundary() {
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
        let ratio = |a: u32, b: u32| {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        };
        use crate::look::Look;
        for (look, dark) in [Look::Native, Look::Relay]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let p = palette_for(look, dark);
            let (track, edge, dot) = toggle_colors(&p, false, true);
            let edge = edge.expect("an off toggle has an edge");
            assert!(ratio(edge, track) >= 3.0, "edge on track (dark {dark})");
            assert!(ratio(edge, p.bg) >= 3.0, "edge on the page (dark {dark})");
            assert!(ratio(dot, track) >= 3.0, "knob on track (dark {dark})");
        }
    }

    #[test]
    fn every_relay_toggle_state_can_be_seen() {
        let lum = |c: u32| {
            let ch = |sh: u32| {
                let v = ((c >> sh) & 0xFF) as f32 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
        };
        let ratio = |a: u32, b: u32| (lum(a).max(lum(b)) + 0.05) / (lum(a).min(lum(b)) + 0.05);
        use crate::look::Look;
        for dark in [false, true] {
            let p = palette_for(Look::Relay, dark);
            for (on, enabled) in [(false, false), (false, true), (true, false), (true, true)] {
                let (track, edge, dot) = toggle_colors(&p, on, enabled);
                // What bounds the control: its edge, or the track itself when it has none.
                let bound = edge.unwrap_or(track);
                for under in [p.card, p.bg] {
                    let r = ratio(bound, under);
                    assert!(
                        r >= 3.0,
                        "bound {r:.2} (dark {dark} on {on} enabled {enabled})"
                    );
                }
                let r = ratio(dot, track);
                assert!(
                    r >= 3.0,
                    "knob {r:.2} (dark {dark} on {on} enabled {enabled})"
                );
                assert_ne!(track, p.card, "the track must not be a frosted card fill");
            }
        }
    }

    #[test]
    fn colorref_swaps_red_and_blue() {
        assert_eq!(colorref(0x3651C5), 0xC55136);
        assert_eq!(colorref(0xFFFFFF), 0xFFFFFF);
    }

    #[test]
    fn theme_change_repaints_registered_windows() {
        let (a, b) = (HWND(0x7110 as *mut _), HWND(0x7120 as *mut _));
        register_window(a);
        register_window(b);
        register_window(a);
        on_theme_change();
        let seen = invalidations();
        unregister_window(a);
        unregister_window(b);
        for h in [a, b] {
            let n = seen.iter().filter(|&&x| x == h.0 as isize).count();
            assert_eq!(n, 1, "{h:?} invalidated once");
        }
    }

    #[test]
    fn a_thread_runs_at_full_speed_while_it_has_a_window_open() {
        let (a, b) = (HWND(0x7210 as *mut _), HWND(0x7220 as *mut _));
        assert!(!full_speed());
        register_window(a);
        register_window(b);
        assert!(full_speed());
        unregister_window(a);
        assert!(full_speed(), "one window is still open");
        unregister_window(b);
        assert!(!full_speed());
    }

    #[cfg(windows)]
    #[test]
    fn text_draws_with_ellipsis_in_a_hidden_window() {
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
                .expect("surface");
        let name = "a very long file name \u{1F4C4} \u{05E9}\u{05DC}\u{05D5}\u{05DD}.txt";
        let mut width = 0.0;
        let mut trimmed = f32::MAX;
        surface
            .draw(|dc| {
                let c = Canvas {
                    dc,
                    s: 1.0,
                    p: palette(),
                };
                let r = rectf(0.0, 0.0, 40.0, 20.0);
                text(&c, Font::Body, name, r, c.p.text, Align::Left);
                width = text_width(&c, Font::Body, name);
                trimmed = laid_out_width(&c, Font::Body, name, r, Align::Left);
            })
            .expect("draw");
        assert!(width > 40.0, "untrimmed width {width}");
        assert!(trimmed <= 40.5, "trimmed to the box: {trimmed}");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    /// Every window fills with the accent; only the main window reads what was filled. Kept anywhere else, the list
    /// grew for as long as Relay ran.
    #[cfg(windows)]
    #[test]
    fn a_fill_outside_the_main_window_s_frame_is_not_kept() {
        let shot = crate::d2d::Shot {
            look: crate::look::Look::Relay,
            dark: true,
            high_contrast: false,
            s: 1.0,
        };
        let r = rectf(10.0, 10.0, 60.0, 40.0);
        crate::d2d::render_surface(crate::look::SurfaceKind::Flyout, shot, 80, 60, |c, _| {
            round_rect(c, &r, Some((c.p.primary, 1.0)), None, 8.0, false);
        });
        assert!(!is_filled(&r));
    }

    #[cfg(windows)]
    #[test]
    fn wrapped_height_counts_the_lines() {
        let hwnd = crate::d2d::test_window();
        let surface = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let (empty, line) = wrapped_height(Font::Body, 1.0, "", 200.0);
        assert_eq!(empty, 0.0);
        assert!(line > 14.0 && line < 30.0, "one Body line: {line}");
        let (one, _) = wrapped_height(Font::Body, 1.0, "Accept", 200.0);
        assert!((one - line).abs() < 0.5, "{one} vs {line}");
        let long = "word ".repeat(60);
        let (many, _) = wrapped_height(Font::Body, 1.0, &long, 200.0);
        assert!(many > 5.0 * line, "wraps onto many lines: {many}");
        let (big, big_line) = wrapped_height(Font::Body, 2.0, &long, 400.0);
        assert!((big_line - 2.0 * line).abs() < 1.0 && big > 1.5 * many);
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    #[cfg(windows)]
    #[test]
    fn letter_spacing_widens_the_code() {
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
                .expect("surface");
        let plain = spaced_width(Font::Code, 1.5, "628 183", 0.0);
        let spaced = spaced_width(Font::Code, 1.5, "628 183", 6.0);
        // Seven characters, 6 px after each.
        assert!((spaced - plain - 42.0).abs() < 1.0, "{plain} -> {spaced}");
        surface
            .draw(|dc| {
                let c = Canvas {
                    dc,
                    s: 1.5,
                    p: palette(),
                };
                let r = rectf(0.0, 0.0, 200.0, 100.0);
                text_spaced(&c, Font::Code, "628 183", r, c.p.text, Align::Center, 6.0);
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    #[test]
    fn a_layout_rect_converts_edge_for_edge() {
        let r = from_rect(RECT {
            left: 1,
            top: 2,
            right: 30,
            bottom: 40,
        });
        assert_eq!((r.left, r.top, r.right, r.bottom), (1.0, 2.0, 30.0, 40.0));
    }

    /// Every `.rs` file under `dir`, with its path relative to `root`
    /// ('/'-separated).
    fn sources(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("source dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                sources(root, &path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let rel = path.strip_prefix(root).expect("under src");
                let rel = rel.to_string_lossy().replace('\\', "/");
                out.push((rel, std::fs::read_to_string(&path).expect("source")));
            }
        }
    }

    /// GDI drawing calls found in `files` ((path, text) pairs), except where
    /// allowed: the native EDIT control (font and text colour) and the
    /// paint pass in `paint_with`. The needles are split so this test does
    /// not match itself; fluent.rs is scanned too (the GDI kit lived here).
    fn gdi_calls(files: &[(String, String)]) -> Vec<String> {
        // (needle, files allowed to use it)
        let rules: [(&str, &[&str]); 15] = [
            (concat!("gdi_", "text("), &[]),
            (concat!("gdi_", "round_rect("), &[]),
            (concat!("gdi_", "paint("), &[]),
            (concat!("gdi_", "icon("), &[]),
            (concat!("Stretch", "DIBits("), &[]),
            (concat!("Bit", "Blt("), &[]),
            (concat!("Draw", "TextW("), &[]),
            (concat!("Fill", "Rect("), &[]),
            (concat!("Round", "Rect("), &[]),
            // The search field draws its own text: the EDIT paints nothing (C4.3).
            (concat!("SetText", "Color("), &[]),
            (concat!("SetBk", "Color("), &[]),
            (concat!("CreateSolid", "Brush("), &[]),
            // Only the search field hides its EDIT behind an empty region.
            (concat!("SetWindow", "Rgn("), &["search_box.rs"]),
            // The native EDIT control needs a GDI font.
            (concat!("CreateFont", "W("), &["search_box.rs"]),
            // `paint_with` validates the window with a paint pass.
            (concat!("Begin", "Paint("), &["fluent.rs"]),
        ];
        let mut offending = Vec::new();
        for (name, body) in files {
            for (needle, allowed) in rules {
                if body.contains(needle) && !allowed.contains(&name.as_str()) {
                    offending.push(format!("{name}: {needle}"));
                }
            }
        }
        offending.sort();
        offending
    }

    /// Every window draws through Direct2D: no GDI text, shapes, blits or
    /// paint passes are left anywhere under src/ (subfolders included).
    #[test]
    fn no_gdi_drawing_left() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &root, &mut files);
        assert!(
            files.iter().any(|(n, _)| n.starts_with("pages/")),
            "subfolders are scanned"
        );
        let offending = gdi_calls(&files);
        assert!(offending.is_empty(), "GDI drawing left in: {offending:#?}");
    }

    /// Every menu, message and question is Relay's own window (COMPONENTS C1): no Win32 popup menu,
    /// message box or task dialog is left anywhere under src/.
    #[test]
    fn no_win32_popup_menus_or_message_boxes_left() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &root, &mut files);
        let banned = [
            concat!("Message", "Box"),
            concat!("TrackPopup", "Menu"),
            concat!("CreatePopup", "Menu("),
            concat!("Task", "Dialog"),
        ];
        let found: Vec<String> = files
            .iter()
            .flat_map(|(n, body)| {
                banned
                    .iter()
                    .filter(|b| body.contains(*b))
                    .map(move |b| format!("{n}: {b}"))
            })
            .collect();
        assert!(found.is_empty(), "old Win32 popups left in: {found:#?}");
    }

    /// COMPONENTS C6: corner radii come from the tokens (`tokens::RADIUS`) or make a pill or circle
    /// (`pill`); no rectangle invents its own radius (finding PC-7: 2, 3, 4 and 5 px were all in use).
    /// COMPONENTS C6: one focus ring, drawn by `focus_ring` / `focus_ring_around` only (finding PC-7 found
    /// four styles: the main window had a copy, the dialog drew a text-coloured 1 px ring).
    #[test]
    fn one_focus_ring_for_every_window() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &root, &mut files);
        let defs: Vec<&String> = files
            .iter()
            .filter(|(_, b)| b.contains(concat!("fn focus", "_ring(")))
            .map(|(n, _)| n)
            .collect();
        assert_eq!(defs, ["fluent.rs"], "focus ring defined elsewhere");
        let dialog = &files
            .iter()
            .find(|(n, _)| n == "dialog_window.rs")
            .expect("dialog")
            .1;
        assert!(
            dialog.contains("focus_ring_around("),
            "the dialog's buttons use the shared ring"
        );
    }

    /// COMPONENTS C6 / finding PC-8: every window Relay draws follows a move to a monitor with another
    /// scale (without it the window keeps its old pixel size and the new layout is cut or loose).
    #[test]
    fn every_window_follows_a_scale_change() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &root, &mut files);
        let windows = [
            "main_window.rs",
            "flyout.rs",
            "dialog_window.rs",
            "menu.rs",
            "qr_window.rs",
            "transfer_window.rs",
            "camera_window.rs",
            "screen_window.rs",
            "status.rs",
        ];
        let missing: Vec<&str> = windows
            .into_iter()
            .filter(|w| {
                let body = &files.iter().find(|(n, _)| n == w).expect("window file").1;
                let body = body
                    .split(
                        "#[cfg(test)]
mod tests",
                    )
                    .next()
                    .unwrap_or("");
                !body.contains(concat!("WM_DPI", "CHANGED =>"))
            })
            .collect();
        assert!(missing.is_empty(), "no WM_DPICHANGED handler: {missing:?}");
    }

    #[test]
    fn relay_solid_is_the_relay_page_not_native_grey() {
        use crate::look::Look;
        for (dark, t) in [
            (false, tokens::RELAY_LIGHT_COLORS),
            (true, tokens::RELAY_DARK_COLORS),
        ] {
            let bg = palette_for(Look::Relay, dark).bg;
            assert_eq!(bg, t.surface, "dark={dark}");
            assert_ne!(bg, palette_for(Look::Native, dark).bg, "dark={dark}");
        }
        // High contrast never reaches a look's table: the system's window colour (0x00BBGGRR in).
        assert_eq!(hc_palette(|_| 0x0033_2211).bg, 0x0011_2233);
    }

    #[test]
    fn a_scaled_window_is_kept_inside_the_work_area() {
        use windows::Win32::Foundation::RECT;
        let r = |l, t, rr, b| RECT {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        };
        // 1080p laptop at 150 %: about 1032 px of work area; the window grew to 1275 px.
        let work = r(1920, 0, 3840, 1032);
        assert_eq!(
            fit_in(r(2000, 40, 2600, 1315), work),
            r(2000, 0, 2600, 1032)
        );
        // Sticks out at the right: moved in, size kept.
        assert_eq!(
            fit_in(r(3500, 100, 4100, 600), work),
            r(3240, 100, 3840, 600)
        );
        // Already inside: unchanged.
        assert_eq!(
            fit_in(r(2000, 100, 2600, 600), work),
            r(2000, 100, 2600, 600)
        );
    }

    #[test]
    fn hover_is_the_text_at_six_percent_over_the_card() {
        use crate::look::Look;
        for (look, dark) in [Look::Native, Look::Relay]
            .into_iter()
            .flat_map(|l| [(l, false), (l, true)])
        {
            let p = palette_for(look, dark);
            assert_eq!(p.hover, mix(p.card, p.text, HOVER_ALPHA), "dark={dark}");
        }
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.5), 0x808080);
        assert_eq!(mix(0x102030, 0x102030, 0.7), 0x102030);
    }

    /// The arguments of a call whose text starts just after its `(`, split at the commas of its own level.
    fn top_level_args(text: &str) -> Vec<String> {
        let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
        for ch in text.chars() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(ch);
        }
        out.push(cur);
        out.retain(|a| !a.trim().is_empty());
        out
    }

    #[test]
    fn the_radius_scan_reads_a_call_over_several_lines() {
        let a = top_level_args(
            "\n    c,\n    &rectf(0.0, 1.0, 2.0, 3.0),\n    None,\n    6.0 * s,\n    false,\n);",
        );
        assert_eq!(a.len(), 5);
        assert_eq!(a[a.len() - 2].trim(), "6.0 * s");
    }

    #[test]
    fn every_corner_radius_comes_from_the_tokens() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &root, &mut files);
        let mut found = Vec::new();
        for (n, body) in &files {
            let body = body.replace("\r\n", "\n");
            let body = body.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
            // Whole calls, also those written over several lines (rustfmt splits the long ones).
            for (at, _) in body.match_indices("round_rect(") {
                let args = top_level_args(&body[at + "round_rect(".len()..]);
                let literal = args.len() >= 2
                    && args[args.len() - 2].trim().ne("0.0")
                    && args[args.len() - 2]
                        .split('*')
                        .next()
                        .is_some_and(|x| x.trim().parse::<f32>().is_ok());
                if literal {
                    let line = body[..at].matches('\n').count() + 1;
                    found.push(format!("{n}:{line}: round_rect({})", args.join(",")));
                }
            }
        }
        assert!(found.is_empty(), "radius not from the tokens: {found:#?}");
    }

    #[test]
    fn the_gdi_guard_catches_each_call_outside_its_allow_list() {
        let file = |n: &str, body: String| (n.to_owned(), body);
        let found = gdi_calls(&[
            file("pages/home.rs", concat!("Bit", "Blt(hdc, 0)").into()),
            file("a.rs", concat!("Fill", "Rect(hdc, &r, b)").into()),
            file("search_box.rs", concat!("SetWindow", "Rgn(edit, r)").into()),
            file("b.rs", concat!("SetText", "Color(hdc, c)").into()),
            file("c.rs", concat!("SetWindow", "Rgn(w, r)").into()),
            file("fluent.rs", concat!("Begin", "Paint(hwnd, &mut ps)").into()),
        ]);
        assert_eq!(
            found,
            [
                concat!("a.rs: Fill", "Rect("),
                concat!("b.rs: SetText", "Color("),
                concat!("c.rs: SetWindow", "Rgn("),
                concat!("pages/home.rs: Bit", "Blt("),
            ]
        );
    }

    /// Owner, 2026-12-24: an icon stands in the middle of its button, at every scale.
    #[test]
    fn an_icon_stands_in_the_middle_of_its_button() {
        let glyphs = [
            glyph::SEND,
            glyph::ADD,
            glyph::CLIPBOARD,
            glyph::MORE,
            glyph::CLOSE,
            glyph::SETTINGS,
            glyph::MESSAGE,
            glyph::PHONE,
            glyph::RENAME,
            glyph::SEARCH,
            glyph::FOLDER,
            glyph::DOWNLOAD,
            glyph::TRANSFERS,
        ];
        let mut off = Vec::new();
        for s in [1.0f32, 1.25, 1.5] {
            let shot = crate::d2d::Shot {
                look: crate::look::Look::Relay,
                dark: false,
                high_contrast: false,
                s,
            };
            let side = (32.0 * s).round() as usize;
            let (w, left, top) = (100usize, 20usize, 20usize);
            for g in glyphs {
                let mut fill = (0u32, 0u32);
                let px = crate::d2d::render_surface(
                    crate::look::SurfaceKind::MainWindow,
                    shot,
                    w as u32,
                    w as u32,
                    |c, _| {
                        let r = rectf(
                            left as f32,
                            top as f32,
                            (left + side) as f32,
                            (top + side) as f32,
                        );
                        fill = (c.p.primary, c.p.on_primary);
                        button_of(c, r, Some(g), "", ButtonKind::Accent);
                    },
                );
                let channel = |v: u32, k: usize| ((v >> (8 * k)) & 0xFF) as f32;
                // How much of a pixel the icon covers: 0 is the button's fill, 1 the icon's colour (BGRA, so k 0 is blue).
                let cover = |x: usize, y: usize| {
                    let i = (y * w + x) * 4;
                    (0..3)
                        .map(|k| {
                            (f32::from(px[i + k]) - channel(fill.0, k))
                                / (channel(fill.1, k) - channel(fill.0, k)).max(1.0)
                        })
                        .fold(0.0f32, f32::max)
                        .clamp(0.0, 1.0)
                };
                let inset = (side / 6).max(4);
                let inner = |start: usize| start + inset..start + side - inset;
                // The ink's edges to a fraction of a pixel, along x and then along y.
                let ends = |along_x: bool| {
                    let (a, b) = if along_x {
                        (inner(left), inner(top))
                    } else {
                        (inner(top), inner(left))
                    };
                    let most: Vec<(usize, f32)> = a
                        .map(|i| {
                            (
                                i,
                                b.clone()
                                    .map(|j| if along_x { cover(i, j) } else { cover(j, i) })
                                    .fold(0.0, f32::max),
                            )
                        })
                        .filter(|(_, m)| *m > 0.05)
                        .collect();
                    let (first, last) = (most[0], most[most.len() - 1]);
                    (first.0 as f32 + 1.0 - first.1, last.0 as f32 + last.1)
                };
                let (mid_x, mid_y) = (
                    left as f32 + side as f32 / 2.0,
                    top as f32 + side as f32 / 2.0,
                );
                let (l, r) = ends(true);
                let (t, b) = ends(false);
                let lean = if g == glyph::SEND {
                    (SEND_LEAN * s).round()
                } else {
                    0.0
                };
                let (dx, dy) = ((l + r) / 2.0 - mid_x - lean, (t + b) / 2.0 - mid_y);
                if dx.abs() > 0.6 || dy.abs() > 0.6 {
                    off.push(format!(
                        "U+{:04X} at {s}: {dx:+.2} across, {dy:+.2} down",
                        g as u32
                    ));
                }
            }
        }
        assert!(
            off.is_empty(),
            "icons off the middle of their buttons: {off:#?}"
        );
    }

    /// Owner, 2026-12-24: no boxy buttons beside round panes. Relay's are capsules, Native keeps Windows' 4 px.
    #[test]
    fn a_relay_button_is_a_capsule_and_a_native_one_is_not() {
        for (look, round) in [
            (crate::look::Look::Relay, true),
            (crate::look::Look::Native, false),
        ] {
            let shot = crate::d2d::Shot {
                look,
                dark: false,
                high_contrast: false,
                s: 1.0,
            };
            let mut fill = 0;
            let px = crate::d2d::render_surface(
                crate::look::SurfaceKind::MainWindow,
                shot,
                100,
                100,
                |c, _| {
                    fill = c.p.primary;
                    button_of(
                        c,
                        rectf(20.0, 20.0, 80.0, 52.0),
                        None,
                        "",
                        ButtonKind::Accent,
                    );
                },
            );
            let at = |x: usize, y: usize| {
                let p = &px[(y * 100 + x) * 4..][..3];
                u32::from(p[2]) << 16 | u32::from(p[1]) << 8 | u32::from(p[0])
            };
            assert_eq!(at(50, 36), fill, "{look:?}: the middle");
            assert_eq!(at(23, 23) != fill, round, "{look:?}: the corner");
        }
    }

    #[test]
    fn spacing_constants_are_on_the_4px_grid() {
        assert_eq!(GROUP_GAP % 4, 0);
        assert_eq!(ROW_PAD % 4, 0);
    }

    #[test]
    fn a_page_is_never_louder_than_home() {
        // Transfers, History, Devices and Settings sit in one big pane; Home sits on the bare light. A pane that
        // repaints the light with more saturation makes every other page look like another product.
        for dark in [false, true] {
            let shot = crate::d2d::Shot {
                look: crate::look::Look::Relay,
                dark,
                high_contrast: false,
                s: 1.0,
            };
            let corner = |pane: bool| {
                let px = crate::d2d::render_surface(
                    crate::look::SurfaceKind::MainWindow,
                    shot,
                    1000,
                    700,
                    |c, _| {
                        if pane {
                            round_rect(
                                c,
                                &rectf(200.0, 40.0, 1000.0, 700.0),
                                Some((c.p.card, 1.0)),
                                None,
                                tokens::RADIUS[1],
                                false,
                            );
                        }
                    },
                );
                let i = (660 * 1000 + 960) * 4;
                let ch = &px[i..i + 3];
                i32::from(*ch.iter().max().unwrap()) - i32::from(*ch.iter().min().unwrap())
            };
            let (page, home) = (corner(true), corner(false));
            assert!(
                page <= home,
                "dark={dark}: chroma {page} on a page, {home} on Home"
            );
        }
    }
}
