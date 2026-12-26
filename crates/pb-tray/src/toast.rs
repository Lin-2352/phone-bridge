//! Real Windows toasts under Phone Bridge's own identity: a Start-menu
//! shortcut carrying the AppUserModelID and a toast-activator CLSID, and a
//! per-user COM registration, so buttons and replies on toasts that sit in
//! the notification centre reach the tray (or start it). No admin rights.
#![allow(unsafe_code)]

use std::{collections::HashSet, path::Path, sync::OnceLock};

use windows::Win32::System::Com::STGM_READWRITE;
use windows::{
    core::{implement, Interface, Ref, BOOL, GUID, HSTRING, PCWSTR},
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    Win32::{
        Foundation::{CLASS_E_NOAGGREGATION, ERROR_SUCCESS, PROPERTYKEY},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoRegisterClassObject, IClassFactory,
                IClassFactory_Impl, IPersistFile,
                StructuredStorage::{InitPropVariantFromCLSID, PropVariantClear, PROPVARIANT},
                CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
                REGCLS_MULTIPLEUSE,
            },
            Registry::{
                RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
                REG_OPTION_NON_VOLATILE, REG_SZ,
            },
            Variant::VT_LPWSTR,
        },
        UI::{
            Notifications::{
                INotificationActivationCallback, INotificationActivationCallback_Impl,
                NOTIFICATION_USER_INPUT_DATA,
            },
            Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, SHStrDupW, ShellLink},
        },
    },
    UI::Notifications::{
        NotificationSetting, ToastDismissalReason, ToastDismissedEventArgs, ToastNotification,
        ToastNotificationManager,
    },
};

use crate::toast_xml::{expiry_secs, toast_xml, ToastSpec};

pub const AUMID: &str = "PhoneBridge.Tray";
const ACTIVATOR: GUID = GUID::from_u128(0x72c4c623_ea97_46ea_8c4d_5de9e1f8582d);
const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const PKEY_TOAST_ACTIVATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 26,
};

/// Raw toast arguments (see `toast_xml::parse_args`) and the reply text.
type OnActivate = Box<dyn Fn(String, Option<String>) + Send + Sync>;
type OnDismiss = Box<dyn Fn(String) + Send + Sync>;
static CALLBACKS: OnceLock<(OnActivate, OnDismiss)> = OnceLock::new();

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Set up the identity and start receiving activations. Call once, on the
/// UI thread (its STA message loop delivers the activations).
pub fn register(on_activate: OnActivate, on_dismiss: OnDismiss) -> Result<(), String> {
    let _ = CALLBACKS.set((on_activate, on_dismiss));
    let exe = std::env::current_exe().map_err(err)?;
    // SAFETY: COM init on this thread; repeated calls are harmless.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    write_shortcut(&exe)?;
    write_com_server(&exe)?;
    if let Some(dir) = pinned_folder() {
        name_pinned(&dir, &exe);
    }
    let factory: IClassFactory = Factory.into();
    // SAFETY: the factory is a valid COM object; the registration lives as
    // long as the process (Windows drops it at exit).
    unsafe {
        CoRegisterClassObject(
            &ACTIVATOR,
            &factory,
            CLSCTX_LOCAL_SERVER,
            REGCLS_MULTIPLEUSE,
        )
        .map_err(err)?;
    }
    Ok(())
}

fn start_menu_link() -> Result<std::path::PathBuf, String> {
    let appdata = std::env::var_os("APPDATA").ok_or("no APPDATA folder")?;
    Ok(std::path::PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join(crate::app_name::LINK_NAME))
}

/// A PROPVARIANT holding a CoTaskMem string (freed by PropVariantClear).
///
/// # Safety
/// The caller clears the result with `PropVariantClear`.
unsafe fn string_variant(s: &str) -> windows::core::Result<PROPVARIANT> {
    // SAFETY: SHStrDupW allocates with CoTaskMemAlloc, which PropVariantClear frees.
    let text = unsafe { SHStrDupW(&HSTRING::from(s))? };
    let mut pv = PROPVARIANT::default();
    // SAFETY: writing the active union member of a zeroed PROPVARIANT.
    unsafe {
        let inner = &mut *pv.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = text;
    }
    Ok(pv)
}

fn write_shortcut(exe: &Path) -> Result<(), String> {
    let link = start_menu_link()?;
    // SAFETY: standard IShellLink / IPropertyStore usage on this thread's
    // STA; strings outlive each call; both PROPVARIANTs are cleared.
    unsafe {
        let sl: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        sl.SetPath(&HSTRING::from(exe.as_os_str())).map_err(err)?;
        sl.SetDescription(&HSTRING::from("Relay")).map_err(err)?;
        sl.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)
            .map_err(err)?;
        let store: IPropertyStore = sl.cast().map_err(err)?;
        let mut id = string_variant(AUMID).map_err(err)?;
        let mut clsid = InitPropVariantFromCLSID(&ACTIVATOR).map_err(err)?;
        let set = store
            .SetValue(&PKEY_APP_ID, &id)
            .and_then(|_| store.SetValue(&PKEY_TOAST_ACTIVATOR, &clsid))
            .and_then(|_| store.Commit());
        let _ = PropVariantClear(&mut id);
        let _ = PropVariantClear(&mut clsid);
        set.map_err(err)?;
        let pf: IPersistFile = sl.cast().map_err(err)?;
        pf.Save(&HSTRING::from(link.as_os_str()), true)
            .map_err(err)?;
    }
    // The shortcut an older build made under its old name would show twice.
    if let Some(dir) = link.parent() {
        let _ = std::fs::remove_file(dir.join(crate::app_name::LEGACY_LINK_NAME));
    }
    Ok(())
}

/// `HKCU\Software\Classes\CLSID\{activator}\LocalServer32` = `"<exe>" -ToastActivated`
fn write_com_server(exe: &Path) -> Result<(), String> {
    let sub = format!("Software\\Classes\\CLSID\\{{{ACTIVATOR:?}}}\\LocalServer32");
    let value = format!("\"{}\" -ToastActivated", exe.display());
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut key = HKEY::default();
    // SAFETY: plain registry calls with owned buffers; the key is closed.
    unsafe {
        let r = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(sub),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        if r != ERROR_SUCCESS {
            return Err(format!("registry: {r:?}"));
        }
        let r = RegSetValueExW(key, PCWSTR::null(), None, REG_SZ, Some(&bytes));
        let _ = RegCloseKey(key);
        if r != ERROR_SUCCESS {
            return Err(format!("registry: {r:?}"));
        }
    }
    Ok(())
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<windows::core::IUnknown>,
        iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> windows::core::Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let activator: INotificationActivationCallback = Activator.into();
        // SAFETY: COM contract: `iid` and `object` come from the caller.
        unsafe { activator.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

#[implement(INotificationActivationCallback)]
struct Activator;

impl INotificationActivationCallback_Impl for Activator_Impl {
    fn Activate(
        &self,
        _app: &PCWSTR,
        args: &PCWSTR,
        data: *const NOTIFICATION_USER_INPUT_DATA,
        count: u32,
    ) -> windows::core::Result<()> {
        // SAFETY: Windows passes valid strings and `count` input entries.
        let (args, reply) = unsafe {
            let args = args.to_string().unwrap_or_default();
            let mut reply = None;
            for i in 0..count as usize {
                let d = &*data.add(i);
                if d.Key.to_string().ok().as_deref() == Some("reply") {
                    reply = d.Value.to_string().ok();
                }
            }
            (args, reply)
        };
        if let Some((on_activate, _)) = CALLBACKS.get() {
            on_activate(args, reply);
        }
        Ok(())
    }
}

/// The person's choice for Relay's own toasts, in seconds; 0 keeps them until dismissed.
static OWN_EXPIRY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(120);

/// Called at start and whenever the setting changes.
pub fn set_own_expiry(secs: Option<u64>) {
    OWN_EXPIRY.store(secs.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
}

fn own_expiry() -> Option<u64> {
    Some(OWN_EXPIRY.load(std::sync::atomic::Ordering::Relaxed)).filter(|s| *s > 0)
}

/// Show (or replace, by tag and group) a toast.
pub fn show(s: &ToastSpec) -> Result<(), String> {
    let doc = XmlDocument::new().map_err(err)?;
    doc.LoadXml(&HSTRING::from(toast_xml(s))).map_err(err)?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(err)?;
    toast.SetTag(&HSTRING::from(&s.tag)).map_err(err)?;
    toast.SetGroup(&HSTRING::from(&s.group)).map_err(err)?;
    toast.SetSuppressPopup(!s.popup).map_err(err)?;
    if let Some(secs) = expiry_secs(s, own_expiry()) {
        // Windows removes it from the notification centre by itself (100 ns ticks since 1601).
        let gone = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            + secs;
        let ticks = (gone as i64 + 11_644_473_600) * 10_000_000;
        if let Ok(when) =
            windows::Foundation::PropertyValue::CreateDateTime(windows::Foundation::DateTime {
                UniversalTime: ticks,
            })
            .and_then(|v| {
                windows::core::Interface::cast::<
                    windows::Foundation::IReference<windows::Foundation::DateTime>,
                >(&v)
            })
        {
            let _ = toast.SetExpirationTime(&when);
        }
    }
    let tag = s.tag.clone();
    toast
        .Dismissed(&TypedEventHandler::new(
            move |_: Ref<ToastNotification>, args: Ref<ToastDismissedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    if a.Reason()? == ToastDismissalReason::UserCanceled {
                        if let Some((_, on_dismiss)) = CALLBACKS.get() {
                            on_dismiss(tag.clone());
                        }
                    }
                }
                Ok(())
            },
        ))
        .map_err(err)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
        .and_then(|n| n.Show(&toast))
        .map_err(err)
}

/// Whether Windows will show Phone Bridge's toasts at all (the user may
/// have turned them off for the app, or for every app).
pub fn enabled() -> bool {
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
        .and_then(|n| n.Setting())
        .is_ok_and(|s| s == NotificationSetting::Enabled)
}

/// Phone Bridge's toasts in the notification centre: (tag, group, launch
/// arguments).
/// Tag, group, launch arguments and when Windows removes it by itself (unknown: `None`).
pub fn history() -> Vec<(String, String, String, Option<std::time::SystemTime>)> {
    let Ok(list) =
        ToastNotificationManager::History().and_then(|h| h.GetHistoryWithId(&HSTRING::from(AUMID)))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for t in list {
        let launch = t
            .Content()
            .and_then(|c| c.DocumentElement())
            .and_then(|e| e.GetAttribute(&HSTRING::from("launch")))
            .map(|s| s.to_string())
            .unwrap_or_default();
        // 100 ns ticks since 1601.
        let expires = t
            .ExpirationTime()
            .and_then(|r| r.Value())
            .ok()
            .and_then(|d| u64::try_from(d.UniversalTime / 10_000_000 - 11_644_473_600).ok())
            .map(|secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        if let (Ok(tag), Ok(group)) = (t.Tag(), t.Group()) {
            out.push((tag.to_string(), group.to_string(), launch, expires));
        }
    }
    out
}

pub fn remove(tag: &str, group: &str) {
    if let Ok(h) = ToastNotificationManager::History() {
        let _ = h.RemoveGroupedTagWithId(
            &HSTRING::from(tag),
            &HSTRING::from(group),
            &HSTRING::from(AUMID),
        );
    }
}

/// Tags of Phone Bridge's toasts still in the notification centre.
pub fn history_tags() -> Result<HashSet<String>, String> {
    let list = ToastNotificationManager::History()
        .and_then(|h| h.GetHistoryWithId(&HSTRING::from(AUMID)))
        .map_err(err)?;
    let mut tags = HashSet::new();
    for t in list {
        if let Ok(tag) = t.Tag() {
            tags.insert(tag.to_string());
        }
    }
    Ok(tags)
}

/// A shortcut to Relay pinned before toasts had a name lacks it, and the running window then gets a second taskbar
/// button. Gives every such shortcut in `dir` the name; others are left alone.
fn name_pinned(dir: &Path, exe: &Path) -> usize {
    let Ok(links) = std::fs::read_dir(dir) else {
        return 0;
    };
    links
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        // A shortcut that cannot be read or written stays as it is: it only shows a second button.
        .filter(|p| name_link(p, exe).unwrap_or(false))
        .count()
}

/// True when `link` points at `exe`, had no name and got ours.
fn name_link(link: &Path, exe: &Path) -> windows::core::Result<bool> {
    let file = HSTRING::from(link.as_os_str());
    // SAFETY: standard IShellLink / IPropertyStore use on this thread's STA; both values are cleared.
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let pf: IPersistFile = sl.cast()?;
        pf.Load(&file, STGM_READWRITE)?;
        let mut target = [0u16; 1024];
        sl.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        let end = target.iter().position(|c| *c == 0).unwrap_or(target.len());
        let target = String::from_utf16_lossy(&target[..end]);
        if !std::ffi::OsStr::new(&target).eq_ignore_ascii_case(exe.as_os_str()) {
            return Ok(false);
        }
        let store: IPropertyStore = sl.cast()?;
        let mut had = store.GetValue(&PKEY_APP_ID)?;
        let named = !had.to_string().is_empty();
        let _ = PropVariantClear(&mut had);
        if named {
            return Ok(false);
        }
        let mut id = string_variant(AUMID)?;
        let set = store
            .SetValue(&PKEY_APP_ID, &id)
            .and_then(|_| store.Commit());
        let _ = PropVariantClear(&mut id);
        set?;
        pf.Save(&file, true)?;
    }
    Ok(true)
}

/// Where Windows keeps what the person pinned to the taskbar.
fn pinned_folder() -> Option<std::path::PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        std::path::PathBuf::from(appdata)
            .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::STGM_READ;

    fn link(at: &Path, target: &Path) {
        // SAFETY: standard IShellLink use on this thread.
        unsafe {
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            sl.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            let pf: IPersistFile = sl.cast().unwrap();
            pf.Save(&HSTRING::from(at.as_os_str()), true).unwrap();
        }
    }

    fn name_of(at: &Path) -> String {
        // SAFETY: as above; the value is cleared.
        unsafe {
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let pf: IPersistFile = sl.cast().unwrap();
            pf.Load(&HSTRING::from(at.as_os_str()), STGM_READ).unwrap();
            let store: IPropertyStore = sl.cast().unwrap();
            let mut v = store.GetValue(&PKEY_APP_ID).unwrap();
            let s = v.to_string();
            let _ = PropVariantClear(&mut v);
            s
        }
    }

    #[test]
    fn only_a_pinned_shortcut_to_this_exe_is_named() {
        // SAFETY: COM for this test thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let dir = std::env::temp_dir().join(format!("pb-pinned-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let (mine, other) = (dir.join("Relay.lnk"), dir.join("Other.lnk"));
        link(&mine, &exe);
        link(&other, Path::new(r"C:\Windows\notepad.exe"));
        assert_eq!(name_pinned(&dir, &exe), 1);
        assert_eq!(name_of(&mine), AUMID);
        assert_eq!(name_of(&other), "");
        assert_eq!(name_pinned(&dir, &exe), 0, "once is enough");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
