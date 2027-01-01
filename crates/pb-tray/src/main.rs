//! Phone Bridge tray app for Windows.
//!
//! pb-tray [--dir DIR] [--port N] [--name NAME] [--pair] [--test-auto-accept (test-hooks builds)]
//!
//! If the tray is already running, `--pair` and `--send-clipboard` are
//! forwarded to it (for keyboard shortcuts) and this process exits.
//! `--pair` opens a pairing code at start; `--test-auto-accept` accepts the
//! SAS without asking and exists only for automated tests.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod a11y;
#[cfg_attr(not(windows), allow(dead_code))]
mod about;
#[cfg_attr(not(windows), allow(dead_code))]
mod acl;
#[cfg_attr(not(windows), allow(dead_code))]
mod app_name;
#[cfg(windows)]
mod applog;
#[cfg(windows)]
mod applog_sys;
#[cfg(windows)]
mod audio;
#[cfg_attr(not(windows), allow(dead_code))]
mod audio_state;
#[cfg(windows)]
mod camera;
#[cfg(windows)]
mod camera_device;
#[cfg(windows)]
mod camera_fit;
#[cfg(windows)]
mod camera_preview;
#[cfg(windows)]
mod camera_register;
#[cfg_attr(not(windows), allow(dead_code))]
mod camera_status;
#[cfg(windows)]
mod camera_window;
#[cfg_attr(not(windows), allow(dead_code))]
mod clip_access;
#[cfg_attr(not(windows), allow(dead_code))]
mod clip_auto;
#[cfg(any(windows, test))]
mod clip_fanout;
#[cfg(windows)]
mod clip_image;
#[cfg(windows)]
mod clip_pull;
#[cfg(any(windows, test))]
mod clip_retry;
#[cfg(windows)]
mod contact_line;
#[cfg(windows)]
mod control;
#[cfg(windows)]
mod copied;
#[cfg(windows)]
mod core;
#[cfg(windows)]
mod d2d;
#[cfg_attr(not(windows), allow(dead_code))]
mod devices;
#[cfg(windows)]
mod diagnose;
#[cfg(windows)]
mod dialog_window;
#[cfg(windows)]
mod drag_out;
#[cfg(windows)]
mod drop_target;
#[cfg_attr(not(windows), allow(dead_code))]
mod ease;
#[cfg(windows)]
mod fluent;
#[cfg(windows)]
mod flyout;
#[cfg(windows)]
mod flyout_tiles;
#[cfg_attr(not(windows), allow(dead_code))]
mod focus;
#[cfg(windows)]
mod frame_clock;
#[cfg(windows)]
mod frost;
#[cfg(windows)]
mod hint;
#[cfg(windows)]
mod ipc;
#[cfg(windows)]
mod kept;
#[cfg(windows)]
mod lens;
#[cfg(windows)]
mod link_open;
#[cfg(windows)]
mod main_window;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod menu_model;
#[cfg_attr(not(windows), allow(dead_code))]
mod motw;
#[cfg_attr(not(windows), allow(dead_code))]
mod neighbor;
mod netpath;
mod netprofile;
#[cfg(windows)]
mod netsample;
mod netwatch;
#[cfg_attr(not(windows), allow(dead_code))]
mod notify;
#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod pause;
#[cfg(windows)]
mod pc_mute;
#[cfg_attr(not(windows), allow(dead_code))]
mod pipe;
#[cfg_attr(not(windows), allow(dead_code))]
mod portable;
#[cfg_attr(not(windows), allow(dead_code))]
mod qr;
#[cfg(windows)]
mod qr_window;
mod queue;
#[cfg_attr(not(windows), allow(dead_code))]
mod stale;
// Its only caller is the Windows tray window; elsewhere the module is built for its tests only.
#[cfg_attr(not(windows), allow(dead_code))]
mod receive_batch;
#[cfg(windows)]
mod relaunch;
#[cfg(windows)]
mod run_entry;
#[cfg(windows)]
mod screen_decode;
#[cfg_attr(not(windows), allow(dead_code))]
mod screen_end;
#[cfg_attr(not(windows), allow(dead_code))]
mod screen_geom;
#[cfg(windows)]
mod screen_render;
#[cfg(windows)]
mod screen_window;
#[cfg_attr(not(windows), allow(dead_code))]
mod settings;
#[cfg_attr(not(windows), allow(dead_code))]
mod settings_groups;
#[cfg_attr(not(windows), allow(dead_code))]
mod settings_rows;
#[cfg(windows)]
mod share;
#[cfg_attr(not(windows), allow(dead_code))]
mod shared_text;
#[cfg(windows)]
mod starts;
#[cfg(windows)]
mod status;
#[cfg(windows)]
mod still;
#[cfg_attr(not(windows), allow(dead_code))]
mod strings;
#[cfg(windows)]
mod taskbar;
#[cfg_attr(not(windows), allow(dead_code))]
mod timeline;
#[cfg(windows)]
#[allow(dead_code)] // used from Task 8 (the main window)
mod titlebar;
#[cfg(windows)]
mod toast;
#[cfg_attr(not(windows), allow(dead_code))]
mod toast_images;
#[cfg_attr(not(windows), allow(dead_code))]
mod toast_xml;
#[cfg(windows)]
mod transfer_window;
mod transfers;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod update_check;
#[cfg(windows)]
mod update_http;
// Generated; some tokens (spacing, other durations) are used by the widgets (pages use them from Task 8 on).
mod look;
#[cfg(all(test, windows))]
mod review_samples;
#[cfg(windows)]
mod search_box;
#[cfg_attr(not(windows), allow(dead_code))]
mod search_view;
mod snapshot;
#[allow(dead_code)]
mod tokens;
mod tokens_rules;
#[cfg(windows)]
mod ui;
mod unlock;
#[cfg(windows)]
// Used from Task 8 on (the pages).
#[allow(dead_code)]
mod widgets;

#[cfg(not(windows))]
fn main() {
    eprintln!("pb-tray runs on Windows only");
}

/// What Windows Settings calls this PC. `COMPUTERNAME` is the old form of it, cut after 15 letters.
#[cfg(windows)]
#[allow(unsafe_code)]
fn pc_name() -> String {
    use windows::{
        core::PWSTR,
        Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW},
    };
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: the buffer outlives the call, which writes at most `len` characters and sets `len` to their number.
    let got = unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    got.ok()
        .map(|()| String::from_utf16_lossy(&buf[..len as usize]))
        .filter(|n| !n.is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "PC".into())
}

#[cfg(all(test, windows))]
mod pc_name_tests {
    #[test]
    fn the_pc_goes_by_its_whole_name() {
        let whole = super::pc_name().to_lowercase();
        let short = std::env::var("COMPUTERNAME").unwrap().to_lowercase();
        assert!(whole.starts_with(&short), "{whole} is not {short}");
        assert!(!whole.contains('\0') && whole.trim() == whole);
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn single_instance() -> bool {
    use windows::{
        core::w,
        Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateMutexW,
        },
    };
    // SAFETY: named mutex lives for the whole process (handle intentionally kept).
    unsafe {
        let ok = CreateMutexW(None, true, w!("Local\\PhoneBridgeTray")).is_ok();
        ok && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[cfg(windows)]
fn main() {
    // DLLs Relay loads by name come from System32 only, never from its own
    // folder, where another account could have put one (M1.8).
    #[allow(unsafe_code)]
    // SAFETY: a process-wide setting, made before anything else runs.
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
    // `Relay.exe --version` exits at once: CI starts it next to planted DLLs
    // to prove none of them is loaded from Relay's folder.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        return;
    }
    use std::{
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    // The elevated camera helpers run on their own, before anything else.
    {
        let argv: Vec<String> = std::env::args().skip(1).collect();
        if argv.iter().any(|a| a == "--register-camera") {
            let sid = argv
                .iter()
                .position(|a| a == "--for-sid")
                .and_then(|i| argv.get(i + 1))
                .cloned()
                .unwrap_or_default();
            std::process::exit(camera_register::register_elevated(&sid));
        }
        if argv.iter().any(|a| a == "--unregister-camera") {
            let any = argv.iter().any(|a| a == "--any");
            std::process::exit(camera_register::unregister_elevated(any));
        }
    }
    let default_dir = portable::pick_default_dir(
        &std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir),
        |p| p.is_dir(),
    );
    let portable_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().and_then(portable::data_dir));
    let mut opts = core::Options {
        dir: portable_dir.unwrap_or_else(|| default_dir.clone()),
        port: 47200,
        name: pc_name(),
        pair_on_start: false,
    };
    let mut auto_accept = false;
    let mut send_clipboard = false;
    let mut open_received = false;
    let mut pick = false;
    let mut ui_request: Option<ipc::Request> = None;
    let mut send_files: Vec<PathBuf> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dir" => opts.dir = args.next().map(PathBuf::from).unwrap_or(opts.dir),
            "--port" => {
                opts.port = args
                    .next()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(opts.port)
            }
            "--name" => opts.name = args.next().unwrap_or(opts.name),
            "--pair" => opts.pair_on_start = true,
            a if is_test_auto_accept(a) => auto_accept = true,
            "--send-clipboard" => send_clipboard = true,
            // The jump list's own two: pick here and hand the files on, or open the folder and be done.
            "--send-files" => pick = true,
            "--open-received" => open_received = true,
            "--pull-clipboard" => ui_request = Some(ipc::Request::PullClipboard),
            "--settings" => ui_request = Some(ipc::Request::Settings),
            "--open" => ui_request = Some(ipc::Request::Open),
            "--menu" => ui_request = Some(ipc::Request::Menu),
            "--show-screen" => ui_request = Some(ipc::Request::ShowScreen),
            "--hide-screen" => ui_request = Some(ipc::Request::HideScreen),
            "--camera-window" => ui_request = Some(ipc::Request::CameraWindow),
            "--start-camera" => ui_request = Some(ipc::Request::StartCamera),
            "--stop-camera" => ui_request = Some(ipc::Request::StopCamera),
            "--audio-phone" => ui_request = Some(ipc::Request::AudioPhone),
            "--audio-pc" => ui_request = Some(ipc::Request::AudioPc),
            "--quit" => ui_request = Some(ipc::Request::Quit),
            "--pause" => ui_request = Some(ipc::Request::Pause),
            "--resume" => ui_request = Some(ipc::Request::Resume),
            "--control-phone" => ui_request = Some(ipc::Request::ControlPhone),
            // once | always | deny | ask: how the next consent questions answer themselves (test builds only).
            #[cfg(feature = "test-hooks")]
            "--test-answer" => {
                ui_request = args
                    .next()
                    .and_then(|a| match a.as_str() {
                        "ask" => Some(0),
                        "once" => Some(1),
                        "always" => Some(2),
                        "deny" => Some(3),
                        _ => None,
                    })
                    .map(ipc::Request::TestAnswer)
            }
            a if is_test_audio_synth(a) => {
                audio::TEST_SYNTH.store(true, std::sync::atomic::Ordering::Relaxed)
            }
            // Everything after --send is a file (Explorer "Send to" passes paths).
            "--send" => send_files.extend(args.by_ref().map(send_path)),
            _ => {}
        }
    }
    relaunch::set(relaunch::args_for(&opts.dir, &default_dir, &opts.name));
    if open_received {
        let dir = settings::Settings::load(&opts.dir.join("settings.txt")).save_dir;
        let _ = std::fs::create_dir_all(&dir);
        if !ui::shell_open(&dir.to_string_lossy(), None) {
            std::process::exit(1);
        }
        return;
    }
    taskbar::name_process();
    // Crisp text and correct sizes on scaled displays.
    #[allow(unsafe_code)]
    // SAFETY: called once at startup before any window exists.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    // After the DPI call: no window may exist before it, and this process can go on to be the tray.
    if pick {
        send_files = ui::pick_files();
        if send_files.is_empty() {
            return;
        }
    }
    // Started by the Windows share sheet: hand the item to the running tray
    // (starting it if needed), tell Windows we are done, and exit.
    if let Some(share) = share::take() {
        let req = match &share.item {
            share::Shared::Files(f) if f.is_empty() => {
                share.failed("Only files on this PC can be sent");
                std::process::exit(1);
            }
            share::Shared::Files(f) => ipc::Request::Send(f.clone()),
            share::Shared::Text(t) => ipc::Request::Text {
                link: false,
                text: t.clone(),
            },
            share::Shared::Link(u) => ipc::Request::Text {
                link: true,
                text: u.clone(),
            },
        };
        let mut ok = ipc::send_request(&req);
        if !ok {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe)
                    .args(relaunch::args())
                    .spawn();
            }
            for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if ipc::send_request(&req) {
                    ok = true;
                    break;
                }
            }
        }
        if ok {
            share.done();
        } else {
            share.failed("Relay is not running");
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    if !single_instance() {
        // Hand the request to the running tray over its local pipe.
        let other = opts.pair_on_start || send_clipboard || !send_files.is_empty();
        let ui_request = ipc::second_launch_ui(ui_request, other);
        let mut ok = true;
        // A Relay that is still starting has no pipe yet: give it a moment before saying it took nothing.
        let send = |r: &ipc::Request| {
            (0..30).any(|n| {
                if n > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                ipc::send_request(r)
            })
        };
        if opts.pair_on_start {
            ok &= send(&ipc::Request::Pair);
        }
        if send_clipboard {
            ok &= send(&ipc::Request::SendClipboard);
        }
        if let Some(r) = &ui_request {
            // The running tray raises a window for it: let it take the
            // foreground from this (foreground) process.
            #[allow(unsafe_code)]
            // SAFETY: plain call; failure only means the window may flash in
            // the taskbar instead of coming forward.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                    windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                );
            }
            ok &= send(r);
        }
        if !send_files.is_empty() {
            ok &= send(&ipc::Request::Send(send_files));
        }
        // A script or installer asking a stuck Relay to quit must not wait for a click.
        let quitting = matches!(ui_request, Some(ipc::Request::Quit));
        if let Some(notice) = ipc::unreached_notice(ok || quitting) {
            let (answer, answered) = std::sync::mpsc::channel();
            dialog_window::ask(notice, move |yes| {
                let _ = answer.send(yes);
            });
            if answered.recv() == Ok(true) {
                ui::restart_other();
            }
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    let _ = std::fs::create_dir_all(&opts.dir);
    // Only this user, SYSTEM and Administrators may read or change the data
    // (the identity key and the trusted devices), wherever it was unpacked.
    let protected = ipc::user_sid().is_some_and(|sid| {
        camera_register::set_dacl(&opts.dir, &portable::data_dir_sddl(&sid)).is_ok()
    });
    let log = core::Log::open(opts.dir.join("tray.log"));
    if !protected {
        log.line("DATA folder permissions couldn't be restricted");
    }
    // Idle almost always: run on efficient cores at low clock.
    if let Err(e) = pb_platform_win::power::set_eco_qos(true) {
        log.line(&format!("EcoQoS unavailable: {e}"));
    }

    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
    let ipc_tx = cmd_tx.clone();
    let peers: core::Peers = Arc::new(Mutex::new(Vec::new()));
    let settings_path = opts.dir.join("settings.txt");
    // Relay ran here before if it already has an identity or pairings: older settings files
    // (no version) are migrated once, so a new default can't move an existing install's folders.
    let migrate_cx = settings::MigrateCtx {
        existing_install: opts.dir.join("peers.txt").exists()
            || opts.dir.join("identity.sealed").exists()
            || opts.dir.join("identity.key").exists(),
        home: std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir),
    };
    let settings: core::SharedSettings = Arc::new(Mutex::new(
        settings::Settings::load_and_migrate(&settings_path, &migrate_cx),
    ));
    #[cfg(windows)]
    if let Ok(s) = settings.lock() {
        toast::set_own_expiry(toast_xml::own_toast_secs(
            s.note_expire,
            s.note_expire_after,
        ));
    }
    if settings.lock().map(|s| s.save_blocked).unwrap_or(false) {
        log.line("SETTINGS couldn't be read: running on defaults, settings.txt left unchanged");
    }
    // A note left by a Relay that was killed while it kept this PC quiet: put the speakers back first.
    #[cfg(windows)]
    pc_mute::init(&opts.dir);
    // An old "Phone Bridge" Start-with-Windows entry for this exe is renamed to Relay.
    #[cfg(windows)]
    if let Some(l) = ui::migrate_startup_entry() {
        log.line(&l);
    }
    fluent::set_theme(settings.lock().map(|s| s.theme).unwrap_or(0));
    fluent::set_look(settings.lock().map(|s| s.look).unwrap_or(0));
    {
        let (want, keep) = settings
            .lock()
            .map(|s| (s.log_dir.clone(), s.keep_logs))
            .unwrap_or_default();
        match applog::init(&want, keep) {
            Some(dir) => {
                applog::install_panic_hook();
                if let Some(lg) = applog::handle() {
                    netsample::start(lg.clone());
                }
                log.line(&format!("LOGS folder {}", dir.display()));
            }
            None => log.line("LOGS couldn't be opened; structured logs are off"),
        }
    }
    {
        let (keep, keep_text) = settings
            .lock()
            .map(|s| (s.keep_history, s.text_keep()))
            .unwrap_or((true, timeline::Keep::Forever));
        let tl_log = log.clone();
        timeline::init(
            &opts.dir,
            Box::new(pb_platform_win::Dpapi),
            keep,
            keep_text,
            move |m| tl_log.line(m),
        );
        // Tells the history whether this PC has a lock (off this thread: it asks Windows Hello).
        std::thread::spawn(unlock::current_availability);
    }
    let show_text = settings.lock().is_ok_and(|s| s.show_text);
    kept::with(|k| k.set_all(show_text));
    let hwnd = match ui::create(
        cmd_tx.clone(),
        peers.clone(),
        auto_accept,
        log.clone(),
        settings.clone(),
        settings_path,
    ) {
        Ok(h) => h,
        Err(e) => {
            log.line(&format!("couldn't create tray icon: {e}"));
            return;
        }
    };
    // The very first run: open the window, which offers Pair a phone, instead of only a tray icon.
    if !migrate_cx.existing_install && !opts.pair_on_start {
        ui::post_command(hwnd, ui::ID_OPEN_MAIN);
    }
    // Unpacked where other accounts can change it (say C:\Relay): say so once.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    if let (Some(sid), Some(dir)) = (ipc::user_sid(), exe_dir) {
        if !acl::folder_is_safe(&dir, &sid) {
            log.line("FOLDER other accounts can change Relay's folder");
            ui::post_event(
                hwnd,
                core::UiEvent::Info(
                    "Other accounts on this PC can change Relay's folder. Move the Relay folder \
                     into your own user folder (for example Downloads)"
                        .into(),
                ),
            );
        }
    }

    // A jump list task picked while Relay was not running.
    if let Some(r @ (ipc::Request::ShowScreen | ipc::Request::Pause)) = &ui_request {
        ui::post_command(hwnd, command_of(r));
    }

    // Started by Explorer "Send to" (or with --send) while no tray ran:
    // queue the files; the core sends them once it is up.
    if !send_files.is_empty() {
        let _ = cmd_tx.send(core::Cmd::SendFiles(None, send_files));
    }

    let core_log = log.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.spawn(ipc::serve(ipc_tx, move |r| {
            ui::post_command(hwnd, command_of(r))
        }));
        let result = rt.block_on(core::run(
            opts,
            cmd_rx,
            peers,
            settings,
            core_log.clone(),
            move |e| ui::post_event(hwnd, e),
        ));
        if let Err(e) = result {
            core_log.line(&format!("FATAL {e}"));
            ui::core_failed(hwnd, e.to_string());
        }
    });
    log.line("tray started");
    ui::message_loop();
    log.line("tray exiting");
    applog::flush();
}

#[cfg_attr(not(windows), allow(dead_code))]
/// `--test-auto-accept` confirms pairing by itself, for automated tests. It
/// exists only in builds with the `test-hooks` feature: a release Relay must
/// never skip that question.
#[cfg(feature = "test-hooks")]
fn is_test_auto_accept(arg: &str) -> bool {
    arg == "--test-auto-accept"
}

#[cfg_attr(not(windows), allow(dead_code))]
#[cfg(not(feature = "test-hooks"))]
fn is_test_auto_accept(_: &str) -> bool {
    false
}

/// `--test-audio-synth` plays test audio and skips the PC's audio question:
/// `test-hooks` builds only.
#[cfg_attr(not(windows), allow(dead_code))]
#[cfg(feature = "test-hooks")]
fn is_test_audio_synth(arg: &str) -> bool {
    arg == "--test-audio-synth"
}

#[cfg_attr(not(windows), allow(dead_code))]
#[cfg(not(feature = "test-hooks"))]
fn is_test_audio_synth(_: &str) -> bool {
    false
}

#[cfg(all(test, not(feature = "test-hooks")))]
mod test_hooks_absent {
    /// A release Relay must never confirm a pairing by itself.
    /// Test audio skips the PC's audio question: never in a release.
    #[test]
    fn test_audio_synth_flag_is_ignored_without_test_hooks() {
        assert!(!super::is_test_audio_synth("--test-audio-synth"));
    }

    #[test]
    fn test_auto_accept_flag_is_ignored_without_test_hooks() {
        assert!(!super::is_test_auto_accept("--test-auto-accept"));
    }
}

/// The command a running Relay does for a request from another start of it.
#[cfg(windows)]
fn command_of(r: &ipc::Request) -> usize {
    match r {
        ipc::Request::Settings => ui::ID_SETTINGS,
        ipc::Request::Open => ui::ID_OPEN_MAIN,
        ipc::Request::Menu => ui::ID_MENU,
        ipc::Request::PullClipboard => ui::ID_PULL_CLIPBOARD,
        ipc::Request::ShowScreen => ui::ID_SCREEN_SHOW,
        ipc::Request::HideScreen => ui::ID_SCREEN_HIDE,
        ipc::Request::CameraWindow => ui::ID_CAMERA_WINDOW,
        ipc::Request::StartCamera => ui::ID_CAMERA_START,
        ipc::Request::StopCamera => ui::ID_CAMERA_STOP,
        ipc::Request::AudioPhone => menu_model::ID_AUDIO_PHONE,
        ipc::Request::AudioPc => menu_model::ID_AUDIO_PC,
        ipc::Request::Quit => ui::ID_QUIT,
        ipc::Request::Pause => ui::ID_PAUSE_SET,
        ipc::Request::Resume => ui::ID_RESUME_SET,
        ipc::Request::ControlPhone => ui::ID_CONTROL,
        _ => ui::ID_SEND_CLIPBOARD,
    }
}

/// A `--send` argument as the path handed on: whole, from the folder this launch was made in, because a running
/// Relay that receives it has another one.
#[cfg(windows)]
fn send_path(arg: String) -> std::path::PathBuf {
    std::path::absolute(&arg).unwrap_or_else(|_| std::path::PathBuf::from(arg))
}

#[cfg(all(test, windows))]
mod send_path_tests {
    use super::*;

    /// `Relay.exe --send photo.jpg` did nothing while Relay ran: the running copy looked for the file from its own
    /// folder. The path is made whole before it is handed over.
    #[test]
    fn a_relative_path_is_made_whole_before_it_is_handed_over() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(send_path("photo.jpg".into()), cwd.join("photo.jpg"));
        let whole = cwd.join("a b").join("c.txt");
        assert_eq!(send_path(whole.to_string_lossy().into_owned()), whole);
    }
}
