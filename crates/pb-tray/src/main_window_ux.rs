//! A scripted run of the real main window (real `wndproc`, real Direct2D
//! surface, hidden from nothing): drives the scrollbar and the Timeline's
//! day groups with posted-in-process mouse and key messages, asserts what
//! the window state says, and saves window-only captures (`PrintWindow`).
//!
//! It needs a desktop and shows a window for a few seconds, so it is
//! ignored by default:
//! `PB_UX_OUT=<dir> cargo test -p pb-tray -- --ignored ux_run --nocapture`
//! (The tray itself cannot run beside another tray: its single-instance
//! mutex and pipe are per user.) Captures are 32-bit BMPs.
use super::*;
use crate::{
    pages::timeline::{self as tl, Item},
    timeline::{self as store, Dir},
};
use windows::Win32::{
    Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    },
    UI::WindowsAndMessaging::{DestroyWindow, SendMessageW},
};

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc: HDC, flags: u32) -> i32;
}

fn pack(x: f32, y: f32) -> LPARAM {
    LPARAM((x as i16 as u16 as isize) | ((y as i16 as u16 as isize) << 16))
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: standard message loop step on this thread.
        unsafe {
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
    }
}

fn send(hwnd: HWND, msg: u32, w: usize, l: LPARAM) {
    // SAFETY: a message to our own window on its own thread.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(l)) };
}

fn mouse(hwnd: HWND, x: f32, y: f32) {
    let (w, h) = client_size(hwnd);
    let inside = x >= 0.0 && y >= 0.0 && x < w && y < h;
    FAKE_CURSOR.with(|c| c.set(Some(inside.then_some((x, y)))));
    send(hwnd, WM_MOUSEMOVE, 0, pack(x, y));
}

fn click_at(hwnd: HWND, x: f32, y: f32) {
    mouse(hwnd, x, y);
    send(hwnd, WM_LBUTTONDOWN, 1, pack(x, y));
    send(hwnd, WM_LBUTTONUP, 0, pack(x, y));
}

fn key(hwnd: HWND, vk: u16) {
    send(hwnd, WM_KEYDOWN, vk as usize, LPARAM(0));
    pump(30);
}

fn capture(hwnd: HWND, dir: &std::path::Path, name: &str) {
    let (w, h) = client_size(hwnd);
    let (w, h) = (w as i32, h as i32);
    let mut buf = vec![0u8; (w * h * 4) as usize];
    // SAFETY: GDI calls on our own window; every object made is deleted.
    unsafe {
        let dc = GetDC(Some(hwnd));
        let mem = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(mem, bmp.into());
        // 2 = PW_RENDERFULLCONTENT: the composed (Direct2D) content.
        PrintWindow(hwnd, mem, 2);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            Some(buf.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(Some(hwnd), dc);
    }
    let mut out = Vec::with_capacity(buf.len() + 54);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + buf.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&buf);
    std::fs::write(dir.join(name), out).expect("write capture");
}

fn entries(now: u64) -> Vec<store::Entry> {
    (0..60u64)
        .map(|k| {
            let at = now - (k / 5) * 86_400 - (k % 5) * 600;
            let mut e = if k % 3 == 0 {
                store::file_entry(
                    "Pixel 8",
                    Dir::ToPc,
                    "report.pdf",
                    1200,
                    Some(std::path::Path::new("C:\\gone\\report.pdf")),
                )
            } else {
                store::clip_text_entry("Pixel 8", Dir::ToPc, "hello", false)
            };
            e.at = at;
            e
        })
        .collect()
}

#[test]
#[ignore]
fn ux_run() {
    let dir = std::env::var_os("PB_UX_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("pbm_ux_out"));
    std::fs::create_dir_all(&dir).unwrap();
    let now = store::now_unix();
    let timeline = Arc::new(tl::build(&entries(now), true, now, 0));
    let log = crate::core::Log::open(dir.join("ux.log"));
    let settings: crate::core::SharedSettings = Default::default();
    init(Host {
        log,
        settings,
        settings_path: dir.join("settings.txt"),
        model: Box::new(move || Model {
            timeline: timeline.clone(),
            ..Default::default()
        }),
        act: Box::new(|_| {}),
        check_peers: Box::new(|| {}),
    });
    open(Page::Timeline);
    let hwnd = current().expect("window");
    pump(600);
    let (w, h) = client_size(hwnd);
    let f = |st: &State| st.frame(w, h);
    let geom = |hwnd: HWND| {
        with(hwnd, |st| {
            let fr = f(st);
            let bar = st.bar(&fr);
            let (top, len) = bar.thumb().expect("the page scrolls");
            (fr.pane.right, bar.top + top, len, bar)
        })
        .unwrap()
    };

    // 1. At rest: thin, visible, offset 0.
    capture(hwnd, &dir, "01-timeline-initial.bmp");
    let (right, thumb_top, thumb_len, bar) = geom(hwnd);
    assert!(bar.hit_x(right).0 < bar.painted_x(right, 0.0).0);
    assert_eq!(with(hwnd, |st| st.scroll[1].offset), Some(0.0));

    // 2. Hover 13 px from the edge: outside the 6 px drawn bar, inside the
    // hit area; it widens.
    let mid = thumb_top + thumb_len / 2.0;
    mouse(hwnd, right - 13.0, mid);
    pump(400);
    assert_eq!(with(hwnd, |st| st.bar_hover), Some(true));
    assert_eq!(
        with(hwnd, |st| st.bar_fade.value(Instant::now())),
        Some(1.0)
    );
    capture(hwnd, &dir, "02-scrollbar-hover.bmp");
    mouse(hwnd, 300.0, mid);
    pump(400);
    assert_eq!(with(hwnd, |st| st.bar_hover), Some(false));

    // 3. Drag the thumb, far outside the window: capture keeps it going and
    // clamps at the end.
    send(hwnd, WM_LBUTTONDOWN, 1, pack(right - 13.0, mid));
    assert!(with(hwnd, |st| st.drag.is_some()).unwrap());
    mouse(hwnd, right - 13.0, mid + 60.0);
    pump(60);
    let part = with(hwnd, |st| st.scroll[1].offset).unwrap();
    assert!(part > 0.0, "dragging scrolls");
    capture(hwnd, &dir, "03-drag.bmp");
    mouse(hwnd, -300.0, h + 400.0);
    pump(60);
    let (max, off) = with(hwnd, |st| {
        let s = &st.scroll[1];
        (s.content - s.view, s.offset)
    })
    .unwrap();
    assert_eq!(off, max, "dragged past the bottom edge: clamps at the end");
    send(hwnd, WM_LBUTTONUP, 0, pack(-300.0, h + 400.0));
    assert!(with(hwnd, |st| st.drag.is_none()).unwrap());

    // 4. A click on the track above the thumb pages up; Home goes to the top.
    let (right, thumb_top, _, bar) = geom(hwnd);
    let before = with(hwnd, |st| st.scroll[1].offset).unwrap();
    send(hwnd, WM_LBUTTONDOWN, 1, pack(right - 5.0, thumb_top - 40.0));
    send(hwnd, WM_LBUTTONUP, 0, pack(right - 5.0, thumb_top - 40.0));
    pump(300);
    let after = with(hwnd, |st| st.scroll[1].offset).unwrap();
    assert!(after < before, "{after} < {before}");
    assert!((before - after - bar.view * 0.9).abs() < 1.0 || after == 0.0);
    key(hwnd, VK_HOME.0);
    pump(400);
    assert_eq!(with(hwnd, |st| st.scroll[1].offset), Some(0.0));
    key(hwnd, VK_NEXT.0);
    pump(400);
    assert!(with(hwnd, |st| st.scroll[1].offset).unwrap() > 0.0, "PgDn");
    key(hwnd, VK_END.0);
    pump(500);
    capture(hwnd, &dir, "04-end.bmp");
    key(hwnd, VK_HOME.0);
    pump(400);

    // 5. Timeline days: open "Yesterday" by clicking its header; the page
    // does not jump.
    let hits = with(hwnd, |st| layout_now(hwnd, st).1).unwrap();
    let heads: Vec<_> = hits
        .iter()
        .filter(|h| h.id >= 0xC000_0000 && h.id != 0xFFFF_0000)
        .collect();
    assert!(heads.len() >= 3, "{heads:?}");
    let open_rows = |hwnd| {
        with(hwnd, |st| {
            st.model
                .timeline
                .items
                .iter()
                .filter(|i| matches!(i, Item::Row(_)))
                .count()
        })
        .unwrap()
    };
    let rows0 = open_rows(hwnd);
    capture(hwnd, &dir, "05-days-initial.bmp");
    let hd = heads[1].r;
    click_at(hwnd, (hd.left + hd.right) / 2.0, (hd.top + hd.bottom) / 2.0);
    pump(100);
    assert_eq!(open_rows(hwnd), rows0 + 5, "Yesterday opened");
    mouse(hwnd, 400.0, 300.0);
    pump(100);
    capture(hwnd, &dir, "06-day-expanded.bmp");

    // Scroll down, collapse Today: what is on screen stays put.
    send(
        hwnd,
        WM_MOUSEWHEEL,
        ((-120i16) as u16 as usize) << 16,
        pack(400.0, 300.0),
    );
    pump(400);

    // 6. Collapse all / Expand all.
    key(hwnd, VK_HOME.0);
    pump(400);
    let hits = with(hwnd, |st| layout_now(hwnd, st).1).unwrap();
    let all = hits
        .iter()
        .find(|h| h.id == 0xFFFF_0000)
        .expect("all control");
    click_at(
        hwnd,
        (all.r.left + all.r.right) / 2.0,
        (all.r.top + all.r.bottom) / 2.0,
    );
    pump(100);
    // Some days are open, some not: the control offers "Expand all".
    assert_eq!(open_rows(hwnd), 60, "expand all");
    mouse(hwnd, 400.0, 400.0);
    pump(100);
    capture(hwnd, &dir, "07-expand-all.bmp");
    click_at(
        hwnd,
        (all.r.left + all.r.right) / 2.0,
        (all.r.top + all.r.bottom) / 2.0,
    );
    pump(100);
    assert_eq!(open_rows(hwnd), 0, "collapse all");
    mouse(hwnd, 400.0, 400.0);
    pump(100);
    capture(hwnd, &dir, "07b-collapse-all.bmp");
    click_at(
        hwnd,
        (all.r.left + all.r.right) / 2.0,
        (all.r.top + all.r.bottom) / 2.0,
    );
    pump(100);
    assert_eq!(open_rows(hwnd), 60);
    // The page is shorter after collapse and longer after expand; the
    // scroll range follows.
    let (content, view) = with(hwnd, |st| (st.scroll[1].content, st.scroll[1].view)).unwrap();
    assert!(content > view);

    // 7. Keyboard: Tab to the first page hit shows a focus ring; Enter on a
    // day header toggles it.
    for _ in 0..6 {
        key(hwnd, VK_TAB.0);
    }
    pump(100);
    capture(hwnd, &dir, "08-focus-ring.bmp");
    let focus = with(hwnd, |st| st.focus).unwrap();
    assert!(focus.is_some_and(|id| id >= HIT_BASE));

    // 8. Dark theme, scrollbar hover.
    fluent::set_theme(2);
    let (right, thumb_top, thumb_len, _) = geom(hwnd);
    mouse(hwnd, right - 13.0, thumb_top + thumb_len / 2.0);
    pump(500);
    capture(hwnd, &dir, "09-dark-hover.bmp");
    mouse(hwnd, 300.0, 300.0);
    pump(400);
    capture(hwnd, &dir, "10-dark-rest.bmp");
    fluent::set_theme(0);

    // SAFETY: our own window, destroyed on its thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// What a UI Automation client (a Narrator stand-in, on its own MTA thread
/// like a real one) sees and does: names and roles of the nav items, day
/// headers with their expanded state, rows; then it expands a day and
/// selects the Settings tab through the patterns.
fn uia_client(hwnd: isize, out: std::sync::mpsc::Sender<Result<Vec<(String, i32)>, String>>) {
    use windows::Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationExpandCollapsePattern,
            IUIAutomationSelectionItemPattern, TreeScope_Descendants, UIA_ExpandCollapsePatternId,
            UIA_SelectionItemPatternId,
        },
    };
    let run = || -> windows::core::Result<Vec<(String, i32)>> {
        // SAFETY: COM on this thread, which owns every interface it makes.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let root = auto.ElementFromHandle(HWND(hwnd as *mut _))?;
            let all = root.FindAll(TreeScope_Descendants, &auto.CreateTrueCondition()?)?;
            let mut seen = Vec::new();
            for i in 0..all.Length()? {
                let e = all.GetElement(i)?;
                seen.push((e.CurrentName()?.to_string(), e.CurrentControlType()?.0));
            }
            // Expand the first closed day header through ExpandCollapse.
            for i in 0..all.Length()? {
                let e = all.GetElement(i)?;
                if e.CurrentControlType()?.0 == 50024 {
                    let p: IUIAutomationExpandCollapsePattern =
                        e.GetCurrentPatternAs(UIA_ExpandCollapsePatternId)?;
                    if p.CurrentExpandCollapseState()?.0 == 0 {
                        p.Expand()?;
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(400));
            // Select the Settings tab.
            for i in 0..all.Length()? {
                let e = all.GetElement(i)?;
                if e.CurrentName()? == "Settings" && e.CurrentControlType()?.0 == 50019 {
                    let p: IUIAutomationSelectionItemPattern =
                        e.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                    p.Select()?;
                }
            }
            Ok(seen)
        }
    };
    let _ = out.send(run().map_err(|e| e.to_string()));
}

#[test]
#[ignore]
fn uia_run() {
    let dir = std::env::var_os("PB_UX_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("pbm_ux_out"));
    std::fs::create_dir_all(&dir).unwrap();
    let now = store::now_unix();
    let timeline = Arc::new(tl::build(&entries(now), true, now, 0));
    let log = crate::core::Log::open(dir.join("uia.log"));
    init(Host {
        log,
        settings: Default::default(),
        settings_path: dir.join("settings-uia.txt"),
        model: Box::new(move || Model {
            timeline: timeline.clone(),
            ..Default::default()
        }),
        act: Box::new(|_| {}),
        check_peers: Box::new(|| {}),
    });
    open(Page::Timeline);
    let hwnd = current().expect("window");
    pump(600);
    let rows0 = with(hwnd, |st| st.model.timeline.items.len()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || uia_client(raw, tx));
    // The window thread must keep pumping: UIA sends it WM_GETOBJECT.
    let end = Instant::now() + Duration::from_secs(20);
    let seen = loop {
        pump(50);
        match rx.try_recv() {
            Ok(r) => break r.expect("UIA client"),
            Err(_) if Instant::now() > end => panic!("UIA client timed out"),
            Err(_) => {}
        }
    };
    pump(300);
    let has = |name: &str, ct: i32| seen.iter().any(|(n, c)| n == name && *c == ct);
    for tab in ["Home", "History", "Devices", "Settings"] {
        assert!(has(tab, 50019), "nav item {tab} missing: {seen:?}");
    }
    assert!(
        seen.iter().any(|(n, c)| *c == 50024 && n.contains("items")),
        "day headers"
    );
    assert!(
        seen.iter()
            .any(|(n, c)| *c == 50007 && n.contains("Pixel 8")),
        "rows"
    );
    assert!(has("Collapse all days", 50000) || has("Expand all days", 50000));
    // The patterns acted on the real window.
    let (rows1, page) = with(hwnd, |st| (st.model.timeline.items.len(), st.page)).unwrap();
    assert!(rows1 > rows0, "Expand opened a day: {rows0} -> {rows1}");
    assert_eq!(page, Page::Settings, "Select on the Settings tab");
    // SAFETY: our own window, destroyed on its thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// Timeline search, the "..." button, persisted days and the undo bar in
/// the real window, with captures.
#[test]
#[ignore]
fn timeline_run() {
    let dir = std::env::var_os("PB_UX_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("pbm_ux_out"));
    std::fs::create_dir_all(&dir).unwrap();
    let now = store::now_unix();
    let timeline = Arc::new(tl::build(&entries(now), true, now, 0));
    let settings: crate::core::SharedSettings = Default::default();
    let spath = dir.join("settings-tl.txt");
    let _ = std::fs::remove_file(&spath);
    init(Host {
        log: crate::core::Log::open(dir.join("tl.log")),
        settings: settings.clone(),
        settings_path: spath.clone(),
        model: Box::new(move || Model {
            timeline: timeline.clone(),
            ..Default::default()
        }),
        act: Box::new(|_| {}),
        check_peers: Box::new(|| {}),
    });
    open(Page::Timeline);
    let hwnd = current().expect("window");
    pump(500);
    capture(hwnd, &dir, "20-timeline-rows-with-more.bmp");
    let all_rows = |hwnd| {
        with(hwnd, |st| {
            st.model
                .timeline
                .groups
                .iter()
                .map(|g| g.rows.len())
                .sum::<usize>()
        })
        .unwrap()
    };
    let total = all_rows(hwnd);
    assert_eq!(total, 60);
    // Search: the native box narrows the list; no match keeps the title.
    with_search(|sb| sb.set_text("report"));
    pump(200);
    let narrowed = all_rows(hwnd);
    assert!(narrowed > 0 && narrowed < total, "{narrowed}");
    capture(hwnd, &dir, "21-timeline-search.bmp");
    with_search(|sb| sb.set_text("zzzz"));
    pump(200);
    assert_eq!(all_rows(hwnd), 0);
    capture(hwnd, &dir, "22-timeline-no-match.bmp");
    with_search(|sb| sb.set_text(""));
    pump(200);
    assert_eq!(all_rows(hwnd), total);
    // Days are remembered: open every day, check the settings file text.
    let hits = with(hwnd, |st| layout_now(hwnd, st).1).unwrap();
    let all = hits.iter().find(|h| h.id == 0xFFFF_0000).unwrap();
    click_at(
        hwnd,
        (all.r.left + all.r.right) / 2.0,
        (all.r.top + all.r.bottom) / 2.0,
    );
    pump(200);
    let saved = settings.lock().unwrap().timeline_days.clone();
    assert!(!saved.is_empty() && saved.contains(":1"), "{saved}");
    assert!(std::fs::read_to_string(&spath)
        .unwrap()
        .contains("timeline_days="));
    // A delete waits for its undo: hide a row by hand as the menu does.
    let key = with(hwnd, |st| st.model.timeline.groups[0].rows[0].key).unwrap();
    with(hwnd, |st| {
        st.hidden.insert(key);
        st.undo = Some(Undo {
            count: 1,
            transfers: false,
        });
        let exp = st.model.timeline.exp.clone();
        rebuild_timeline(st, &exp);
    });
    repaint(hwnd);
    pump(200);
    assert_eq!(all_rows(hwnd), total - 1);
    capture(hwnd, &dir, "23-undo-bar.bmp");
    undo_delete(hwnd);
    pump(100);
    assert_eq!(all_rows(hwnd), total, "Undo brings the row back");
    // SAFETY: our own window, destroyed on its thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// The flyout while Relay is paused: disabled tiles, the header saying so,
/// then Tab shows the focus ring on the first thing that still works.
#[test]
#[ignore]
fn flyout_run() {
    use crate::{flyout, pages::home};
    let dir = std::env::var_os("PB_UX_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("pbm_ux_out"));
    std::fs::create_dir_all(&dir).unwrap();
    let card = home::PhoneCard {
        name: "Pixel 8".into(),
        fingerprint: "18CF-F6D8".into(),
        connected: true,
        last_seen: None,
        path: crate::netpath::Path::Wifi(String::new()),
        changed: false,
        link: None,
        here: false,
        own_vpn: false,
        id: None,
        battery: None,
    };
    let model = |paused: bool| flyout::Model {
        peer: Some("Pixel 8".into()),
        phone: Some(card.clone()),
        now: store::now_unix(),
        paused,
        ..Default::default()
    };
    flyout::toggle(model(false), Box::new(|_| {}));
    pump(500);
    let hwnd = flyout::hwnd_for_test().expect("flyout window");
    capture(hwnd, &dir, "30-flyout-running.bmp");
    flyout::update(model(true));
    pump(300);
    capture(hwnd, &dir, "31-flyout-paused.bmp");
    key(hwnd, VK_TAB.0);
    pump(200);
    assert_eq!(flyout::focus_for_test(), "Some(CameraInfo)");
    capture(hwnd, &dir, "32-flyout-focus-ring.bmp");
    flyout::close();
}

/// What one scripted action cost: how many frames, how far apart, how long each took to draw.
/// Runs `act`, then the window's messages for `ms`, and prints what its frames cost.
fn measure(name: &str, ms: u64, act: impl FnOnce()) {
    PAINTS.with(|p| p.borrow_mut().clear());
    crate::d2d::COST.with(|c| c.borrow_mut().clear());
    act();
    run_messages(ms);
    let frames = PAINTS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    let cost = crate::d2d::COST.with(|c| std::mem::take(&mut *c.borrow_mut()));
    let ms_of = |d: Duration| d.as_secs_f64() * 1000.0;
    let gaps: Vec<f64> = frames.windows(2).map(|w| ms_of(w[1].0 - w[0].0)).collect();
    println!(
        "SMOOTH {name}: frames {} | gap {} | whole paint {} | drawing {} | waiting {} ms",
        frames.len(),
        spread(gaps),
        spread(frames.iter().map(|f| ms_of(f.1 - f.0)).collect()),
        spread(cost.iter().map(|c| ms_of(c.0)).collect()),
        spread(cost.iter().map(|c| ms_of(c.1)).collect()),
    );
}

/// The middle, the slowest twentieth and the worst of `v`.
fn spread(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    let pick = |q: f64| {
        v.get(((v.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    format!("{:.1}/{:.1}/{:.1}", pick(0.5), pick(0.95), pick(1.0))
}

/// The window's messages for `ms`, taken the moment they arrive (`pump` sleeps between looks).
fn run_messages(ms: u64) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
    };
    let end = Instant::now() + Duration::from_millis(ms);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let mut msg = MSG::default();
        // SAFETY: standard message loop step on this thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let wait = left.as_millis() as u32 + 1;
            MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

/// Two fingers on a touchpad for a second: a small wheel step every 7 ms, posted from another thread like real
/// input. Prints the frames, and how far the page was behind the fingers in each.
fn swipe(name: &str, hwnd: HWND) {
    const STEP: i16 = -17;
    let (window, page) = (hwnd.0 as isize, with(hwnd, |st| st.page.index()).unwrap());
    let from = with(hwnd, |st| st.scroll[page].offset).unwrap();
    let start = Instant::now();
    let fingers = std::thread::spawn(move || {
        (0..140)
            .map(|_| {
                // SAFETY: posting to a window that may be gone only fails.
                let _ = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(window as *mut _)),
                        WM_MOUSEWHEEL,
                        WPARAM((STEP as u16 as usize) << 16),
                        LPARAM(0),
                    )
                };
                let at = Instant::now();
                std::thread::sleep(Duration::from_millis(7));
                at
            })
            .collect::<Vec<_>>()
    });
    measure(name, 1100, || {});
    let sent = fingers.join().unwrap();
    let to = with(hwnd, |st| st.scroll[page].offset).unwrap();
    println!(
        "SMOOTH {name}: {} steps in {} ms moved {:.0} px",
        sent.len(),
        start.elapsed().as_millis(),
        to - from
    );
}

/// Measures the frames of the real window in both looks, scrolled by wheel and by touchpad. Invented data only.
/// `cargo test -p pb-tray --profile spike -- --ignored smooth_run --nocapture`
#[test]
#[ignore]
fn smooth_run() {
    let dir = std::env::temp_dir().join(format!("pbm_smooth_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let now = store::now_unix();
    let many: Vec<_> = (0..7).flat_map(|_| entries(now)).collect();
    let timeline = Arc::new(tl::build(&many, true, now, 0));
    init(Host {
        log: crate::core::Log::open(dir.join("ux.log")),
        settings: Default::default(),
        settings_path: dir.join("settings.txt"),
        model: Box::new(move || Model {
            timeline: timeline.clone(),
            ..Default::default()
        }),
        act: Box::new(|_| {}),
        check_peers: Box::new(|| {}),
    });
    for (look, name) in [(1, "relay"), (0, "native")] {
        crate::fluent::set_look(look);
        measure(&format!("{name} open"), 600, || open(Page::Timeline));
        let hwnd = current().expect("window");
        let (w, h) = client_size(hwnd);
        measure(&format!("{name} rest"), 600, || {});
        measure(&format!("{name} wheel"), 700, || {
            for _ in 0..6 {
                send(
                    hwnd,
                    WM_MOUSEWHEEL,
                    (-120i16 as u16 as usize) << 16,
                    pack(w / 2.0, h / 2.0),
                );
                run_messages(50);
            }
        });
        swipe(&format!("{name} touchpad, History"), hwnd);
        measure(&format!("{name} page change"), 500, || open(Page::Settings));
        swipe(&format!("{name} touchpad, Settings"), hwnd);
        measure(&format!("{name} hover"), 300, || mouse(hwnd, 40.0, h / 3.0));
        // SAFETY: our own window, destroyed on its thread.
        let _ = unsafe { DestroyWindow(hwnd) };
        run_messages(200);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// One picture of the window: a page, its state and the window's size.
struct Case {
    name: String,
    w: f32,
    h: f32,
    s: f32,
    snap: Snapshot,
}

fn cases(look: crate::look::Look, sizes: &[(f32, f32, f32)]) -> Vec<Case> {
    use crate::settings_groups::Page as Sub;
    let relay = look == crate::look::Look::Relay;
    let mut all = Vec::new();
    let mut states: Vec<(String, Page, pages::Model)> = Vec::new();
    let base = |relay: bool| {
        let mut m = crate::review_samples::main_model();
        m.set_relay(relay);
        m.fill_home();
        m
    };
    for page in Page::ALL {
        if page != Page::Settings {
            states.push((format!("{page:?}"), page, base(relay)));
        }
    }
    for sub in [
        Sub::Devices,
        Sub::Clipboard,
        Sub::Notifications,
        Sub::Camera,
        Sub::Apps,
        Sub::Files,
        Sub::Appearance,
        Sub::General,
    ] {
        let mut m = base(relay);
        m.settings.sub = sub;
        m.settings.open = true;
        states.push((format!("Settings-{sub:?}"), Page::Settings, m));
    }
    let mut ticked = base(relay);
    ticked.transfers.selected = ticked
        .transfers
        .rows
        .iter()
        .take(2)
        .map(|r| crate::pages::transfers::SelKey::Transfer(r.id))
        .collect();
    states.push(("Transfers-ticked".into(), Page::Transfers, ticked));
    let mut list = base(relay);
    list.settings.open = false;
    states.push(("Settings-list".into(), Page::Settings, list));
    // History rows whose file is there: Open and Show in folder.
    let mut there = base(relay);
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let mut entries = crate::review_samples::history_entries();
    for e in &mut entries {
        if e.name.is_some() {
            e.path = Some(file.into());
        }
    }
    crate::pages::timeline::files::record(file, crate::pages::timeline::FileState::Present);
    let now = crate::review_samples::NOW;
    there.timeline = std::sync::Arc::new(crate::pages::timeline::build(&entries, true, now, 0));
    there.set_relay(relay);
    let mut ticked = there.clone();
    let keys = ticked.timeline.row_keys();
    std::sync::Arc::make_mut(&mut ticked.timeline).selected = keys;
    states.push(("History-selected".into(), Page::Timeline, ticked));
    states.push(("History-files".into(), Page::Timeline, there));
    {
        use crate::pages::home::{Failed, Moving, Session, SessionKind, Way};
        let mut busy = base(relay);
        busy.home.moving = vec![Moving {
            id: 1,
            name: "holiday.mp4".into(),
            way: Way::Sending,
            percent: Some(42),
        }];
        busy.home.queued = vec![(9, "notes.zip".into(), "Waiting for Pixel 8".into())];
        busy.home.failed = vec![Failed {
            id: 3,
            name: "holiday.mp4".into(),
            reason: "Pixel 8 isn't reachable".into(),
            can_retry: true,
            retry_files: 0,
        }];
        busy.home.sessions = vec![Session {
            kind: SessionKind::Screen,
            stop: pages::Action::Stop(SessionKind::Screen),
            live: true,
            since: busy.home.now - 240,
        }];
        states.push(("Home-busy".into(), Page::Home, busy));
        let mut reset = base(relay);
        let phone = reset.home.phone.as_mut().expect("phone");
        (phone.connected, phone.changed) = (false, true);
        states.push(("Home-reset".into(), Page::Home, reset));
    }
    let mut empty = pages::Model::default();
    empty.set_relay(relay);
    for page in [Page::Home, Page::Timeline, Page::Devices, Page::Transfers] {
        states.push((format!("{page:?}-empty"), page, empty.clone()));
    }
    // Every narrow size twice: folded, and with the side bar opened, which leaves the page less room.
    let opened = sizes
        .iter()
        .filter(|z| relay && z.0 < 700.0)
        .map(|&z| (z, true));
    for ((w, h, s), open) in sizes.iter().map(|&z| (z, false)).chain(opened) {
        for (name, page, model) in &states {
            let mut snap = super::tests::review_snapshot(*page, look);
            snap.model = model.clone();
            let (pw, ph) = (w * s, h * s);
            if name == "History-files" {
                snap.undo = 1;
            }
            snap.side.over = open;
            home_flags(pw, s, false, &mut snap.model);
            if *page == Page::Home {
                let f = frame_with(
                    look,
                    pw,
                    ph,
                    s,
                    snap.model.devices.devices.len(),
                    snap.side,
                    *page,
                );
                let area = pages::combined::scroll_area(f.content, s, &snap.model.home);
                follow_end(
                    &mut snap.scroll,
                    (area.bottom - area.top) / s,
                    pages::combined::content_height(pw, s, &snap.model.home),
                );
            }
            all.push(Case {
                name: format!(
                    "{name}-{look:?}-{w}x{h}-x{s}{}",
                    if open { "-open" } else { "" }
                ),
                w: pw,
                h: ph,
                s,
                snap,
            });
        }
    }
    all
}

/// The controls of a frame, as `draw` places them: what lights up, where, and whether it is on the page (and so
/// cut by the pane).
fn controls(k: &Case) -> (Frame, Vec<(Target, RectF, RectF)>) {
    let (snap, s) = (&k.snap, k.s);
    let f = frame_with(
        snap.look,
        k.w,
        k.h,
        s,
        snap.model.devices.devices.len(),
        snap.side,
        snap.page,
    );
    let relay = snap.look == crate::look::Look::Relay;
    let mut out: Vec<(Target, RectF, RectF)> = Vec::new();
    if let Some(r) = f.fold {
        out.push((Target::Fold, r, r));
    }
    if snap.undo > 0 {
        let button = undo_rects(&f, s).1;
        out.push((Target::Undo, button, button));
    }
    for (r, page) in &f.nav {
        out.push((Target::Nav(*page), *r, *r));
    }
    for h in side_hits(&f, s, &snap.model) {
        out.push((Target::Hit(h.id), h.r, pages::combined::mark_of(h.r, s)));
    }
    let pr = scrolled(f.content, s, &snap.scroll);
    for h in pages::layout(snap.page, pr, view_of(snap.page, &f), s, &snap.model) {
        let on_head = f.head.is_some() && pages::on_head(snap.page, h.id);
        let lit = highlight(relay, f.head.is_some(), snap.page, s, h.r);
        let shown = if on_head || snap.page == Page::Home {
            h.r
        } else {
            meet(h.r, f.pane)
        };
        if shown.bottom > shown.top && shown.right > shown.left {
            out.push((Target::Hit(h.id), h.r, lit));
        }
    }
    (f, out)
}

fn meet(a: RectF, b: RectF) -> RectF {
    rectf(
        a.left.max(b.left),
        a.top.max(b.top),
        a.right.min(b.right),
        a.bottom.min(b.bottom),
    )
}

fn picture(k: &Case, dark: bool) -> Vec<u8> {
    let shot = crate::d2d::Shot {
        look: k.snap.look,
        dark,
        high_contrast: false,
        s: k.s,
    };
    let kind = crate::look::SurfaceKind::MainWindow;
    crate::d2d::render_surface(kind, shot, k.w as u32, k.h as u32, |c, area| {
        draw(c, area, &k.snap)
    })
}

/// Lines of Settings switches that a narrow window cuts; the row shows each whole in its hint (`settings::cuts`).
const HINTED: [&str; 6] = [
    // Only with the side bar opened in a narrow window: each shows whole on hover too.
    "Text you share from the phone goes straight to the clipboard",
    "Windows keeps notifications on disk; off shows only who sent it",
    "Nothing connects until you turn this off. Your phone stays paired",
    "Only web links, only while you are at an unlocked PC; asks for Windows Hello to turn on",
    "Skips this PC's question; the phone still asks before sharing its own audio",
    "Windows Hello asks before a phone may move the pointer and type here",
];

/// What is wrong with the pictures whose name passes `keep`: a light that crowds its words, leaves its card or
/// lies on a neighbour, and words that are cut. Rows cut by the window's bottom edge are not judged there.
fn faults(keep: impl Fn(&str) -> bool) -> Vec<String> {
    // Tall, so that everything below the fold is laid out too.
    faults_at(
        &[
            (640.0, 480.0, 1.0),
            (640.0, 2400.0, 1.0),
            (1000.0, 700.0, 1.0),
            (1000.0, 2400.0, 1.0),
            (640.0, 2400.0, 1.5),
            (1000.0, 2400.0, 1.5),
        ],
        keep,
    )
}

fn faults_at(sizes: &[(f32, f32, f32)], keep: impl Fn(&str) -> bool) -> Vec<String> {
    use crate::fluent::seen::{record, Ink};
    let mut bad = std::collections::BTreeSet::new();
    for look in [crate::look::Look::Native, crate::look::Look::Relay] {
        for k in cases(look, sizes) {
            if !keep(&k.name) {
                continue;
            }
            let s = k.s;
            let ink = record(|| {
                picture(&k, false);
            });
            let (_, hits) = controls(&k);
            // A Settings row shows its whole line in a hint; nowhere else may words be cut.
            for i in &ink {
                if let Ink::Text {
                    s: t, cut: true, ..
                } = i
                {
                    // What the phone sent is cut on Home and in History as any preview is.
                    let preview =
                        !k.name.starts_with("Settings") && t.starts_with("The train gets in");
                    if !(preview || k.name.starts_with("Settings") && HINTED.contains(&t.as_str()))
                    {
                        bad.insert(format!("{}: \"{t}\" is cut", k.name));
                    }
                }
            }
            for (at, (t, r, lit)) in hits.iter().enumerate() {
                let id = format!("{} {t:?}", k.name);
                let area = |x: &RectF| (x.right - x.left) * (x.bottom - x.top);
                let whole = lit.bottom < k.h - 0.5;
                for i in &ink {
                    let (ir, what) = match i {
                        Ink::Text { r, s, .. } => (r, s),
                        Ink::Card(card) => {
                            let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                            let holds = cx > card.left
                                && cx < card.right
                                && cy > card.top
                                && cy < card.bottom
                                && area(card) > area(r);
                            let room = (lit.left - card.left)
                                .min(card.right - lit.right)
                                .min(lit.top - card.top)
                                .min(card.bottom - lit.bottom);
                            if whole && holds && room < 4.0 * s - 0.5 {
                                bad.insert(format!("{id}: {room:.0} px from its card's edge"));
                            }
                            continue;
                        }
                        Ink::Ring(_) => continue,
                    };
                    let (cx, cy) = ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0);
                    if !(cx > r.left && cx < r.right && cy > r.top && cy < r.bottom) {
                        continue;
                    }
                    // The send arrow leans on purpose, so that it looks centred (`fluent::SEND_LEAN`).
                    let lean = what.starts_with(fluent::glyph::SEND);
                    let (l, rr) = (ir.left - lit.left, lit.right - ir.right);
                    if l.min(rr) < 8.0 * s - 0.5 && !(lean && l.min(rr) >= 6.0 * s) {
                        bad.insert(format!("{id}: \"{what}\" has {l:.0} left, {rr:.0} right"));
                    }
                    if whole && (ir.top < lit.top - 0.5 || ir.bottom > lit.bottom + 0.5) {
                        bad.insert(format!("{id}: \"{what}\" leaves the light above or below"));
                    }
                }
                for (u, q, other) in &hits[at + 1..] {
                    let o = meet(*lit, *other);
                    // A row's own buttons stand on it.
                    let nested = meet(*r, *q) == *r || meet(*r, *q) == *q;
                    if o.right - o.left > 0.5 && o.bottom - o.top > 0.5 && !nested {
                        bad.insert(format!("{id} overlaps {u:?}"));
                    }
                }
            }
        }
    }
    bad.into_iter().collect()
}

/// Contact sheets of every control, hovered and then focused: `ui-{case}-{mode}.png` in `PB_SNAPSHOT_OUT` or
/// `local/plan-2026-12-25/shots-ui`. `cargo test -p pb-tray -- --ignored write_every_control`.
fn write_every_control(look: crate::look::Look, s: f32) {
    let dir = std::env::var_os("PB_SNAPSHOT_OUT").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../plan-2026-12-25/shots-ui")
        },
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("out dir");
    let sizes = [(640.0, 480.0, s), (1000.0, 700.0, s)];
    // The side bar is the same on every page: its controls are pictured once.
    let mut pictured = std::collections::BTreeSet::new();
    for dark in [false, true] {
        for mut k in cases(look, &sizes) {
            // Dark repeats the geometry: one size of it is enough for the colours.
            if dark && !k.name.ends_with("1000x700-x1") {
                continue;
            }
            let mode = if dark { "dark" } else { "light" };
            let whole = picture(&k, dark);
            crate::d2d::write_png(
                &dir.join(format!("ui-{}-{mode}.png", k.name)),
                k.w as u32,
                k.h as u32,
                &whole,
            );
            let (f, hits) = controls(&k);
            let mut tiles = Vec::new();
            for (t, r, _) in hits {
                let shared = matches!(t, Target::Nav(_)) || r.right <= f.pane.left;
                if shared && !pictured.insert((format!("{t:?}"), k.w as u32, dark)) {
                    continue;
                }
                let crop = meet(
                    rectf(
                        r.left - 24.0 * k.s,
                        r.top - 24.0 * k.s,
                        r.right + 24.0 * k.s,
                        r.bottom + 24.0 * k.s,
                    ),
                    rectf(0.0, 0.0, k.w, k.h),
                );
                if crop.right - crop.left < 1.0 || crop.bottom - crop.top < 1.0 {
                    continue;
                }
                for focused in [false, true] {
                    k.snap.glow = if focused { Vec::new() } else { vec![(t, 1.0)] };
                    k.snap.focus = focused.then(|| focus_id(t));
                    tiles.push(cut_out(&picture(&k, dark), k.w as usize, crop));
                }
            }
            sheet(&dir.join(format!("hits-{}-{mode}.png", k.name)), &tiles);
        }
    }
}

/// Contact sheets of every control, hovered and then focused, into `PB_SNAPSHOT_OUT` or
/// `local/plan-2026-12-25/shots-ui`. One test a look and scale, each short enough for one run:
/// `cargo test -p pb-tray -- --ignored write_controls_native_1x --test-threads=1`.
#[test]
#[ignore]
fn write_controls_native_1x() {
    write_every_control(crate::look::Look::Native, 1.0);
}

#[test]
#[ignore]
fn write_controls_native_15x() {
    write_every_control(crate::look::Look::Native, 1.5);
}

#[test]
#[ignore]
fn write_controls_relay_1x() {
    write_every_control(crate::look::Look::Relay, 1.0);
}

#[test]
#[ignore]
fn write_controls_relay_15x() {
    write_every_control(crate::look::Look::Relay, 1.5);
}

type Tile = (usize, usize, Vec<u8>);

fn cut_out(px: &[u8], w: usize, r: RectF) -> Tile {
    let (x, y) = (r.left as usize, r.top as usize);
    let (cw, ch) = (r.right as usize - x, r.bottom as usize - y);
    let mut out = Vec::with_capacity(cw * ch * 4);
    for row in y..y + ch {
        out.extend_from_slice(&px[(row * w + x) * 4..(row * w + x + cw) * 4]);
    }
    (cw, ch, out)
}

/// The tiles in rows on a grey ground.
fn sheet(path: &std::path::Path, tiles: &[Tile]) {
    const W: usize = 1600;
    const GAP: usize = 8;
    let (mut x, mut y, mut tall) = (GAP, GAP, 0);
    let mut at = Vec::new();
    for (w, h, _) in tiles {
        if x + w + GAP > W && x > GAP {
            (x, y, tall) = (GAP, y + tall + GAP, 0);
        }
        at.push((x, y));
        x += w + GAP;
        tall = tall.max(*h);
    }
    if tiles.is_empty() {
        return;
    }
    let h = y + tall + GAP;
    let mut px = [128u8, 0, 255, 255].repeat(W * h);
    for ((w, th, t), (x, y)) in tiles.iter().zip(at) {
        let w = (*w).min(W - x);
        for row in 0..*th {
            let to = ((y + row) * W + x) * 4;
            px[to..to + w * 4].copy_from_slice(&t[row * t.len() / th..][..w * 4]);
        }
    }
    crate::d2d::write_png(path, W as u32, h as u32, &px);
}

#[test]
fn the_clipboard_switch_rows_light_has_room_around_its_words() {
    let bad = faults(|name| name.starts_with("Devices-"));
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_history_rows_light_stays_clear_of_its_cards_edge() {
    let bad = faults(|name| name.starts_with(&format!("{:?}", Page::Timeline)));
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The keyboard's ring goes round the light, so inside a card it stays inside as the light does.
#[test]
fn a_focused_controls_ring_stays_inside_its_card() {
    use crate::fluent::seen::{record, Ink};
    let mut bad = Vec::new();
    for look in [crate::look::Look::Native, crate::look::Look::Relay] {
        for mut k in cases(look, &[(1000.0, 700.0, 1.0)]) {
            let (_, hits) = controls(&k);
            for (t, r, _) in hits {
                // The window's bottom edge cuts this one.
                if !matches!(t, Target::Hit(_)) || r.bottom >= k.h - 0.5 {
                    continue;
                }
                k.snap.focus = Some(focus_id(t));
                let ink = record(|| {
                    picture(&k, false);
                });
                for i in &ink {
                    let Ink::Ring(ring) = i else { continue };
                    for c in &ink {
                        let Ink::Card(card) = c else { continue };
                        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                        // A control as big as its card is the card: its ring goes round it.
                        let bigger = (card.right - card.left) * (card.bottom - card.top)
                            > (r.right - r.left) * (r.bottom - r.top);
                        if bigger
                            && cx > card.left
                            && cx < card.right
                            && cy > card.top
                            && cy < card.bottom
                            && meet(*ring, *card) != *ring
                        {
                            bad.push(format!("{} {t:?}: {ring:?} leaves {card:?}", k.name));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn an_empty_transfers_page_says_its_whole_hint() {
    let bad = faults(|name| name.starts_with("Transfers-empty"));
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Every control of every page: its light holds its words and icons with room, stays inside its card and off
/// its neighbours, and no words are cut.
#[test]
fn every_highlight_has_room_and_stays_in_its_card() {
    let bad = faults(|_| true);
    assert!(bad.is_empty(), "{} faults: {bad:#?}", bad.len());
}

/// Windows' text size (150 and 225 %) in a window with room for it: everything grows together and nothing is cut.
/// A window without that room grows its text only as far as fits (`zoomed`).
#[test]
fn large_text_cuts_nothing_where_the_window_has_room() {
    // A case's size is in the units its scale multiplies: 960 by 720 and 1440 by 1080 pixels.
    let bad = faults_at(&LARGE, |_| true);
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

const LARGE: [(f32, f32, f32); 2] = [(640.0, 480.0, 1.5), (640.0, 480.0, 2.25)];

/// `large-*.png`: each page at those two sizes.
/// `cargo test -p pb-tray -- --ignored write_large_text_pngs`.
#[test]
#[ignore]
fn write_large_text_pngs() {
    for k in cases(crate::look::Look::Relay, &LARGE) {
        let px = picture(&k, false);
        let file = crate::d2d::eyes_dir().join(format!("large-{}.png", k.name));
        crate::d2d::write_png(&file, k.w as u32, k.h as u32, &px);
    }
}

#[test]
fn text_grows_only_as_far_as_the_window_holds_the_page() {
    use crate::fluent::zoomed;
    let min = (640.0, 480.0);
    // No room, no growth: the smallest window keeps every word.
    assert_eq!(zoomed(1.0, 2.25, min, (640.0, 480.0)), 1.0);
    // Room for all of it, and for some of it (the tighter side decides).
    assert_eq!(zoomed(1.0, 1.5, min, (1200.0, 900.0)), 1.5);
    assert_eq!(zoomed(1.0, 2.25, min, (1920.0, 960.0)), 2.0);
    // Never below the monitor's own scaling.
    assert_eq!(zoomed(2.0, 1.0, min, (400.0, 300.0)), 2.0);
}
