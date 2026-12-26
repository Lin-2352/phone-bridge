//! Second-instance commands (Explorer "Send to", keyboard shortcuts) reach the
//! running tray over a local named pipe: `pb-tray --send <files>`,
//! `--pair`, `--send-clipboard`.
//!
//! The pipe name includes the user name; remote clients are rejected and the
//! pipe's ACL admits only this user (by SID) and SYSTEM. The client writes only to a pipe this user owns.
//! Messages are UTF-8 lines: a verb, then one file path per line for `send`.

#![allow(unsafe_code)]
use std::{io::Write, path::PathBuf};

use tokio::{
    io::AsyncReadExt, net::windows::named_pipe::ServerOptions, sync::mpsc::UnboundedSender,
};

use crate::core::Cmd;

fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    crate::pipe::pipe_name_for(user_sid().as_deref(), &user)
}

/// The window request a second launch forwards: what its flags asked for,
/// or, when it asked for nothing at all (a plain launch from the Start menu
/// or a shortcut), the main window, so a second launch brings Relay forward.
pub fn second_launch_ui(asked: Option<Request>, other_request: bool) -> Option<Request> {
    match asked {
        None if !other_request => Some(Request::Open),
        a => a,
    }
}

/// What a second launch says when the running Relay did not take its request.
pub fn unreached_notice(reached: bool) -> Option<crate::dialog_window::Dialog> {
    (!reached).then(|| {
        crate::dialog_window::Dialog::question(
            "Relay isn't answering".into(),
            "Relay is running in the background but did not take the request. Restart it to use it again.".into(),
            "Restart Relay",
            "Close",
        )
    })
}

/// What a second instance can ask for.
pub enum Request {
    Pair,
    SendClipboard,
    /// Ask the phone for what it has copied (the same as Ctrl+Alt+V).
    PullClipboard,
    /// Open the settings window.
    Settings,
    /// Open the main window on Home.
    Open,
    /// Show the tray menu (for checks without clicking the icon).
    Menu,
    /// Open the phone-screen window (for checks without clicking).
    ShowScreen,
    HideScreen,
    /// Start / stop the phone camera (for checks without clicking).
    StartCamera,
    StopCamera,
    /// Start or stop phone audio on this PC.
    AudioPhone,
    /// Start or stop PC audio on the phone.
    AudioPc,
    /// Open the phone-camera window.
    CameraWindow,
    /// Quit Relay the way the tray menu does (the phones read "going away").
    Quit,
    /// Pause or resume Relay (the tray menu's Pause).
    Pause,
    Resume,
    /// Start or end driving the phone with this PC's mouse and keyboard (Ctrl+Alt+P).
    ControlPhone,
    /// `test-hooks` builds only: how the next consent questions answer themselves (0 ask, 1 once, 2 always, 3 no).
    #[cfg(feature = "test-hooks")]
    TestAnswer(u8),
    /// Text or a link from the share sheet.
    Text {
        link: bool,
        text: String,
    },
    Send(Vec<PathBuf>),
}

fn encode(r: &Request) -> String {
    match r {
        Request::Pair => "pair\n".into(),
        Request::SendClipboard => "send-clipboard\n".into(),
        Request::PullClipboard => "pull-clipboard\n".into(),
        Request::Settings => "settings\n".into(),
        Request::Open => "open\n".into(),
        Request::Menu => "menu\n".into(),
        Request::ShowScreen => "show-screen\n".into(),
        Request::HideScreen => "hide-screen\n".into(),
        Request::StartCamera => "start-camera\n".into(),
        Request::StopCamera => "stop-camera\n".into(),
        Request::AudioPhone => "audio-phone\n".into(),
        Request::AudioPc => "audio-pc\n".into(),
        Request::CameraWindow => "camera-window\n".into(),
        Request::Quit => "quit\n".into(),
        Request::Pause => "pause\n".into(),
        Request::Resume => "resume\n".into(),
        Request::ControlPhone => "control-phone\n".into(),
        #[cfg(feature = "test-hooks")]
        Request::TestAnswer(a) => format!("test-answer\n{a}\n"),
        Request::Text { link, text } => format!("text\n{}\n{text}", u8::from(*link)),
        Request::Send(files) => {
            let mut s = "send\n".to_owned();
            for f in files {
                s.push_str(&f.display().to_string());
                s.push('\n');
            }
            s
        }
    }
}

/// Parse a request; unknown verbs and empty file lists are rejected.
pub fn decode(text: &str) -> Option<Request> {
    let mut lines = text.lines();
    match lines.next()? {
        "pair" => Some(Request::Pair),
        "send-clipboard" => Some(Request::SendClipboard),
        "pull-clipboard" => Some(Request::PullClipboard),
        "settings" => Some(Request::Settings),
        "open" => Some(Request::Open),
        "menu" => Some(Request::Menu),
        "show-screen" => Some(Request::ShowScreen),
        "hide-screen" => Some(Request::HideScreen),
        "start-camera" => Some(Request::StartCamera),
        "stop-camera" => Some(Request::StopCamera),
        "audio-phone" => Some(Request::AudioPhone),
        "audio-pc" => Some(Request::AudioPc),
        "camera-window" => Some(Request::CameraWindow),
        "quit" => Some(Request::Quit),
        "pause" => Some(Request::Pause),
        "resume" => Some(Request::Resume),
        "control-phone" => Some(Request::ControlPhone),
        #[cfg(feature = "test-hooks")]
        "test-answer" => lines
            .next()
            .and_then(|a| a.trim().parse::<u8>().ok())
            .filter(|a| *a <= 3)
            .map(Request::TestAnswer),
        "text" => {
            let link = lines.next()? == "1";
            let text: Vec<&str> = lines.collect();
            Some(Request::Text {
                link,
                text: text.join("\n"),
            })
        }
        "send" => {
            let files: Vec<PathBuf> = lines.filter(|l| !l.is_empty()).map(PathBuf::from).collect();
            (!files.is_empty()).then_some(Request::Send(files))
        }
        _ => None,
    }
}

/// Whether this user owns the object behind `pipe`. Another account can create the pipe's name before the tray does,
/// but cannot make this user its owner. [`owner_only`] names the owner, so an elevated tray's pipe passes too.
fn owned_by_me(pipe: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows::Win32::{
        Foundation::{LocalFree, ERROR_SUCCESS, HANDLE, HLOCAL},
        Security::{
            Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT},
            OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        },
    };
    let mut owner = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: a handle open for the call; `owner` points into `sd`, which is freed after its last use.
    unsafe {
        let r = GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut sd),
        );
        if r != ERROR_SUCCESS {
            return false;
        }
        let theirs = sid_string(owner);
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        theirs.is_some() && theirs == user_sid()
    }
}

/// `S-1-...` for `sid`.
///
/// # Safety
/// `sid` points to a valid SID.
unsafe fn sid_string(sid: windows::Win32::Security::PSID) -> Option<String> {
    use windows::{
        core::PWSTR,
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Authorization::ConvertSidToStringSidW,
        },
    };
    let mut s = PWSTR::null();
    // SAFETY: the caller's SID; the string Windows allocates is freed with LocalFree.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}

/// Client side (second instance). Returns false if no tray is running.
pub fn send_request(r: &Request) -> bool {
    match std::fs::OpenOptions::new().write(true).open(pipe_name()) {
        Ok(mut pipe) => owned_by_me(&pipe) && pipe.write_all(encode(r).as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// This process's user SID as a string (`S-1-5-21-...`).
pub(crate) fn user_sid() -> Option<String> {
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: token queried into a buffer of the size Windows asked for
    // (u64s, so TOKEN_USER is aligned); the SID it holds is read while the buffer lives.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let got = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        );
        let _ = CloseHandle(token);
        got.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        sid_string(user.User.Sid)
    }
}

/// Security attributes for the pipe: only this user and SYSTEM. The default
/// pipe DACL also lets other accounts on the PC connect. The user's SID, not
/// "owner": an elevated tray's objects are owned by Administrators, which
/// would lock out the user's own unelevated "Send to".
fn owner_only() -> Option<usize> {
    use windows::{
        core::HSTRING,
        Win32::Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
    };
    // The owner is named too: an elevated tray's pipe would be owned by Administrators, and the client checks it.
    let sddl = HSTRING::from(match user_sid() {
        Some(me) => format!("O:{me}D:P(A;;GA;;;{me})(A;;GA;;;SY)"),
        None => "D:P(A;;GA;;;OW)(A;;GA;;;SY)".to_owned(),
    });
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: valid SDDL string; the descriptor is intentionally never freed
    // because every pipe instance of this process uses it.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None)
            .ok()?;
    }
    let sa = Box::new(SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    });
    Some(Box::into_raw(sa) as usize)
}

/// The longest request taken: 5,000 long paths fit with room to spare.
const MAX_REQUEST: usize = 4 * 1024 * 1024;

/// A whole request, or nothing: one over the limit is refused, not cut in the middle of a path.
async fn read_request(from: impl tokio::io::AsyncRead + Unpin) -> Option<String> {
    let mut buf = Vec::new();
    from.take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut buf)
        .await
        .ok()?;
    (buf.len() <= MAX_REQUEST).then(|| String::from_utf8_lossy(&buf).into_owned())
}

/// Server side: accept requests forever. Requests that need the UI thread
/// (clipboard, windows) go to `on_ui`.
pub async fn serve(cmds: UnboundedSender<Cmd>, on_ui: impl Fn(&Request) + Send + Sync + 'static) {
    let name = pipe_name();
    let on_ui = std::sync::Arc::new(on_ui);
    let sa = owner_only();
    let create = |first: bool| {
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first).reject_remote_clients(true);
        match sa {
            // SAFETY: `sa` points to a SECURITY_ATTRIBUTES that lives for the
            // rest of the process (leaked once in `owner_only`).
            Some(p) => unsafe { opts.create_with_security_attributes_raw(&name, p as *mut _) },
            None => opts.create(&name),
        }
    };
    let mut server = match create(true) {
        Ok(s) => s,
        // Another process holds the name (maybe another account's): "Send to" cannot reach this tray.
        Err(e) => {
            crate::applog::emit(crate::applog::error(
                "ipc",
                &format!("the command pipe was not created: {e}"),
            ));
            return;
        }
    };
    loop {
        if server.connect().await.is_err() {
            match create(false) {
                Ok(s) => server = s,
                Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            }
            continue;
        }
        // Next instance first, so another request never finds the pipe busy
        // while this client is being served.
        let client = server;
        server = loop {
            match create(false) {
                Ok(s) => break s,
                Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            }
        };
        let (cmds, on_ui) = (cmds.clone(), on_ui.clone());
        tokio::spawn(async move {
            let mut client = client;
            // Bounded in size and time: a client that never finishes must not hold anything.
            let read = read_request(&mut client);
            let Ok(Some(request)) =
                tokio::time::timeout(std::time::Duration::from_secs(2), read).await
            else {
                return;
            };
            match decode(&request) {
                Some(Request::Pair) => {
                    let _ = cmds.send(Cmd::Pair);
                }
                Some(Request::Send(files)) => {
                    // Folders too; they are walked by the engine.
                    let files: Vec<_> = files.into_iter().filter(|f| f.exists()).collect();
                    if !files.is_empty() {
                        let _ = cmds.send(Cmd::SendFiles(None, files));
                    }
                }
                Some(Request::Text { link, text }) => {
                    let _ = cmds.send(Cmd::SendText {
                        text,
                        link,
                        to: None,
                    });
                }
                Some(
                    r @ (Request::SendClipboard
                    | Request::PullClipboard
                    | Request::Settings
                    | Request::Open
                    | Request::Menu
                    | Request::ShowScreen
                    | Request::HideScreen
                    | Request::StartCamera
                    | Request::StopCamera
                    | Request::AudioPhone
                    | Request::AudioPc
                    | Request::CameraWindow
                    | Request::Quit
                    | Request::Pause
                    | Request::Resume
                    | Request::ControlPhone),
                ) => on_ui(&r),
                #[cfg(feature = "test-hooks")]
                Some(Request::TestAnswer(a)) => {
                    crate::dialog_window::TEST_ANSWER.store(a, std::sync::atomic::Ordering::SeqCst);
                }
                None => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_second_launch_opens_the_main_window() {
        assert!(matches!(second_launch_ui(None, false), Some(Request::Open)));
        // A flag's own request wins.
        assert!(matches!(
            second_launch_ui(Some(Request::Settings), false),
            Some(Request::Settings)
        ));
        // --pair, --send-clipboard or --send: no window on top of that.
        assert!(second_launch_ui(None, true).is_none());
    }

    #[test]
    fn pull_clipboard_round_trips_through_the_pipe_text() {
        assert!(matches!(
            decode(&encode(&Request::PullClipboard)),
            Some(Request::PullClipboard)
        ));
        assert_eq!(encode(&Request::PullClipboard), "pull-clipboard\n");
    }

    /// Ruling P6: quit, pause, resume and phone control can be asked for without a click (device tests).
    #[test]
    fn the_new_requests_round_trip() {
        for (r, verb) in [
            (
                Request::Quit,
                "quit
",
            ),
            (
                Request::Pause,
                "pause
",
            ),
            (
                Request::Resume,
                "resume
",
            ),
            (
                Request::ControlPhone,
                "control-phone
",
            ),
        ] {
            assert_eq!(encode(&r), verb);
            assert_eq!(encode(&decode(verb).expect(verb)), verb);
        }
    }

    /// A release build has no way to answer a question from outside.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn a_test_answer_is_refused_without_test_hooks() {
        assert!(decode(
            "test-answer
2
"
        )
        .is_none());
    }

    #[test]
    fn decode_survives_random_text() {
        // Whatever another process writes into the pipe: no panic.
        let parts = [
            "send", "pair", "text", "open", "1", "0", "\n", "C:\\a", "", "\u{0}", "\u{e9}",
        ];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            let mut t = String::new();
            for _ in 0..seed % 9 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                t.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            let _ = decode(&t);
        }
    }

    #[test]
    fn requests_round_trip_and_garbage_is_rejected() {
        let r = Request::Send(vec![
            PathBuf::from(r"C:\a b\c.jpg"),
            PathBuf::from(r"D:\x.txt"),
        ]);
        match decode(&encode(&r)) {
            Some(Request::Send(f)) => assert_eq!(f.len(), 2),
            _ => panic!(),
        }
        assert!(matches!(decode("pair\n"), Some(Request::Pair)));
        assert!(matches!(
            decode(&encode(&Request::ShowScreen)),
            Some(Request::ShowScreen)
        ));
        assert!(matches!(
            decode(&encode(&Request::HideScreen)),
            Some(Request::HideScreen)
        ));
        assert!(matches!(
            decode(&encode(&Request::AudioPhone)),
            Some(Request::AudioPhone)
        ));
        assert!(matches!(
            decode(&encode(&Request::AudioPc)),
            Some(Request::AudioPc)
        ));
        assert!(matches!(
            decode(&encode(&Request::StartCamera)),
            Some(Request::StartCamera)
        ));
        assert!(matches!(
            decode(&encode(&Request::StopCamera)),
            Some(Request::StopCamera)
        ));
        assert!(matches!(
            decode(&encode(&Request::CameraWindow)),
            Some(Request::CameraWindow)
        ));
        assert!(decode("send\n").is_none());
        assert!(decode("rm -rf /\n").is_none());
        assert!(decode("").is_none());
    }

    /// Another account can create the pipe name first: nothing is written to a pipe that is not this user's.
    #[tokio::test]
    async fn only_this_users_pipe_is_written_to() {
        let name = format!(r"\\.\pipe\pb-owner-test-{}", std::process::id());
        let sa = owner_only().expect("security attributes");
        // SAFETY: `sa` lives for the rest of the process (leaked in `owner_only`).
        let _server = unsafe {
            ServerOptions::new().create_with_security_attributes_raw(&name, sa as *mut _)
        }
        .expect("test pipe");
        let client = std::fs::OpenOptions::new()
            .write(true)
            .open(&name)
            .expect("connect");
        assert!(owned_by_me(&client), "our own pipe");
        // Owned by the system, not by this user: stands in for another account's pipe.
        let system = std::env::var("SystemRoot").expect("SystemRoot");
        let theirs = std::fs::File::open(format!(r"{system}\System32\ntdll.dll")).expect("ntdll");
        assert!(!owned_by_me(&theirs));
    }
    #[test]
    fn a_second_launch_that_reaches_nobody_says_so() {
        assert!(super::unreached_notice(true).is_none());
        let d = super::unreached_notice(false).expect("a message");
        assert_eq!(d.primary, "Restart Relay");
        assert!(d.secondary.is_some(), "and a way to leave it");
    }
}

#[cfg(test)]
mod read_tests {
    use super::*;

    #[tokio::test]
    async fn requests_over_64_kb_arrive_whole() {
        let files: Vec<PathBuf> = (0..5000)
            .map(|i| PathBuf::from(format!(r"C:\Pictures\Holiday\{i:05} a picture.jpg")))
            .collect();
        let sent = encode(&Request::Send(files));
        assert!(sent.len() > 64 * 1024);
        let got = read_request(sent.as_bytes()).await.expect("whole");
        match decode(&got) {
            Some(Request::Send(f)) => assert_eq!(f.len(), 5000),
            _ => panic!("not a send"),
        }
        // Over the limit the request is refused, never cut in the middle of a path.
        let huge = vec![b'a'; MAX_REQUEST + 1];
        assert!(read_request(&huge[..]).await.is_none());
    }
}
