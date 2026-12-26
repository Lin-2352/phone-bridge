//! Pulling a file Relay holds out of its window: into Explorer, a mail, anything that takes files.
#![allow(unsafe_code)]

#[cfg(windows)]
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        System::{Com::IDataObject, Ole::DROPEFFECT_COPY},
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
    },
};

/// Whether a row's file can be pulled out at all.
pub fn can_drag(path: Option<&str>, missing: impl Fn(&str) -> bool) -> bool {
    path.is_some_and(|p| !missing(p))
}

/// Whether the pointer has gone far enough from where the button went down for a drag, by Windows' own drag
/// distance (`SM_CXDRAG`, `SM_CYDRAG`). Up to there it is still a click.
pub fn drag_starts(down: (i32, i32), now: (i32, i32), distance: (i32, i32)) -> bool {
    (now.0 - down.0).abs() >= distance.0 || (now.1 - down.1).abs() >= distance.1
}

/// The shell's own data object for a file: it carries `CF_HDROP`, which Explorer and mail programs read.
#[cfg(windows)]
fn data_object(path: &str) -> windows::core::Result<IDataObject> {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
            .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
    }
}

/// Runs Windows' drag of one file until the button is let go. Copy only: the file Relay saved stays where it is.
/// It runs its own message loop, so the caller holds no borrow and no mouse capture.
#[cfg(windows)]
pub fn drag(hwnd: HWND, path: &str) {
    // SAFETY: OLE runs on this (the window's) thread; the data object is released when it goes out of scope.
    let done = data_object(path)
        .and_then(|data| unsafe { SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY) });
    if done.is_err() {
        crate::ui::pill("Windows couldn't pick up that file", 5);
    }
}

/// What Explorer would hand a window for this file: a `CF_HDROP` block (the test frees it as a drop does).
#[cfg(all(test, windows))]
pub(crate) fn tests_hdrop(path: &str) -> windows::Win32::UI::Shell::HDROP {
    use windows::Win32::System::{
        Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
        Ole::CF_HDROP,
    };
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: a valid format; the block that comes back is owned by the caller.
    unsafe {
        let data = data_object(path).expect("a data object");
        let medium = data.GetData(&format).expect("CF_HDROP");
        windows::Win32::UI::Shell::HDROP(medium.u.hGlobal.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_cannot_be_dragged() {
        let gone = |p: &str| p == r"C:\x\gone.pdf";
        assert!(can_drag(Some(r"C:\x\here.pdf"), gone));
        assert!(!can_drag(Some(r"C:\x\gone.pdf"), gone));
        assert!(!can_drag(None, gone), "a text has no file");
    }

    #[test]
    fn a_small_move_is_still_a_click() {
        let at = (100, 100);
        assert!(!drag_starts(at, at, (4, 4)));
        assert!(!drag_starts(at, (103, 97), (4, 4)));
        assert!(drag_starts(at, (104, 100), (4, 4)));
        assert!(drag_starts(at, (100, 95), (4, 4)));
    }
}
