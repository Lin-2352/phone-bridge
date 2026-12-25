//! Files dragged over the tray window. `WM_DROPFILES` reports only the drop, so the window is an OLE
//! drop target: it hears the files arrive and leave as well. The thread must run OLE (`ui::start_ole`).
#![allow(unsafe_code)]

use std::{cell::Cell, path::PathBuf};

use windows::{
    core::{implement, Ref},
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
            Ole::{
                IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
};

/// Files are over the window (true) or left it (false); answers whether a drop would send them.
pub type Over = Box<dyn Fn(bool) -> bool>;
/// The dropped files.
pub type Dropped = Box<dyn Fn(Vec<PathBuf>)>;

#[implement(IDropTarget)]
struct Target {
    over: Over,
    dropped: Dropped,
    /// What the pointer is told while the files are over the window.
    effect: Cell<DROPEFFECT>,
}

pub fn register(hwnd: HWND, over: Over, dropped: Dropped) -> windows::core::Result<()> {
    let target: IDropTarget = Target {
        over,
        dropped,
        effect: Cell::new(DROPEFFECT_NONE),
    }
    .into();
    // SAFETY: our own window and a live target, which Windows keeps until `revoke`.
    unsafe { RegisterDragDrop(hwnd, &target) }
}

/// Releases the window's target. A window that never got one is left as it is.
pub fn revoke(hwnd: HWND) {
    // SAFETY: our own window; with no target registered the call only says so.
    let _ = unsafe { RevokeDragDrop(hwnd) };
}

/// The clipboard format of dragged files.
fn files_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The files `data` carries; empty when it carries none.
fn files_of(data: &IDataObject) -> Vec<PathBuf> {
    // SAFETY: a valid format; the medium that comes back is read and then released once.
    unsafe {
        let Ok(mut medium) = data.GetData(&files_format()) else {
            return Vec::new();
        };
        let drop = HDROP(medium.u.hGlobal.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..n)
            .map(|i| {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, Some(&mut buf));
                PathBuf::from(String::from_utf16_lossy(&buf[..len]))
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        files
    }
}

/// Writes the answer where Windows asked for it.
fn answer(out: *mut DROPEFFECT, effect: DROPEFFECT) {
    // SAFETY: Windows passes a valid place for the effect (checked for null).
    if let Some(out) = unsafe { out.as_mut() } {
        *out = effect;
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: a plain question about a valid format.
        let has_files = data
            .as_ref()
            .is_some_and(|d| unsafe { d.QueryGetData(&files_format()) }.0 == 0);
        // Dragged text or links show no box.
        let sends = has_files && (self.over)(true);
        self.effect.set(if sends {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        });
        answer(effect, self.effect.get());
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        answer(effect, self.effect.get());
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.effect.set(DROPEFFECT_NONE);
        (self.over)(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let files = data.as_ref().map(files_of).unwrap_or_default();
        let sends = (self.over)(false) && !files.is_empty();
        answer(
            effect,
            if sends {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            },
        );
        if sends {
            (self.dropped)(files);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use windows::{
        core::HSTRING,
        Win32::{
            System::Ole::{OleInitialize, OleUninitialize},
            UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
        },
    };

    /// The shell's own data object for one file, driven through the interface as Explorer would.
    #[test]
    fn dragged_files_are_announced_and_handed_on() {
        std::thread::spawn(|| {
            let path = std::env::temp_dir().join(format!("pb-drop-{}.txt", std::process::id()));
            std::fs::write(&path, "x").expect("temp file");
            let seen = Rc::new(RefCell::new(Vec::new()));
            let got = Rc::new(RefCell::new(Vec::new()));
            // SAFETY: OLE and shell calls on this test's own thread, with a file that exists.
            unsafe {
                OleInitialize(None).expect("OLE");
                {
                    let item: IShellItem =
                        SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)
                            .expect("shell item");
                    let data: IDataObject = item
                        .BindToHandler(None, &BHID_DataObject)
                        .expect("data object");
                    let (s, g) = (seen.clone(), got.clone());
                    let target: IDropTarget = Target {
                        over: Box::new(move |on| {
                            s.borrow_mut().push(on);
                            true
                        }),
                        dropped: Box::new(move |f| g.borrow_mut().extend(f)),
                        effect: Cell::new(DROPEFFECT_NONE),
                    }
                    .into();
                    let at = POINTL::default();
                    let keys = MODIFIERKEYS_FLAGS(0);
                    let mut effect = DROPEFFECT_NONE;
                    target
                        .DragEnter(&data, keys, at, &mut effect)
                        .expect("enter");
                    assert_eq!(effect, DROPEFFECT_COPY);
                    target.DragLeave().expect("leave");
                    target.Drop(&data, keys, at, &mut effect).expect("drop");
                }
                OleUninitialize();
            }
            std::fs::remove_file(&path).expect("remove");
            assert_eq!(*seen.borrow(), [true, false, false]);
            let names: Vec<_> = got
                .borrow()
                .iter()
                .map(|p| p.file_name().map(|n| n.to_owned()))
                .collect();
            assert_eq!(names, [path.file_name().map(|n| n.to_owned())]);
        })
        .join()
        .expect("the OLE thread");
    }
}
