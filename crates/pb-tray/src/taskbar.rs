//! Relay's button on the Windows taskbar: how far the moving files are (red when one failed), and the jump list's
//! four tasks. The jump list starts Relay again with a switch; a running Relay takes it over its pipe.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};

use windows::{
    core::{w, Interface, HSTRING, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize,
                StructuredStorage::{PropVariantClear, PROPVARIANT},
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            Variant::VT_LPWSTR,
        },
        UI::{
            Shell::{
                Common::{IObjectArray, IObjectCollection},
                DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
                ITaskbarList3,
                PropertiesSystem::IPropertyStore,
                SHStrDupW, SetCurrentProcessExplicitAppUserModelID, ShellLink, TaskbarList,
                TBPF_ERROR, TBPF_NOPROGRESS, TBPF_NORMAL,
            },
            WindowsAndMessaging::FindWindowW,
        },
    },
};

use crate::transfers::{Row, State};

/// What the button shows over its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    None,
    /// Files are moving: this many thousandths done.
    Moving(u64),
    /// One failed and is still listed: red.
    Failed(u64),
}

/// From each listed transfer: whether it moves, whether it failed, and its bytes.
pub fn progress(rows: impl IntoIterator<Item = (bool, bool, u64, u64)>) -> Progress {
    let (mut done, mut total, mut moving, mut failed) = (0u128, 0u128, false, false);
    for (is_moving, is_failed, d, t) in rows {
        failed |= is_failed;
        if is_moving {
            moving = true;
            done += u128::from(d.min(t));
            total += u128::from(t);
        }
    }
    let part = (done * 1000).checked_div(total).unwrap_or(0) as u64;
    match (failed, moving) {
        (true, true) => Progress::Failed(part),
        // Nothing left to move: the whole button says it.
        (true, false) => Progress::Failed(1000),
        (false, true) => Progress::Moving(part),
        (false, false) => Progress::None,
    }
}

fn of_row(r: &Row) -> (bool, bool, u64, u64) {
    (
        r.state == State::Active,
        matches!(r.state, State::Failed(_)),
        r.done,
        r.total,
    )
}

thread_local! {
    static LIST: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
    static SHOWS: Cell<bool> = const { Cell::new(false) };
}

/// Brings the main window's button up to date. On the UI thread; does nothing while there is nothing to show and
/// nothing was shown.
pub fn update() {
    let now = progress(crate::transfers::rows().iter().map(of_row));
    if now == Progress::None && !SHOWS.get() {
        return;
    }
    // SAFETY: a lookup of our own window by its class.
    let Ok(hwnd) = (unsafe { FindWindowW(w!("PhoneBridgeMain"), PCWSTR::null()) }) else {
        return;
    };
    LIST.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            // SAFETY: COM object creation on this thread's apartment.
            *slot = unsafe {
                CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                    .and_then(|l| l.HrInit().map(|()| l))
            }
            .ok();
        }
        let Some(list) = slot.as_ref() else { return };
        let (state, value) = match now {
            Progress::None => (TBPF_NOPROGRESS, None),
            Progress::Moving(v) => (TBPF_NORMAL, Some(v)),
            Progress::Failed(v) => (TBPF_ERROR, Some(v)),
        };
        // SAFETY: calls on a live object for our own window.
        let ok = unsafe {
            list.SetProgressState(hwnd, state).is_ok()
                && value.is_none_or(|v| list.SetProgressValue(hwnd, v, 1000).is_ok())
        };
        if ok {
            SHOWS.set(now != Progress::None);
        }
    });
}

/// The jump list's tasks: what each is called and the switch it starts Relay with.
pub fn tasks() -> [(&'static str, &'static str); 4] {
    [
        ("Send files", "--send-files"),
        (crate::starts::STARTS[0].name, "--show-screen"),
        ("Open received files", "--open-received"),
        ("Pause Relay", "--pause"),
    ]
}

/// Gives this process the name its toasts have, so that the jump list belongs to its taskbar button. Call before
/// any window exists.
pub fn name_process() {
    // SAFETY: a constant string; a failure only means no jump list.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(crate::toast::AUMID)) };
}

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};

fn write_jump_list() -> windows::core::Result<()> {
    let exe = std::env::current_exe()?;
    let exe = HSTRING::from(exe.as_os_str());
    // SAFETY: standard destination list use on this thread's apartment; every string outlives its call and the
    // PROPVARIANT is cleared.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        list.SetAppID(&HSTRING::from(crate::toast::AUMID))?;
        let mut slots = 0;
        let _removed: IObjectArray = list.BeginList(&mut slots)?;
        let all: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for (title, switch) in tasks() {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&exe)?;
            let mut args = crate::relaunch::args().to_vec();
            args.push(switch.into());
            link.SetArguments(&HSTRING::from(crate::relaunch::quoted(&args)))?;
            link.SetIconLocation(&exe, 0)?;
            let store: IPropertyStore = link.cast()?;
            let text = SHStrDupW(&HSTRING::from(title))?;
            let mut value = PROPVARIANT::default();
            let inner = &mut *value.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = text;
            let set = store
                .SetValue(&PKEY_TITLE, &value)
                .and_then(|()| store.Commit());
            let _ = PropVariantClear(&mut value);
            set?;
            all.AddObject(&link)?;
        }
        list.AddUserTasks(&all.cast::<IObjectArray>()?)?;
        list.CommitList()
    }
}

/// Writes the jump list on its own thread (the shell writes a file for it).
pub fn set_jump_list(log: impl Fn(&str) + Send + 'static) {
    std::thread::spawn(move || {
        // SAFETY: this thread's own apartment, left again below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Err(e) = write_jump_list() {
            log(&format!("JUMPLIST couldn't be written: {e}"));
        }
        if com.is_ok() {
            // SAFETY: pairs the successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_taskbar_shows_progress_and_a_failure() {
        let moving = |d, t| (true, false, d, t);
        let failed = (false, true, 10, 100);
        let done = (false, false, 100, 100);
        assert_eq!(progress([]), Progress::None);
        assert_eq!(progress([done]), Progress::None);
        assert_eq!(
            progress([moving(25, 100), moving(75, 100), done]),
            Progress::Moving(500)
        );
        assert_eq!(progress([moving(25, 100), failed]), Progress::Failed(250));
        assert_eq!(progress([failed, done]), Progress::Failed(1000));
        assert_eq!(progress([moving(0, 0)]), Progress::Moving(0));
    }

    #[test]
    fn the_jump_list_names_its_four_tasks() {
        assert_eq!(
            tasks().map(|t| t.0),
            ["Send files", "Screen", "Open received files", "Pause Relay"]
        );
    }
}
