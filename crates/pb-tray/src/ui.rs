//! Win32 tray UI: notification-area icon, context menu, balloons and modal
//! prompts. All `unsafe` of the tray lives here.
#![allow(unsafe_code)]

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
};

mod clipboard_delivery;

use pb_platform_win::clipboard::{self, ClipText};
use tokio::sync::mpsc::UnboundedSender;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP,
                NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW,
                NOTIFYICON_VERSION_4,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, LoadIconW,
                PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, IDI_APPLICATION,
                MSG, WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION,
                WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED, WNDCLASSW,
            },
        },
    },
};

use crate::{
    core::{Cmd, Peers, UiEvent},
    dialog_window::Dialog,
};

/// Window class name; test tooling finds the window by it (hidden top-level window).
pub const CLASS: PCWSTR = w!("PhoneBridgeTray");
const WM_TRAY: u32 = WM_APP + 1;
pub const WM_CORE_EVENT: u32 = WM_APP + 2;

pub const ID_PAIR: usize = 1;
pub const ID_SEND_CLIPBOARD: usize = 2;
/// Get what is copied on the phone (hotkey Ctrl+Alt+V, `--pull-clipboard`).
pub const ID_PULL_CLIPBOARD: usize = 34;
pub const ID_QUIT: usize = 3;
/// Why the core stopped (it never came up, or died): Home, the flyout and
/// the tooltip say so, and Restart starts the tray again.
static CORE_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn core_error() -> Option<String> {
    CORE_ERROR.lock().ok().and_then(|g| g.clone())
}

/// Called by the core thread when `core::run` ends with an error.
pub fn core_failed(hwnd_raw: isize, msg: String) {
    if let Ok(mut g) = CORE_ERROR.lock() {
        *g = Some(msg.clone());
    }
    post_event(hwnd_raw, UiEvent::Info(format!("Relay stopped: {msg}")));
}

/// Starts a new tray (same data folder) a moment after this one is gone
/// (the single-instance mutex is released then), and quits this one.
fn restart_app(raw: isize) {
    start_after_quit();
    post_command(raw, ID_QUIT);
}

/// From a second launch: asks the running tray to quit and starts a new one after it.
pub fn restart_other() {
    // SAFETY: looks up our own window class and posts it the Quit command.
    let posted = unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowW(CLASS, None)
            .and_then(|w| PostMessageW(Some(w), WM_COMMAND, WPARAM(ID_QUIT), LPARAM(0)))
    };
    if posted.is_ok() {
        start_after_quit();
    }
}

fn start_after_quit() {
    if let Ok(exe) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .raw_arg(crate::relaunch::restart_line(&exe, crate::relaunch::args()))
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
    }
}

/// The user said yes to "a transfer is running, quit anyway?".
static QUIT_CONFIRMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const ID_UNPAIR_BASE: usize = 100;
/// "Send to" menu rows: one id per paired phone, above every other command id.
const ID_SEND_TO_BASE: usize = 10_000;
/// The send the "Send to" menu was opened for (clipboard or files), run again once a phone is chosen.
static PENDING_SEND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct State {
    cmds: UnboundedSender<Cmd>,
    peers: Peers,
    auto_accept: bool,
    log: crate::core::Log,
    settings: crate::core::SharedSettings,
    settings_path: std::path::PathBuf,
}

pub const ID_SEND_FILES: usize = 4;
/// Files dropped on a Relay window: asks which phone when several are paired, then sends them.
const ID_SEND_DROPPED: usize = 41;
/// What was dropped, held while the "Send to" menu is open.
static PENDING_DROP: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());
pub const ID_TOGGLE_CLIP: usize = 5;
const ID_TOGGLE_AUTO: usize = 6;
const ID_OPEN_FOLDER: usize = 7;
const ID_SENDTO: usize = 8;
const ID_TOGGLE_PRIVATE: usize = 9;
pub const ID_OPEN_FLYOUT: usize = 10;
pub const ID_SETTINGS: usize = 11;
pub const ID_MENU: usize = 12;
/// The longest input idle seen since the last automatic pull (for its log line).
static PEAK_IDLE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const ID_CONTROL: usize = 13;
/// Pause or resume Relay whatever it is now (a second launch with --pause / --resume).
pub const ID_PAUSE_SET: usize = 9101;
pub const ID_RESUME_SET: usize = 9102;
pub const ID_SCREEN: usize = 14;
pub const ID_SCREEN_SHOW: usize = 15;
pub const ID_SCREEN_HIDE: usize = 16;
pub const ID_CAMERA: usize = 17;
pub const ID_CAMERA_START: usize = 18;
pub const ID_CAMERA_STOP: usize = 19;
const ID_CAMERA_LENS: usize = 20;
const ID_CAMERA_REMOVE: usize = 21;
pub const ID_CAMERA_WINDOW: usize = 22;
pub const ID_CAMERA_REPAIR: usize = 23;
/// The main window on Home (menu "Open Relay", IPC `--open`).
pub const ID_OPEN_MAIN: usize = 24;
/// Ends PC -> phone control if it still runs (Home's Stop; never starts it).
const ID_CONTROL_STOP: usize = 25;
/// The tray's hidden window, for the main window's actions.
static TRAY_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
const TIMER_CONTROL: usize = 8;
const HOTKEY_CONTROL: i32 = 1;
/// Ctrl+Alt+V: get what is copied on the phone (the PC asks, the phone answers).
const HOTKEY_PULL: i32 = 2;
const WM_SETTINGS_ACTION: u32 = WM_APP + 5;
/// Each peer check dials every paired device (5 s timeout each): at most
/// one per this long, whoever asks.
const PEER_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
static LAST_PEER_CHECK: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Whether a peer check may run at `now` after the one at `last`.
fn peer_check_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| {
        now.checked_duration_since(t)
            .is_some_and(|d| d >= PEER_CHECK_EVERY)
    })
}

static LAST_NETWORK_NOTE: Mutex<Option<String>> = Mutex::new(None);

/// When Windows calls every connected network Public, say why the phone cannot reach this PC (the firewall
/// rule is for Private networks only). Said again whenever the network changes to such a one, not only at
/// start: asked from the same looks as the peer check.
fn network_note(hwnd: HWND) {
    network_note_with(hwnd, crate::netprofile::connected);
}

fn network_note_with(hwnd: HWND, connected: fn() -> Vec<crate::netprofile::Category>) {
    let raw = hwnd.0 as isize;
    // On a thread of its own: Windows can take seconds to list its networks.
    std::thread::spawn(move || {
        let hwnd = HWND(raw as *mut _);
        let text = crate::netprofile::news(
            &mut LAST_NETWORK_NOTE.lock().unwrap_or_else(|p| p.into_inner()),
            crate::netprofile::guidance(&connected()),
        );
        if let Some(text) = text {
            crate::status::show(&text, 15);
            // Also in the notification panel (where it can be expanded and read later), not only in the pill
            // that goes away.
            balloon(hwnd, "Relay", &text);
        }
    });
}

/// Asks which devices still answer as the paired one (Settings and Devices
/// show the "Reinstalled or reset" note from it), debounced.
fn check_peers(cmds: &UnboundedSender<Cmd>) {
    let now = std::time::Instant::now();
    let due = LAST_PEER_CHECK
        .lock()
        .map(|mut last| {
            let due = peer_check_due(*last, now);
            if due {
                *last = Some(now);
            }
            due
        })
        .unwrap_or(true);
    if due {
        let _ = cmds.send(Cmd::CheckPeers);
        let raw = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
        if raw != 0 {
            network_note(HWND(raw as *mut _));
        }
    }
}

/// Settings page controls, applied on the UI thread (`WM_SETTINGS_ACTION`).
static SETTINGS_ACTIONS: Mutex<VecDeque<crate::settings_rows::Action>> =
    Mutex::new(VecDeque::new());
/// Settings actions Windows Hello is being asked about.
static ASKING: Mutex<Vec<crate::settings_rows::Action>> = Mutex::new(Vec::new());
/// A Timeline file action finished (toasts queued in `PAGE_FILES`), or a
/// file's state changed: toast and repaint the main window.
const WM_PAGE_FILE: u32 = WM_APP + 8;
static PAGE_FILES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static MY_FINGERPRINT: Mutex<String> = Mutex::new(String::new());
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;
/// Version-4 tray callbacks: left click / keyboard Enter on the icon.
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;
const TIMER_CLIP: usize = 7;
/// Checks whether mirrored toasts were cleared in the notification centre.
const TIMER_NOTIFY: usize = 9;
/// Clears a copied one-time code after 60 s.
const TIMER_OTP: usize = 10;
/// Writes held-back timeline entries (a trailing write within about a
/// second) and refreshes the open main window and flyout. Runs only while
/// one of those needs it (`timeline_timer_needed`).
const TIMER_TIMELINE: usize = 11;
/// 30 s after the last Direct2D surface on the UI thread went (the main
/// window, flyout, menu, QR, camera window and pill): release the shared
/// device and trim the working set. Dialogs and the screen window run on
/// their own threads; their devices go when those threads end.
const TIMER_RELEASE: usize = 12;
const TIMER_CLIP_RETRY: usize = 13;
/// Four times a second: has the user just come back to this PC? Then the phone is asked for its clipboard.
const TIMER_AWAY: usize = 14;
/// Checks a timed pause against the clock while one waits.
const TIMER_PAUSE: usize = 15;
/// The tray icon could not be put up.
const TIMER_ICON: usize = 16;
/// Tries since the icon last went up.
static ICON_FAILED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Another app holds Ctrl+Alt+P, or Ctrl+Alt+V: Settings says so.
static CONTROL_TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PULL_TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// How long the device stays after the last window, for a quick reopen.
const RELEASE_AFTER_MS: u32 = 30_000;
/// The timeline timer is armed (set before SetTimer, cleared after KillTimer).
static TIMELINE_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Another thread added a timeline entry: arm the timeline timer.
const WM_TIMELINE_WAKE: u32 = WM_APP + 9;
/// Windows' text size changed (posted from the event's own thread).
const WM_TEXT_SCALE: u32 = WM_APP + 10;
const WM_TOAST: u32 = WM_APP + 7;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

/// A click, button, reply or dismissal on one of our toasts.
enum ToastEvent {
    /// Raw arguments (parsed on the UI thread) and the reply text.
    Activated(String, Option<String>),
    Dismissed(String),
}
static TOAST_EVENTS: Mutex<VecDeque<ToastEvent>> = Mutex::new(VecDeque::new());

/// Phone Bridge's own messages kept in the notification centre at once.
const OWN_TOASTS: u64 = 5;

/// Why this PC does not start driving the phone right now.
fn control_refusal(locked: bool) -> Option<&'static str> {
    locked.then_some("Unlock this PC to control the phone")
}

/// Toasts for phone notifications and Phone Bridge's own messages.
struct NotifyUi {
    mirror: crate::notify::Mirror,
    /// tag -> (group, index of the reply action, picture file)
    meta: std::collections::HashMap<String, (String, Option<u32>, Option<std::path::PathBuf>)>,
    locked: bool,
    /// (clipboard sequence right after copying, the code)
    otp_pending: Option<(u32, String)>,
    /// Real toasts work; otherwise the old balloons are used.
    toasts_ok: bool,
    own_counter: u64,
    /// Toasts shown without content because the PC was locked, kept to be
    /// shown in full (quietly) at unlock.
    hidden: std::collections::HashMap<String, HiddenToast>,
    /// Per phone, the newest notification History had before this run's first one from it.
    history_before: std::collections::HashMap<String, Option<u64>>,
}

impl Default for NotifyUi {
    fn default() -> Self {
        Self {
            // Locked until Windows says otherwise.
            locked: true,
            mirror: Default::default(),
            meta: Default::default(),
            otp_pending: None,
            toasts_ok: false,
            own_counter: 0,
            hidden: Default::default(),
            history_before: Default::default(),
        }
    }
}

/// (phone, notification, app icon, picture)
type HiddenToast = (
    pb_identity::PeerId,
    Box<pb_protocol::control::Notification>,
    Option<std::path::PathBuf>,
    Option<std::path::PathBuf>,
);
static NOTIFY: std::sync::LazyLock<Mutex<NotifyUi>> = std::sync::LazyLock::new(Mutex::default);

fn notify_ui() -> std::sync::MutexGuard<'static, NotifyUi> {
    NOTIFY.lock().unwrap_or_else(|p| p.into_inner())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Clipboard sequence number right after our own write, so the listener
/// does not send back what we just received.
static OWN_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// What a click on one of Relay's own messages opens.
#[derive(Clone, Debug, PartialEq)]
enum ClickTarget {
    File(std::path::PathBuf),
    Link(String),
}
/// The click target of each own toast, by its tag (there are only [`OWN_TOASTS`]); a balloon, which has no tag, uses
/// the empty one.
static CLICK_TARGETS: Mutex<std::collections::BTreeMap<String, ClickTarget>> =
    Mutex::new(std::collections::BTreeMap::new());

fn click_targets() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<String, ClickTarget>>
{
    CLICK_TARGETS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Opens what the message `tag` is about; false when it is about neither a file nor a link.
fn open_click_target(tag: &str) -> bool {
    let target = click_targets().get(tag).cloned();
    match target {
        Some(ClickTarget::Link(u)) => open_link(&u),
        Some(ClickTarget::File(p)) => reveal(&p),
        None => return false,
    }
    true
}
/// Decides whether a received link opens by itself; holds the last time one did.
static LINK_GATE: Mutex<crate::link_open::AutoOpen> = Mutex::new(crate::link_open::AutoOpen::new());

/// `SessionFlags` of this session (0 locked, 1 unlocked), or None when Windows does not say.
fn session_lock_flags() -> Option<i32> {
    use windows::{
        core::PWSTR,
        Win32::System::RemoteDesktop::{
            WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
            WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
        },
    };
    let mut buf = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: the out parameters are valid for the call; the returned buffer is freed below.
    unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut len,
        )
        .ok()?;
        let flags = (!buf.is_null() && len as usize >= std::mem::size_of::<WTSINFOEXW>())
            .then(|| {
                let info = std::ptr::read_unaligned(buf.0 as *const WTSINFOEXW);
                if info.Level == 1 {
                    Some(info.Data.WTSInfoExLevel1.SessionFlags)
                } else {
                    None
                }
            })
            .flatten();
        WTSFreeMemory(buf.0 as *mut _);
        flags
    }
}

/// Milliseconds on the monotonic tick clock, for rate limits that must not jump with the wall clock.
fn tick_ms() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    // SAFETY: no arguments.
    unsafe { GetTickCount64() }
}

/// Open a received link in the default browser. Web links only: anything else
/// (file:, ms-settings:, custom schemes) could launch arbitrary handlers.
fn open_link(url: &str) {
    let Some(url) = pb_transport::files::normalize_web_link(url) else {
        return;
    };
    let wide_url = wide(&url);
    // SAFETY: valid NUL-terminated strings for the duration of the call.
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide_url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

fn clipboard_seq() -> u32 {
    // SAFETY: plain query with no arguments.
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

fn set_clipboard_own(hwnd: HWND, text: &str, sensitive: bool) -> std::io::Result<()> {
    clipboard::set_text(text, sensitive, Some(hwnd))?;
    OWN_SEQ.store(clipboard_seq(), std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// Send the image on the clipboard to the core as a PNG, converting a DIB on a worker
/// thread (a large screenshot takes a moment to encode). Nothing happens if the
/// clipboard has no shareable image.
fn read_clipboard_png(hwnd: HWND, st: &State) {
    use clipboard::ClipImage;
    let seq = clipboard_seq();
    // A private image (from a password manager) is never shared.
    let img = match clipboard::get_image(Some(hwnd)) {
        Ok((Some(img), false)) => img,
        Ok(_) => return,
        Err(e) => {
            st.log
                .line(&format!("CLIPSYNC skipped: picture couldn't be read ({e})"));
            // The platform's words for a picture it refuses to read for its size.
            if e.to_string() == "clipboard image is too large" {
                say_unread_too_large(seq, &st.settings, &st.peers, &st.log, true);
            }
            return;
        }
    };
    let (cmds, settings, peers, log) = (
        st.cmds.clone(),
        st.settings.clone(),
        st.peers.clone(),
        st.log.clone(),
    );
    std::thread::spawn(move || {
        let png = match img {
            ClipImage::Png(p) => Ok(p),
            ClipImage::Dib(d) => pb_platform_win::dib::dib_to_png(&d),
        };
        match png {
            Ok(png) => {
                let _ = cmds.send(Cmd::ClipboardImageChanged { png });
            }
            Err(e) => {
                log.line(&format!(
                    "CLIPSYNC skipped: picture couldn't be converted ({e})"
                ));
                if e == "the image is too large to share" {
                    say_unread_too_large(seq, &settings, &peers, &log, true);
                }
            }
        }
    });
}

/// A copy refused for its size before it could be read whole: the clipboard's sequence number stands for it.
fn say_unread_too_large(
    seq: u32,
    settings: &crate::core::SharedSettings,
    peers: &Peers,
    log: &crate::core::Log,
    image: bool,
) {
    if crate::core::copies_go_somewhere(settings, peers, image) {
        crate::core::say_if_too_large(&seq.to_le_bytes(), 1, 0, log);
    }
}

fn sendto_folder() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| {
        std::path::PathBuf::from(a)
            .join("Microsoft")
            .join("Windows")
            .join("SendTo")
    })
}

fn sendto_link() -> Option<std::path::PathBuf> {
    sendto_folder().map(|d| d.join(crate::app_name::LINK_NAME))
}

/// The shortcut an older build made under its old name.
fn legacy_sendto_link() -> Option<std::path::PathBuf> {
    sendto_folder().map(|d| d.join(crate::app_name::LEGACY_LINK_NAME))
}

/// The program a shortcut starts, unreadable or missing: `None`.
fn link_target(link: &std::path::Path) -> Option<String> {
    use windows::{
        core::{Interface, HSTRING},
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED, STGM_READ,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };
    if !link.exists() {
        return None;
    }
    // SAFETY: standard IShellLink usage on this thread's apartment; the buffer outlives the call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = sl.cast().ok()?;
        pf.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        sl.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end])).filter(|p| !p.is_empty())
    }
}

/// The Send to entries (either name) that start this program; another copy's is not ours.
fn my_sendto_links() -> Vec<std::path::PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    [sendto_link(), legacy_sendto_link()]
        .into_iter()
        .flatten()
        .filter(|l| {
            link_target(l).is_some_and(|t| crate::run_entry::starts_exe(&format!("\"{t}\""), &exe))
        })
        .collect()
}

fn sendto_enabled() -> bool {
    !my_sendto_links().is_empty()
}

/// Create (or remove) the Explorer "Send to > Phone Bridge" shortcut. Explorer
/// runs it as `pb-tray.exe --send <selected files>`, which reaches the running
/// tray over the local pipe.
fn toggle_sendto() -> Result<bool, String> {
    let mine = my_sendto_links();
    if !mine.is_empty() {
        for l in mine {
            std::fs::remove_file(&l).map_err(|e| e.to_string())?;
        }
        return Ok(false);
    }
    write_sendto(&sendto_link().ok_or("no APPDATA folder")?)?;
    Ok(true)
}

fn write_sendto(link: &std::path::Path) -> Result<(), String> {
    use windows::{
        core::{Interface, HSTRING},
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // SAFETY: standard IShellLink usage on this thread's STA; strings are
    // HSTRINGs that outlive each call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let sl: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        sl.SetPath(&HSTRING::from(exe.as_os_str()))
            .map_err(|e| e.to_string())?;
        sl.SetArguments(&HSTRING::from(send_to_arguments()))
            .map_err(|e| e.to_string())?;
        sl.SetDescription(&HSTRING::from("Send to your phone with Relay"))
            .map_err(|e| e.to_string())?;
        sl.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)
            .map_err(|e| e.to_string())?;
        let pf: IPersistFile = sl.cast().map_err(|e| e.to_string())?;
        pf.Save(&HSTRING::from(link.as_os_str()), true)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `--dir`/`--name` first (so a portable copy keeps its folder), then `--send`,
/// which takes every following argument as a file.
fn send_to_arguments() -> String {
    let a = crate::relaunch::quoted(crate::relaunch::args());
    if a.is_empty() {
        "--send".into()
    } else {
        format!("{a} --send")
    }
}

/// The last transfer, shown at the bottom of the tray window: verb first, and the file's name in it.
static LAST_ACTIVITY: Mutex<(String, Option<String>)> = Mutex::new((String::new(), None));

fn note_activity(s: &str, file: Option<&str>) {
    if let Ok(mut l) = LAST_ACTIVITY.lock() {
        *l = (s.to_owned(), file.map(str::to_owned));
    }
}

/// The file in "Sent photo.jpg to Pixel 8"; none in "Sent to Pixel 8", which sends no file.
fn sent_file(msg: &str) -> Option<&str> {
    let rest = msg.strip_prefix("Sent ")?;
    rest.rsplit_once(" to ").map(|(file, _)| file)
}

/// The session flags Home and the flyout header read: the screen window is
/// open and live, the camera runs and streams, control is active. A camera
/// request still waiting for the phone is not a session (the Camera tile
/// cancels it); the screen and camera stay open while they wait to
/// reconnect, and only a live picture is contact.
fn session_flags() -> (bool, bool, bool, bool, bool) {
    (
        crate::screen_window::is_open(),
        crate::screen_window::is_streaming(),
        crate::camera::is_running(),
        crate::camera::is_streaming(),
        crate::control::is_active(),
    )
}

/// The sessions that belong to a phone other than `shown`, with that phone's name.
fn elsewhere(
    st: &State,
    shown: Option<pb_identity::PeerId>,
) -> Vec<(crate::pages::home::SessionKind, String)> {
    use crate::audio_state::Dir;
    use crate::core::{session_phone, CAMERA_PHONE, CONTROL_PHONE, SCREEN_PHONE};
    use crate::pages::home::SessionKind;
    let audio = |d| {
        (crate::audio::phase(d) != Default::default())
            .then(|| crate::audio::peer(d))
            .flatten()
    };
    let owners = [
        (
            SessionKind::Screen,
            session_phone(SCREEN_PHONE)
                .filter(|_| crate::screen_window::is_open() || crate::core::screen_pending()),
        ),
        (
            SessionKind::Camera,
            session_phone(CAMERA_PHONE)
                .filter(|_| crate::camera::is_running() || crate::camera::pending()),
        ),
        (
            SessionKind::Control,
            session_phone(CONTROL_PHONE).filter(|_| crate::control::is_active()),
        ),
        (SessionKind::PhoneAudio, audio(Dir::PhoneToPc)),
        (SessionKind::PcAudio, audio(Dir::PcToPhone)),
    ];
    let Ok(peers) = st.peers.lock() else {
        return Vec::new();
    };
    owners
        .into_iter()
        .filter(|(_, id)| *id != shown)
        .filter_map(|(kind, id)| {
            let name = peers.iter().find(|(p, _)| Some(*p) == id)?.1.clone();
            Some((kind, name))
        })
        .collect()
}

/// The paired phone as Home's builder takes it.
/// Why the phone shown is not connected, for Home and the tray menu.
fn why_not(
    p: &crate::pages::home::PhoneIn,
    id: &pb_identity::PeerId,
    paused: bool,
) -> Option<crate::diagnose::Cause> {
    let up = p.open || p.link == Some(pb_transport::presence::Link::Connected);
    if up || p.changed {
        return None;
    }
    crate::diagnose::cause(&crate::diagnose::Facts {
        paused,
        link: p.link,
        vpn: p.own_vpn,
        here: p.here,
        net: crate::core::contact(id).net,
    })
}

fn phone_in((id, name): (pb_identity::PeerId, String)) -> crate::pages::home::PhoneIn {
    let c = crate::core::contact(&id);
    let link = crate::core::link_of(&id);
    crate::pages::home::PhoneIn {
        name,
        fingerprint: id.fingerprint()[..9].to_owned(),
        changed: crate::core::is_changed(&id),
        open: c.open > 0,
        // The later of the two: a link that opened or closed is contact too.
        last_seen: c
            .last_seen
            .max(link.and_then(|l| l.last_contact_ms).map(|ms| ms / 1000)),
        path: c.path.clone(),
        link: link.map(|l| l.link),
        here: c.here,
        own_vpn: c.own_vpn,
    }
}

/// The flyout's peer name and header card, from one look at the peers so
/// the tiles and the header never disagree; built like Home's hero card.
fn flyout_phone(
    st: &State,
) -> (
    Option<String>,
    Option<crate::pages::home::PhoneCard>,
    Vec<crate::pages::home::SessionKind>,
) {
    use crate::pages::home;
    let saved = st
        .settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let first = st
        .peers
        .lock()
        .ok()
        .and_then(|g| home::shown_phone(&g, &saved));
    let (screen, screen_live, camera, camera_live, control) = session_flags();
    let audio = [
        crate::audio::phase(crate::audio_state::Dir::PhoneToPc),
        crate::audio::phase(crate::audio_state::Dir::PcToPhone),
    ];
    let other = elsewhere(st, first.as_ref().map(|p| p.0));
    let ours = |kind| !other.iter().any(|(k, _)| *k == kind);
    use home::SessionKind as K;
    let live = home::sessions_live(
        screen && ours(K::Screen),
        screen_live,
        camera && ours(K::Camera),
        camera_live,
        control && ours(K::Control),
        [
            if ours(K::PhoneAudio) {
                audio[0]
            } else {
                Default::default()
            },
            if ours(K::PcAudio) {
                audio[1]
            } else {
                Default::default()
            },
        ],
    );
    let name = first.as_ref().map(|(_, n)| n.clone());
    let card = first.map(|p| home::phone_card(phone_in(p), live));
    (name, card, other.into_iter().map(|(k, _)| k).collect())
}

/// Unix seconds in whole minutes: "5 min ago" changes no faster, and an
/// unchanged model is not repainted.
fn minute_now() -> u64 {
    crate::timeline::now_unix() / 60 * 60
}

/// Everything the flyout shows, from one look at the peers, sessions,
/// clipboard setting and last activity.
fn flyout_model(st: &State) -> crate::flyout::Model {
    let (peer, phone, elsewhere) = flyout_phone(st);
    let reach = clipboard_reach(st);
    crate::flyout::Model {
        peer,
        phone,
        now: minute_now(),
        clipboard_on: crate::flyout_tiles::clipboard_lit(&reach, paired_ids(st).len()),
        clipboard_some: crate::flyout_tiles::clipboard_some(&reach),
        screen_on: crate::screen_window::is_open(),
        camera_on: crate::camera::is_running(),
        camera_fps: crate::camera::fps(),
        camera_pending: crate::camera::pending(),
        screen_pending: crate::core::screen_pending(),
        audio: [
            crate::audio::phase(crate::audio_state::Dir::PhoneToPc),
            crate::audio::phase(crate::audio_state::Dir::PcToPhone),
        ],
        audio_stalled: crate::audio::stalled(),
        control_on: crate::control::is_active(),
        elsewhere,
        last: LAST_ACTIVITY
            .lock()
            .map(|l| l.0.clone())
            .unwrap_or_default(),
        last_file: LAST_ACTIVITY.lock().ok().and_then(|l| l.1.clone()),
        paused: st.settings.lock().map(|s| s.paused).unwrap_or(false),
        stopped: core_error().is_some(),
    }
}

/// Keeps an open flyout (header, tiles, drop zone, footer) in step with
/// the tray: a phone paired or removed, a session started or ended.
fn refresh_flyout(st: &State) {
    refresh_light(st);
    if crate::flyout::is_open() {
        crate::flyout::update(flyout_model(st));
    }
}

fn open_flyout(hwnd: HWND, st: &State) {
    refresh_light(st);
    let model = flyout_model(st);
    let raw = hwnd.0 as isize;
    let cmds = st.cmds.clone();
    // Runs on the UI thread from the flyout's window procedure: only post
    // messages here, never call back into the flyout.
    crate::flyout::toggle(model, Box::new(move |a| flyout_action(raw, &cmds, a)));
    // Opened from the tray icon or a command alike: refresh it every second.
    if crate::flyout::is_open() {
        // Someone looks at the phone's state: check it (at most every 30 s; ruling P3).
        check_peers(&st.cmds);
        arm_timeline(hwnd);
    }
}

/// Runs a flyout command (from the flyout or Home's quick actions). Only
/// posts: the caller may be inside another window's procedure.
fn flyout_action(raw: isize, _cmds: &UnboundedSender<Cmd>, a: crate::flyout::Action) {
    match a {
        crate::flyout::Action::Restart => restart_app(raw),
        crate::flyout::Action::ToggleClipboard => post_command(raw, ID_TOGGLE_CLIP),
        crate::flyout::Action::SendFiles => post_command(raw, ID_SEND_FILES),
        crate::flyout::Action::Pair => post_command(raw, ID_PAIR),
        crate::flyout::Action::SendClipboard => post_command(raw, ID_SEND_CLIPBOARD),
        crate::flyout::Action::TogglePcAudio => post_command(raw, crate::menu_model::ID_AUDIO_PC),
        crate::flyout::Action::ControlPhone => post_command(raw, ID_CONTROL),
        crate::flyout::Action::ShowScreen => post_command(raw, ID_SCREEN),
        crate::flyout::Action::ToggleCamera => post_command(raw, ID_CAMERA),
        crate::flyout::Action::TogglePhoneAudio => {
            post_command(raw, crate::menu_model::ID_AUDIO_PHONE)
        }
        crate::flyout::Action::CameraWindow => post_command(raw, ID_CAMERA_WINDOW),
        // Opens the main window on Home.
        crate::flyout::Action::OpenRelay => post_command(raw, ID_OPEN_MAIN),
        crate::flyout::Action::Dropped(files) => drop_files(raw, files),
        crate::flyout::Action::DropsOff(e) => {
            if let Some(st) = STATE.get() {
                st.log
                    .line(&format!("UI the tray window takes no drops: {e}"));
            }
        }
    }
}

/// Files dropped on the flyout, the main window or the screen window. They wait here while the
/// "Send to" menu asks which phone (when several are paired); `command` then sends them.
fn drop_files(raw: isize, files: Vec<std::path::PathBuf>) {
    if files.is_empty() {
        return;
    }
    *PENDING_DROP.lock().unwrap_or_else(|p| p.into_inner()) = files;
    post_command(raw, ID_SEND_DROPPED);
}

/// A main window page action other than switching pages. Stop takes the
/// same path as the tray menu's stop items.
fn page_action(a: crate::pages::Action) {
    use crate::pages::{home::SessionKind, Action, PhoneDo};
    let raw = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
    let Some(st) = STATE.get().filter(|_| raw != 0) else {
        return;
    };
    match a {
        Action::Go(_)
        | Action::TimelineDay(_)
        | Action::TimelineAll(_)
        | Action::TimelineFilter(_)
        | Action::ShowSelected
        | Action::DeleteSelected
        | Action::PhoneMenu
        | Action::TimelineMenu(_)
        | Action::TimelineDetails(_) => {}
        Action::CopyText(t) => match set_clipboard_own(HWND(raw as *mut _), &t, false) {
            Ok(()) => {
                st.log.line("CLIPBOARD text written to this PC's clipboard");
                crate::copied::done(&t);
                crate::main_window::refresh();
            }
            Err(e) => {
                st.log.line(&format!("CLIPBOARD text write failed: {e}"));
                balloon(HWND(raw as *mut _), "Relay", "Couldn't set the clipboard");
            }
        },
        Action::Flyout(f) => flyout_action(raw, &st.cmds, f),
        // Asks with the unlock gate off too; without Windows Hello the text shows directly.
        Action::Reveal(id) => {
            let asked = crate::kept::with(|k| k.leaves());
            crate::unlock::guard(
                crate::unlock::Guarded::ShowText,
                true,
                let_hello_come_forward().unwrap_or(raw),
                "Show message text".into(),
                move |ok| crate::kept::answered(ok, id, asked, redraw),
            );
        }
        // The same path as the hotkey and IPC: private clips are refused.
        Action::SendClipboard => post_command(raw, ID_SEND_CLIPBOARD),
        // The window holds the draft and sends it as `SendText`.
        Action::SendDraft => {}
        // The window opens Home and asks for `MakeDefault`.
        Action::OpenPhone(_) => {}
        // The window unfolds its own bubble.
        Action::ShowMore(_) => {}
        // The window scrolls its own conversation.
        Action::Newest => {}
        // To the phone it names, past the "Send to" question and the default.
        Action::OnPhone(id, what) => {
            let hwnd = HWND(raw as *mut _);
            match what {
                PhoneDo::SendFiles => send(hwnd, st, ID_SEND_FILES, Some(id)),
                PhoneDo::SendClipboard => send(hwnd, st, ID_SEND_CLIPBOARD, Some(id)),
                PhoneDo::SendFolder => {
                    let cmds = st.cmds.clone();
                    std::thread::spawn(move || {
                        let folders = pick(true);
                        if !folders.is_empty() {
                            let _ = cmds.send(Cmd::SendFiles(Some(id), folders));
                        }
                    });
                }
                PhoneDo::Ring(on) => {
                    let _ = st.cmds.send(Cmd::Ring(id, on));
                }
                PhoneDo::Screen => screen_on(st, id),
                PhoneDo::Text(text) => {
                    let _ = st.cmds.send(Cmd::SendText {
                        text,
                        link: false,
                        to: Some(id),
                    });
                }
            }
        }
        Action::SendText(text) => {
            let _ = st.cmds.send(Cmd::SendText {
                text,
                link: false,
                to: None,
            });
        }
        Action::Restart => restart_app(raw),
        // The page only offers Resume while paused, so the menu's toggle resumes.
        // Set, not toggled: a page drawn before the state changed cannot flip it back.
        Action::Resume => post_command(raw, ID_RESUME_SET),
        Action::Fix(cause) => match crate::diagnose::page(cause) {
            Some(page) => {
                shell_open(page, None);
            }
            None if cause == crate::diagnose::Cause::Paused => post_command(raw, ID_RESUME_SET),
            None => {
                // Look for the phone again, and read this PC's network again.
                let _ = st.cmds.send(Cmd::NetworkChanged);
                let _ = st.cmds.send(Cmd::CheckPeers);
            }
        },
        Action::Stop(SessionKind::Screen) => post_command(raw, ID_SCREEN_HIDE),
        Action::Stop(SessionKind::Camera) => post_command(raw, ID_CAMERA_STOP),
        Action::Stop(SessionKind::Control) => post_command(raw, ID_CONTROL_STOP),
        Action::Stop(SessionKind::PhoneAudio)
        | Action::Audio(crate::audio_state::Dir::PhoneToPc) => {
            post_command(raw, crate::menu_model::ID_AUDIO_PHONE)
        }
        Action::Stop(SessionKind::PcAudio) | Action::Audio(crate::audio_state::Dir::PcToPhone) => {
            post_command(raw, crate::menu_model::ID_AUDIO_PC)
        }
        // The tray's own Remove: it asks first, then unpairs.
        Action::Unpair(i) => post_command(raw, ID_UNPAIR_BASE + i),
        Action::Rename(i, name) => {
            let id = st.peers.lock().ok().and_then(|g| g.get(i).map(|p| p.0));
            if let Some(id) = id {
                let _ = st.cmds.send(Cmd::Rename { id, name });
            }
        }
        Action::StartRename(_) => {}
        // Only a preference for where sends go: saved at once, no consent involved.
        Action::MakeDefault(i) => {
            let id = st
                .peers
                .lock()
                .ok()
                .and_then(|g| g.get(i).map(|(id, _)| id.to_string()));
            if let Some(id) = id {
                if let Ok(mut s) = st.settings.lock() {
                    s.default_device = id;
                }
                // Both windows show the new choice now.
                post_settings_action(raw);
                save_settings(st);
            }
        }
        // The registry's own cancel and retry, off the window thread (retry starts a send).
        Action::TransferCancel(id) => {
            std::thread::spawn(move || {
                crate::transfers::cancel(id, crate::transfers::CancelBy::User);
            });
        }
        Action::TransferRetry(id) => {
            std::thread::spawn(move || crate::transfers::retry(id));
        }
        Action::DropFiles(files) => drop_files(raw, files),
        Action::QueuePause => {
            let _ = st.cmds.send(Cmd::QueuePause);
        }
        Action::QueueResume => {
            let _ = st.cmds.send(Cmd::QueueResume);
        }
        Action::QueueRemove(peer, id) => {
            let _ = st.cmds.send(Cmd::QueueRemove { peer, id });
        }
        Action::QueueHold(peer, id) => {
            let _ = st.cmds.send(Cmd::QueueHold { peer, id });
        }
        Action::QueueRelease(peer, id) => {
            let _ = st.cmds.send(Cmd::QueueRelease { peer, id });
        }
        Action::QueueCancelAll => {
            let _ = st.cmds.send(Cmd::QueueCancelAll);
        }
        Action::TransferHold(peer, path) => {
            let _ = st.cmds.send(Cmd::QueueHoldPath { peer, path });
        }
        Action::TransferDismiss(id) => {
            crate::transfers::dismiss(id);
        }
        Action::ToggleSelect(k) => {
            crate::pages::transfers::toggle_selection(k);
            crate::main_window::refresh();
        }
        Action::SelectAll(keys) => {
            crate::pages::transfers::set_selection(keys);
            crate::main_window::refresh();
        }
        Action::ClearSelection => {
            crate::pages::transfers::clear_selection();
            crate::main_window::refresh();
        }
        Action::Many(list) => {
            for a in list {
                page_action(a);
            }
        }
        // On a worker: the check and the shell may wait on a slow share.
        Action::OpenFile(path) => page_file(raw, path, true),
        Action::ShowInFolder(path) => page_file(raw, path, false),
        // Queued for the tray window, as the settings window's were.
        Action::Settings(a) => {
            if let Ok(mut q) = SETTINGS_ACTIONS.lock() {
                q.push_back(a);
            }
            post_settings_action(raw);
        }
        // The window switches its own Settings page.
        Action::SettingsPage(_) => {}
    }
}

/// Wakes the tray window to apply queued Settings actions (or just to
/// refresh the main window when the queue is empty).
fn post_settings_action(raw: isize) {
    // SAFETY: posting to our own message window.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut _)),
            WM_SETTINGS_ACTION,
            WPARAM(0),
            LPARAM(0),
        )
    };
}

/// Draws the pages again after a worker changed what they may show.
fn redraw() {
    let raw = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
    if raw != 0 {
        post_settings_action(raw);
    }
}

/// Open or Show in folder on a Timeline file, on a worker thread so a slow
/// or offline share never stalls the window. The file is checked again
/// first (it may have gone since the row was drawn); a toast says when it
/// is gone or the shell could not act.
fn page_file(raw: isize, path: String, open: bool) {
    use crate::pages::timeline::{file_state, files, FileState, MISSING};
    std::thread::spawn(move || {
        let st = file_state(&path);
        // The row shows it now, and the next layout skips a re-check.
        files::record(&path, st);
        let toast = if st == FileState::Missing {
            Some(MISSING.to_owned())
        } else {
            // SAFETY: COM for the shell on this fresh thread; paired below.
            let com = unsafe {
                windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED
                        | windows::Win32::System::Com::COINIT_DISABLE_OLE1DDE,
                )
            };
            let ok = if open {
                shell_open(&path, None)
            } else {
                show_in_folder(&path)
            };
            if com.is_ok() {
                // SAFETY: pairs the successful CoInitializeEx above.
                unsafe { windows::Win32::System::Com::CoUninitialize() };
            }
            (!ok).then(|| failed_text(&path, open))
        };
        if let Some(t) = toast {
            if let Ok(mut q) = PAGE_FILES.lock() {
                q.push_back(t);
            }
            post_page_file(raw);
        }
    });
}

/// Wakes the tray window to show queued toasts and repaint the main window.
fn post_page_file(raw: isize) {
    // SAFETY: posting to our own message window.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut _)),
            WM_PAGE_FILE,
            WPARAM(0),
            LPARAM(0),
        )
    };
}

/// The toast when the shell could not open or show the file.
fn failed_text(path: &str, open: bool) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    if open {
        format!("Couldn't open {name}")
    } else {
        format!("Couldn't show {name} in its folder")
    }
}

/// `ShellExecuteW` "open" on `file` (with `params`); false when the shell
/// reports an error (a result of 32 or less).
pub(crate) fn shell_open(file: &str, params: Option<&str>) -> bool {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let file = wide(file);
    let params = params.map(wide);
    let p = params
        .as_ref()
        .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
    // SAFETY: valid NUL-terminated strings for the duration of the call.
    let h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(file.as_ptr()),
            p,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    h.0 as isize > 32
}

/// Explorer with the file selected. The one way Relay shows a file in its
/// folder (Timeline, toasts, balloons).
pub(crate) fn show_in_folder(path: &str) -> bool {
    select_arg(path).is_some_and(|p| shell_open("explorer.exe", Some(&p)))
}

/// Explorer's `/select,"<path>"`. Windows paths cannot hold a quote, so one
/// that does is refused rather than allowed to end the quoting early.
fn select_arg(path: &str) -> Option<String> {
    (!path.contains('"')).then(|| format!("/select,\"{path}\""))
}

/// This PC's offset from UTC now (DST included), in seconds.
fn local_offset_s() -> i64 {
    use windows::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};
    // 100 ns ticks since 1601.
    let utc = (crate::timeline::now_unix() + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: utc as u32,
        dwHighDateTime: (utc >> 32) as u32,
    };
    let mut local = FILETIME::default();
    // SAFETY: both point to live FILETIMEs for the duration of the call.
    if unsafe { FileTimeToLocalFileTime(&ft, &mut local) }.is_err() {
        return 0;
    }
    let local = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    (local as i64 - utc as i64) / 10_000_000
}

/// The paired devices as (name, short fingerprint, reinstalled or reset),
/// in peer order (Remove names one by its index).
fn paired_devices(st: &State) -> Vec<(String, String, bool)> {
    st.peers
        .lock()
        .map(|g| {
            g.iter()
                .map(|(id, n)| {
                    (
                        n.clone(),
                        id.fingerprint()[..9].to_owned(),
                        crate::core::is_changed(id),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Each paired phone's state, in the order of [`paired_devices`]. The phone `shown` on Home takes its `connected`
/// from Home's card, so the two pages agree.
fn devices_live(
    st: &State,
    shown: Option<&(pb_identity::PeerId, bool)>,
) -> Vec<crate::pages::devices::DeviceLive> {
    let peers = st.peers.lock().map(|g| g.clone()).unwrap_or_default();
    peers
        .into_iter()
        .map(|p| {
            let id = p.0;
            let connected = match shown {
                Some(&(s, up)) if s == id => up,
                _ => crate::pages::home::phone_card(phone_in(p), false).connected,
            };
            crate::pages::devices::DeviceLive {
                id,
                connected,
                battery: crate::pages::devices::battery(crate::core::device_state(&id).as_ref()),
            }
        })
        .collect()
}

/// Index (in the tray's peer order) of the default device: the saved one while it is still paired, otherwise the
/// first, so sends always have somewhere to go. None when nothing is paired.
fn default_index(st: &State) -> Option<usize> {
    let saved = st
        .settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let ids: Vec<String> = st
        .peers
        .lock()
        .map(|g| g.iter().map(|(id, _)| id.to_string()).collect())
        .unwrap_or_default();
    crate::devices::default_position(&ids, &saved)
}

/// The ids (hex) of the paired phones, in the tray's order.
fn paired_ids(st: &State) -> Vec<String> {
    st.peers
        .lock()
        .map(|g| g.iter().map(|(i, _)| i.to_string()).collect())
        .unwrap_or_default()
}

/// What the Timeline model was built from: the store's version, history
/// on, the local day and the time zone.
type TimelineKey = (u64, bool, i64, i64, bool, u64);
/// The last Timeline model and the entries it was built from, with their key.
type TimelineCache = Option<(
    TimelineKey,
    Arc<crate::pages::timeline::TimelineModel>,
    Arc<[crate::timeline::Entry]>,
)>;
static TIMELINE_MODEL: Mutex<TimelineCache> = Mutex::new(None);

/// The Timeline model and its entries, newest first. The entries are copied
/// and the model rebuilt only when the store, the day or the time zone
/// changed, so the main window's once-a-second model check stays cheap.
fn timeline_model(
    history_on: bool,
    now: u64,
) -> (
    Arc<crate::pages::timeline::TimelineModel>,
    Arc<[crate::timeline::Entry]>,
) {
    let tz = local_offset_s();
    let relay = crate::fluent::look() == crate::look::Look::Relay;
    let today = (now as i64 + tz).div_euclid(86_400);
    let mut cache = TIMELINE_MODEL.lock().unwrap_or_else(|p| p.into_inner());
    let cached = cache.as_ref().map(|(k, _, _)| *k);
    let mut fresh = None;
    let shown = crate::kept::with(|k| k.generation());
    crate::timeline::with(|t| {
        let key = (t.version(), history_on, today, tz, relay, shown);
        if cached != Some(key) {
            fresh = Some((key, t.entries().to_vec()));
        }
    });
    if let Some((key, mut entries)) = fresh {
        crate::kept::fill(&mut entries, redraw);
        let mut m = crate::pages::timeline::build(&entries, history_on, now, tz);
        m.relay = relay;
        let m = Arc::new(m);
        // Kept for Home's conversation: no more than it can show of each phone, not the whole history again.
        let mut held = std::collections::HashMap::<(Option<String>, String), usize>::new();
        entries.retain(|e| {
            let n = held.entry((e.peer_id.clone(), e.peer.clone())).or_default();
            *n += 1;
            *n <= crate::pages::home::CONVERSATION
        });
        *cache = Some((key, m, entries.into()));
    }
    cache
        .as_ref()
        .map(|(_, m, r)| (m.clone(), r.clone()))
        .unwrap_or_else(|| (Default::default(), Vec::new().into()))
}

/// Everything the main window's pages show. Each lock is taken and
/// released on its own.
fn page_model(st: &State) -> crate::pages::Model {
    use crate::pages::home;
    let settings = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
    // The default phone: shares go there, so its sessions are the ones counted (review I4).
    let phone = st
        .peers
        .lock()
        .ok()
        .and_then(|g| home::shown_phone(&g, &settings.default_device));
    let (screen, screen_live, camera, camera_live, control) = session_flags();
    let shown = phone.as_ref().map(|p| p.0);
    let (notes, locked) = {
        let ns = notify_ui();
        (ns.mirror.notes_of(shown), ns.locked)
    };
    let now = crate::timeline::now_unix();
    let (timeline, recent) = timeline_model(settings.keep_history, now);
    let elsewhere = elsewhere(st, shown);
    let phone = phone.map(phone_in);
    let why = phone
        .as_ref()
        .zip(shown)
        .and_then(|(p, id)| why_not(p, &id, settings.paused));
    let mut home_model = home::build(home::Inputs {
        phone,
        screen,
        screen_live,
        camera,
        camera_live,
        control,
        camera_pending: crate::camera::pending(),
        screen_pending: crate::core::screen_pending(),
        audio: [
            crate::audio_state::shown_phase(
                crate::audio::phase(crate::audio_state::Dir::PhoneToPc),
                crate::audio::stalled(),
            ),
            crate::audio::phase(crate::audio_state::Dir::PcToPhone),
        ],
        elsewhere,
        notes: &notes,
        settings: &settings,
        locked,
        recent: &recent,
        // Whole minutes: the labels change no faster, and an unchanged
        // model is not repainted.
        now: now / 60 * 60,
    });
    home_model.why = why;
    home_model.error = core_error();
    let transfers = crate::pages::transfers::TransfersModel::from_registry();
    let running = transfers
        .rows
        .iter()
        .find(|r| r.kind == crate::pages::transfers::Kind::Running);
    refresh_light(st);
    let relay = crate::fluent::look() == crate::look::Look::Relay;
    // High contrast keeps the plain page: the drawn phone and glass have colours of their own.
    let drawn_home = relay && !crate::fluent::high_contrast();
    // The conversation is the shown phone's, also with one paired (a removed one's is not its); History holds all.
    let only = shown.zip(home_model.phone.as_ref()).map(|(id, p)| {
        let alone = st
            .peers
            .lock()
            .is_ok_and(|g| g.iter().filter(|(_, n)| *n == p.name).count() == 1);
        (id.to_string(), alone.then(|| p.name.clone()))
    });
    home_model.recent = home::conversation(
        &recent,
        only.as_ref()
            .map(|(id, name)| (id.as_str(), name.as_deref())),
    );
    home_model.tz = local_offset_s();
    let started = *SINCE.lock().unwrap_or_else(|p| p.into_inner());
    for s in &mut home_model.sessions {
        s.since = match s.kind {
            home::SessionKind::Screen => crate::core::started_at(crate::core::SCREEN_PHONE),
            home::SessionKind::Camera => crate::core::started_at(crate::core::CAMERA_PHONE),
            kind => started[kind as usize].unwrap_or(now),
        };
    }
    if let Some(id) = shown {
        home_model.declined = crate::core::declined(id, now);
        (home_model.moving, home_model.failed) =
            home::transfers_of(&transfers.rows, &id.to_string());
        home_model.notes_off =
            crate::core::device_state(&id).is_some_and(|d| d.notifications == Some(false));
    }
    home_model.passing = running.map(|r| crate::contact_line::Passing {
        // This PC is on the left: sending goes left to right.
        way: if r.outgoing {
            crate::contact_line::Way::Sending
        } else {
            crate::contact_line::Way::Receiving
        },
        progress: r.percent as f32 / 100.0,
        state: crate::contact_line::PassState::Moving,
    });
    let card = shown.zip(home_model.phone.as_ref().map(|p| p.connected));
    let mut m = crate::pages::Model {
        was: None,
        home: home_model,
        timeline,
        devices: crate::pages::devices::DevicesModel {
            devices: paired_devices(st),
            live: devices_live(st, card.as_ref()),
            default: default_index(st),
            relay,
            share: st
                .settings
                .lock()
                .map(|s| s.universal_clipboard)
                .unwrap_or(false),
            phones: phone_shares(st),
        },
        transfers,
        // The window adds its own sub-page and query. The rows (a registry
        // read and two file checks) are built only while Settings shows.
        settings: crate::pages::settings::SettingsModel {
            rows: if crate::main_window::shows_settings() {
                settings_model(st)
            } else {
                Default::default()
            },
            ..Default::default()
        },
    };
    m.set_relay(relay);
    m.home.relay = drawn_home;
    m
}

/// When each running session began, by `SessionKind`.
static SINCE: Mutex<[Option<u64>; 5]> = Mutex::new([None; 5]);

/// A session's start time: kept while it stays on (also while it reconnects), forgotten when it ends.
fn since(prev: Option<u64>, on: bool, now: u64) -> Option<u64> {
    on.then(|| prev.unwrap_or(now))
}

/// Run after every batch of events, so a start is timed when it happens, not when a window first looks.
fn time_sessions() {
    use crate::audio_state::{Dir, Phase};
    let control = crate::control::is_active();
    let audio = |d| matches!(crate::audio::phase(d), Phase::Running | Phase::Retrying);
    // In `SessionKind` order; the screen's and camera's times come from the core.
    let on = [
        false,
        false,
        control,
        audio(Dir::PhoneToPc),
        audio(Dir::PcToPhone),
    ];
    let now = crate::timeline::now_unix();
    let mut held = SINCE.lock().unwrap_or_else(|p| p.into_inner());
    for (t, on) in held.iter_mut().zip(on) {
        *t = since(*t, on, now);
    }
}

/// The colour of every window's light follows the connection; a change repaints them all. Cheap enough to run
/// after every batch of events, so it is right whether or not the main window is open.
fn refresh_light(st: &State) {
    use crate::pages::{home, transfers};
    time_sessions();
    let tray = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
    if tray != 0 {
        show_face(HWND(tray as *mut _), st);
        crate::taskbar::update();
    }
    let (paused, default) = st
        .settings
        .lock()
        .map(|s| (s.paused, s.default_device.clone()))
        .unwrap_or_default();
    let phone = st
        .peers
        .lock()
        .ok()
        .and_then(|g| home::shown_phone(&g, &default))
        .map(phone_in)
        .map(|p| home::phone_card(p, false));
    let passing = transfers::TransfersModel::from_registry()
        .rows
        .iter()
        .any(|r| r.kind == transfers::Kind::Running);
    let mood = crate::frost::mood_for(
        paused,
        core_error().is_some(),
        phone.as_ref().is_some_and(|p| p.connected),
        phone.as_ref().and_then(|p| p.link),
        passing,
    );
    if crate::frost::set_mood(mood) {
        crate::fluent::repaint_themed();
    }
}

static SAVE_FAILING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True when a save result should tell the user: the first failure of a streak
/// (a locked or full disk fails every toggle, one message is enough), and not again
/// until a save succeeds.
fn tell_save_failure(ok: bool, failing: &std::sync::atomic::AtomicBool) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if ok {
        failing.store(false, SeqCst);
        false
    } else {
        !failing.swap(true, SeqCst)
    }
}

/// Hands the toast module the person's choice for Relay's own toasts.
fn apply_note_expiry(st: &State) {
    if let Ok(s) = st.settings.lock() {
        crate::toast::set_own_expiry(crate::toast_xml::own_toast_secs(
            s.note_expire,
            s.note_expire_after,
        ));
    }
}

fn save_settings(st: &State) {
    save_or_tell(&st.settings, &st.settings_path, &st.log);
}

/// Saves the settings; a failure is logged, and said once until a save works again.
pub(crate) fn save_or_tell(
    settings: &crate::core::SharedSettings,
    path: &std::path::Path,
    log: &crate::core::Log,
) {
    let res = crate::settings::save_shared(settings, path);
    if let Err(e) = &res {
        log.line(&format!("SETTINGS save failed: {e}"));
    }
    if tell_save_failure(res.is_ok(), &SAVE_FAILING) {
        pill(crate::core::SETTINGS_NOT_SAVED, 8);
    }
}

fn reveal(path: &std::path::Path) {
    let _ = show_in_folder(&path.to_string_lossy());
}

/// Multi-select file picker; runs on its own thread (COM STA).
pub(crate) fn pick_files() -> Vec<std::path::PathBuf> {
    pick(false)
}

/// The file picker, or the folder picker: Windows' dialog takes one kind at a time.
fn pick(folders: bool) -> Vec<std::path::PathBuf> {
    use windows::Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM,
            FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    };
    let mut out = Vec::new();
    // SAFETY: standard COM usage on a fresh STA thread; every returned string
    // is freed with CoTaskMemFree after copying.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(dlg) =
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
        else {
            return out;
        };
        if let Ok(opts) = dlg.GetOptions() {
            let kind = if folders {
                FOS_PICKFOLDERS
            } else {
                Default::default()
            };
            let _ = dlg.SetOptions(opts | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | kind);
        }
        let _ = dlg.SetTitle(if folders {
            w!("Send folders with Relay")
        } else {
            w!("Send files with Relay")
        });
        if dlg.Show(None).is_err() {
            return out; // cancelled
        }
        let Ok(items) = dlg.GetResults() else {
            return out;
        };
        let n = items.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(item) = items.GetItemAt(i) {
                if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                    if let Ok(s) = name.to_string() {
                        out.push(std::path::PathBuf::from(s));
                    }
                    CoTaskMemFree(Some(name.0 as *const _));
                }
            }
        }
    }
    out
}

static STATE: OnceLock<State> = OnceLock::new();
static EVENTS: Mutex<VecDeque<UiEvent>> = Mutex::new(VecDeque::new());

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let src: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..src.len()].copy_from_slice(&src);
    dst[src.len()] = 0;
}

/// Where the tray icon is on screen, when the shell says (it may sit in
/// the overflow, or on another monitor than the cursor).
pub fn tray_icon_rect(hwnd: HWND) -> Option<windows::Win32::Foundation::RECT> {
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
    let id = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: a query into a valid struct.
    unsafe { Shell_NotifyIconGetRect(&id).ok() }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

/// A message from Phone Bridge itself: a toast (it stays in the notification
/// centre), or a tray balloon when toasts are not available.
/// The full text of recent toasts Windows cuts short, by tag: what a click on such a toast opens (ruling R10.2).
static FULL_TEXTS: Mutex<crate::toast_xml::FullTexts> =
    Mutex::new(crate::toast_xml::FullTexts::new(40));

fn remember_full(tag: &str, title: &str, lines: &[String]) {
    FULL_TEXTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remember(tag, title, lines);
}

/// Opens the full text kept for `tag` in a Relay window; false when none was kept.
fn show_full_text(tag: &str) -> bool {
    let kept = FULL_TEXTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(tag)
        .map(|(t, x)| (t.to_owned(), x.to_owned()));
    match kept {
        Some((title, text)) => {
            if let Some(st) = STATE.get() {
                // The length only, never the text.
                st.log.line(&format!(
                    "TOAST full text opened ({} characters)",
                    text.chars().count()
                ));
            }
            crate::dialog_window::info(Dialog::notice(title, text));
            true
        }
        None => false,
    }
}

/// The open batch of received files per phone (see `receive_batch`).
static RECEIVED: Mutex<crate::receive_batch::Batches> =
    Mutex::new(crate::receive_batch::Batches::new());
/// The toast that announced each phone's open batch, by phone name.
static BATCH_TOASTS: Mutex<std::collections::BTreeMap<String, String>> =
    Mutex::new(std::collections::BTreeMap::new());

fn balloon(hwnd: HWND, title: &str, text: &str) {
    balloon_with(hwnd, title, text, None, None);
}

/// A message that opens `opens` when clicked. `reuse`: the tag of an earlier own toast, which Windows then replaces
/// in place. Returns the tag it was shown under; empty for a balloon.
/// Where one of Relay's own messages can be seen.
#[derive(Debug, PartialEq)]
enum Surface {
    Toast,
    Balloon,
    Pill,
}

/// `registered`: real toasts work on this PC. `enabled`: Windows shows Relay's.
fn surface(registered: bool, enabled: bool) -> Surface {
    match (registered, enabled) {
        (true, true) => Surface::Toast,
        // Windows would take the toast and show nothing.
        (true, false) => Surface::Pill,
        (false, _) => Surface::Balloon,
    }
}

fn own_surface() -> Surface {
    let registered = notify_ui().toasts_ok;
    surface(registered, !registered || crate::toast::enabled())
}

fn balloon_with(
    hwnd: HWND,
    title: &str,
    text: &str,
    opens: Option<ClickTarget>,
    reuse: Option<String>,
) -> String {
    use crate::toast_xml::{args, ToastArgs, ToastSpec};
    if own_surface() == Surface::Pill {
        let said = if title == "Relay" {
            text.to_owned()
        } else {
            format!("{title}: {text}")
        };
        crate::status::show(&said, 8);
        return String::new();
    }
    let tag = {
        let mut n = notify_ui();
        n.toasts_ok.then(|| {
            if let Some(tag) = reuse.filter(|t| !t.is_empty()) {
                return tag;
            }
            // A few rotating tags: newer messages replace older ones, so
            // Phone Bridge's own toasts never crowd out phone notifications
            // (Windows keeps 20 per app).
            n.own_counter += 1;
            format!("pb-{}", n.own_counter % OWN_TOASTS)
        })
    };
    if let Some(tag) = tag {
        set_click_target(&tag, opens.clone());
        remember_full(&tag, title, &[text.to_owned()]);
        let spec = ToastSpec {
            group: "pb".into(),
            title: title.into(),
            lines: vec![text.into()],
            when_ms: now_ms(),
            launch: args(&ToastArgs::Open { tag: tag.clone() }),
            tag: tag.clone(),
            popup: true,
            ..Default::default()
        };
        if crate::toast::show(&spec).is_ok() {
            return tag;
        }
    }
    shell_balloon(hwnd, title, text);
    set_click_target("", opens);
    String::new()
}

/// The message `tag` now shows opens `opens` (nothing: what it opened before no longer applies).
fn set_click_target(tag: &str, opens: Option<ClickTarget>) {
    let mut t = click_targets();
    match opens {
        Some(x) => t.insert(tag.to_owned(), x),
        None => t.remove(tag),
    };
}

fn shell_balloon(hwnd: HWND, title: &str, text: &str) {
    set_click_target("", None);
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    copy_into(&mut nid.szInfoTitle, title);
    copy_into(&mut nid.szInfo, text);
    // SAFETY: `nid` is fully initialised and refers to our icon.
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

/// What the tray icon shows. The number is the icon's resource id (build.rs draws them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    Connected = 2,
    NotConnected = 3,
    Paused = 4,
    Sharing = 5,
}

/// The icon and tooltip for what is true now: `phone` is a connected phone and how it is reached.
fn tray_face(
    stopped: Option<&str>,
    paused: bool,
    phone: Option<(&str, Option<&str>)>,
    sharing: bool,
) -> (Face, String) {
    if stopped.is_some() || paused {
        let face = if stopped.is_some() {
            Face::NotConnected
        } else {
            Face::Paused
        };
        return (
            face,
            crate::pause::current_tooltip(stopped, paused, "", false),
        );
    }
    let (mut face, link) = match phone {
        Some((name, path)) => {
            let path = path.map(|p| format!(" \u{b7} {p}")).unwrap_or_default();
            (Face::Connected, format!("Connected to {name}{path}"))
        }
        None => (Face::NotConnected, "Not connected".to_owned()),
    };
    let mut tip = "Relay".to_owned();
    if sharing {
        face = Face::Sharing;
        tip.push_str(" \u{b7} Sharing");
    }
    (face, format!("{tip} \u{b7} {link}"))
}

/// [`tray_face`] from the real core, pause, peers and sessions.
fn current_face(st: &State) -> (Face, String) {
    let (paused, default) = st
        .settings
        .lock()
        .map(|s| (s.paused, s.default_device.clone()))
        .unwrap_or_default();
    let peers = st.peers.lock().map(|g| g.clone()).unwrap_or_default();
    // The phone Relay shows first, else any other that is connected.
    let shown = crate::pages::home::shown_phone(&peers, &default);
    let phone = shown
        .into_iter()
        .chain(peers.iter().cloned())
        .map(|p| crate::pages::home::phone_card(phone_in(p), false))
        .find(|c| c.connected);
    let audio = crate::audio_state::Dir::ALL
        .iter()
        .any(|d| crate::audio::phase(*d) == crate::audio_state::Phase::Running);
    let (_, screen_live, _, camera_live, control) = session_flags();
    tray_face(
        core_error().as_deref(),
        paused,
        phone.as_ref().map(|c| (c.name.as_str(), c.path.words())),
        screen_live || camera_live || control || audio,
    )
}

/// What the icon last showed, so that an unchanged one is not sent to Windows again.
static SHOWN_FACE: Mutex<Option<(Face, String)>> = Mutex::new(None);

/// The embedded icon `id` (1 is the app's own).
fn icon(id: u16) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    // SAFETY: resources embedded by build.rs; MAKEINTRESOURCE(id).
    unsafe {
        GetModuleHandleW(None)
            .ok()
            .and_then(|h| {
                LoadIconW(
                    Some(h.into()),
                    PCWSTR(std::ptr::without_provenance::<u16>(id.into())),
                )
                .ok()
            })
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
            .unwrap_or_default()
    }
}

/// Brings the tray icon and its tooltip up to date.
fn show_face(hwnd: HWND, st: &State) {
    let now = current_face(st);
    let Ok(mut shown) = SHOWN_FACE.lock() else {
        return;
    };
    if shown.as_ref() == Some(&now) {
        return;
    }
    let mut nid = icon_data(hwnd);
    nid.uFlags = windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS(NIF_ICON.0 | TIP_FLAGS.0);
    nid.hIcon = icon(now.0 as u16);
    copy_into(&mut nid.szTip, &now.1);
    // SAFETY: as in `balloon`.
    if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool() {
        *shown = Some(now);
    }
}

/// Questions and notices are Fluent dialogs on their own thread, so the tray
/// keeps working while one is open.
fn ask_yes_no(d: Dialog, done: impl FnOnce(bool) + Send + 'static) {
    crate::dialog_window::ask(d, done);
}

/// Pairing comparison prompts on screen, by pairing id: the flag is the
/// dialog's "still alive" test.
static SAS_OPEN: std::sync::Mutex<Vec<(u64, std::sync::Arc<std::sync::atomic::AtomicBool>)>> =
    std::sync::Mutex::new(Vec::new());

fn sas_open(id: u64) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    if let Ok(mut v) = SAS_OPEN.lock() {
        v.push((id, flag.clone()));
    }
    flag
}

/// The prompt was answered or closed by the user.
fn sas_closed(id: u64) {
    if let Ok(mut v) = SAS_OPEN.lock() {
        v.retain(|(i, _)| *i != id);
    }
}

/// Closes the prompt for `id`; false when it was already gone.
fn sas_withdraw(id: u64) -> bool {
    let Ok(mut v) = SAS_OPEN.lock() else {
        return false;
    };
    let Some(at) = v.iter().position(|(i, _)| *i == id) else {
        return false;
    };
    v.remove(at)
        .1
        .store(false, std::sync::atomic::Ordering::SeqCst);
    true
}

fn show_info_pill(text: &str) {
    crate::status::show(text, 8);
}

fn show_info(d: Dialog) {
    crate::dialog_window::info(d);
}

/// Run a menu command on the UI thread (used by the pipe server).
pub fn post_command(hwnd_raw: isize, id: usize) {
    // SAFETY: posting to our own window.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            WM_COMMAND,
            WPARAM(id),
            LPARAM(0),
        )
    };
}

/// Queue an event from the core and wake the UI thread.
/// Shows a status pill from any thread: the pill window must be made on the UI thread, which is
/// the only one with a message loop, so the request is queued to it.
pub fn pill(text: &str, secs: u32) {
    post_event(
        TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed),
        UiEvent::Pill(text.to_owned(), secs),
    );
}

/// Something started or stopped that no event tells of: has the tray read what is running again.
pub(crate) fn session_changed() {
    let tray = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
    if tray != 0 {
        // SAFETY: posting to our own window; an empty batch of events only refreshes.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(tray as *mut _)),
                WM_CORE_EVENT,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub fn post_event(hwnd_raw: isize, e: UiEvent) {
    if let Ok(mut q) = EVENTS.lock() {
        q.push_back(e);
    }
    // SAFETY: posting to our own window; harmless if it is already gone.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            WM_CORE_EVENT,
            WPARAM(0),
            LPARAM(0),
        )
    };
}

fn handle_event(hwnd: HWND, st: &State, e: UiEvent) {
    match e {
        UiEvent::AskShareClipboard { id, name } => {
            let (peers, log, cmds) = (st.peers.clone(), st.log.clone(), st.cmds.clone());
            crate::dialog_window::ask_guarded(
                Dialog::question(
                    format!("Share clipboard with {name}?"),
                    "What you copy on this PC is sent to it, and what it sends is put on this PC. The phone has its own switch for this PC.".into(),
                    "Share",
                    "Not now",
                ),
                // Letting one more phone in asks Windows Hello, like everything that lets a phone do more.
                crate::unlock::gate(
                    crate::unlock::Guarded::AlwaysAllow,
                    st.settings.clone(),
                    "Share the clipboard with a new phone",
                ),
                // The question goes with the phone.
                move || peers.lock().is_ok_and(|g| g.iter().any(|(p, _)| *p == id)),
                move |a| {
                    log.line(&format!("PAIRING clipboard question answered {a:?}"));
                    if a.is_yes() {
                        let _ = cmds.send(Cmd::IncludeClipboard { id });
                    }
                },
            );
        }
        UiEvent::Ready { fingerprint, note } => {
            if let Ok(mut f) = MY_FINGERPRINT.lock() {
                *f = fingerprint[..9].to_owned();
            }
            if let Some(n) = note {
                balloon(hwnd, "Relay", n);
            }
            show_face(hwnd, st);
            network_note(hwnd);
            if st.settings.lock().is_ok_and(|s| s.unsaved) {
                save_settings(st);
            }
            // Toasts restored from the notification centre whose phone is no
            // longer paired go now.
            let paired: Vec<pb_identity::PeerId> = st
                .peers
                .lock()
                .map(|g| g.iter().map(|(id, _)| *id).collect())
                .unwrap_or_default();
            take_away(|m| {
                let mut tags = Vec::new();
                for p in m.peers() {
                    if !paired.contains(&p) {
                        tags.extend(m.remove_peer(&p));
                    }
                }
                tags
            });
        }
        UiEvent::Code {
            code,
            refresh_in,
            closes_in,
        } => {
            if let Err(e) = crate::qr_window::show(&code, refresh_in, closes_in) {
                show_info(Dialog::notice(
                    "Pair a phone".into(),
                    format!(
                        "Pairing code (valid 30 seconds):

{code}

({e})"
                    ),
                ));
            }
        }
        UiEvent::PairingClosed => {
            crate::qr_window::close();
            balloon(hwnd, "Relay", "Pairing window expired");
        }
        UiEvent::Sas { id, peer_name, sas } => {
            crate::qr_window::close();
            let cmds = st.cmds.clone();
            if st.auto_accept {
                st.log.line("SAS auto-accepted (test mode)");
                let _ = cmds.send(Cmd::Decide { id, accept: true });
                return;
            }
            let open = sas_open(id);
            let settings = st.settings.clone();
            st.log
                .line(&format!("PAIRING prompt {id} opening for \"{peer_name}\""));
            let log = st.log.clone();
            crate::dialog_window::ask_guarded(
                Dialog::pairing(&peer_name, &sas),
                // Confirming a pairing is guarded: a failed or cancelled unlock turns "yes" into "no".
                crate::unlock::gate(
                    crate::unlock::Guarded::ConfirmPairing,
                    settings,
                    "Confirm pairing",
                ),
                {
                    let open = open.clone();
                    move || open.load(std::sync::atomic::Ordering::SeqCst)
                },
                move |a| {
                    sas_closed(id);
                    log.line(&format!("PAIRING prompt {id} answered {a:?}"));
                    let _ = cmds.send(Cmd::Decide {
                        id,
                        accept: a.is_yes(),
                    });
                },
            );
        }
        UiEvent::RemovedByPhone { id, name, removed } => {
            if removed {
                // It is out of the paired list already; this clears what else is kept about it.
                let _ = st.cmds.send(Cmd::Unpair(id));
            }
            show_info_pill(&crate::devices::removed_there_text(&name, removed));
        }
        UiEvent::SasWithdrawn { id, why } => {
            if sas_withdraw(id) {
                show_info_pill(why);
            }
        }
        UiEvent::Clipboard {
            peer_id,
            from,
            text,
            sensitive,
        } => {
            clipboard_delivery::text(
                hwnd,
                st,
                from,
                text,
                sensitive,
                clipboard_delivery::Source::Explicit(peer_id),
            );
        }
        UiEvent::SharedText { from, text } => {
            let (auto, keep) = st
                .settings
                .lock()
                .map(|s| (s.auto_copy_shared_text, s.keep_in_history))
                .unwrap_or((false, false));
            let plan = crate::shared_text::plan(auto, keep);
            if !plan.copy_now {
                show_shared_text_toast(hwnd, &from, text);
            } else {
                clipboard_delivery::text(
                    hwnd,
                    st,
                    from,
                    text,
                    false,
                    clipboard_delivery::Source::Shared,
                );
            }
        }
        UiEvent::RemoteClipboard {
            peer_id,
            pulled,
            from,
            text,
            sensitive,
        } => {
            clipboard_delivery::text(
                hwnd,
                st,
                from,
                text,
                sensitive,
                clipboard_delivery::Source::Sync {
                    peer: peer_id,
                    pulled,
                },
            );
        }
        UiEvent::RemoteImage { peer_id, from, png } => {
            clipboard_delivery::image(hwnd, st, peer_id, from, png)
        }
        UiEvent::ControlReady { name, sender } => {
            // Locked while the phone was answering: the sender drops, which ends the session.
            // On its own line: the lock must be free again before `balloon` below takes it.
            let locked = notify_ui().locked;
            if let Some(why) = control_refusal(locked) {
                st.log.line("CONTROL not started: this PC is locked");
                crate::status::show(why, 4);
            } else if crate::control::start(hwnd, sender) {
                // SAFETY: timer on our own window; checks the session is alive.
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(hwnd),
                        TIMER_CONTROL,
                        1000,
                        None,
                    )
                };
                crate::status::show(
                    &format!("You're now controlling {name}. Ctrl+Alt+P returns to this PC"),
                    6,
                );
                balloon(
                    hwnd,
                    &format!("Controlling {name}"),
                    "Your mouse and keyboard now drive the phone. Press Ctrl+Alt+P to return.",
                );
            } else {
                st.log.line(crate::control::start_failed_line());
                crate::status::show("Couldn't take over this PC's mouse and keyboard", 6);
                // The session ends (sender dropped) and the phone hides its cursor.
                balloon(
                    hwnd,
                    "Relay",
                    "Couldn't take over this PC's mouse and keyboard. Try again.",
                );
            }
        }
        UiEvent::Link { from, url } => {
            note_activity(&format!("Received a link from {from}"), None);
            let (show, switch_on) = st
                .settings
                .lock()
                .map(|s| (s.toast_show_text, s.open_links_now))
                .unwrap_or((false, false));
            // The one place a received link can reach the browser by itself; every rule is in `link_open`.
            let cx = crate::link_open::Context {
                switch_on,
                locked: notify_ui().locked
                    || crate::link_open::locked_from_flags(session_lock_flags()),
                idle: idle_time(),
                now_ms: tick_ms(),
            };
            match LINK_GATE
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .decide(cx, &url)
            {
                crate::link_open::LinkAction::Open(u) => {
                    st.log
                        .line(&format!("LINK opened from \"{from}\" (switch on)"));
                    open_link(&u);
                    balloon_with(
                        hwnd,
                        &format!("Opened a link from {from}"),
                        "In your browser",
                        Some(ClickTarget::Link(url)),
                        None,
                    );
                }
                crate::link_open::LinkAction::Toast => {
                    let body = crate::shared_text::link_toast_body(show, &url);
                    let opens = Some(ClickTarget::Link(url));
                    balloon_with(hwnd, &format!("Link from {from}"), &body, opens, None);
                }
            }
        }
        UiEvent::FileReceived {
            from,
            path,
            size,
            set,
        } => {
            let file = || path.file_name().map(|n| n.to_string_lossy().into_owned());
            let name = set
                .as_ref()
                .map(|s| s.0.clone())
                .or_else(file)
                .unwrap_or_default();
            note_activity(&format!("Received {name}"), Some(&name));
            // Files from one phone that arrive together are one announcement with their count (ruling R10.3).
            let folder = set
                .as_ref()
                .map(|s| s.1.as_path())
                .or_else(|| path.parent())
                .map(|d| d.display().to_string())
                .unwrap_or_default();
            let a = RECEIVED.lock().unwrap_or_else(|p| p.into_inner()).add(
                &from,
                &name,
                size,
                &folder,
                now_ms().max(0) as u64,
            );
            let announce = st
                .settings
                .lock()
                .map(|s| s.announce_received)
                .unwrap_or(true);
            // The count only: the file's name is already in the FILE line.
            st.log.line(&format!(
                "RECEIVED announcement count={} shown={announce}",
                a.count
            ));
            if announce {
                // A later file of the batch replaces the toast of the one before instead of stacking another.
                let mut toasts = BATCH_TOASTS.lock().unwrap_or_else(|p| p.into_inner());
                let before = toasts.remove(&from).filter(|_| a.count > 1);
                let opens = Some(ClickTarget::File(path));
                let tag = balloon_with(hwnd, &a.title, &a.text, opens, before);
                toasts.insert(from, tag);
            }
        }
        UiEvent::AskControl {
            from,
            peer_id,
            reply,
        } => {
            let settings = st.settings.clone();
            ask_consent(
                st,
                Dialog::consent(
                    format!("Allow {from} to control this PC?"),
                    "It will be able to use this PC's mouse and keyboard. \"Always allow\" stops asking for this phone; Relay settings can take it back.".into(),
                    "Allow once",
                    "Always allow",
                    "Deny",
                ),
                (crate::unlock::Guarded::AllowControl, "Allow PC control"),
                crate::core::OfferReply::new(reply),
                move || crate::core::remember_always(&settings, &peer_id, true),
                Some(format!("INPUT question for \"{from}\"")),
            );
        }
        UiEvent::IncomingOffer {
            from,
            name,
            peer_id,
            can_always,
            size,
            folder,
            reply,
        } => {
            let heading = format!("{from} wants to send a file");
            let body = format!(
                "{name} ({})\n\nSave it to {}?",
                crate::transfers::fmt_bytes(size),
                folder.display()
            );
            let d = if can_always {
                Dialog::consent(
                    heading,
                    format!(
                        "{body}\n\n\"Always accept\" saves this phone's ordinary files without asking; programs and shortcuts still ask."
                    ),
                    "Accept",
                    "Always accept from this phone",
                    "Decline",
                )
            } else {
                Dialog::question(heading, body, "Accept", "Decline")
            };
            let (settings, log) = (st.settings.clone(), st.log.clone());
            ask_consent(
                st,
                d,
                (crate::unlock::Guarded::AllowFile, "Save the incoming file"),
                reply,
                move || {
                    log.line("FILE always-accept stored for one phone");
                    crate::core::remember_auto_accept(&settings, &peer_id);
                },
                None,
            );
        }
        // Nothing to do here: the settings window is rebuilt after every event batch.
        // A phone's link or contact changed: what is drawn from it follows.
        UiEvent::PeersChecked => {
            sync_away_timer(hwnd, st);
            show_face(hwnd, st);
            refresh_flyout(st);
        }
        UiEvent::Pill(text, secs) => crate::status::show(&text, secs),
        UiEvent::TextNotSent(text) => crate::main_window::restore_draft(&text),
        UiEvent::Renamed(old, new) => {
            // Two phones under the old name cannot be told apart in history: leave it.
            let shared = st
                .peers
                .lock()
                .is_ok_and(|g| g.iter().any(|(_, n)| *n == old));
            if !shared {
                crate::timeline::with(|t| t.relabel(&old, &new));
                wake_timeline();
            }
        }
        // The menu, Home and the flyout read the state when they draw.
        UiEvent::PhoneAsks(cmd) => {
            let _ = st.cmds.send(cmd);
        }
        UiEvent::AudioChanged => {
            show_face(hwnd, st);
            refresh_flyout(st);
        }
        UiEvent::AudioAsking(text) => crate::status::show(&text, 40),
        UiEvent::AudioAskEnded => crate::status::close_if_asking(),
        UiEvent::AskAudioShare {
            from,
            peer_id,
            reply,
        } => {
            let (title, body, once, always, no) = crate::audio_state::confirm_text(&from);
            let settings = st.settings.clone();
            ask_consent(
                st,
                Dialog::consent(title, body, once, always, no),
                (crate::unlock::Guarded::AllowAudio, "Allow audio sharing"),
                reply,
                move || crate::core::remember_always(&settings, &peer_id, false),
                Some(format!("AUDIO question for \"{from}\"")),
            );
        }
        UiEvent::Info(msg) => {
            if msg.starts_with("Sent ") {
                note_activity(&msg, sent_file(&msg));
            }
            // Answers to the user's own actions: shown in the pill (Do Not
            // Disturb hides balloons), and as a balloon for the history.
            let secs = if msg.starts_with("Asking ") || msg.starts_with("Connecting ") {
                35
            } else {
                6
            };
            crate::status::show(&msg, secs);
            // The pill above is this message already, for its own time.
            if own_surface() != Surface::Pill {
                balloon(hwnd, "Relay", &msg)
            }
        }
        UiEvent::Notify {
            peer,
            from,
            n,
            logo,
            picture,
        } => show_phone_notification(hwnd, st, peer, &from, *n, logo, picture, false),
        UiEvent::NotifyRemoved { peer, key } => {
            take_away(|m| m.remove_key(&peer, &key).into_iter().collect());
        }
        UiEvent::NotifySync { peer, keys } => take_away(|m| {
            if keys.is_empty() {
                m.remove_peer(&peer)
            } else {
                m.retain_live(&peer, &keys)
            }
        }),
        UiEvent::ScreenShown => crate::status::close_if_asking(),
        UiEvent::ScreenPinned(p) => {
            let _ = st.settings.lock().map(|mut s| s.screen_pinned = p);
            save_settings(st);
        }
        UiEvent::ScreenDim(d) => {
            let _ = st.settings.lock().map(|mut s| s.screen_dim = d);
            save_settings(st);
        }
        UiEvent::ScreenTouch(t) => {
            let _ = st.settings.lock().map(|mut s| s.screen_touch = t);
            save_settings(st);
        }
        UiEvent::ScreenFiles(files) => {
            drop_files(TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed), files);
        }
        UiEvent::NotifyActionFailed { reason, reply } => {
            crate::status::show(&reason, 6);
            let text = match reply {
                Some(r) => format!("{reason}\nYour reply: {r}"),
                None => reason,
            };
            balloon(hwnd, "Relay", &text);
        }
    }
}

/// Drops the picked toasts from the list and takes them out of Windows, with their pictures. The lock is released
/// before Windows is called: COM may dispatch our timers while it waits.
fn take_away(pick: impl FnOnce(&mut crate::notify::Mirror) -> Vec<String>) {
    let gone: Vec<_> = {
        let mut ns = notify_ui();
        pick(&mut ns.mirror)
            .into_iter()
            .filter_map(|tag| {
                ns.hidden.remove(&tag);
                ns.meta
                    .remove(&tag)
                    .map(|(group, _, picture)| (tag, group, picture))
            })
            .collect()
    };
    for (tag, group, picture) in gone {
        crate::toast::remove(&tag, &group);
        if let Some(p) = picture {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Asks whether a phone may do something. The yes passes Windows Hello (while that gate is on), the question closes
/// when the request ends, and `always` keeps the standing grant. `asked` names the question in the log.
fn ask_consent(
    st: &State,
    d: Dialog,
    (area, hello): (crate::unlock::Guarded, &'static str),
    reply: crate::core::OfferReply,
    always: impl FnOnce() + Send + 'static,
    asked: Option<String>,
) {
    let (alive, log) = (reply.clone(), st.log.clone());
    crate::dialog_window::ask_guarded(
        d,
        crate::unlock::gate(area, st.settings.clone(), hello),
        move || alive.alive(),
        move |a| {
            if let Some(q) = asked {
                log.line(&format!("{q} answered {a:?}"));
            }
            if !answer_consent(&reply, a, always) && a.is_yes() {
                pill("That request expired. Try again from the phone", 8);
            }
        },
    );
}

/// Hands a consent answer to the request waiting for it, and stores the standing grant ("Always") only if that
/// request still waited: an open dialog or Windows Hello can outlast it. False: the request had ended.
fn answer_consent(
    reply: &crate::core::OfferReply,
    a: crate::dialog_window::Answer,
    store: impl FnOnce(),
) -> bool {
    let waited = reply.answer(a.is_yes());
    if waited && a == crate::dialog_window::Answer::Always {
        store();
    }
    waited
}

fn tell_power() {
    let (battery, charging) = crate::netpath::battery();
    crate::core::set_power(battery, charging);
    if let Some(st) = STATE.get() {
        let _ = st.cmds.send(Cmd::TellPhones);
    }
}

/// A one-time code's time ran out while the PC was locked: clear it at the unlock.
static OTP_AFTER_UNLOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Clears a copied one-time code while it is still on the clipboard. One that can't be read or cleared stays
/// pending and is tried again.
fn clear_otp(hwnd: HWND) {
    use crate::notify::Otp;
    let Some((seq, code)) = notify_ui().otp_pending.take() else {
        return;
    };
    let read = clipboard::get_text_marked(Some(hwnd));
    let now = match &read {
        Ok((ClipText::Text(t), _)) => Ok(Some(t.as_str())),
        Ok(_) => Ok(None),
        Err(_) => Err(()),
    };
    let again = match crate::notify::otp_step(seq, clipboard_seq(), now, &code) {
        Otp::Drop => false,
        Otp::Retry => true,
        Otp::Clear => {
            let cleared = clipboard::clear(Some(hwnd)).is_ok();
            if cleared {
                OWN_SEQ.store(clipboard_seq(), std::sync::atomic::Ordering::Relaxed);
            }
            !cleared
        }
    };
    if again {
        let locked = {
            let mut ns = notify_ui();
            ns.otp_pending = Some((seq, code));
            ns.locked
        };
        match crate::notify::otp_wait(locked) {
            crate::notify::OtpWait::Timer => arm_timer(hwnd, TIMER_OTP, 5000),
            crate::notify::OtpWait::Unlock => {
                OTP_AFTER_UNLOCK.store(true, std::sync::atomic::Ordering::Relaxed)
            }
        }
    }
}

/// How long since the last key or mouse input in this session (it reports that input happened, never which).
fn idle_time() -> Option<std::time::Duration> {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid LASTINPUTINFO with its size set.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return None;
    }
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount64() } as u32;
    Some(std::time::Duration::from_millis(u64::from(
        now.wrapping_sub(info.dwTime),
    )))
}

fn arm_timer(hwnd: HWND, id: usize, ms: u32) {
    // SAFETY: timer on our own window.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(hwnd), id, ms, None);
    }
}

/// The timeline timer has work: a write is owed, or a window shows times
/// and states that change without a message.
fn timeline_timer_needed(wants_flush: bool, main_open: bool, flyout_open: bool) -> bool {
    wants_flush || main_open || flyout_open
}

/// Arms the timeline timer unless it runs already (UI thread).
fn arm_timeline(hwnd: HWND) {
    use std::sync::atomic::Ordering;
    if !TIMELINE_ARMED.swap(true, Ordering::SeqCst) {
        arm_timer(hwnd, TIMER_TIMELINE, 1000);
    }
}

/// A timeline entry was added (any thread): make sure it gets written.
pub fn wake_timeline() {
    use std::sync::atomic::Ordering;
    let raw = TRAY_HWND.load(Ordering::Relaxed);
    if raw != 0 && !TIMELINE_ARMED.load(Ordering::SeqCst) {
        // SAFETY: posting to our own tray window from any thread.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(raw as *mut _)),
                WM_TIMELINE_WAKE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// Hands unused pages back to Windows (after the device is released).
fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: (-1, -1) on our own process only trims; it sets no limits.
    let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Runs the 250 ms "came back to the PC" timer only while it can do something (clipboard sharing on, not paused); a
/// sleeping idle PC otherwise woke about 345,600 times a day for nothing. Called at start and whenever either changes.
fn sync_away_timer(hwnd: HWND, st: &State) {
    let (sharing, paused) = st
        .settings
        .lock()
        .map(|s| (s.universal_clipboard, s.paused))
        .unwrap_or((false, false));
    if crate::clip_auto::away_timer_wanted(sharing, paused) && a_phone_to_ask(st) {
        arm_timer(hwnd, TIMER_AWAY, 250);
    } else {
        kill_timer(hwnd, TIMER_AWAY);
    }
}

/// The chosen phone may share the clipboard and is connected, or was lately.
fn a_phone_to_ask(st: &State) -> bool {
    let saved = st
        .settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let Some((id, _)) = st
        .peers
        .lock()
        .ok()
        .and_then(|g| crate::pages::home::shown_phone(&g, &saved))
    else {
        return false;
    };
    let connected = crate::core::link_of(&id)
        .is_some_and(|l| l.link == pb_transport::presence::Link::Connected);
    let seen_ago = if connected {
        Some(0)
    } else {
        crate::core::contact(&id)
            .last_seen
            .map(|at| crate::timeline::now_unix().saturating_sub(at) * 1000)
    };
    crate::clip_auto::phone_to_ask(
        crate::core::perms_of(&st.settings, &id.to_string()).clipboard,
        seen_ago,
    )
}

fn kill_timer(hwnd: HWND, id: usize) {
    // SAFETY: timer on our own window.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), id) };
}

/// Copy a one-time code, kept out of clipboard history; cleared after 60 s
/// if nothing else was copied meanwhile.
/// Texts shared from the phone, waiting for their toast's Copy button.
static SHARED_TEXTS: Mutex<crate::shared_text::Pending> =
    Mutex::new(crate::shared_text::Pending::new());

/// A toast with Copy for text shared from the phone. The text itself stays
/// in memory: toasts are kept in Windows' notification history.
fn show_shared_text_toast(hwnd: HWND, from: &str, text: String) {
    use crate::toast_xml::{args, ToastArgs, ToastSpec};
    let title = crate::shared_text::title(from);
    let tag = SHARED_TEXTS
        .lock()
        .map(|mut p| p.insert(text))
        .unwrap_or_default();
    if !tag.is_empty() && crate::toast::enabled() {
        let copy = args(&ToastArgs::CopyText { tag: tag.clone() });
        let spec = ToastSpec {
            group: "pb".into(),
            title: title.clone(),
            lines: vec![crate::shared_text::body(false).into()],
            when_ms: now_ms(),
            launch: copy.clone(),
            buttons: vec![("Copy".into(), copy)],
            tag: crate::shared_text::toast_tag(&tag),
            popup: true,
            ..Default::default()
        };
        if crate::toast::show(&spec).is_ok() {
            return;
        }
    }
    // A balloon has no button: without toasts the text can't be offered.
    balloon(
        hwnd,
        &title,
        "Turn on notifications for Relay in Windows to copy shared text",
    );
}

/// The toast's Copy: the text once, kept out of history unless allowed.
fn copy_shared_text(hwnd: HWND, st: &State, tag: &str) {
    let Some(text) = SHARED_TEXTS.lock().ok().and_then(|mut p| p.take(tag)) else {
        return;
    };
    let keep = st
        .settings
        .lock()
        .map(|s| s.keep_in_history)
        .unwrap_or(false);
    let plan = crate::shared_text::plan(false, keep);
    match set_clipboard_own(hwnd, &text, plan.exclude_from_history) {
        Ok(()) => st.log.line("SHARED text written to this PC's clipboard"),
        Err(e) => {
            st.log.line(&format!("SHARED text write failed: {e}"));
            balloon(hwnd, "Relay", &format!("Couldn't set clipboard: {e}"));
        }
    }
}

fn copy_otp(hwnd: HWND, code: &str) {
    if code.is_empty() {
        return;
    }
    if set_clipboard_own(hwnd, code, true).is_ok() {
        notify_ui().otp_pending = Some((clipboard_seq(), code.to_owned()));
        // A new code has its own 60 s: an unlock must not clear it early.
        OTP_AFTER_UNLOCK.store(false, std::sync::atomic::Ordering::Relaxed);
        arm_timer(hwnd, TIMER_OTP, 60_000);
    }
}

/// Rebuild the list of phone toasts from the notification centre (after a
/// restart), so their buttons work and the phone's sync can remove them.
fn restore_from_history() -> (usize, usize) {
    use crate::{notify::Entry, toast_xml::parse_ctx};
    let history = crate::toast::history();
    let mut ns = notify_ui();
    let mut restored = 0;
    for (tag, group, launch, expires) in &history {
        let (tag, group) = (tag.clone(), group.clone());
        if tag.starts_with("pb-") {
            continue;
        }
        let Some(ctx) = parse_ctx(launch) else {
            continue;
        };
        let Ok(peer) = pb_identity::PeerId::from_hex(&ctx.peer) else {
            continue;
        };
        ns.mirror.restore(
            tag.clone(),
            Entry {
                peer,
                key: ctx.key,
                package: ctx.package,
                // Never in the toast: the phone's re-send brings it back.
                otp: String::new(),
            },
            // Windows' own expiry for it, as a deadline on our clock.
            expires.map(|at| {
                std::time::Instant::now()
                    + at.duration_since(std::time::SystemTime::now())
                        .unwrap_or_default()
            }),
        );
        ns.meta.insert(tag, (group, ctx.reply, None));
        restored += 1;
    }
    (restored, history.len())
}

#[allow(clippy::too_many_arguments)]
fn show_phone_notification(
    hwnd: HWND,
    st: &State,
    peer: pb_identity::PeerId,
    from: &str,
    n: pb_protocol::control::Notification,
    logo: Option<std::path::PathBuf>,
    picture: Option<std::path::PathBuf>,
    refresh: bool,
) {
    use crate::notify::{present, Ctx, Entry};
    let app = if n.app_name.is_empty() {
        n.package.clone()
    } else {
        n.app_name.clone()
    };
    // Remember the app for the per-app switches in Settings.
    let new_app = st
        .settings
        .lock()
        .map(|mut s| {
            let on = s.notify_enabled;
            crate::notify::remember_app(&mut s.notify_apps, on, &n.package, &app)
        })
        .unwrap_or(false);
    if new_app {
        save_settings(st);
    }
    let settings = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let (locked, toasts_ok) = {
        let ns = notify_ui();
        (ns.locked, ns.toasts_ok)
    };
    let ctx = Ctx {
        locked,
        mirroring_focused: crate::screen_window::is_focused(),
    };
    let Some(p) = present(&n, &settings, &ctx) else {
        return;
    };
    if !toasts_ok {
        // No toasts on this PC: a balloon, and nothing to keep in step.
        if p.popup {
            shell_balloon(hwnd, &p.title, &p.lines.join("\n"));
        }
        return;
    }
    let tag = crate::notify::tag(&peer, &n.key);
    let group = crate::notify::group(&peer, &n);
    remember_full(&tag, &p.title, &p.lines);
    let reply_index = crate::notify::reply_index(&n);
    let spec = crate::notify::toast(&n, &p, &peer, &app, logo.clone(), picture.clone(), refresh);
    // An update, a quiet re-send (the sync at start) or a refresh at unlock
    // of a toast already shown is not a new Timeline event. Checked before
    // the mirror takes this one.
    let is_new = crate::notify::is_new_event(&notify_ui().mirror, &tag, refresh);
    // Windows does not show it at all (turned off for Phone Bridge): do not
    // keep it in step, so its absence is never taken for a clear.
    let shown = crate::toast::enabled() && crate::toast::show(&spec).is_ok();
    if shown {
        // App name only.
        let phone = crate::core::shown_name(crate::timeline::notification_peer(from));
        // Read before this run records anything for the phone: the later ones of the same sync must not count.
        let before = *notify_ui()
            .history_before
            .entry(phone.clone())
            .or_insert_with(|| {
                let mut at = None;
                crate::timeline::with(|t| at = t.newest_notification(&phone));
                at
            });
        if is_new && !crate::notify::from_before(n.when_ms, before) {
            crate::core::record(
                &st.settings,
                &peer,
                crate::timeline::notification_entry(crate::timeline::notification_peer(from), &app),
            );
        }
        let old_picture = {
            let mut ns = notify_ui();
            if crate::notify::hidden_now(&p) {
                ns.hidden.insert(
                    tag.clone(),
                    (peer, Box::new(n.clone()), logo.clone(), picture.clone()),
                );
            } else {
                ns.hidden.remove(&tag);
            }
            ns.mirror.insert(
                tag.clone(),
                Entry {
                    peer,
                    key: n.key.clone(),
                    package: n.package.clone(),
                    otp: n.otp.clone(),
                },
            );
            // Windows removes the toast by itself at its expiry: that is not the person clearing it (audit b1).
            // A mirrored toast always has an expiry: Relay's own-toast setting does not touch it.
            if let Some(secs) = crate::toast_xml::expiry_secs(&spec, None) {
                ns.mirror.set_expiry(
                    &tag,
                    std::time::Instant::now() + std::time::Duration::from_secs(secs),
                );
            }
            // Home presents it again under the settings of the moment; it
            // needs the text only, not the picture bytes.
            ns.mirror.set_note(
                &tag,
                pb_protocol::control::Notification {
                    picture: Vec::new(),
                    ..n.clone()
                },
            );
            ns.meta
                .insert(tag, (group, reply_index, picture.clone()))
                .and_then(|(_, _, old)| old)
        };
        if let Some(old) = old_picture.filter(|o| Some(o) != picture.as_ref()) {
            let _ = std::fs::remove_file(old);
        }
        if settings.notify_clear_on_phone {
            arm_timer(hwnd, TIMER_NOTIFY, 5000);
        }
    } else {
        st.log.line(&format!(
            "NOTIFY toast not shown key={}",
            pb_transport::notify::key_hash(&n.key)
        ));
        if let Some(p) = picture {
            let _ = std::fs::remove_file(p);
        }
    }
    // A quiet copy (re-send, sync at start) is old news: never auto-copy it.
    if settings.notify_otp_autocopy && !locked && !refresh && !n.quiet && !n.otp.is_empty() {
        copy_otp(hwnd, &n.otp);
    }
}

/// At unlock: show in full the toasts that arrived while the PC was locked.
fn refresh_hidden(hwnd: HWND, st: &State) {
    let list: Vec<HiddenToast> = notify_ui().hidden.drain().map(|(_, h)| h).collect();
    for (peer, n, logo, picture) in list {
        // A refresh records nothing, so it needs no device name.
        show_phone_notification(hwnd, st, peer, "", *n, logo, picture, true);
    }
}

/// A click, button, reply or dismissal on one of our toasts.
fn on_toast(hwnd: HWND, st: &State, ev: ToastEvent) {
    use crate::{
        notify::{click, Click, Entry},
        toast_xml::{parse_args, parse_ctx, ToastArgs},
    };
    use pb_protocol::control::NotifyActionKind as K;
    let settings = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let paired = |p: &pb_identity::PeerId| {
        st.peers
            .lock()
            .map(|g| g.iter().any(|(id, _)| id == p))
            .unwrap_or(false)
    };
    match ev {
        ToastEvent::Activated(raw, reply) => {
            let Some(a) = parse_args(&raw) else { return };
            let tag = a.tag().to_owned();
            if matches!(a, ToastArgs::CopyText { .. }) {
                copy_shared_text(hwnd, st, &tag);
                return;
            }
            if matches!(a, ToastArgs::Full { .. }) {
                // Its whole text in a window; Home only when it was not kept (a restart).
                if !show_full_text(&tag) {
                    crate::main_window::open(crate::main_window::Page::Home);
                }
                return;
            }
            if tag.starts_with("pb-") {
                // Phone Bridge's own message: like a balloon click (the link or file it is about), and a long one
                // that is about neither opens in full.
                if !open_click_target(&tag) {
                    show_full_text(&tag);
                }
                return;
            }
            // Which phone and notification: from the list, or (after a
            // restart, before the phone synced) from the toast itself.
            let ctx = parse_ctx(&raw);
            let (entry, reply_index) = {
                let mut ns = notify_ui();
                // Windows removed the clicked toast: not a clear.
                ns.mirror.unsee(&tag);
                let known = ns.mirror.get(&tag).cloned();
                let reply_index = ns.meta.get(&tag).and_then(|m| m.1);
                (known, reply_index.or(ctx.as_ref().and_then(|c| c.reply)))
            };
            let entry = entry.or_else(|| {
                let c = ctx?;
                Some(Entry {
                    peer: pb_identity::PeerId::from_hex(&c.peer).ok()?,
                    key: c.key,
                    package: c.package,
                    otp: String::new(),
                })
            });
            // Unknown, or the phone was removed: nothing to do.
            let Some(e) = entry.filter(|e| paired(&e.peer)) else {
                return;
            };
            match click(&a, &e, reply_index, reply, settings.notify_open_on_phone) {
                Click::Nothing => {}
                Click::Send(kind, index, text) => {
                    let _ = st.cmds.send(Cmd::NotifyAction {
                        peer: e.peer,
                        key: e.key,
                        kind,
                        index,
                        text,
                    });
                }
                Click::CodeGone => {
                    crate::status::show("Relay no longer has that code. Read it on the phone", 6)
                }
                Click::CopyCode => copy_otp(hwnd, &e.otp),
                Click::Mute => {
                    let _ = st.settings.lock().map(|mut s| {
                        match s.notify_apps.iter_mut().find(|(p, _, _)| *p == e.package) {
                            Some(app) => app.2 = true,
                            None => {
                                s.notify_apps
                                    .push((e.package.clone(), e.package.clone(), true))
                            }
                        }
                    });
                    save_settings(st);
                    take_away(|m| m.remove_package(&e.package));
                }
            }
        }
        ToastEvent::Dismissed(tag) => {
            if tag.starts_with("pb-") {
                return;
            }
            let entry = {
                let mut ns = notify_ui();
                let e = ns.mirror.get(&tag).cloned();
                if let Some(e) = &e {
                    ns.mirror.remove_key(&e.peer, &e.key);
                    ns.hidden.remove(&tag);
                    if let Some((_, _, Some(p))) = ns.meta.remove(&tag) {
                        let _ = std::fs::remove_file(p);
                    }
                }
                e
            };
            if let (Some(e), true) = (entry, settings.notify_clear_on_phone) {
                let _ = st.cmds.send(Cmd::NotifyAction {
                    peer: e.peer,
                    key: e.key,
                    kind: K::Dismiss,
                    index: 0,
                    text: String::new(),
                });
            }
        }
    }
}

/// Toasts the user cleared from the notification centre: clear them on the
/// phone too (when that setting is on).
fn check_cleared(hwnd: HWND, st: &State) {
    let clear = st
        .settings
        .lock()
        .map(|s| s.notify_clear_on_phone)
        .unwrap_or(false);
    if !notify_ui().mirror.watching() || !clear {
        kill_timer(hwnd, TIMER_NOTIFY);
        return;
    }
    // Read outside the lock (a WinRT call).
    let Ok(history) = crate::toast::history_tags() else {
        return;
    };
    let gone = {
        let mut ns = notify_ui();
        let gone = ns.mirror.vanished(&history);
        for e in &gone {
            let tag = crate::notify::tag(&e.peer, &e.key);
            ns.hidden.remove(&tag);
            if let Some((_, _, Some(p))) = ns.meta.remove(&tag) {
                let _ = std::fs::remove_file(p);
            }
        }
        gone
    };
    for e in gone {
        st.log.line(&crate::notify::cleared_log_line(&e.key));
        let _ = st.cmds.send(Cmd::NotifyAction {
            peer: e.peer,
            key: e.key,
            kind: pb_protocol::control::NotifyActionKind::Dismiss,
            index: 0,
            text: String::new(),
        });
    }
}

/// `via`: what asked (the hotkey, or the Control command), for the log.
fn toggle_control(hwnd: HWND, st: &State, via: &str) {
    if crate::control::is_active() {
        end_control(hwnd, "Back to this PC", via);
        return;
    }
    let locked = notify_ui().locked;
    if let Some(why) = control_refusal(locked) {
        st.log.line("CONTROL refused: this PC is locked");
        crate::status::show(why, 4);
    } else {
        st.log.line(&format!("CONTROL asked for by {via}"));
        let _ = st.cmds.send(Cmd::ControlPhone);
    }
}

/// `via`: which path ended it (three of them tell the person "Back to this PC").
fn end_control(hwnd: HWND, why: &str, via: &str) {
    if let Some(st) = STATE.get() {
        st.log.line(&crate::control::end_line(why, via));
    }
    // Control ran until now (every caller ends a session that was set up):
    // that was contact with the phone, whether or not Home is open.
    if let Some(id) = crate::core::session_phone(crate::core::CONTROL_PHONE) {
        crate::core::touch(&id);
    }
    crate::control::stop();
    // SAFETY: timer on our own window.
    let _ =
        unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_CONTROL) };
    crate::status::show(why, 4);
    balloon(hwnd, "Relay", why);
    session_changed();
}

/// The menu entry and the Home tile: start when idle, otherwise stop or
/// cancel the question.
fn toggle_audio(st: &State, d: crate::audio_state::Dir) {
    let cmd = if crate::audio::phase(d) == crate::audio_state::Phase::Idle {
        Cmd::StartAudio(d, None)
    } else {
        Cmd::StopAudio(d)
    };
    let _ = st.cmds.send(cmd);
}

fn show_menu(hwnd: HWND) {
    use crate::menu_model::{build, Camera, Ids, Inputs};
    let Some(st) = STATE.get() else { return };
    // Read fresh every time: the rows show the real settings and sessions.
    let settings = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let has_peer = st.peers.lock().map(|g| !g.is_empty()).unwrap_or(false);
    let camera = if crate::camera::pending() {
        Camera::Pending
    } else if crate::camera::is_running() {
        Camera::Running
    } else {
        Camera::Idle
    };
    let items = build(
        &Inputs {
            settings: &settings,
            has_peer,
            // The same answer as Home's row, so the entry never promises a reason Home has not got.
            offline: st
                .peers
                .lock()
                .ok()
                .and_then(|g| crate::pages::home::shown_phone(&g, &settings.default_device))
                .is_some_and(|p| {
                    let id = p.0;
                    why_not(&phone_in(p), &id, settings.paused).is_some()
                }),
            screen_open: crate::screen_window::is_open(),
            control_on: crate::control::is_active(),
            camera,
            audio: [
                crate::audio::phase(crate::audio_state::Dir::PhoneToPc),
                crate::audio::phase(crate::audio_state::Dir::PcToPhone),
            ],
            hidden_transfers: crate::transfer_window::hidden_running(),
            clipboard: &clipboard_reach(st),
        },
        &Ids {
            open: ID_OPEN_MAIN,
            send_files: ID_SEND_FILES,
            send_clipboard: ID_SEND_CLIPBOARD,
            pair: ID_PAIR,
            open_folder: ID_OPEN_FOLDER,
            screen: ID_SCREEN,
            camera: ID_CAMERA,
            control_stop: ID_CONTROL_STOP,
            settings: ID_SETTINGS,
            quit: ID_QUIT,
        },
    );
    crate::menu::show(hwnd, items);
}

/// Pause or resume Relay: saved, logged, and what is open is closed.
/// "Disconnect everything": every "always allow" goes off, then Relay pauses (which closes every session,
/// transfer, share and audio stream). It stays paused until the person resumes it.
fn disconnect_everything(hwnd: HWND, st: &State) {
    let changed = st
        .settings
        .lock()
        .map(|mut s| crate::settings::always_allow_off(&mut s))
        .unwrap_or(false);
    // Every phone's own "always" goes too, not only the global switches.
    let ids = paired_ids(st);
    crate::core::update_devices(|d| d.always_allow_off());
    crate::core::sync_mirror(&st.settings);
    if changed || !ids.is_empty() {
        save_settings(st);
    }
    st.log
        .line("DISCONNECT everything: always-allow off, Relay paused");
    set_paused(hwnd, st, true);
}

fn set_paused(hwnd: HWND, st: &State, on: bool) {
    set_paused_until(hwnd, st, on, 0);
}

/// Pause (or resume) Relay. `until` is when a timed pause ends in Unix seconds, 0 for a pause with no end;
/// a resume always clears it.
fn set_paused_until(hwnd: HWND, st: &State, on: bool, until: u64) {
    // Pausing ends any request still asking the phone: its "Asking…" pill goes too (audit, Part 8).
    if on {
        crate::status::close_if_asking();
    }
    let was = st
        .settings
        .lock()
        .map(|mut s| {
            s.pause_until = if on { until } else { 0 };
            std::mem::replace(&mut s.paused, on)
        })
        .unwrap_or(false);
    save_settings(st);
    sync_away_timer(hwnd, st);
    sync_pause_timer(hwnd, st);
    let Some(t) = crate::pause::transition(was, on) else {
        return;
    };
    crate::applog::emit(crate::applog::pause(on));
    if t == crate::pause::Transition::Paused {
        st.log.line("PAUSE Relay paused: sessions closed");
        // The setting is already on, so nothing new slips in while closing. The transport is told first.
        let _ = st.cmds.send(crate::core::Cmd::Away(Some(b"paused")));
        crate::core::pause_now();
        if crate::control::is_active() {
            end_control(hwnd, "Relay is paused", "Pause");
        }
        crate::screen_window::close();
        crate::camera_window::close();
        // Tearing the virtual camera down waits on the Frame Server: not on this thread.
        std::thread::spawn(crate::camera::stop);
        crate::audio::stop_all();
        // A pairing code on screen would be refused by the core: take it down.
        let _ = st.cmds.send(crate::core::Cmd::CancelPair);
        crate::qr_window::close();
    } else {
        st.log.line("PAUSE Relay resumed");
        let _ = st.cmds.send(crate::core::Cmd::Away(None));
    }
    show_face(hwnd, st);
    // The main window and an open flyout show it now.
    refresh_flyout(st);
    post_settings_action(hwnd.0 as isize);
}

/// How often a timed pause is checked against the clock. A 30 s tick (not one timer for the whole hour) so a
/// sleep, a clock change or a restart cannot leave Relay paused past its end.
const PAUSE_CHECK_MS: u32 = 30_000;

/// The pause timer runs only while a timed pause is waiting; an ended one resumes Relay now.
fn sync_pause_timer(hwnd: HWND, st: &State) {
    use crate::pause::{pending, sane_until, Pending};
    let now = crate::timeline::now_unix();
    let mut moved = false;
    let (paused, until) = st
        .settings
        .lock()
        .map(|mut s| {
            // The clock was set back since the pause began: it still ends an hour from now at most.
            let sane = sane_until(s.pause_until, now);
            moved = sane != s.pause_until;
            s.pause_until = sane;
            (s.paused, sane)
        })
        .unwrap_or((false, 0));
    if moved {
        save_settings(st);
    }
    match pending(paused, until, now) {
        Pending::Nothing => kill_timer(hwnd, TIMER_PAUSE),
        Pending::After(_) => arm_timer(hwnd, TIMER_PAUSE, PAUSE_CHECK_MS),
        Pending::Over => {
            kill_timer(hwnd, TIMER_PAUSE);
            st.log.line("PAUSE the hour is over: resuming");
            set_paused(hwnd, st, false);
        }
    }
}

/// "Pause for an hour".
fn pause_for_an_hour(hwnd: HWND, st: &State) {
    let until = crate::pause::pause_until(crate::timeline::now_unix());
    set_paused_until(hwnd, st, true, until);
}

/// What the Settings page shows that costs a look at the disk or the registry.
#[derive(Clone)]
struct SettingsFacts {
    sendto: bool,
    startup: bool,
    log_bytes: u64,
}

static SETTINGS_FACTS: crate::stale::Stale<SettingsFacts> = crate::stale::Stale::new();
static CAMERA_FACTS: crate::stale::Stale<(bool, bool, crate::camera_status::Access)> =
    crate::stale::Stale::new();
/// The page is rebuilt every second while it shows.
const FACTS_AGE: std::time::Duration = std::time::Duration::from_secs(5);

fn read_settings_facts() -> SettingsFacts {
    SettingsFacts {
        sendto: sendto_enabled(),
        startup: startup_enabled(),
        log_bytes: crate::applog::size_bytes(),
    }
}

/// Installed, an update waiting, and Windows' camera switch.
fn read_camera_facts() -> (bool, bool, crate::camera_status::Access) {
    let installed = crate::camera_register::is_registered();
    (
        installed,
        installed && crate::camera_register::needs_install(),
        crate::camera_register::camera_access(),
    )
}

/// Snapshot of everything the Settings page shows.
fn settings_model(st: &State) -> crate::settings_rows::Model {
    let n = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let avail = crate::unlock::cached_availability();
    let (update_note, update_open) =
        crate::update_check::note(&crate::update_check::phase(), env!("CARGO_PKG_VERSION"));
    let facts = SETTINGS_FACTS.get(FACTS_AGE, read_settings_facts);
    crate::settings_rows::Model {
        relay: crate::fluent::look() == crate::look::Look::Relay,
        unlock_available: avail == crate::unlock::GateAvailability::Available,
        unlock_reason: crate::unlock::row_text(&avail, n.unlock_gate),
        no_lock: {
            let mut lock = true;
            crate::timeline::with(|t| lock = t.has_lock());
            !lock
        },
        control_taken: CONTROL_TAKEN.load(std::sync::atomic::Ordering::Relaxed),
        pull_taken: PULL_TAKEN.load(std::sync::atomic::Ordering::Relaxed),
        sendto: facts.sendto,
        startup: facts.startup,
        log_dir: crate::applog::dir().display().to_string(),
        log_bytes: facts.log_bytes,
        update_note,
        update_open,
        logs_failed: crate::applog::handle().is_none(),
        devices: paired_devices(st),
        share_line: crate::settings_rows::share_words(&clipboard_reach(st)),
        phones: phone_shares(st),
        my_fingerprint: MY_FINGERPRINT.lock().map(|f| f.clone()).unwrap_or_default(),
        camera: crate::main_window::wants_camera().then(|| camera_summary(st)),
        ..crate::settings_rows::Model::of(&n)
    }
}

/// Each paired phone's own clipboard switch, in the tray's peer order.
fn phone_shares(st: &State) -> Vec<crate::settings_rows::PhoneShare> {
    paired_ids(st)
        .into_iter()
        .map(|id| crate::settings_rows::PhoneShare {
            on: crate::core::perms_of(&st.settings, &id).clipboard,
            id,
        })
        .collect()
}

/// What the camera is doing, from the same model the camera window uses
/// (the slow measurements are left to that window).
fn camera_summary(st: &State) -> crate::camera_status::Summary {
    let streaming = crate::camera::is_running();
    let (installed, update_ready, access) = CAMERA_FACTS.get(FACTS_AGE, read_camera_facts);
    // The phone the camera is asked from (the default), and whether it can be reached now (audit, Part 8).
    let saved = st
        .settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let shown = st
        .peers
        .lock()
        .ok()
        .and_then(|g| crate::pages::home::shown_phone(&g, &saved));
    let phone_connected = shown.as_ref().is_some_and(|(id, _)| {
        crate::core::link_reachable(crate::core::link_of(id).map(|l| l.link))
    });
    let inputs = crate::camera_status::Inputs {
        phone: shown.map(|(_, n)| n),
        phone_connected,
        installed,
        update_ready,
        access,
        streaming,
        fps: crate::camera::fps(),
        listed: None,
        dark: crate::camera::picture_dark(),
        preview_fps: None,
        pending: crate::camera::pending(),
        start_error: crate::camera::last_error(),
        lens: streaming.then(|| crate::camera::lens() as u8),
    };
    crate::camera_status::summary(&inputs, crate::camera::playback_error())
}

/// One Hello question per switch: a second click while it is open adds nothing (two approvals flip it twice).
fn first_ask(
    asking: &mut Vec<crate::settings_rows::Action>,
    a: &crate::settings_rows::Action,
) -> bool {
    if asking.contains(a) {
        return false;
    }
    asking.push(a.clone());
    true
}

fn answered(asking: &mut Vec<crate::settings_rows::Action>, a: &crate::settings_rows::Action) {
    asking.retain(|x| x != a);
}

/// The window in front, when it is one of Relay's; the Hello box may then come in front of it.
fn let_hello_come_forward() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId, ASFW_ANY,
    };
    let mut pid = 0;
    // SAFETY: the only pointer is to a live local.
    unsafe {
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut pid));
        (pid == std::process::id()).then(|| {
            // Only the front process may let another one come forward.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            front.0 as isize
        })
    }
}

fn toggle_share(hwnd: HWND, st: &State) {
    let on = st
        .settings
        .lock()
        .map(|mut s| {
            s.universal_clipboard = !s.universal_clipboard;
            s.universal_clipboard
        })
        .unwrap_or(false);
    if on {
        // The switch speaks for every paired phone: each phone's own clipboard permission follows it on,
        // or the screen says On while nothing is shared.
        crate::core::set_all_perms(&st.settings, &paired_ids(st), |p| p.clipboard = true);
    }
    save_settings(st);
    sync_away_timer(hwnd, st);
    st.log.line(&format!("SETTING universal_clipboard={on}"));
    refresh_flyout(st);
    balloon(
        hwnd,
        "Share clipboard",
        if on {
            "On: what you copy is shared with your devices"
        } else {
            "Off"
        },
    );
}

/// One phone's own clipboard permission; a phone removed meanwhile is not brought back.
fn set_phone_clipboard(hwnd: HWND, st: &State, id: &str, on: bool) {
    if !paired_ids(st).iter().any(|p| p == id) {
        return;
    }
    crate::core::update_devices(|d| crate::settings_rows::share_with(d, id, on));
    st.log
        .line(&format!("SETTING clipboard phone={id} on={on}"));
    sync_away_timer(hwnd, st);
    refresh_flyout(st);
}

/// The tray tile's "No phone": every paired phone is let in, the global switch stays as it is.
fn include_every_phone(hwnd: HWND, st: &State) {
    crate::core::set_all_perms(&st.settings, &paired_ids(st), |p| p.clipboard = true);
    st.log.line("SETTING clipboard every phone on=true");
    sync_away_timer(hwnd, st);
    refresh_flyout(st);
}

/// Where this PC's copies go now.
fn clipboard_reach(st: &State) -> crate::clip_access::Reach {
    let phones = st.peers.lock().map(|g| g.clone()).unwrap_or_default();
    crate::core::clipboard_reach(&st.settings, &phones)
}

/// A button of the About rows.
fn about(hwnd: HWND, st: &State, item: crate::about::Item) {
    use crate::about::{self, Item};
    let version = env!("CARGO_PKG_VERSION");
    match item {
        Item::WhatsNew => crate::dialog_window::info(Dialog::notice(
            format!("What's new in {version}"),
            about::whats_new(),
        )),
        Item::Help => {
            shell_open(&about::help_url(), None);
        }
        Item::Report => {
            shell_open(&about::report_url(version), None);
        }
        Item::Details => {
            let phones = paired_ids(st).len();
            let Ok(report) = st.settings.lock().map(|s| {
                about::report(
                    &s,
                    version,
                    crate::fluent::os_build(),
                    std::env::consts::ARCH,
                    phones,
                )
            }) else {
                return;
            };
            match set_clipboard_own(hwnd, &report, false) {
                Ok(()) => {
                    pill("Details copied", 3);
                    crate::copied::done("");
                }
                Err(e) => pill(&format!("Couldn't copy the details: {e}"), 5),
            }
        }
        // The release folder carries every licence in one file; a copy without it opens the list on the web.
        Item::Licences => {
            let beside = std::env::current_exe()
                .ok()
                .map(|p| p.with_file_name("THIRD_PARTY.txt"))
                .filter(|p| p.is_file());
            match beside {
                Some(p) => shell_open(&p.to_string_lossy(), None),
                None => shell_open(about::LICENCES_URL, None),
            };
        }
    }
}

fn apply_settings_action(hwnd: HWND, st: &State, a: crate::settings_rows::Action) {
    use crate::settings_rows::{Action, CameraAct, ChoiceKey, Key};
    // Guarded settings ask for Windows Hello first. Once the person unlocked (the grace then holds), the same
    // action is queued again and applied; a failed or cancelled unlock leaves the setting as it was.
    let asks = st
        .settings
        .lock()
        .ok()
        .and_then(|s| crate::settings_rows::asks_hello(&s, &a));
    if let Some((what, message)) = asks {
        // Showing message text asks with the gate off too.
        let enabled = what == crate::unlock::Guarded::ShowText
            || st.settings.lock().map(|s| s.unlock_gate).unwrap_or(false);
        if crate::unlock::would_prompt(what, enabled) {
            let raw = hwnd.0 as isize;
            let again = a.clone();
            if !first_ask(&mut ASKING.lock().unwrap_or_else(|p| p.into_inner()), &a) {
                return;
            }
            // Hello opens over the window the switch is in, not over the hidden tray window.
            let over = let_hello_come_forward().unwrap_or(raw);
            crate::unlock::guard(what, enabled, over, message.into(), move |ok| {
                answered(
                    &mut ASKING.lock().unwrap_or_else(|p| p.into_inner()),
                    &again,
                );
                if ok {
                    if let Ok(mut q) = SETTINGS_ACTIONS.lock() {
                        q.push_back(again);
                    }
                    post_settings_action(raw);
                }
            });
            return;
        }
    }
    if let Action::Toggle(k) = a {
        let flipped = st.settings.lock().ok().and_then(|mut s| k.flip(&mut s));
        if let Some(on) = flipped {
            match k {
                Key::ShowText => crate::kept::with(|k| k.set_all(on)),
                Key::NoteExpire => apply_note_expiry(st),
                Key::FollowRemoval => {
                    let _ = st.cmds.send(Cmd::FollowRemoval(on));
                }
                // Off asks every phone again, also one that said "Always play" (ruling P5).
                Key::AudioSkipConfirm if !on => {
                    crate::core::update_devices(|d| d.clear_audio_skips());
                }
                Key::KeepLogs => crate::applog::set_enabled(on),
                _ => {}
            }
            save_settings(st);
            return;
        }
    }
    match a {
        Action::Theme(t) => {
            let _ = st.settings.lock().map(|mut s| s.theme = t);
            crate::fluent::set_theme(t);
            crate::fluent::on_theme_change();
            save_settings(st);
        }
        Action::Look(l) => {
            let l = l.min(1);
            let _ = st.settings.lock().map(|mut s| s.look = l);
            crate::fluent::set_look(l);
            crate::fluent::on_theme_change();
            save_settings(st);
        }
        Action::Toggle(Key::Share) => toggle_share(hwnd, st),
        Action::Toggle(Key::Passwords) => command(hwnd, st, ID_TOGGLE_PRIVATE),
        Action::Toggle(Key::Auto) => command(hwnd, st, ID_TOGGLE_AUTO),
        Action::Toggle(Key::SendTo) => command(hwnd, st, ID_SENDTO),
        Action::Toggle(Key::Control) => {
            // The switch speaks for every paired phone; each phone's own permission follows it.
            let now_on = !st.settings.lock().map(|s| s.allow_control).unwrap_or(false);
            crate::core::set_all_perms(&st.settings, &paired_ids(st), |p| {
                p.control = if now_on {
                    crate::devices::Allow::Always
                } else {
                    crate::devices::Allow::Ask
                };
            });
            save_settings(st);
            if !now_on {
                crate::core::stop_phone_control();
            }
        }
        Action::Choice(k, i) => {
            let _ = st.settings.lock().map(|mut s| match k {
                ChoiceKey::Content => s.notify_content = i.min(2),
                ChoiceKey::Sound => s.notify_sound = i.min(2),
                ChoiceKey::NoteTime => s.note_expire_after = i.min(2),
                ChoiceKey::KeepText => s.keep_text = i.min(3),
            });
            if k == ChoiceKey::KeepText {
                let keep = crate::timeline::Keep::from_index(i);
                crate::timeline::with(|t| t.set_keep(keep));
            }
            apply_note_expiry(st);
            save_settings(st);
        }
        Action::Mute(i) => {
            let muted_now = st
                .settings
                .lock()
                .ok()
                .and_then(|mut s| {
                    s.notify_apps.get_mut(i).map(|app| {
                        app.2 = !app.2;
                        app.2.then(|| app.0.clone())
                    })
                })
                .flatten();
            save_settings(st);
            // Muting takes the app's toasts away now.
            if let Some(package) = muted_now {
                take_away(|m| m.remove_package(&package));
            }
        }
        // Off stops recording and deletes the stored history: asked first.
        Action::Toggle(Key::KeepHistory) => {
            let on = st.settings.lock().map(|s| s.keep_history).unwrap_or(true);
            if !on {
                set_keep_history(st, true);
            } else {
                let raw = hwnd.0 as isize;
                ask_yes_no(
                    Dialog::question(
                        "Turn off history?".into(),
                        "This deletes the history on this PC.".into(),
                        "Turn off",
                        "Cancel",
                    ),
                    move |yes| {
                        if yes {
                            if let Some(st) = STATE.get() {
                                set_keep_history(st, false);
                            }
                            // The switch and the Timeline show it now.
                            post_settings_action(raw);
                        }
                    },
                );
            }
        }
        Action::ClearHistory => {
            let raw = hwnd.0 as isize;
            ask_yes_no(
                Dialog::question(
                    "Clear history?".into(),
                    "Everything in History will be deleted.".into(),
                    "Clear",
                    "Cancel",
                ),
                move |yes| {
                    if yes {
                        crate::timeline::with(|t| t.clear());
                        crate::kept::with(|k| k.forget());
                        // The Timeline page shows it now.
                        post_settings_action(raw);
                    }
                },
            );
        }
        Action::CheckUpdates => {
            if let Some(url) = crate::update_check::open_url() {
                shell_open(&url, None);
            } else {
                let raw = hwnd.0 as isize;
                crate::update_check::start(move || post_settings_action(raw));
                // Show "Checking..." now.
                post_settings_action(raw);
            }
        }
        Action::About(item) => about(hwnd, st, item),
        Action::OpenLogs => {
            let dir = crate::applog::dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
        }
        Action::ClearLogs => {
            let raw = hwnd.0 as isize;
            ask_yes_no(
                Dialog::question(
                    "Clear all logs?".into(),
                    format!(
                        "This deletes all {} of logs on this PC.",
                        crate::settings_rows::log_size_text(crate::applog::size_bytes())
                    ),
                    "Clear",
                    "Cancel",
                ),
                move |yes| {
                    if yes {
                        crate::applog::clear_all();
                        SETTINGS_FACTS.forget();
                        // The row shows the new size.
                        post_settings_action(raw);
                    }
                },
            );
        }
        Action::Toggle(Key::Pause) => post_command(hwnd.0 as isize, crate::menu_model::ID_PAUSE),
        Action::Toggle(Key::Startup) => {
            if let Err(e) = set_startup(!startup_enabled()) {
                balloon(hwnd, "Relay", &format!("Couldn't change startup: {e}"));
            }
            SETTINGS_FACTS.forget();
        }
        Action::ChangeFolder => {
            let raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                let Some(dir) = pick_folder() else { return };
                if let Some(st) = STATE.get() {
                    let _ = st.settings.lock().map(|mut s| s.save_dir = dir);
                    save_settings(st);
                }
                post_settings_action(raw);
            });
        }
        // Every other switch was flipped above.
        Action::Toggle(_) => {}
        Action::OpenFolder => command(hwnd, st, ID_OPEN_FOLDER),
        Action::Include(id) if id == crate::settings_rows::EVERY_PHONE => {
            include_every_phone(hwnd, st)
        }
        Action::Include(id) => set_phone_clipboard(hwnd, st, &id, true),
        Action::PhoneClipboard(id, on) => set_phone_clipboard(hwnd, st, &id, on),
        // The same commands as the tray entry and the camera window.
        Action::Camera(CameraAct::Toggle) => command(hwnd, st, ID_CAMERA),
        Action::Camera(CameraAct::Repair) => {
            let _ = st.cmds.send(Cmd::RepairCamera);
        }
        Action::Camera(CameraAct::OpenWindow) => command(hwnd, st, ID_CAMERA_WINDOW),
    }
}

/// "Keep history": saved, and the Timeline records (or is deleted) to match.
fn set_keep_history(st: &State, on: bool) {
    let _ = st.settings.lock().map(|mut s| s.keep_history = on);
    save_settings(st);
    crate::timeline::with(|t| t.set_enabled(on));
}

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

/// The Run value Relay writes, and the one older builds wrote.
const RUN_NAME: &str = crate::app_name::APP_NAME;

/// The command line stored under Run value `name`, if it exists.
fn run_value(name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let n = wide(name);
    let mut size = 0u32;
    // SAFETY: a size query, then a read into a buffer of that size; `n` is NUL-terminated.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2).max(1)];
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn write_run_value(name: &str, command: &str) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let (n, value) = (wide(name), wide(command));
    // SAFETY: NUL-terminated UTF-16 name and value with its byte length.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            PCWSTR(n.as_ptr()),
            REG_SZ.0,
            Some(value.as_ptr() as *const _),
            (value.len() * 2) as u32,
        )
    }
    .ok()
    .map_err(|e| e.to_string())
}

fn delete_run_value(name: &str) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};
    let n = wide(name);
    // SAFETY: deletes our own value; `n` is NUL-terminated.
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, PCWSTR(n.as_ptr())) }
        .ok()
        .map_err(|e| e.to_string())
}

fn run_steps(steps: &[crate::run_entry::RunStep]) -> Result<(), String> {
    use crate::run_entry::RunStep;
    for s in steps {
        match s {
            RunStep::WriteNew => {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                write_run_value(
                    RUN_NAME,
                    &crate::relaunch::command_line(&exe, crate::relaunch::args()),
                )?
            }
            RunStep::CopyOldToNew => {
                let old = run_value(crate::app_name::LEGACY_RUN_NAME).ok_or("old entry gone")?;
                write_run_value(RUN_NAME, &old)?
            }
            RunStep::DeleteNew => delete_run_value(RUN_NAME)?,
            RunStep::DeleteOld => delete_run_value(crate::app_name::LEGACY_RUN_NAME)?,
        }
    }
    Ok(())
}

/// Whether the old "Phone Bridge" entry exists and starts this exe (another copy's is not ours).
fn old_startup_is_mine() -> bool {
    let old = run_value(crate::app_name::LEGACY_RUN_NAME);
    std::env::current_exe().is_ok_and(|e| crate::run_entry::old_is_mine(old.as_deref(), &e))
}

const APPROVED_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");

/// What Task Manager's Startup tab decided about the entry `name` (`None`: nothing).
fn approved_value(name: &str) -> Option<Vec<u8>> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let n = wide(name);
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    // SAFETY: NUL-terminated names; `size` is the buffer's length in bytes.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(buf[..(size as usize).min(buf.len())].to_vec())
}

fn startup_enabled() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    [RUN_NAME, crate::app_name::LEGACY_RUN_NAME]
        .into_iter()
        .any(|n| {
            crate::run_entry::is_on(run_value(n).as_deref(), approved_value(n).as_deref(), &exe)
        })
}

/// At start: an old "Phone Bridge" Run entry that starts this exe becomes one entry named Relay (Task
/// Manager's Startup tab then shows Relay). An entry for another copy is left alone.
/// Returns the log line to write when it did something.
pub fn migrate_startup_entry() -> Option<String> {
    let repaired = repair_entries();
    migrate_old_startup_entry().or(repaired)
}

/// An entry whose program is gone (Relay's folder was moved) is rewritten for this one.
fn repair_entries() -> Option<String> {
    let gone = |v: &str| crate::run_entry::program_is_gone(v, |p| std::path::Path::new(p).exists());
    let mut said = None;
    if run_value(RUN_NAME).is_some_and(|v| gone(&v)) {
        said = Some(match run_steps(&[crate::run_entry::RunStep::WriteNew]) {
            Ok(()) => "STARTUP entry rewritten: its program was gone".to_owned(),
            Err(e) => format!("STARTUP entry not rewritten: {e}"),
        });
    }
    if let Some(link) = sendto_link() {
        if link_target(&link).is_some_and(|t| gone(&format!("\"{t}\""))) {
            if let Err(e) = write_sendto(&link) {
                said = Some(format!("SENDTO entry not rewritten: {e}"));
            }
        }
    }
    said
}

fn migrate_old_startup_entry() -> Option<String> {
    let old = run_value(crate::app_name::LEGACY_RUN_NAME)?;
    let mine = std::env::current_exe().is_ok_and(|e| crate::run_entry::starts_exe(&old, &e));
    let steps = crate::run_entry::migrate_steps(true, run_value(RUN_NAME).is_some(), mine);
    if steps.is_empty() {
        return None;
    }
    Some(match run_steps(&steps) {
        Ok(()) => format!("STARTUP entry renamed to {RUN_NAME}"),
        Err(e) => format!("STARTUP entry not renamed: {e}"),
    })
}

/// "Start with Windows": a per-user Run entry for this exe (no admin, removable).
fn set_startup(on: bool) -> Result<(), String> {
    let old = old_startup_is_mine();
    let new = run_value(RUN_NAME).is_some();
    run_steps(&crate::run_entry::set_steps(old, new, on))?;
    // Turned off in Task Manager before: On here has to mean on.
    if on && approved_value(RUN_NAME).is_some() {
        use windows::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};
        let n = wide(RUN_NAME);
        // SAFETY: removes Windows' note about our own entry; `n` is NUL-terminated.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, PCWSTR(n.as_ptr())) }
            .ok()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Folder picker for "Save received files to"; runs on its own thread.
fn pick_folder() -> Option<std::path::PathBuf> {
    use windows::Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_PICKFOLDERS, SIGDN_FILESYSPATH},
    };
    // SAFETY: standard COM usage on a fresh STA thread; the string is freed.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS).ok()?;
        let _ = dlg.SetTitle(w!("Save received files to"));
        dlg.Show(None).ok()?;
        let item = dlg.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(std::path::PathBuf::from);
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}

/// With several phones paired, a send from the tray, flyout or hotkey asks which phone first (default on top).
/// True when the menu was shown; the send then continues from [`command`] with the chosen phone.
fn ask_send_target(hwnd: HWND, st: &State, action: usize) -> bool {
    let raw_peers: Vec<(String, String, String)> = st
        .peers
        .lock()
        .map(|g| {
            g.iter()
                .map(|(i, n)| (i.to_string(), n.clone(), i.fingerprint()))
                .collect()
        })
        .unwrap_or_default();
    let labels = crate::devices::unique_labels(
        &raw_peers
            .iter()
            .map(|(_, n, fp)| (n.clone(), fp.clone()))
            .collect::<Vec<_>>(),
    );
    let peers: Vec<(String, String)> = raw_peers
        .iter()
        .zip(labels)
        .map(|((i, _, _), label)| (i.clone(), label))
        .collect();
    let saved = st
        .settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let crate::devices::SendTarget::Ask(order) = crate::devices::send_target(&peers, None, &saved)
    else {
        return false;
    };
    let mut items = Vec::new();
    let mut offered = Vec::new();
    for id in &order {
        let Some((_, name)) = peers.iter().find(|(p, _)| p == id) else {
            continue;
        };
        items.push(crate::menu::Item::new(
            crate::fluent::glyph::PHONE,
            name,
            ID_SEND_TO_BASE + offered.len(),
        ));
        offered.push(id.clone());
    }
    *SEND_MENU.lock().unwrap_or_else(|p| p.into_inner()) = offered;
    PENDING_SEND.store(action, std::sync::atomic::Ordering::SeqCst);
    crate::menu::show(hwnd, items);
    true
}

/// The phones the open "Send to" menu lists, item by item.
static SEND_MENU: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The phone item `item` of a "Send to" menu stands for: the one it named, if still paired. The list can change
/// while the menu is open.
fn send_choice(offered: &[String], paired: &[String], item: usize) -> Option<String> {
    offered.get(item).filter(|id| paired.contains(id)).cloned()
}

/// What a phone menu's "Screen" does, with one screen window for all phones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScreenDo {
    Show,
    Close,
    Cancel,
    /// Another phone's screen is open: say so, leave it.
    Elsewhere,
    /// Another phone is still being asked for its screen.
    AskingElsewhere,
}

fn screen_choice(open: bool, pending: bool, on: Option<&str>, want: &str) -> ScreenDo {
    if !open && !pending {
        ScreenDo::Show
    } else if on != Some(want) {
        if open {
            ScreenDo::Elsewhere
        } else {
            ScreenDo::AskingElsewhere
        }
    } else if open {
        ScreenDo::Close
    } else {
        ScreenDo::Cancel
    }
}

/// A phone menu's "Screen", for the phone `id` (hex).
fn screen_on(st: &State, id: String) {
    let on = crate::core::session_phone(crate::core::SCREEN_PHONE).map(|p| p.to_string());
    let open = crate::screen_window::is_open();
    match screen_choice(open, crate::core::screen_pending(), on.as_deref(), &id) {
        ScreenDo::Show => {
            let _ = st.cmds.send(Cmd::ShowScreen(Some(id)));
        }
        ScreenDo::Close => crate::screen_window::close(),
        ScreenDo::Cancel => {
            let _ = st.cmds.send(Cmd::CancelScreen);
        }
        ScreenDo::Elsewhere => {
            crate::status::show("Another phone's screen is showing. Close it first", 4)
        }
        ScreenDo::AskingElsewhere => {
            crate::status::show("Relay is still asking another phone for its screen", 4)
        }
    }
}

/// The files and folders on the clipboard; empty when it holds something else.
fn copied_files(hwnd: HWND) -> Vec<std::path::PathBuf> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    const CF_HDROP: u32 = 15;
    // SAFETY: the handle Windows returns is read only between open and close, and is not freed here.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return Vec::new();
        }
        let files = GetClipboardData(CF_HDROP).map_or_else(
            |_| Vec::new(),
            |data| {
                let drop = HDROP(data.0);
                (0..DragQueryFileW(drop, u32::MAX, None))
                    .map(|i| {
                        let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                        let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                        std::path::PathBuf::from(String::from_utf16_lossy(&name[..n]))
                    })
                    .collect()
            },
        );
        let _ = CloseClipboard();
        files
    }
}

/// Runs one of the three sends, to the phone `to` (hex) or the default one. The phone travels with the command: a
/// file dialog can stay open for as long as it likes.
fn send(hwnd: HWND, st: &State, what: usize, to: Option<String>) {
    match what {
        ID_SEND_DROPPED => {
            let files =
                std::mem::take(&mut *PENDING_DROP.lock().unwrap_or_else(|p| p.into_inner()));
            if !files.is_empty() {
                let _ = st.cmds.send(Cmd::SendFiles(to, files));
            }
        }
        ID_SEND_FILES => {
            let cmds = st.cmds.clone();
            std::thread::spawn(move || {
                let files = pick_files();
                if !files.is_empty() {
                    let _ = cmds.send(Cmd::SendFiles(to, files));
                }
            });
        }
        // Files or folders copied in Explorer (Ctrl+V): they are sent, as a drop is.
        _ if !copied_files(hwnd).is_empty() => {
            let _ = st.cmds.send(Cmd::SendFiles(to, copied_files(hwnd)));
        }
        _ => match clipboard::get_text(Some(hwnd)) {
            Ok(ClipText::Text(t)) => {
                let _ = st.cmds.send(Cmd::SendClipboard(to, t));
            }
            Ok(ClipText::Excluded) => {
                st.log
                    .line("SEND refused: clipboard marked private by its source app");
                balloon(
                    hwnd,
                    "Relay",
                    "Not sent: the app that copied this marked it private",
                );
            }
            Ok(ClipText::Empty) => balloon(hwnd, "Relay", "Clipboard has no text"),
            Err(e) => balloon(hwnd, "Relay", &format!("Couldn't read clipboard: {e}")),
        },
    }
}

fn camera_toggle() -> Cmd {
    if crate::camera::is_running() || crate::camera::pending() {
        Cmd::StopCamera
    } else {
        Cmd::StartCamera(None)
    }
}

fn command(hwnd: HWND, st: &State, id: usize) {
    if matches!(id, ID_SEND_CLIPBOARD | ID_SEND_FILES | ID_SEND_DROPPED) {
        if !ask_send_target(hwnd, st, id) {
            send(hwnd, st, id, None);
        }
        return;
    }
    match id {
        n if (ID_SEND_TO_BASE..ID_SEND_TO_BASE + 64).contains(&n) => {
            let paired: Vec<String> = st
                .peers
                .lock()
                .map(|g| g.iter().map(|(i, _)| i.to_string()).collect())
                .unwrap_or_default();
            let offered = std::mem::take(&mut *SEND_MENU.lock().unwrap_or_else(|p| p.into_inner()));
            let phone = send_choice(&offered, &paired, n - ID_SEND_TO_BASE);
            let action = PENDING_SEND.swap(0, std::sync::atomic::Ordering::SeqCst);
            if let (Some(phone), true) = (phone, action != 0) {
                send(hwnd, st, action, Some(phone));
            }
        }
        ID_PAIR => {
            let _ = st.cmds.send(Cmd::Pair);
        }
        ID_PULL_CLIPBOARD => {
            let _ = st.cmds.send(Cmd::PullClipboard {
                auto: false,
                pc_changed_ago_ms: 0,
            });
        }
        ID_SENDTO => match toggle_sendto().inspect(|_| SETTINGS_FACTS.forget()) {
            Ok(true) => balloon(hwnd, "Relay", "Added: right-click files, Send to, Relay"),
            Ok(false) => balloon(hwnd, "Relay", "Removed from the Send to menu"),
            Err(e) => balloon(
                hwnd,
                "Relay",
                &format!("Couldn't change the Send to menu: {e}"),
            ),
        },
        ID_OPEN_FOLDER => {
            // Copy the path out: no disk access while holding the settings lock.
            if let Some(dir) = st.settings.lock().ok().map(|s| s.save_dir.clone()) {
                // Off this thread: the folder can be on a drive that takes long to answer.
                std::thread::spawn(move || {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                });
            }
        }
        // Through the same door as Settings, so turning it on asks Windows Hello here too.
        ID_TOGGLE_CLIP => {
            let reach = clipboard_reach(st);
            let lit = crate::flyout_tiles::clipboard_lit(&reach, paired_ids(st).len());
            let some = crate::flyout_tiles::clipboard_some(&reach);
            apply_settings_action(
                hwnd,
                st,
                crate::settings_rows::clipboard_tile_action(lit, some),
            );
            // The tile flipped itself on the click: show what is so, also while Hello is still asking.
            refresh_flyout(st);
            post_settings_action(hwnd.0 as isize);
        }
        ID_TOGGLE_PRIVATE => {
            let _ = st
                .settings
                .lock()
                .map(|mut s| s.skip_private = !s.skip_private);
            save_settings(st);
        }
        ID_TOGGLE_AUTO => {
            let now_on = !st.settings.lock().map(|s| s.auto_accept).unwrap_or(false);
            crate::core::set_all_perms(&st.settings, &paired_ids(st), |p| p.auto_accept = now_on);
            save_settings(st);
        }
        ID_OPEN_FLYOUT => open_flyout(hwnd, st),
        ID_OPEN_MAIN => crate::main_window::open_last(),
        crate::menu_model::ID_WHY => crate::main_window::open(crate::main_window::Page::Home),
        ID_SETTINGS => {
            // Which devices still answer as the paired one (the page updates
            // when it ends); the window asks too, under the same debounce.
            check_peers(&st.cmds);
            crate::main_window::open(crate::main_window::Page::Settings);
        }
        ID_MENU => show_menu(hwnd),
        crate::menu_model::ID_PAUSE => {
            let now = st.settings.lock().map(|s| s.paused).unwrap_or(false);
            set_paused(hwnd, st, !now);
        }
        crate::menu_model::ID_PAUSE_HOUR => pause_for_an_hour(hwnd, st),
        ID_PAUSE_SET | ID_RESUME_SET => {
            let want = id == ID_PAUSE_SET;
            if st.settings.lock().map(|s| s.paused).unwrap_or(false) != want {
                set_paused(hwnd, st, want);
            }
        }
        // Takes access away and asks nothing: no confirmation and no unlock (it only removes access).
        crate::menu_model::ID_DISCONNECT => disconnect_everything(hwnd, st),
        crate::menu_model::ID_SHOW_TRANSFERS => crate::transfer_window::show_again(),
        crate::menu_model::ID_CLIPBOARD_STATE => command(hwnd, st, ID_SETTINGS),
        // The menu's quick settings run the Settings page's own setters.
        crate::menu_model::ID_TOGGLE_ALLOW_CONTROL => apply_settings_action(
            hwnd,
            st,
            crate::settings_rows::Action::Toggle(crate::settings_rows::Key::Control),
        ),
        ID_CONTROL => toggle_control(
            hwnd,
            st,
            "the Control command (menu, tile or --control-phone)",
        ),
        crate::menu_model::ID_AUDIO_PHONE => toggle_audio(st, crate::audio_state::Dir::PhoneToPc),
        crate::menu_model::ID_AUDIO_PC => toggle_audio(st, crate::audio_state::Dir::PcToPhone),
        ID_CONTROL_STOP => {
            if crate::control::is_active() {
                end_control(hwnd, "Back to this PC", "the Stop command");
            }
        }
        ID_SCREEN_SHOW => {
            if !crate::screen_window::is_open() && !crate::core::screen_pending() {
                let _ = st.cmds.send(Cmd::ShowScreen(None));
            }
        }
        ID_SCREEN_HIDE => crate::screen_window::close(),
        ID_CAMERA_START => {
            let _ = st.cmds.send(Cmd::StartCamera(None));
        }
        ID_CAMERA_STOP => {
            let _ = st.cmds.send(Cmd::StopCamera);
        }
        ID_CAMERA_LENS => {
            let _ = st.cmds.send(Cmd::SwitchCameraLens);
        }
        ID_CAMERA_REPAIR => {
            let _ = st.cmds.send(Cmd::RepairCamera);
        }
        ID_CAMERA_REMOVE => {
            let _ = st.cmds.send(Cmd::RemoveCamera);
        }
        ID_CAMERA_WINDOW => {
            let (peers, settings) = (st.peers.clone(), st.settings.clone());
            let cmds = st.cmds.clone();
            crate::camera_window::open(
                // The phone the camera is asked from: the default (finding c8), not the first paired.
                std::sync::Arc::new(move || {
                    let saved = settings
                        .lock()
                        .map(|s| s.default_device.clone())
                        .unwrap_or_default();
                    peers
                        .lock()
                        .ok()
                        .and_then(|g| crate::pages::home::shown_phone(&g, &saved))
                        .map(|(id, n)| {
                            let up = crate::core::link_reachable(
                                crate::core::link_of(&id).map(|l| l.link),
                            );
                            (n, up)
                        })
                }),
                Box::new(move |a| {
                    let _ = cmds.send(match a {
                        crate::camera_window::Action::Toggle => camera_toggle(),
                        crate::camera_window::Action::Lens => Cmd::SwitchCameraLens,
                        crate::camera_window::Action::Remove => Cmd::RemoveCamera,
                        crate::camera_window::Action::Repair => Cmd::RepairCamera,
                    });
                }),
            );
        }
        ID_CAMERA => {
            let _ = st.cmds.send(camera_toggle());
        }
        ID_SCREEN => {
            if crate::screen_window::is_open() {
                crate::screen_window::close();
            } else if crate::core::screen_pending() {
                let _ = st.cmds.send(Cmd::CancelScreen);
            } else {
                let _ = st.cmds.send(Cmd::ShowScreen(None));
            }
        }
        ID_QUIT => {
            // Transfers running: ask first; "yes" comes back here confirmed.
            let running = crate::transfers::active_count();
            if running > 0 && !QUIT_CONFIRMED.swap(false, std::sync::atomic::Ordering::SeqCst) {
                let raw = hwnd.0 as isize;
                let (heading, body) = crate::transfers::quit_warning(running);
                ask_yes_no(
                    Dialog::question(heading, body, "Quit and stop", "Keep running"),
                    move |yes| {
                        if yes {
                            QUIT_CONFIRMED.store(true, std::sync::atomic::Ordering::SeqCst);
                            post_command(raw, ID_QUIT);
                        }
                    },
                );
                return;
            }
            // Running transfers end cleanly: the peers are told. Best effort,
            // the process exits right after.
            crate::transfers::cancel_all(crate::transfers::CancelBy::Quit);
            // Audio and the phone-screen window are stopped the same way, so the phone shows
            // "stopped" and not "lost the connection".
            crate::audio::stop_all();
            // The PC's speakers come back now, not when the share's task ends (the process is about to).
            crate::pc_mute::restore_now();
            // The phones read this PC as away now (the process ends before the core's own shutdown runs).
            let _ = st.cmds.send(crate::core::Cmd::Away(Some(b"quit")));
            crate::screen_window::close();
            // Long enough for the core to close the connections as "going away" (and for ended transfers and
            // audio to tell their peers).
            std::thread::sleep(std::time::Duration::from_millis(400));
            crate::camera_window::close();
            // Nothing of the camera stays behind: Stop, Remove, Shutdown.
            crate::camera::stop();
            // SAFETY: our own window.
            let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd) };
        }
        n if n >= ID_UNPAIR_BASE => {
            let peer = st
                .peers
                .lock()
                .ok()
                .and_then(|g| g.get(n - ID_UNPAIR_BASE).cloned());
            if let Some((pid, name)) = peer {
                let cmds = st.cmds.clone();
                crate::dialog_window::ask_guarded(
                    Dialog::question(
                        format!("Remove \"{name}\"?"),
                        "It will no longer be able to connect.".into(),
                        "Remove",
                        "Cancel",
                    ),
                    // Unpairing is guarded: a failed or cancelled unlock leaves the device paired.
                    crate::unlock::gate(
                        crate::unlock::Guarded::Unpair,
                        st.settings.clone(),
                        "Remove a paired device",
                    ),
                    || true,
                    move |a| {
                        if a.is_yes() {
                            let _ = cmds.send(Cmd::Unpair(pid));
                        }
                    },
                );
            }
        }
        _ => {}
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(st) = STATE.get() else {
        // SAFETY: default handling for messages before init.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    let taskbar = TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed);
    if taskbar != 0 && msg == taskbar {
        // Explorer restarted: our icon is gone, add it again (same tooltip).
        ICON_FAILED.store(0, std::sync::atomic::Ordering::Relaxed);
        add_icon(hwnd, &current_face(st));
        return LRESULT(0);
    }
    match msg {
        WM_TRAY => {
            let ev = (lparam.0 & 0xffff) as u32;
            // Version 4: exactly one event per gesture, so a click opens one surface.
            if ev == NIN_SELECT || ev == NIN_KEYSELECT {
                open_flyout(hwnd, st);
            } else if ev == WM_CONTEXTMENU {
                crate::flyout::close();
                show_menu(hwnd);
            } else if ev == NIN_BALLOONUSERCLICK {
                open_click_target("");
            }
            LRESULT(0)
        }
        WM_CORE_EVENT => {
            let drained: Vec<UiEvent> = EVENTS
                .lock()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for e in drained {
                handle_event(hwnd, st, e);
            }
            if core_error().is_some() {
                show_face(hwnd, st);
            }
            if crate::main_window::is_open() {
                crate::main_window::refresh();
            }
            refresh_flyout(st);
            LRESULT(0)
        }
        WM_TOAST => {
            let drained: Vec<ToastEvent> = TOAST_EVENTS
                .lock()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for ev in drained {
                on_toast(hwnd, st, ev);
            }
            if crate::main_window::is_open() {
                crate::main_window::refresh();
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 {
                WTS_SESSION_LOCK => {
                    notify_ui().locked = true;
                    kill_timer(hwnd, TIMER_CLIP_RETRY);
                    // Texts the eye showed are hidden again.
                    crate::kept::with(|k| k.hide());
                    // Locking the session ends the 60 s after an unlock: the next guarded action asks again.
                    crate::unlock::reset_grace();
                    // The lock screen takes the keys and the mouse, so releases there never reach the phone.
                    if crate::control::is_active() {
                        end_control(hwnd, "Back to this PC", "the lock screen");
                    }
                }
                WTS_SESSION_UNLOCK => {
                    notify_ui().locked = false;
                    clipboard_delivery::retry(hwnd, st, false);
                    if OTP_AFTER_UNLOCK.swap(false, std::sync::atomic::Ordering::Relaxed) {
                        clear_otp(hwnd);
                    }
                    refresh_hidden(hwnd, st);
                }
                _ => {}
            }
            // Home lists notifications only while their content may show.
            if crate::main_window::is_open() {
                crate::main_window::refresh();
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_RELEASE => {
            kill_timer(hwnd, TIMER_RELEASE);
            // Busy: a window opened meanwhile; its closing arms this again.
            if crate::d2d::release_if_unused() == crate::d2d::Release::Released {
                trim_working_set();
                st.log.line("UI device released");
            }
            LRESULT(0)
        }
        WM_TIMELINE_WAKE => {
            arm_timeline(hwnd);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_TIMELINE => {
            use std::sync::atomic::Ordering;
            let mut wants_flush = false;
            crate::timeline::with(|t| {
                t.flush_if_due(std::time::Instant::now());
                wants_flush = t.wants_flush();
            });
            // Catches what changes without a message (a session or
            // connection ending, timeline adds from the core, "5 min ago");
            // the window repaints only if its model changed.
            let main_open = crate::main_window::is_looked_at();
            if main_open {
                crate::main_window::refresh();
            }
            refresh_flyout(st);
            let flyout_open = crate::flyout::is_open();
            // Someone is looking at the phone's state: keep it checked (at most every 30 s), so a phone that came back
            // is not shown as unreachable for as long as the window stays open (audit, Part 8).
            if main_open || flyout_open {
                check_peers(&st.cmds);
            }
            if !timeline_timer_needed(wants_flush, main_open, flyout_open) {
                // Idle: no more wake-ups until an add or a window opens.
                kill_timer(hwnd, TIMER_TIMELINE);
                TIMELINE_ARMED.store(false, Ordering::SeqCst);
                // An add that saw the timer still armed posted no wake.
                let mut late = false;
                crate::timeline::with(|t| late = t.wants_flush());
                if late {
                    arm_timeline(hwnd);
                }
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_NOTIFY => {
            check_cleared(hwnd, st);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_OTP => {
            kill_timer(hwnd, TIMER_OTP);
            clear_otp(hwnd);
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            // Ignore our own writes; debounce bursts from apps that set the
            // clipboard several times in a row.
            if clipboard_seq() != OWN_SEQ.load(std::sync::atomic::Ordering::Relaxed) {
                clipboard_delivery::local_copy(hwnd, st, clipboard_seq());
                // SAFETY: timer on our own window.
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(hwnd),
                        TIMER_CLIP,
                        300,
                        None,
                    )
                };
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_ICON => {
            kill_timer(hwnd, TIMER_ICON);
            add_icon(hwnd, &current_face(st));
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_PAUSE => {
            if let Some(st) = STATE.get() {
                sync_pause_timer(hwnd, st);
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_AWAY => {
            // Input counts only as "back" when the session is unlocked; input at the lock screen keeps the PC away,
            // so the first input after the unlock asks.
            let locked = notify_ui().locked;
            // Rests itself once the phone has not been seen for a day.
            if !a_phone_to_ask(st) {
                kill_timer(hwnd, TIMER_AWAY);
            } else if let Some(idle) = idle_time() {
                // The longest idle before this "back": tells a person coming back from a device that moves the
                // input clock every few seconds (134 automatic pulls in 65 min with nobody there, 2026-12-01).
                let idle_ms = idle.as_millis() as u64;
                let peak = PEAK_IDLE_MS
                    .fetch_max(idle_ms, std::sync::atomic::Ordering::Relaxed)
                    .max(idle_ms);
                // Input the phone injects while it controls this PC is not the person coming back (audit, Part 8).
                // The away clock is still fed (with no idle), so the end of control does not read as coming back.
                let pulled = if crate::core::phone_controlling() {
                    let _ = crate::clip_auto::poll(std::time::Duration::ZERO, locked);
                    None
                } else {
                    crate::clip_auto::poll(idle, locked)
                };
                if let Some(pc_changed_ago_ms) = pulled {
                    PEAK_IDLE_MS.store(0, std::sync::atomic::Ordering::Relaxed);
                    st.log.line(&format!(
                        "PULL auto: back after being away (idle {peak} ms, changed {pc_changed_ago_ms} ms ago)"
                    ));
                    let _ = st.cmds.send(Cmd::PullClipboard {
                        auto: true,
                        pc_changed_ago_ms,
                    });
                }
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_CLIP_RETRY => {
            clipboard_delivery::retry(hwnd, st, false);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_CLIP => {
            // SAFETY: timer created above on this window.
            let _ = unsafe {
                windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_CLIP)
            };
            let (on, images) = st
                .settings
                .lock()
                .map(|s| (s.universal_clipboard, s.share_images))
                .unwrap_or((false, false));
            if on {
                // Private (password manager) content reads as Excluded and is skipped.
                // Passing it along is the user's choice ("Send passwords and codes").
                let skip = st.settings.lock().map(|s| s.skip_private).unwrap_or(true);
                match clipboard::get_text_marked(Some(hwnd)) {
                    Ok((ClipText::Text(text), sensitive)) => {
                        if sensitive && skip {
                            // Every drop says why, so a copy that never arrived is explained in the log.
                            st.log.line(
                                "CLIPSYNC skipped: the app that copied this marked it private",
                            );
                        } else {
                            let _ = st.cmds.send(Cmd::ClipboardChanged { text, sensitive });
                        }
                    }
                    Ok((ClipText::Excluded, _)) => {
                        st.log
                            .line("CLIPSYNC skipped: the app that copied this marked it private");
                    }
                    other => {
                        if let Err(e) = &other {
                            st.log.line(&format!(
                                "CLIPSYNC skipped: clipboard couldn't be read ({e})"
                            ));
                            if e.to_string() == "clipboard text is too large" {
                                let seq = clipboard_seq();
                                say_unread_too_large(seq, &st.settings, &st.peers, &st.log, false);
                            }
                        }
                        if crate::clip_image::enabled(on, images) {
                            read_clipboard_png(hwnd, st);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            command(hwnd, st, wparam.0 & 0xffff);
            if crate::main_window::is_open() {
                crate::main_window::refresh();
            }
            // The main window opens through a command: refresh it every second.
            if crate::main_window::is_open() {
                arm_timeline(hwnd);
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY if wparam.0 as i32 == HOTKEY_CONTROL => {
            toggle_control(hwnd, st, "the Ctrl+Alt+P hotkey");
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY if wparam.0 as i32 == HOTKEY_PULL => {
            st.log.line("HOTKEY Ctrl+Alt+V: get the phone's clipboard");
            command(hwnd, st, ID_PULL_CLIPBOARD);
            LRESULT(0)
        }
        crate::control::WM_CONTROL_EXIT => {
            end_control(
                hwnd,
                "Back to this PC",
                "Ctrl+Alt+P seen by the keyboard hook",
            );
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER if wparam.0 == TIMER_CONTROL => {
            if crate::control::session_closed() {
                end_control(
                    hwnd,
                    "The phone ended control",
                    "the phone closed the session, or the link dropped",
                );
            }
            LRESULT(0)
        }
        WM_PAGE_FILE => {
            let drained: Vec<_> = PAGE_FILES
                .lock()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for t in drained {
                balloon(hwnd, "Relay", &t);
            }
            // A file found missing (or back) shows so on its row now.
            crate::main_window::repaint_page();
            LRESULT(0)
        }
        WM_SETTINGS_ACTION => {
            let drained: Vec<_> = SETTINGS_ACTIONS
                .lock()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for a in drained {
                apply_settings_action(hwnd, st, a);
            }
            refresh_flyout(st);
            if crate::main_window::is_open() {
                crate::main_window::refresh();
            }
            LRESULT(0)
        }
        // Windows switched light/dark (or accent): repaint the themed windows.
        WM_TEXT_SCALE => {
            crate::main_window::text_scale_changed();
            // The open transfer card takes its new size; the other windows do when next opened.
            crate::transfer_window::poke();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let area = if lparam.0 != 0 {
                // SAFETY: for WM_SETTINGCHANGE a non-null lParam is a
                // NUL-terminated string naming the changed area.
                unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.ok()
            } else {
                None
            };
            if crate::look::setting_change_needs_refresh(wparam.0, area.as_deref()) {
                crate::fluent::on_theme_change();
            }
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // The system colours or the visual theme changed (high contrast switches both).
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            crate::fluent::on_theme_change();
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // Going to sleep: the phones read this PC as away now (not as a link that times out later). Back from
        // sleep: a discovery probe brings their links back. A paused Relay stays away either way.
        windows::Win32::UI::WindowsAndMessaging::WM_POWERBROADCAST => {
            const PBT_APMSUSPEND: usize = 0x4;
            const PBT_APMRESUMESUSPEND: usize = 0x7;
            const PBT_APMPOWERSTATUSCHANGE: usize = 0xA;
            const PBT_APMRESUMEAUTOMATIC: usize = 0x12;
            // The phones show this PC's battery: read when Windows says it changed, never on a timer.
            if matches!(wparam.0, PBT_APMPOWERSTATUSCHANGE | PBT_APMRESUMEAUTOMATIC) {
                tell_power();
            }
            if let Some(st) = STATE.get() {
                let paused = st.settings.lock().map(|s| s.paused).unwrap_or(false);
                match wparam.0 {
                    PBT_APMSUSPEND if !paused => {
                        st.log
                            .line("POWER suspending: phones are told this PC is away");
                        let _ = st.cmds.send(crate::core::Cmd::Away(Some(b"asleep")));
                    }
                    PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC if !paused => {
                        let _ = st.cmds.send(crate::core::Cmd::Away(None));
                    }
                    _ => {}
                }
            }
            LRESULT(1)
        }
        // Windows sign-out or shutdown: Stop, Remove, Shutdown now (Session
        // lifetime would also remove the device, but nothing is left to chance).
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                // The history first: stopping the camera can take a while
                // and Windows may end the process at any moment now.
                crate::timeline::with(|t| t.flush());
                clear_otp(hwnd);
                crate::core::save_unsaved_devices();
                // The PC's speakers come back before Windows ends the process (no clean-up runs after this).
                crate::audio::stop_all();
                crate::pc_mute::restore_now();
                if let Some(st) = STATE.get() {
                    let _ = st.cmds.send(crate::core::Cmd::Away(Some(b"signing out")));
                }
                crate::camera::stop();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            clear_otp(hwnd);
            crate::camera::stop();
            crate::timeline::with(|t| t.flush());
            crate::core::save_unsaved_devices();
            let nid = icon_data(hwnd);
            // SAFETY: removes our icon; then ends the message loop.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Tells the window thread that Windows' text size changed; called on the event's own thread.
fn post_text_scale(raw: isize) {
    // SAFETY: posts to our own window.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut _)),
            WM_TEXT_SCALE,
            WPARAM(0),
            LPARAM(0),
        )
    };
}

/// OLE on this thread, which drag and drop needs; it also makes the thread single-threaded for COM.
fn start_ole() -> windows::core::Result<()> {
    // SAFETY: COM init on this thread, which lives as long as the process.
    unsafe { windows::Win32::System::Ole::OleInitialize(None) }
}

/// Create the hidden window and tray icon. Returns the window as an integer
/// so the core thread can post to it.
pub fn create(
    cmds: UnboundedSender<Cmd>,
    peers: Peers,
    auto_accept: bool,
    log: crate::core::Log,
    settings: crate::core::SharedSettings,
    settings_path: std::path::PathBuf,
) -> windows::core::Result<isize> {
    // Before this thread's first window.
    if let Err(e) = start_ole() {
        log.line(&format!("UI OLE did not start, drag and drop is off: {e}"));
    }
    let close_cmds = cmds.clone();
    crate::qr_window::set_on_user_close(Box::new(move || {
        let _ = close_cmds.send(Cmd::CancelPair);
    }));
    crate::main_window::init(crate::main_window::Host {
        log: log.clone(),
        settings: settings.clone(),
        settings_path: settings_path.clone(),
        model: Box::new(|| STATE.get().map(page_model).unwrap_or_default()),
        act: Box::new(page_action),
        check_peers: Box::new(|| {
            if let Some(st) = STATE.get() {
                check_peers(&st.cmds);
            }
        }),
    });
    // A Timeline file check that changes a row repaints the window.
    crate::pages::timeline::files::set_notify(|| {
        let raw = TRAY_HWND.load(std::sync::atomic::Ordering::Relaxed);
        if raw != 0 {
            post_page_file(raw);
        }
    });
    let _ = STATE.set(State {
        cmds,
        peers,
        auto_accept,
        log,
        settings,
        settings_path,
    });
    // SAFETY: standard window-class registration and creation on this thread.
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);
        // A hidden top-level window (never shown), not a message-only one:
        // only top-level windows get the TaskbarCreated broadcast we need to
        // put the icon back after Explorer restarts.
        let hwnd = CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW,
            CLASS,
            w!("Relay"),
            windows::Win32::UI::WindowsAndMessaging::WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;
        TASKBAR_CREATED.store(
            windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(w!("TaskbarCreated")),
            std::sync::atomic::Ordering::Relaxed,
        );
        TRAY_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let raw = hwnd.0 as isize;
        match crate::fluent::watch_text_scale(move || {
            post_text_scale(raw);
        }) {
            // Kept for as long as the process: the event stops with it.
            Ok(settings) => std::mem::forget(settings),
            Err(e) => {
                if let Some(st) = STATE.get() {
                    st.log.line(&format!("UI text size not read: {e}"));
                }
            }
        }
        let paused = STATE
            .get()
            .and_then(|st| st.settings.lock().ok().map(|s| s.paused))
            .unwrap_or(false);
        add_icon(
            hwnd,
            &if paused {
                (Face::Paused, crate::pause::tooltip(true, ""))
            } else {
                (Face::NotConnected, "Relay (starting)".to_owned())
            },
        );
        tell_power();
        let log = STATE.get().map(|st| st.log.clone());
        if let Some(log) = log {
            crate::taskbar::set_jump_list(move |l| log.line(l));
        }
        // Real toasts with Phone Bridge's identity; balloons if that fails.
        let raw = hwnd.0 as isize;
        let push = move |ev: ToastEvent| {
            if let Ok(mut q) = TOAST_EVENTS.lock() {
                q.push_back(ev);
            }
            // SAFETY: posting to our own window.
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_TOAST, WPARAM(0), LPARAM(0));
        };
        let on_dismiss = push;
        let registered = crate::toast::register(
            Box::new(move |a, reply| push(ToastEvent::Activated(a, reply))),
            Box::new(move |tag| on_dismiss(ToastEvent::Dismissed(tag))),
        );
        // Ruling P15: this PC's own network changing sends the discovery probe at once (debounced).
        if let Some(st) = STATE.get() {
            let cmds = st.cmds.clone();
            let gate = std::sync::Mutex::new(crate::netwatch::Debounce::default());
            let started = crate::netwatch::start(move || {
                let due = gate
                    .lock()
                    .map(|mut g| g.due(std::time::Instant::now()))
                    .unwrap_or(false);
                if due {
                    let _ = cmds.send(Cmd::NetworkChanged);
                }
                due
            });
            st.log
                .line(&format!("NETWORK change watch started={started}"));
        }
        if let Some(st) = STATE.get() {
            match &registered {
                Ok(()) => st.log.line("TOAST identity registered"),
                Err(e) => st
                    .log
                    .line(&format!("TOAST setup failed, using balloons: {e}")),
            }
        }
        notify_ui().toasts_ok = registered.is_ok();
        if registered.is_ok() {
            let (restored, total) = restore_from_history();
            if let Some(st) = STATE.get() {
                st.log.line(&format!(
                    "TOAST restored {restored} of {total} toasts from the notification centre"
                ));
            }
            arm_timer(hwnd, TIMER_NOTIFY, 5000);
        }
        // The last surface on this thread going schedules the device's
        // release (a window opening before then keeps it).
        let raw = hwnd.0 as isize;
        crate::d2d::set_on_idle(Box::new(move || {
            arm_timer(HWND(raw as *mut _), TIMER_RELEASE, RELEASE_AFTER_MS)
        }));
        // Stops itself after the first tick when nothing needs it. The
        // shared Direct2D device is made by the first window (about 0.2 s)
        // rather than ahead of time: kept warm it costs ~50 MB of private
        // bytes for as long as the tray runs.
        arm_timeline(hwnd);
        // Session lock and unlock (content hidden while locked).
        let _ = windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
            hwnd,
            windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
        );
        // The changes arrive from here on; what it is now has to be asked.
        notify_ui().locked = crate::link_open::locked_from_flags(session_lock_flags());
        // Universal Clipboard: get WM_CLIPBOARDUPDATE for every clipboard change.
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
        if let Some(st) = STATE.get() {
            sync_away_timer(hwnd, st);
            // A timed pause saved before a restart keeps its remaining time, or ends now.
            sync_pause_timer(hwnd, st);
            // Links open by themselves only when this reads Some(1): the log shows what this PC answers.
            st.log.line(&format!(
                "LOCK session flag at start: {:?} (1 = unlocked)",
                session_lock_flags()
            ));
        }
        // Ctrl+Alt+P: drive the phone with this PC's mouse and keyboard.
        let control = windows::Win32::UI::Input::KeyboardAndMouse::RegisterHotKey(
            Some(hwnd),
            HOTKEY_CONTROL,
            windows::Win32::UI::Input::KeyboardAndMouse::MOD_CONTROL
                | windows::Win32::UI::Input::KeyboardAndMouse::MOD_ALT
                | windows::Win32::UI::Input::KeyboardAndMouse::MOD_NOREPEAT,
            0x50,
        );
        CONTROL_TAKEN.store(control.is_err(), std::sync::atomic::Ordering::Relaxed);
        // Ctrl+Alt+V: get the phone's clipboard.
        let pull = windows::Win32::UI::Input::KeyboardAndMouse::RegisterHotKey(
            Some(hwnd),
            HOTKEY_PULL,
            windows::Win32::UI::Input::KeyboardAndMouse::MOD_CONTROL
                | windows::Win32::UI::Input::KeyboardAndMouse::MOD_ALT
                | windows::Win32::UI::Input::KeyboardAndMouse::MOD_NOREPEAT,
            0x56,
        );
        PULL_TAKEN.store(pull.is_err(), std::sync::atomic::Ordering::Relaxed);
        if let Err(e) = pull {
            crate::applog::emit(crate::applog::error(
                "hotkey",
                &format!("Ctrl+Alt+V is taken by another program: {e}"),
            ));
        }
        Ok(hwnd.0 as isize)
    }
}

/// Message Explorer broadcasts when the taskbar is (re)created.
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The notification-area flags that carry the tooltip.
const TIP_FLAGS: windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS =
    windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS(NIF_TIP.0 | NIF_SHOWTIP.0);

/// How long to wait before putting the tray icon up again after `failed` tries (`None`: stop).
fn icon_retry_ms(failed: u32) -> Option<u32> {
    [1_000, 5_000, 30_000]
        .get(failed.saturating_sub(1) as usize)
        .copied()
}

fn add_icon(hwnd: HWND, shows: &(Face, String)) {
    // SAFETY: icon data refers to our window.
    unsafe {
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | TIP_FLAGS;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon(shows.0 as u16);
        copy_into(&mut nid.szTip, &shows.1);
        let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        if let Ok(mut shown) = SHOWN_FACE.lock() {
            *shown = added.then(|| shows.clone());
        }
        // The shell may not be ready (sign-in, Explorer restarting): try again, a few times only.
        if added {
            ICON_FAILED.store(0, std::sync::atomic::Ordering::Relaxed);
        } else if let Some(ms) =
            icon_retry_ms(ICON_FAILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)
        {
            arm_timer(hwnd, TIMER_ICON, ms);
        }
    }
}

const WM_TIMER_MSG: u32 = windows::Win32::UI::WindowsAndMessaging::WM_TIMER;
/// The transfer window's "something changed" (`transfer_window::poke`).
const WM_POKE_MSG: u32 = WM_APP + 7;

/// Run the Win32 message loop until Quit.
pub fn message_loop() {
    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            // Transfers moving or ending wake the transfer window by these two; the taskbar follows them, without
            // a timer of its own.
            if matches!(msg.message, WM_TIMER_MSG | WM_POKE_MSG) {
                crate::taskbar::update();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// Windows can take a while to list its networks; the thread that draws does not wait for it.
    #[test]
    fn asking_for_the_network_type_does_not_hold_up_the_window() {
        let slow = || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            Vec::new()
        };
        let start = std::time::Instant::now();
        super::network_note_with(super::HWND::default(), slow);
        assert!(start.elapsed() < std::time::Duration::from_millis(100));
    }

    #[test]
    fn a_send_to_choice_is_the_phone_the_menu_named() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let offered = s(&["a", "b"]);
        // Unchanged, then a phone paired and one removed while the menu was open.
        for paired in [s(&["a", "b"]), s(&["c", "a", "b"]), s(&["b"])] {
            assert_eq!(
                super::send_choice(&offered, &paired, 1),
                Some("b".into()),
                "{paired:?}"
            );
        }
        assert_eq!(
            super::send_choice(&offered, &s(&["b"]), 0),
            None,
            "a is gone"
        );
    }

    use super::*;

    #[test]
    fn a_toast_taken_away_leaves_the_list_and_deletes_its_picture() {
        let dir = std::env::temp_dir().join(format!("relay-take-away-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("p.jpg");
        std::fs::write(&picture, b"x").unwrap();
        let entry = |package: &str| crate::notify::Entry {
            peer: pb_identity::Identity::generate().unwrap().peer_id(),
            key: "k".into(),
            package: package.into(),
            otp: String::new(),
        };
        {
            let mut ns = notify_ui();
            ns.mirror.insert("test-gone".into(), entry("test.gone"));
            ns.mirror.insert("test-stays".into(), entry("test.stays"));
            for t in ["test-gone", "test-stays"] {
                let p = (t == "test-gone").then(|| picture.clone());
                ns.meta.insert(t.into(), ("test".into(), None, p));
            }
        }
        take_away(|m| m.remove_package("test.gone"));
        let ns = notify_ui();
        assert!(ns.mirror.get("test-gone").is_none() && !ns.meta.contains_key("test-gone"));
        assert!(ns.mirror.get("test-stays").is_some() && ns.meta.contains_key("test-stays"));
        assert!(!picture.exists());
        let _ = std::fs::remove_dir(&dir);
    }

    /// Two approvals would flip the switch back.
    #[test]
    fn a_second_click_while_hello_is_asked_adds_nothing() {
        use crate::settings_rows::{Action, Key};
        let mut asking = Vec::new();
        assert!(first_ask(&mut asking, &Action::Toggle(Key::UnlockGate)));
        assert!(!first_ask(&mut asking, &Action::Toggle(Key::UnlockGate)));
        assert!(
            first_ask(&mut asking, &Action::Toggle(Key::GateFiles)),
            "another switch asks for itself"
        );
        answered(&mut asking, &Action::Toggle(Key::UnlockGate));
        assert!(first_ask(&mut asking, &Action::Toggle(Key::UnlockGate)));
    }

    #[test]
    fn dropped_files_have_a_command_id_of_their_own() {
        let ids = [
            ID_SEND_FILES,
            ID_SEND_DROPPED,
            ID_TOGGLE_CLIP,
            ID_SENDTO,
            ID_OPEN_MAIN,
            crate::menu_model::ID_PAUSE,
            crate::menu_model::ID_DISCONNECT,
            crate::menu_model::ID_SHOW_TRANSFERS,
            crate::menu_model::ID_CLIPBOARD_STATE,
            ID_PULL_CLIPBOARD,
        ];
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            sorted.len(),
            ids.len(),
            "a reused id runs the wrong command"
        );
        const { assert!(ID_SEND_DROPPED < ID_UNPAIR_BASE) };
    }

    #[test]
    fn an_empty_drop_sends_nothing_and_waits_for_nothing() {
        drop_files(0, Vec::new());
        assert!(PENDING_DROP.lock().unwrap().is_empty());
    }

    #[test]
    fn a_withdrawn_pairing_prompt_is_closed_once() {
        let flag = sas_open(9_000_001);
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
        assert!(sas_withdraw(9_000_001));
        assert!(!flag.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!sas_withdraw(9_000_001), "second withdrawal finds nothing");
        // An answered prompt is not withdrawn later.
        let flag = sas_open(9_000_002);
        sas_closed(9_000_002);
        assert!(!sas_withdraw(9_000_002));
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_failed_settings_save_is_announced_once_per_streak() {
        let f = std::sync::atomic::AtomicBool::new(false);
        assert!(!tell_save_failure(true, &f));
        assert!(tell_save_failure(false, &f));
        assert!(!tell_save_failure(false, &f));
        assert!(!tell_save_failure(true, &f));
        assert!(tell_save_failure(false, &f));
    }

    #[test]
    fn timeline_timer_runs_only_while_needed() {
        assert!(
            !timeline_timer_needed(false, false, false),
            "idle: no wake-ups"
        );
        assert!(timeline_timer_needed(true, false, false), "a write is owed");
        assert!(
            timeline_timer_needed(false, true, false),
            "the main window refreshes"
        );
        assert!(
            timeline_timer_needed(false, false, true),
            "the flyout refreshes"
        );
    }

    #[test]
    fn show_in_folder_quotes_the_path_and_refuses_a_quote() {
        assert_eq!(
            select_arg(r"C:\Users\Me\Downloads\a b,c.pdf").as_deref(),
            Some(r#"/select,"C:\Users\Me\Downloads\a b,c.pdf""#)
        );
        // A quote would end the quoting early: never passed on.
        assert_eq!(select_arg(r#"C:\x" /root,C:\Windows"#), None);
    }

    #[test]
    fn peer_checks_run_at_most_every_30_seconds() {
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        assert!(peer_check_due(None, t0));
        assert!(!peer_check_due(Some(t0), t0 + s(29)));
        assert!(peer_check_due(Some(t0), t0 + s(30)));
        // A last check "in the future" is not due yet.
        assert!(!peer_check_due(Some(t0 + s(5)), t0));
    }

    #[test]
    fn a_failed_open_names_the_file() {
        assert_eq!(
            failed_text(r"C:\Users\Me\Downloads\report.pdf", true),
            "Couldn't open report.pdf"
        );
        assert_eq!(
            failed_text(r"C:\Users\Me\Downloads\report.pdf", false),
            "Couldn't show report.pdf in its folder"
        );
    }

    #[test]
    fn local_offset_is_a_real_time_zone() {
        let tz = local_offset_s();
        assert!((-14 * 3600..=14 * 3600).contains(&tz), "{tz}");
        assert_eq!(tz % 900, 0, "zones are whole quarter hours: {tz}");
    }

    /// "Always allow" answered after the request gave up (a slow Hello prompt, a dialog left open) stores nothing.
    #[test]
    fn a_standing_grant_is_stored_only_while_the_request_waits() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        drop(rx);
        let mut stored = false;
        let reply = crate::core::OfferReply::new(tx);
        assert!(!answer_consent(
            &reply,
            crate::dialog_window::Answer::Always,
            || stored = true
        ));
        assert!(!stored, "the request had timed out");

        let (tx, _rx) = tokio::sync::oneshot::channel();
        let reply = crate::core::OfferReply::new(tx);
        assert!(answer_consent(
            &reply,
            crate::dialog_window::Answer::Always,
            || stored = true
        ));
        assert!(stored);
    }

    /// A received link stays clickable until another message that would take the click is shown.
    #[test]
    fn only_a_new_relay_message_replaces_what_a_click_opens() {
        let dir = std::env::temp_dir().join(format!("pb-ui-click-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cmds, _keep) = tokio::sync::mpsc::unbounded_channel();
        let st = State {
            cmds,
            peers: Default::default(),
            auto_accept: false,
            log: crate::core::Log::open(dir.join("tray.log")),
            settings: Default::default(),
            settings_path: dir.join("settings.txt"),
        };
        // No window: the shell calls fail quietly, nothing appears on screen.
        let none = HWND::default();
        let link = || click_targets().get("").cloned();
        handle_event(
            none,
            &st,
            UiEvent::Link {
                from: "Phone".into(),
                url: "https://example.com/a".into(),
            },
        );
        let a = ClickTarget::Link("https://example.com/a".into());
        assert_eq!(link(), Some(a));
        handle_event(none, &st, UiEvent::PeersChecked);
        assert!(
            link().is_some(),
            "nothing was shown: the link is still the target"
        );
        balloon(none, "Relay", "something else");
        assert_eq!(link(), None);
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn a_phone_menu_screen_only_closes_that_phones_screen() {
        use super::{screen_choice, ScreenDo};
        let a = Some("a");
        assert_eq!(screen_choice(false, false, None, "a"), ScreenDo::Show);
        // The last phone's id stays after its window has closed.
        assert_eq!(screen_choice(false, false, a, "b"), ScreenDo::Show);
        assert_eq!(screen_choice(true, false, a, "a"), ScreenDo::Close);
        assert_eq!(screen_choice(false, true, a, "a"), ScreenDo::Cancel);
        assert_eq!(screen_choice(true, false, a, "b"), ScreenDo::Elsewhere);
        assert_eq!(
            screen_choice(false, true, a, "b"),
            ScreenDo::AskingElsewhere
        );
    }

    /// Choosing a phone repaints both windows from the change itself, not from the next tick.
    #[test]
    fn a_new_default_phone_is_shown_at_once() {
        let src = include_str!("ui.rs").replace('\r', "");
        let part = |from: &str, to: &str| {
            let s = &src[src.find(from).expect(from)..];
            s[..s.find(to).expect(to)].to_owned()
        };
        let chosen = part(
            "Action::MakeDefault(i) => {",
            "// The registry's own cancel",
        );
        assert!(chosen.contains("post_settings_action(raw)"));
        let woken = part(
            "        WM_SETTINGS_ACTION => {",
            "        WM_SETTINGCHANGE => {",
        );
        assert!(woken.contains("main_window::refresh()"));
        assert!(woken.contains("refresh_flyout(st)"));
    }

    #[test]
    fn a_session_keeps_its_start_time_until_it_ends() {
        assert_eq!(super::since(None, true, 10), Some(10));
        assert_eq!(super::since(Some(10), true, 99), Some(10));
        assert_eq!(super::since(Some(10), false, 99), None);
    }

    #[windows::core::implement(windows::Win32::System::Ole::IDropTarget)]
    struct NoDrop;

    impl windows::Win32::System::Ole::IDropTarget_Impl for NoDrop_Impl {
        fn DragEnter(
            &self,
            _: windows::core::Ref<windows::Win32::System::Com::IDataObject>,
            _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
            _: &windows::Win32::Foundation::POINTL,
            _: *mut windows::Win32::System::Ole::DROPEFFECT,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn DragOver(
            &self,
            _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
            _: &windows::Win32::Foundation::POINTL,
            _: *mut windows::Win32::System::Ole::DROPEFFECT,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn DragLeave(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn Drop(
            &self,
            _: windows::core::Ref<windows::Win32::System::Com::IDataObject>,
            _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
            _: &windows::Win32::Foundation::POINTL,
            _: *mut windows::Win32::System::Ole::DROPEFFECT,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// Only a thread with OLE running may take drops, so registering a drop target proves it.
    #[test]
    fn the_ui_thread_can_use_ole() {
        use windows::Win32::{
            System::Ole::{IDropTarget, OleUninitialize, RegisterDragDrop, RevokeDragDrop},
            UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
        };
        std::thread::spawn(|| {
            super::start_ole().expect("OLE");
            // SAFETY: a hidden window of a system class, made, used and destroyed on this thread.
            unsafe {
                let w = CreateWindowExW(
                    Default::default(),
                    windows::core::w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("window");
                let target: IDropTarget = NoDrop.into();
                let registered = RegisterDragDrop(w, &target);
                let _ = RevokeDragDrop(w);
                let _ = DestroyWindow(w);
                OleUninitialize();
                registered.expect("a drop target");
            }
        })
        .join()
        .expect("the OLE thread");
        let src = include_str!("ui.rs");
        let body = &src[src.find("pub fn create(").expect("create")..];
        assert!(
            body.find("start_ole()").expect("called")
                < body.find("CreateWindowExW(").expect("window")
        );
    }
}

#[cfg(test)]
mod light_tests {
    /// The light is every window's, so it follows the link even while the main window is closed: it is set on the
    /// path that runs after every batch of events, not only where the main window's pages are built.
    #[test]
    fn the_light_follows_the_link_with_the_main_window_closed() {
        let src = include_str!("ui.rs").replace("\r\n", "\n");
        let body = |head: &str| {
            let from = src.find(head).expect(head);
            src[from..from + src[from..].find("\n}").expect("end")].to_string()
        };
        assert!(body("fn refresh_flyout(st: &State)").contains("refresh_light(st)"));
        assert!(body("fn open_flyout(").contains("refresh_light(st)"));
        assert!(body("fn page_model(st: &State)").contains("refresh_light(st)"));
        // One rule only: two would disagree and repaint each other every second.
        assert_eq!(src.matches(concat!("frost::", "mood_for(")).count(), 1);
    }

    #[test]
    fn a_failure_uses_the_pill_when_toasts_are_off() {
        use super::{surface, Surface};
        assert_eq!(surface(true, true), Surface::Toast);
        assert_eq!(surface(true, false), Surface::Pill);
        assert_eq!(surface(false, false), Surface::Balloon);
    }

    /// Four faces, the most telling first: paused, then sharing, then connected or not; a stopped Relay says why.
    #[test]
    fn the_icon_follows_the_state() {
        use super::{tray_face, Face};
        let pixel = Some(("Pixel 8", Some("Phone's hotspot")));
        assert_eq!(
            tray_face(None, false, pixel, false),
            (
                Face::Connected,
                "Relay \u{b7} Connected to Pixel 8 \u{b7} Phone's hotspot".into()
            )
        );
        assert_eq!(
            tray_face(None, false, Some(("Pixel 8", None)), false).1,
            "Relay \u{b7} Connected to Pixel 8"
        );
        assert_eq!(
            tray_face(None, false, None, false),
            (Face::NotConnected, "Relay \u{b7} Not connected".into())
        );
        assert_eq!(
            tray_face(None, false, pixel, true),
            (
                Face::Sharing,
                "Relay \u{b7} Sharing \u{b7} Connected to Pixel 8 \u{b7} Phone's hotspot".into()
            )
        );
        assert_eq!(
            tray_face(None, true, pixel, true),
            (Face::Paused, "Relay is paused".into())
        );
        let stopped = tray_face(Some("port in use"), false, pixel, true);
        assert_eq!(stopped.0, Face::NotConnected);
        assert!(stopped.1.starts_with("Relay stopped."), "{}", stopped.1);
        // The resource ids build.rs writes.
        assert_eq!(
            [
                Face::Connected,
                Face::NotConnected,
                Face::Paused,
                Face::Sharing
            ]
            .map(|f| f as u16),
            [2, 3, 4, 5]
        );
    }

    #[test]
    fn the_icon_asks_for_its_tooltip() {
        use windows::Win32::UI::Shell::{NIF_SHOWTIP, NIF_TIP};
        assert!(super::TIP_FLAGS.contains(NIF_TIP) && super::TIP_FLAGS.contains(NIF_SHOWTIP));
    }

    #[test]
    fn a_failed_icon_is_tried_again() {
        let waits: Vec<Option<u32>> = (1..=4).map(super::icon_retry_ms).collect();
        assert_eq!(waits, [Some(1_000), Some(5_000), Some(30_000), None]);
    }

    #[test]
    fn control_does_not_start_while_locked() {
        assert!(super::NotifyUi::default().locked, "until Windows answers");
        assert!(super::control_refusal(true).is_some());
        assert!(super::control_refusal(false).is_none());
    }
}
