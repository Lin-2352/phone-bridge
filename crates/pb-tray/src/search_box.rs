//! Search field. Relay draws all of it in Direct2D: frame, placeholder, text, selection and caret
//! (COMPONENTS C4.3). A native `EDIT` child does the rest: keyboard, IME, clipboard, undo and screen
//! readers. The EDIT has an empty window region, so it never shows a pixel, on glass or not (it would
//! otherwise paint outside `WM_PAINT` and draw its own caret); clicks fall through to the parent, which
//! passes them to `click` and `drag_to`. The parent forwards `EN_CHANGE` as an ordinary `WM_COMMAND`.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::{
            Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
            Gdi::{
                CreateFontW, CreateRectRgn, DeleteObject, InvalidateRect, SetWindowRgn,
                FONT_QUALITY, HFONT, HGDIOBJ,
            },
        },
        UI::{
            Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETLIMITTEXT, EM_SETSEL},
            Input::KeyboardAndMouse::{
                GetFocus, GetKeyState, SetFocus, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB,
            },
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetCaretBlinkTime, GetDlgCtrlID, GetParent,
                GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, KillTimer, MoveWindow,
                SendMessageW, SetTimer, SetWindowLongW, SetWindowTextW, ShowWindow,
                SystemParametersInfoW, ES_AUTOHSCROLL, GWL_STYLE, HMENU, SPI_GETCARETWIDTH,
                SW_HIDE, SW_SHOWNA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE,
                WINDOW_STYLE, WM_CHAR, WM_CLEAR, WM_COMMAND, WM_CONTEXTMENU, WM_COPY, WM_CUT,
                WM_KEYDOWN, WM_KILLFOCUS, WM_NCDESTROY, WM_PASTE, WM_SETFOCUS, WM_SETFONT,
                WM_SETTEXT, WM_SYSKEYDOWN, WM_TIMER, WM_UNDO, WS_CHILD, WS_CLIPCHILDREN,
                WS_TABSTOP, WS_VISIBLE,
            },
        },
    },
};

use pb_platform_win::clipboard::{self, ClipText};

use crate::{
    d2d::color,
    fluent::{self, icon, rectf, round_rect, text, Align, Canvas, Font, RectF},
    search_view::{self, FieldPaint, SearchView},
};

/// The field's height in logical px, on every page (COMPONENTS C4.1).
pub const HEIGHT: f32 = 32.0;
/// Logical px: inset before the glyph, glyph area, right inset, text box height.
const LEFT_INSET: f32 = 12.0;
const GLYPH_AREA: f32 = 20.0;
/// From the glyph area to the text.
const GLYPH_GAP: f32 = 4.0;
const RIGHT_INSET: f32 = 8.0;
const EDIT_HEIGHT: f32 = 20.0;
/// Edit font height in logical px (the EDIT still measures and reads its text in it).
const FONT_PX: f32 = 14.0;
/// The caret blink timer on the EDIT.
const BLINK: usize = 0x5242;

/// What the subclass and the drawing share, kept beside the EDIT (its subclass data points here).
struct Field {
    caret_on: Cell<bool>,
    /// The end of the selection that moves, and the selection it was measured against.
    caret: Cell<u32>,
    prev_sel: Cell<(u32, u32)>,
    /// Where a mouse selection started.
    anchor: Cell<u32>,
    /// The word a double click picked: a drag then grows by whole words.
    word: Cell<Option<(u32, u32)>>,
    scroll: Cell<f32>,
    outer: Cell<RectF>,
    scale: Cell<f32>,
    cue: RefCell<String>,
    /// A message is typed here, not a search: see `SearchBox::set_message`.
    message: Cell<bool>,
}

/// The `EN_` code the parent gets when Enter sends a typed message.
pub const EN_SUBMIT: u32 = 0x5000;

/// The field as one frame draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSnap {
    pub outer: RectF,
    pub view: SearchView,
    pub paint: FieldPaint,
    pub cue: String,
    pub caret_w: f32,
    /// The icon before the text: a magnifier, or a speech bubble for a message.
    pub glyph: char,
    /// How far (logical px) the frame runs on past `outer`, over a button in its end. Only Home's message has one.
    pub tail: f32,
}

impl FieldSnap {
    /// The field in `outer` at scale `s` showing `view`, measured with DirectWrite; `prev_scroll` is the
    /// last frame's scroll.
    pub fn measure(
        outer: RectF,
        s: f32,
        view: SearchView,
        cue: &str,
        prev_scroll: f32,
    ) -> FieldSnap {
        let tr = edit_rect(outer, s);
        let caret_w = caret_width(s);
        let width = tr.right - tr.left;
        let paint = match fluent::line_layout(Font::Body, s, &view.text) {
            Some(l) => search_view::layout(&view, width, caret_w, prev_scroll, l.width(), &|i| {
                l.x_of(i)
            }),
            None => search_view::layout(&view, width, caret_w, 0.0, 0.0, &|_| 0.0),
        };
        FieldSnap {
            outer,
            view,
            paint,
            cue: cue.to_owned(),
            caret_w,
            glyph: fluent::glyph::SEARCH,
            tail: 0.0,
        }
    }
}

pub struct SearchBox {
    edit: HWND,
    field: Box<Field>,
    font: Cell<HFONT>,
    font_scale: Cell<f32>,
}

fn make_font(s: f32) -> HFONT {
    // SAFETY: plain font creation; deleted when replaced and in `Drop`.
    unsafe {
        CreateFontW(
            -((FONT_PX * s).round() as i32),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            // CLEARTYPE_QUALITY
            FONT_QUALITY(5),
            0,
            w!("Segoe UI Variable Text"),
        )
    }
}

const SUBCLASS_ID: usize = 1;

#[cfg(test)]
thread_local! {
    /// Repaints asked for by the subclass (hidden test windows keep no update region to read).
    static REPAINTS: Cell<u32> = const { Cell::new(0) };
    /// Messages the subclass asked to send.
    static SUBMITS: Cell<u32> = const { Cell::new(0) };
}

/// Puts `t` where the selection is, as typing would (Ctrl+Z takes it back), line breaks and all.
fn replace_selection(edit: HWND, t: &str) {
    let wide: Vec<u16> = t.encode_utf16().chain([0]).collect();
    // SAFETY: our edit reads the NUL-terminated text before the call returns.
    unsafe {
        SendMessageW(
            edit,
            EM_REPLACESEL,
            Some(WPARAM(1)),
            Some(LPARAM(wide.as_ptr() as isize)),
        );
    }
}

/// Enter in a message box sends; with Shift it starts a new line.
fn enter(hwnd: HWND) {
    // SAFETY: a key state query and a notification to our own parent.
    unsafe {
        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
            return replace_selection(hwnd, "\r\n");
        }
        #[cfg(test)]
        SUBMITS.with(|c| c.set(c.get() + 1));
        if let Ok(parent) = GetParent(hwnd) {
            let id = GetDlgCtrlID(hwnd) as u16 as usize;
            SendMessageW(
                parent,
                WM_COMMAND,
                Some(WPARAM(id | (EN_SUBMIT as usize) << 16)),
                Some(LPARAM(hwnd.0 as isize)),
            );
        }
    }
}

/// The caret is drawn again and the parent repaints the field.
fn changed(hwnd: HWND, field: &Field) {
    field.caret_on.set(true);
    #[cfg(test)]
    REPAINTS.with(|c| c.set(c.get() + 1));
    // SAFETY: timer and paint requests on our own windows.
    unsafe {
        if GetFocus() == hwnd {
            if let Some(ms) = search_view::blink_interval(GetCaretBlinkTime()) {
                SetTimer(Some(hwnd), BLINK, ms, None);
            }
        }
        if let Ok(parent) = GetParent(hwnd) {
            let _ = InvalidateRect(Some(parent), None, false);
        }
    }
}

/// The edit's keys outside a dialog: Tab and Shift+Tab go to the parent (which moves its focus), Esc
/// clears the text (`EN_CHANGE` follows), Enter does nothing and Ctrl+A selects all; none of them beep.
/// Every change of text, selection or focus repaints the field; the blink timer runs while focused.
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY (whole body): messages on the edit this procedure subclasses; `data` points at the
    // `Field` boxed in its `SearchBox`, which outlives the edit (the edit is destroyed first).
    unsafe {
        let field = &*(data as *const Field);
        match msg {
            // Ctrl+F, Ctrl+O, Ctrl+1 to 4, Ctrl+comma and Alt+Left are the window's, also from here.
            WM_KEYDOWN | WM_SYSKEYDOWN
                if crate::main_window::is_window_shortcut(
                    wparam.0 as u16,
                    GetKeyState(0x11) < 0,
                    GetKeyState(0x12) < 0,
                ) =>
            {
                if let Ok(parent) = GetParent(hwnd) {
                    SendMessageW(parent, msg, Some(wparam), Some(lparam));
                }
                LRESULT(0)
            }
            // Ctrl+F and Ctrl+O as characters: the edit would beep.
            WM_CHAR if matches!(wparam.0, 0x06 | 0x0f) => LRESULT(0),
            WM_KEYDOWN if wparam.0 == VK_TAB.0 as usize => {
                if let Ok(parent) = GetParent(hwnd) {
                    SendMessageW(parent, WM_KEYDOWN, Some(wparam), Some(lparam));
                }
                LRESULT(0)
            }
            // A draft is not thrown away by a key: Esc only leaves the box.
            // Esc only takes an open hint away, and does nothing else then.
            WM_KEYDOWN
                if wparam.0 == VK_ESCAPE.0 as usize
                    && GetParent(hwnd).is_ok_and(crate::hint::is_open) =>
            {
                if let Ok(parent) = GetParent(hwnd) {
                    crate::hint::close(parent);
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize && field.message.get() => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = SetFocus(Some(parent));
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                if GetWindowTextLengthW(hwnd) > 0 {
                    let _ = SetWindowTextW(hwnd, w!(""));
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize => {
                if field.message.get() {
                    enter(hwnd);
                }
                LRESULT(0)
            }
            // A one-line edit keeps only the first line of a paste; a message keeps them all.
            WM_PASTE if field.message.get() => match clipboard::get_text(Some(hwnd)) {
                Ok(ClipText::Text(t)) => {
                    replace_selection(hwnd, &t);
                    LRESULT(0)
                }
                // Marked private or not text: the edit's own paste decides.
                _ => DefSubclassProc(hwnd, msg, wparam, lparam),
            },
            // Ctrl+A: the plain edit beeps; select everything.
            WM_CHAR if wparam.0 == 0x01 => {
                SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                LRESULT(0)
            }
            // Tab, Enter and Esc as characters: the edit would beep.
            WM_CHAR if matches!(wparam.0, 0x09 | 0x0d | 0x1b) => LRESULT(0),
            WM_TIMER if wparam.0 == BLINK => {
                field.caret_on.set(!field.caret_on.get());
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = InvalidateRect(Some(parent), None, false);
                }
                LRESULT(0)
            }
            // The edit's own menu is Windows' plain one: the parent shows Relay's instead.
            WM_CONTEXTMENU => {
                if let Ok(parent) = GetParent(hwnd) {
                    SendMessageW(
                        parent,
                        WM_CONTEXTMENU,
                        Some(WPARAM(parent.0 as usize)),
                        Some(lparam),
                    );
                }
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = KillTimer(Some(hwnd), BLINK);
                changed(hwnd, field);
                r
            }
            WM_SETFOCUS | WM_KEYDOWN | WM_CHAR | WM_CUT | WM_PASTE | WM_CLEAR | WM_UNDO
            | WM_SETTEXT | EM_SETSEL | EM_REPLACESEL => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                changed(hwnd, field);
                r
            }
            WM_NCDESTROY => {
                let _ = KillTimer(Some(hwnd), BLINK);
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// Gives the edit `font` with no inner margins, so its text starts where Relay draws it.
fn set_font(edit: HWND, font: HFONT) {
    use windows::Win32::UI::Controls::EM_SETMARGINS;
    // SAFETY: our edit; the font outlives its use (deleted in `place`/`Drop`).
    unsafe {
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        // EC_LEFTMARGIN | EC_RIGHTMARGIN, both 0.
        SendMessageW(edit, EM_SETMARGINS, Some(WPARAM(3)), Some(LPARAM(0)));
    }
}

/// The caret's width in pixels at scale `s` (Windows' text cursor thickness setting).
fn caret_width(s: f32) -> f32 {
    let mut w: u32 = 1;
    // SAFETY: SPI_GETCARETWIDTH writes one DWORD through the pointer.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCARETWIDTH,
            0,
            Some(&mut w as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (w.max(1) as f32 * s).round().max(1.0)
}

impl SearchBox {
    /// Creates the `EDIT` under `parent` with control id `id`. It never paints: an empty window region
    /// hides it while its rect, focus and text stay real for the keyboard, the IME and screen readers.
    pub fn new(parent: HWND, id: u16) -> Result<Self, String> {
        // SAFETY: style change and child creation on a window of this thread.
        let edit = unsafe {
            let style = GetWindowLongW(parent, GWL_STYLE) as u32;
            if style & WS_CLIPCHILDREN.0 == 0 {
                SetWindowLongW(parent, GWL_STYLE, (style | WS_CLIPCHILDREN.0) as i32);
            }
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(id as usize as *mut _)),
                None,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(EDIT): {e}"))?;
        let field = Box::new(Field {
            caret_on: Cell::new(true),
            caret: Cell::new(0),
            prev_sel: Cell::new((0, 0)),
            anchor: Cell::new(0),
            word: Cell::new(None),
            scroll: Cell::new(0.0),
            outer: Cell::new(rectf(0.0, 0.0, 0.0, 0.0)),
            scale: Cell::new(1.0),
            cue: RefCell::new(String::new()),
            message: Cell::new(false),
        });
        // SAFETY: the region is handed to the system (it owns and frees it); the subclass is removed on
        // WM_NCDESTROY, and its data (the boxed field) lives until after the edit is destroyed.
        unsafe {
            let _ = SetWindowRgn(edit, Some(CreateRectRgn(0, 0, 0, 0)), false);
            let _ = SetWindowSubclass(
                edit,
                Some(subclass),
                SUBCLASS_ID,
                &*field as *const Field as usize,
            );
        }
        let font = make_font(1.0);
        set_font(edit, font);
        Ok(Self {
            edit,
            field,
            font: Cell::new(font),
            font_scale: Cell::new(1.0),
        })
    }

    /// Moves the edit inside `outer` (client pixels) at scale `s`; nothing happens when neither changed.
    pub fn place(&self, outer: RectF, s: f32) {
        if self.field.outer.get() == outer && (self.font_scale.get() - s).abs() <= f32::EPSILON {
            return;
        }
        self.field.outer.set(outer);
        self.field.scale.set(s);
        if (self.font_scale.get() - s).abs() > f32::EPSILON {
            let font = make_font(s);
            set_font(self.edit, font);
            // SAFETY: the control switched to the new font, so the old one is free.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.get().0)) };
            self.font.set(font);
            self.font_scale.set(s);
        }
        let r = edit_rect(outer, s);
        // SAFETY: moves our own child window.
        let _ = unsafe {
            MoveWindow(
                self.edit,
                r.left.round() as i32,
                r.top.round() as i32,
                (r.right - r.left).round() as i32,
                (r.bottom - r.top).round() as i32,
                false,
            )
        };
    }

    /// The field's state for drawing: the text, the selection and its moving end, the focus and the blink.
    pub fn view(&self) -> SearchView {
        let mut text = self.text();
        if self.field.message.get() {
            // One line is drawn: each break shows as a mark, as long as what it stands for.
            text = text
                .replace("\r\n", "\u{23ce} ")
                .replace(['\r', '\n'], "\u{23ce}");
        }
        let (mut a, mut b) = (0u32, 0u32);
        // SAFETY: EM_GETSEL writes the two positions through the pointers, which outlive the call.
        unsafe {
            SendMessageW(
                self.edit,
                EM_GETSEL,
                Some(WPARAM(&mut a as *mut u32 as usize)),
                Some(LPARAM(&mut b as *mut u32 as isize)),
            );
        }
        let f = &self.field;
        let caret = search_view::active_end(f.prev_sel.get(), (a, b), f.caret.get());
        f.prev_sel.set((a, b));
        f.caret.set(caret);
        SearchView {
            text,
            sel: (a, b),
            caret,
            focused: self.focused(),
            caret_on: f.caret_on.get(),
        }
    }

    /// The text laid out for hit-testing at the field's scale.
    fn line(&self, text: &str) -> Option<fluent::LineLayout> {
        fluent::line_layout(Font::Body, self.field.scale.get(), text)
    }

    /// Everything one frame draws, measured; keeps the scroll for the next frame. The text scrolls as
    /// far as the edit scrolled it (where it has the first character), so the IME window, Narrator and
    /// Magnifier, which follow the edit's own caret, find it where Relay draws it.
    pub fn snap(&self) -> FieldSnap {
        let view = self.view();
        let prev = self
            .edit_scroll(&view.text)
            .unwrap_or(self.field.scroll.get());
        let mut f = FieldSnap::measure(
            self.field.outer.get(),
            self.field.scale.get(),
            view,
            &self.field.cue.borrow(),
            prev,
        );
        if self.field.message.get() {
            f.glyph = fluent::glyph::MESSAGE;
        }
        self.field.scroll.set(f.paint.scroll_x);
        f
    }

    /// How far the edit scrolled its text, in pixels: minus where it has the first character
    /// (`EM_POSFROMCHAR` packs a signed x in the low word). None for no text.
    fn edit_scroll(&self, text: &str) -> Option<f32> {
        use windows::Win32::UI::Controls::EM_POSFROMCHAR;
        if text.is_empty() {
            return None;
        }
        // SAFETY: a plain query to our own edit.
        let r = unsafe { SendMessageW(self.edit, EM_POSFROMCHAR, Some(WPARAM(0)), None) }.0;
        (r != -1).then(|| (-f32::from(r as u32 as u16 as i16)).max(0.0))
    }

    /// Selects from `anchor` to `pos`, the caret at `pos`.
    fn select(&self, anchor: u32, pos: u32) {
        let f = &self.field;
        f.anchor.set(anchor);
        f.caret.set(pos);
        f.prev_sel.set((anchor.min(pos), anchor.max(pos)));
        // SAFETY: a plain message to our own edit (the caret goes to the second position).
        unsafe {
            SendMessageW(
                self.edit,
                EM_SETSEL,
                Some(WPARAM(anchor as usize)),
                Some(LPARAM(pos as isize)),
            );
        }
    }

    /// The position under `x_in_box` pixels from the text box's left edge, through the scroll.
    fn pos_at(&self, x_in_box: f32) -> u32 {
        let text = self.text();
        match self.line(&text) {
            Some(l) => search_view::hit(x_in_box, self.field.scroll.get(), &|x| l.pos_at(x)),
            None => 0,
        }
    }

    /// A press at `x_in_box` pixels from the text box's left edge: moves the caret there, or extends the
    /// selection to it with Shift.
    pub fn click(&self, x_in_box: f32, extend: bool) {
        let pos = self.pos_at(x_in_box);
        let anchor = if extend {
            let v = self.view();
            if v.caret == v.sel.0 {
                v.sel.1
            } else {
                v.sel.0
            }
        } else {
            pos
        };
        self.field.word.set(None);
        self.select(anchor, pos);
    }

    /// The pointer dragged to `x_in_box` with the button down: the selection follows it, by whole
    /// words after a double click.
    pub fn drag_to(&self, x_in_box: f32) {
        let pos = self.pos_at(x_in_box);
        match self.field.word.get() {
            Some(word) => {
                let (anchor, caret) = search_view::extend_word(&self.text(), word, pos);
                self.select(anchor, caret);
                self.field.word.set(Some(word));
            }
            None => self.select(self.field.anchor.get(), pos),
        }
    }

    /// A double click at `x_in_box`: selects the word there.
    pub fn select_word(&self, x_in_box: f32) {
        let pos = self.pos_at(x_in_box);
        let (a, b) = search_view::word_at(&self.text(), pos);
        self.select(a, b);
        self.field.word.set(Some((a, b)));
    }

    pub fn text(&self) -> String {
        // SAFETY: reads our edit's text into a buffer of the reported length.
        unsafe {
            let n = GetWindowTextLengthW(self.edit).max(0) as usize;
            let mut buf = vec![0u16; n + 1];
            let got = GetWindowTextW(self.edit, &mut buf).max(0) as usize;
            String::from_utf16_lossy(&buf[..got])
        }
    }

    pub fn set_text(&self, t: &str) {
        let wide: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let _ = unsafe { SetWindowTextW(self.edit, PCWSTR(wide.as_ptr())) };
    }

    /// The grey hint drawn while the field is empty; it is also the edit's accessible name (the edit
    /// has no window text of its own), so Narrator reads the field's purpose.
    pub fn set_cue(&self, t: &str) {
        if *self.field.cue.borrow() != t {
            *self.field.cue.borrow_mut() = t.to_owned();
            name_for_screen_readers(self.edit, t);
        }
    }

    /// A box for typing a message: Enter sends (`EN_SUBMIT`), Shift+Enter starts a line, a paste keeps
    /// its lines and Esc keeps the draft.
    pub fn set_message(&self, on: bool) {
        self.field.message.set(on);
    }

    #[cfg(test)]
    fn insert(&self, t: &str) {
        replace_selection(self.edit, t);
    }

    pub fn focus(&self) {
        // SAFETY: focuses our own child.
        let _ = unsafe { SetFocus(Some(self.edit)) };
    }

    /// Typing (and pasting) stops at `units` UTF-16 units.
    pub fn limit(&self, units: usize) {
        // SAFETY: a plain message to our own edit.
        unsafe {
            SendMessageW(self.edit, EM_SETLIMITTEXT, Some(WPARAM(units)), None);
        }
    }

    /// Shows the edit (without activating it) or hides it; a hidden edit
    /// hands the keyboard focus back to its parent.
    pub fn show(&self, on: bool) {
        // SAFETY: focus and visibility of our own child; may send focus
        // notifications to the parent, so the caller holds no borrow of it.
        unsafe {
            if !on && GetFocus() == self.edit {
                if let Ok(parent) = GetParent(self.edit) {
                    let _ = SetFocus(Some(parent));
                }
            }
            let _ = ShowWindow(self.edit, if on { SW_SHOWNA } else { SW_HIDE });
        }
    }

    /// Runs a field menu command on the edit, as its own keys would.
    pub fn command(&self, c: FieldCmd) {
        let (msg, w, l) = match c {
            FieldCmd::Cut => (WM_CUT, 0, 0),
            FieldCmd::Copy => (WM_COPY, 0, 0),
            FieldCmd::Paste => (WM_PASTE, 0, 0),
            FieldCmd::SelectAll => (EM_SETSEL, 0, -1),
        };
        self.focus();
        // SAFETY: a plain message to our own edit.
        unsafe {
            SendMessageW(self.edit, msg, Some(WPARAM(w)), Some(LPARAM(l)));
        }
    }

    /// Whether the edit has the keyboard focus.
    pub fn focused(&self) -> bool {
        // SAFETY: plain query.
        unsafe { GetFocus() == self.edit }
    }
}

impl Drop for SearchBox {
    fn drop(&mut self) {
        clear_name(self.edit);
        // SAFETY: handles we created; the edit goes first so nothing uses the font or the field.
        unsafe {
            let _ = DestroyWindow(self.edit);
            let _ = DeleteObject(HGDIOBJ(self.font.get().0));
        }
    }
}

/// What the field's own context menu can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldCmd {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The field menu's WM_COMMAND ids (outside the tray's and the row menu's).
const FIELD_IDS: [(usize, FieldCmd); 4] = [
    (0x5211, FieldCmd::Cut),
    (0x5212, FieldCmd::Copy),
    (0x5213, FieldCmd::Paste),
    (0x5214, FieldCmd::SelectAll),
];

/// The command a field menu id stands for.
pub fn field_cmd_of(id: usize) -> Option<FieldCmd> {
    FIELD_IDS.iter().find(|(i, _)| *i == id).map(|(_, c)| *c)
}

/// The field's context menu (Relay's own, COMPONENTS C1): Cut and Copy need a selection, Paste needs
/// text on the clipboard, Select all needs text; an item that cannot act says why.
pub fn field_menu_items(has_sel: bool, has_text: bool, can_paste: bool) -> Vec<crate::menu::Item> {
    use crate::menu::Item;
    let item = |glyph, label, cmd: FieldCmd, why: Option<&str>| {
        let id = FIELD_IDS
            .iter()
            .find(|(_, c)| *c == cmd)
            .map_or(0, |(i, _)| *i);
        let it = Item::new(glyph, label, id);
        match why {
            Some(w) => it.disabled(w),
            None => it,
        }
    };
    let no_sel = (!has_sel).then_some("Select text first");
    vec![
        item('\u{E8C6}', "Cut", FieldCmd::Cut, no_sel),
        item('\u{E8C8}', "Copy", FieldCmd::Copy, no_sel),
        item(
            '\u{E77F}',
            "Paste",
            FieldCmd::Paste,
            (!can_paste).then_some("Nothing to paste"),
        ),
        Item::separator(),
        item(
            '\u{E8B3}',
            "Select all",
            FieldCmd::SelectAll,
            (!has_text).then_some("Nothing to select"),
        ),
    ]
}

/// Whether the clipboard holds text (its contents are not read).
pub fn clipboard_has_text() -> bool {
    use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
    // SAFETY: a plain query; CF_UNICODETEXT.
    unsafe { IsClipboardFormatAvailable(13) }.is_ok()
}

/// OBJID_CLIENT, CHILDID_SELF: the edit itself.
const OBJID_CLIENT: u32 = 0xFFFF_FFFC;

fn acc_props() -> Option<windows::Win32::UI::Accessibility::IAccPropServices> {
    use windows::Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        UI::Accessibility::CLSID_AccPropServices,
    };
    // SAFETY: COM on this UI thread (an STA, as the app's other UI threads are; a thread already in
    // another mode keeps it), then an in-process object.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER).ok()
    }
}

/// Sets the accessible name of `edit` (Dynamic Annotation, read by Narrator and UI Automation).
fn name_for_screen_readers(edit: HWND, name: &str) {
    use windows::Win32::UI::Accessibility::PROPID_ACC_NAME;
    let Some(svc) = acc_props() else { return };
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: our own edit; `wide` is NUL-terminated and outlives the call.
    let _ = unsafe {
        svc.SetHwndPropStr(
            edit,
            OBJID_CLIENT,
            0,
            PROPID_ACC_NAME,
            PCWSTR(wide.as_ptr()),
        )
    };
}

/// Drops the annotation before the edit goes (the service keeps it per window handle).
fn clear_name(edit: HWND) {
    use windows::Win32::UI::Accessibility::PROPID_ACC_NAME;
    let Some(svc) = acc_props() else { return };
    // SAFETY: our own edit, still alive here.
    let _ = unsafe { svc.ClearHwndProps(edit, OBJID_CLIENT, 0, &[PROPID_ACC_NAME]) };
}

/// The text box inside the frame `outer` (pixels) at scale `s`: after the glyph area, 8 logical px
/// from the right, 20 px high, centred. The hidden EDIT sits exactly here.
pub fn edit_rect(outer: RectF, s: f32) -> RectF {
    let h = EDIT_HEIGHT * s;
    let top = outer.top + ((outer.bottom - outer.top) - h) / 2.0;
    rectf(
        outer.left + (LEFT_INSET + GLYPH_AREA + GLYPH_GAP) * s,
        top,
        outer.right - RIGHT_INSET * s,
        top + h,
    )
}

/// A message field at rest, saying `cue`: what a page draws where the live field sits over it.
pub fn draw_resting(c: &mut Canvas, outer: RectF, cue: &str) {
    let view = SearchView {
        text: String::new(),
        sel: (0, 0),
        caret: 0,
        focused: false,
        caret_on: false,
    };
    let mut f = FieldSnap::measure(outer, c.s, view, cue, 0.0);
    f.glyph = fluent::glyph::MESSAGE;
    f.tail = crate::pages::combined::BUTTON_H;
    draw_field(c, &f);
}

/// The frame around the text: surface fill, a 3:1 border (accent while focused) and the field's glyph.
pub fn draw_frame(c: &mut Canvas, outer: RectF, focused: bool, mark: char) {
    let p = c.p;
    let border = if focused { p.primary } else { p.outline_strong };
    round_rect(
        c,
        &outer,
        Some((p.card, 1.0)),
        Some(border),
        fluent::control_radius(c, &outer),
        false,
    );
    let left = outer.left + LEFT_INSET * c.s;
    let glyph = rectf(left, outer.top, left + GLYPH_AREA * c.s, outer.bottom);
    icon(c, mark, glyph, p.text2);
}

/// A plain filled rectangle (selection, caret).
fn fill(c: &Canvas, r: RectF, rgb: u32) {
    // SAFETY: drawing calls inside the surface's BeginDraw/EndDraw; the brush is dropped here.
    unsafe {
        if let Ok(b) = c.dc.CreateSolidColorBrush(&color(rgb, 1.0), None) {
            c.dc.FillRectangle(&r, &b);
        }
    }
}

/// The whole field: frame, then the placeholder or the text (scrolled), the selection with its text in
/// the accent's text colour, and the caret. Clipped to the text box.
pub fn draw_field(c: &mut Canvas, f: &FieldSnap) {
    let mut frame = f.outer;
    frame.right += f.tail * c.s;
    draw_frame(c, frame, f.view.focused, f.glyph);
    let p = c.p;
    let tr = edit_rect(f.outer, c.s);
    // SAFETY: clip push/pop pair inside the surface's BeginDraw/EndDraw.
    unsafe { c.dc.PushAxisAlignedClip(&tr, D2D1_ANTIALIAS_MODE_ALIASED) };
    if f.paint.placeholder {
        text(c, Font::Body, &f.cue, tr, p.text2, Align::Left);
    } else {
        let x0 = tr.left + f.paint.origin_x;
        let line = rectf(x0, tr.top, x0 + 100_000.0, tr.bottom);
        text(c, Font::Body, &f.view.text, line, p.text, Align::Left);
        if let Some((a, b)) = f.paint.selection {
            let sel = rectf(tr.left + a, tr.top, tr.left + b, tr.bottom);
            fill(c, sel, p.primary);
            // SAFETY: a nested clip pair inside the one above.
            unsafe { c.dc.PushAxisAlignedClip(&sel, D2D1_ANTIALIAS_MODE_ALIASED) };
            text(c, Font::Body, &f.view.text, line, p.on_primary, Align::Left);
            // SAFETY: pops the clip pushed just above.
            unsafe { c.dc.PopAxisAlignedClip() };
        }
    }
    if let Some(x) = f.paint.caret {
        let inset = 2.0 * c.s;
        let r = rectf(
            tr.left + x,
            tr.top + inset,
            tr.left + x + f.caret_w,
            tr.bottom - inset,
        );
        fill(c, r, p.text);
    }
    // SAFETY: pops the clip pushed at the top.
    unsafe { c.dc.PopAxisAlignedClip() };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluent::rectf;

    #[test]
    fn edit_sits_inside_the_frame_after_the_glyph() {
        let r = edit_rect(rectf(0., 0., 300., 36.), 1.0);
        assert!(r.left >= 36.0 && r.right <= 292.0 && (r.top - 8.0).abs() < 0.5);
    }

    #[test]
    fn the_edit_never_paints_on_screen() {
        use windows::Win32::{
            Foundation::RECT,
            Graphics::Gdi::{CreateRectRgn, GetWindowRgn, NULLREGION},
            UI::WindowsAndMessaging::GetWindowRect,
        };
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.place(rectf(10.0, 10.0, 310.0, 42.0), 1.0);
        // SAFETY: queries on our own windows; the region handle is ours and deleted.
        unsafe {
            let rgn = CreateRectRgn(0, 0, 1, 1);
            assert_eq!(
                GetWindowRgn(sb.edit, rgn),
                NULLREGION,
                "empty window region"
            );
            let _ = DeleteObject(HGDIOBJ(rgn.0));
            let mut r = RECT::default();
            let _ = GetWindowRect(sb.edit, &mut r);
            assert!(
                r.right > r.left && r.bottom > r.top,
                "its rect stays real for UIA and the IME"
            );
        }
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    /// A key as the edit gets it, with Shift held or not.
    fn key(sb: &SearchBox, vk: u16, shift: bool) {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState;
        let mut state = [0u8; 256];
        state[0x10] = if shift { 0x80 } else { 0 };
        // SAFETY: this thread's key state and a message to our own edit.
        unsafe {
            let _ = SetKeyboardState(&state);
            SendMessageW(
                sb.edit,
                WM_KEYDOWN,
                Some(WPARAM(vk as usize)),
                Some(LPARAM(0)),
            );
            let _ = SetKeyboardState(&[0u8; 256]);
        }
    }

    #[test]
    fn in_a_message_box_enter_sends_shift_enter_breaks_the_line_and_esc_keeps_the_draft() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("box");
        sb.set_message(true);
        sb.set_text("hi");
        // SAFETY: a message to our own edit: the caret to the end.
        unsafe { SendMessageW(sb.edit, EM_SETSEL, Some(WPARAM(2)), Some(LPARAM(2))) };
        let before = SUBMITS.with(Cell::get);
        key(&sb, VK_RETURN.0, true);
        assert_eq!(sb.text(), "hi\r\n", "Shift+Enter starts a line");
        assert_eq!(SUBMITS.with(Cell::get), before);
        sb.insert("there\r\nfriend");
        assert_eq!(
            sb.text(),
            "hi\r\nthere\r\nfriend",
            "every line of a paste stays"
        );
        assert_eq!(
            sb.view().text,
            "hi\u{23ce} there\u{23ce} friend",
            "drawn on one line, a mark for each break, same length"
        );
        key(&sb, VK_ESCAPE.0, false);
        assert!(sb.text().ends_with("friend"), "Esc keeps what was typed");
        key(&sb, VK_RETURN.0, false);
        assert_eq!(SUBMITS.with(Cell::get), before + 1);
        sb.set_message(false);
        key(&sb, VK_RETURN.0, false);
        assert_eq!(
            SUBMITS.with(Cell::get),
            before + 1,
            "a search box has nothing to send"
        );
        key(&sb, VK_ESCAPE.0, false);
        assert_eq!(sb.text(), "");
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn view_reports_text_selection_and_focus() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.set_text("camera");
        // SAFETY: a message to our own edit.
        unsafe {
            SendMessageW(
                sb.edit,
                windows::Win32::UI::Controls::EM_SETSEL,
                Some(WPARAM(1)),
                Some(LPARAM(4)),
            );
        }
        let v = sb.view();
        assert_eq!(v.text, "camera");
        assert_eq!(v.sel, (1, 4));
        assert!(!v.focused);
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn a_caret_move_asks_for_a_repaint() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.place(rectf(10.0, 10.0, 310.0, 42.0), 1.0);
        sb.set_text("camera");
        let before = REPAINTS.with(Cell::get);
        // SAFETY: a key as the keyboard would send it, to our own edit.
        unsafe {
            // VK_LEFT
            SendMessageW(sb.edit, WM_KEYDOWN, Some(WPARAM(0x25)), None);
        }
        assert!(
            REPAINTS.with(Cell::get) > before,
            "a caret move must repaint the field"
        );
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn a_click_in_the_text_sets_the_caret() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.place(rectf(10.0, 10.0, 310.0, 42.0), 1.0);
        sb.set_text("camera");
        sb.click(-10.0, false);
        assert_eq!(sb.view().sel, (0, 0));
        sb.click(1000.0, false);
        assert_eq!(sb.view().sel, (6, 6));
        sb.click(-10.0, true);
        assert_eq!(sb.view().sel, (0, 6), "Shift extends from the caret");
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    /// The IME window, Narrator and Magnifier follow the edit's own caret: where Relay draws a
    /// character must be where the edit has it, also once a long query has scrolled.
    #[test]
    fn the_drawn_text_sits_where_the_edit_puts_it() {
        use windows::Win32::UI::Controls::{EM_POSFROMCHAR, EM_SCROLLCARET};
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.limit(200);
        let outer = rectf(10.0, 10.0, 210.0, 42.0);
        sb.place(outer, 1.0);
        let long = "a very long query that does not fit in the field at all, typed to the end";
        sb.set_text(long);
        let n = long.encode_utf16().count() as u32;
        let l = fluent::line_layout(Font::Body, 1.0, long).expect("layout");
        for at in [n - 1, n / 2, 3] {
            // SAFETY: messages to our own edit.
            let edit_x = unsafe {
                SendMessageW(
                    sb.edit,
                    EM_SETSEL,
                    Some(WPARAM(at as usize)),
                    Some(LPARAM(at as isize)),
                );
                SendMessageW(sb.edit, EM_SCROLLCARET, None, None);
                let r = SendMessageW(sb.edit, EM_POSFROMCHAR, Some(WPARAM(at as usize)), None);
                (r.0 as u32 & 0xFFFF) as u16 as i16 as f32
            };
            let snap = sb.snap();
            let drawn = snap.paint.origin_x + l.x_of(at);
            assert!(
                (edit_x - drawn).abs() <= 3.0,
                "char {at}: the edit has it at {edit_x}, Relay draws it at {drawn}"
            );
        }
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn a_double_clicked_word_survives_a_small_drag() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.place(rectf(10.0, 10.0, 310.0, 42.0), 1.0);
        let t = "alpha beta gamma";
        sb.set_text(t);
        let l = fluent::line_layout(Font::Body, 1.0, t).expect("layout");
        let mid = (l.x_of(7) + l.x_of(8)) / 2.0;
        sb.select_word(mid);
        assert_eq!(sb.view().sel, (6, 10));
        sb.drag_to(mid + 2.0);
        assert_eq!(sb.view().sel, (6, 10), "a jitter keeps the word");
        sb.drag_to(l.x_of(14));
        assert_eq!(sb.view().sel, (6, 16), "dragging on picks whole words");
        sb.click(l.x_of(1), false);
        sb.drag_to(l.x_of(3));
        assert_eq!(
            sb.view().sel,
            (1, 3),
            "a plain press drags by characters again"
        );
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    /// Narrator reads the field's purpose: the edit has no window text of its own, so its accessible
    /// name is set from the placeholder.
    #[test]
    fn the_field_is_named_for_screen_readers() {
        use windows::core::{Interface, BSTR};
        use windows::Win32::{
            System::{
                Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
                Variant::{VARIANT, VT_I4},
            },
            UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
        };
        // SAFETY: COM on this test thread, then queries on our own windows.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.set_cue("Search settings");
        // SAFETY: the accessible object of our own edit; the VARIANT is a plain VT_I4 0 (CHILDID_SELF).
        let name = unsafe {
            let mut p = std::ptr::null_mut();
            // OBJID_CLIENT
            AccessibleObjectFromWindow(sb.edit, 0xFFFF_FFFC, &IAccessible::IID, &mut p)
                .expect("accessible object");
            let acc = IAccessible::from_raw(p);
            let mut v = VARIANT::default();
            (*v.Anonymous.Anonymous).vt = VT_I4;
            acc.get_accName(&v).unwrap_or_else(|_| BSTR::new())
        };
        assert_eq!(name.to_string(), "Search settings");
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn the_field_menu_offers_cut_copy_paste_and_select_all() {
        let labels = |v: Vec<crate::menu::Item>| -> Vec<(String, bool)> {
            v.into_iter()
                .filter(|i| i.id != 0)
                .map(|i| (i.label.clone(), i.clickable()))
                .collect()
        };
        let s = |x: &str| x.to_owned();
        assert_eq!(
            labels(field_menu_items(true, true, true)),
            [
                (s("Cut"), true),
                (s("Copy"), true),
                (s("Paste"), true),
                (s("Select all"), true)
            ]
        );
        assert_eq!(
            labels(field_menu_items(false, false, false)),
            [
                (s("Cut"), false),
                (s("Copy"), false),
                (s("Paste"), false),
                (s("Select all"), false)
            ]
        );
        assert_eq!(field_cmd_of(0x5214), Some(FieldCmd::SelectAll));
        assert_eq!(
            field_cmd_of(0x5202),
            None,
            "a row menu id is not a field command"
        );
    }

    #[test]
    fn select_all_from_the_menu_selects_the_text() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.set_text("camera");
        sb.command(FieldCmd::SelectAll);
        assert_eq!(sb.view().sel, (0, 6));
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn esc_clears_and_enter_and_tab_type_nothing() {
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.set_text("cam");
        // SAFETY: messages to our own edit, as the keyboard would send them.
        unsafe {
            for ch in [0x0d, 0x09, 0x1b] {
                SendMessageW(sb.edit, WM_CHAR, Some(WPARAM(ch)), None);
            }
            SendMessageW(
                sb.edit,
                WM_KEYDOWN,
                Some(WPARAM(VK_RETURN.0 as usize)),
                None,
            );
        }
        assert_eq!(sb.text(), "cam");
        // SAFETY: as above.
        unsafe {
            SendMessageW(
                sb.edit,
                WM_KEYDOWN,
                Some(WPARAM(VK_ESCAPE.0 as usize)),
                None,
            );
        }
        assert_eq!(sb.text(), "");
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(parent);
        }
    }

    #[test]
    fn typed_text_round_trips_and_parent_clips_children() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DestroyWindow, GetWindowLongW, GWL_STYLE, WS_CLIPCHILDREN,
        };
        let parent = crate::d2d::test_window();
        let sb = SearchBox::new(parent, 101).expect("search box");
        sb.set_text("héllo 📄");
        assert_eq!(sb.text(), "héllo 📄");
        // SAFETY: our own test window.
        unsafe {
            let style = GetWindowLongW(parent, GWL_STYLE) as u32;
            assert!(style & WS_CLIPCHILDREN.0 != 0);
        }
        drop(sb);
        // SAFETY: our own test window.
        unsafe {
            let _ = DestroyWindow(parent);
        }
    }
}
