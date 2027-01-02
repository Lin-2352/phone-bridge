use super::*;

struct Plain;
impl SeedWrapper for Plain {
    fn wrap(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut v = vec![0xA5];
        v.extend_from_slice(plain);
        Ok(v)
    }
    fn unwrap(&self, sealed: &[u8]) -> io::Result<Vec<u8>> {
        match sealed.split_first() {
            Some((0xA5, rest)) => Ok(rest.to_vec()),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "not sealed")),
        }
    }
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pb-timeline-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pic(w: u32, h: u32, size: u64) -> Entry {
    Entry {
        dims: Some((w, h)),
        size: Some(size),
        ..blank(Kind::ClipImage, Dir::ToPc, "Phone")
    }
}

fn collect_log(s: &mut Store) -> std::sync::Arc<Mutex<Vec<String>>> {
    let msgs = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let m = msgs.clone();
    s.set_logger(move |l| m.lock().unwrap().push(l.to_owned()));
    msgs
}

#[test]
fn round_trips_all_kinds_with_tabs_and_newlines_in_names() {
    let mut f = file_entry(
        "Pixel\t8",
        Dir::ToPhone,
        "a\tb\nc\\d.txt",
        42,
        Some(Path::new("C:\\x\\a.txt")),
    );
    f.at = 100;
    let mut t = clip_text_entry("Phone", Dir::ToPc, "hello", false);
    t.at = 101;
    let mut i = clip_image_entry("Phone", Dir::ToPhone, &[]);
    i.dims = Some((1080, 2412));
    i.at = 102;
    let mut n = notification_entry("Phone", "Chat \u{1f4ac}\r\n");
    n.at = 103;
    let mut empty_name = f.clone();
    empty_name.name = Some(String::new());
    let mut a = audio_entry("Phone", Dir::ToPc, "Phone audio on this PC", 252);
    a.at = 104;
    assert_eq!(summary(&a), "Phone audio on this PC, 4 min 12 s");
    assert_eq!(a.size, None);
    assert_eq!(a.path, None);
    let v = vec![f, t, i, n, empty_name, a];
    assert_eq!(parse(&encode(&v)).unwrap(), v);
    assert!(parse(b"tl2\n").is_err());
    assert!(parse(b"tl1\nF\tp\n").is_err());
}

#[test]
fn keeps_newest_1000_and_drops_older_than_30_days() {
    let now = 100 * 86400;
    let mk = |at| Entry {
        at,
        ..clip_text_entry("p", Dir::ToPc, "x", false)
    };
    let mut v: Vec<Entry> = (0..1150).map(|i| mk(now - 10 - i)).collect();
    v.extend((0..50).map(|i| mk(now - 31 * 86400 - i)));
    prune(&mut v, now, Keep::Week);
    assert_eq!(v.len(), 1000);
    assert_eq!(v[0].at, now - 10);
    assert_eq!(v[999].at, now - 10 - 999);
    assert!(v.iter().all(|e| e.at >= now - MAX_AGE_SECS));
}

#[test]
fn never_stores_text_or_titles() {
    let text = format!("secret words{}", "x".repeat(130));
    let mut e = clip_text_entry("pc", Dir::ToPc, &text, false);
    e.at = 5;
    assert_eq!(e.chars, Some(142));
    let s = String::from_utf8(encode(&[e])).unwrap();
    assert!(s.contains("142"));
    assert!(!s.contains("secret"));
    // A notification keeps the app name and nothing else.
    let n = notification_entry("pc", "WhatsApp");
    assert!(n.name.is_none() && n.path.is_none() && n.chars.is_none());
}

#[test]
fn summaries_read_well() {
    assert_eq!(
        summary(&pic(1080, 2412, 1_200_000)),
        "Picture, 1080 \u{d7} 2412, 1.2 MB"
    );
    let mut t = clip_text_entry("p", Dir::ToPc, &"a".repeat(142), false);
    assert_eq!(summary(&t), "Text, 142 characters");
    t.chars = Some(1);
    assert_eq!(summary(&t), "Text, 1 character");
    assert_eq!(
        summary(&file_entry("p", Dir::ToPc, "photo.jpg", 3_400_000, None)),
        "photo.jpg, 3.4 MB"
    );
    assert_eq!(
        summary(&notification_entry("p", "WhatsApp")),
        "WhatsApp notification"
    );
}

#[test]
fn png_dimensions_come_from_the_header() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&1080u32.to_be_bytes());
    png.extend_from_slice(&2412u32.to_be_bytes());
    let e = clip_image_entry("p", Dir::ToPc, &png);
    assert_eq!(e.dims, Some((1080, 2412)));
    assert_eq!(e.size, Some(png.len() as u64));
    assert_eq!(clip_image_entry("p", Dir::ToPc, b"junk").dims, None);
}

/// A sealer whose output never holds the plain words, like DPAPI's.
struct Flip;

impl SeedWrapper for Flip {
    fn wrap(&self, p: &[u8]) -> io::Result<Vec<u8>> {
        Ok(p.iter().map(|b| b ^ 0x55).collect())
    }
    fn unwrap(&self, s: &[u8]) -> io::Result<Vec<u8>> {
        match s.first() {
            // Not a sealed text: stands for a blob DPAPI refuses.
            Some(0) => Err(io::Error::other("no")),
            _ => self.wrap(s),
        }
    }
}

fn said(at: u64, text: &str) -> Entry {
    let mut e = clip_text_entry("Pixel 8", Dir::ToPhone, text, false).saying(text);
    e.at = at;
    e
}

#[test]
fn a_text_sent_on_purpose_is_sealed_on_its_entry_and_loads_again() {
    let d = tmpdir("kept");
    let mut s = Store::open(&d, Box::new(Flip));
    s.add(said(now_unix(), "meet at five"));
    assert_eq!(s.entries()[0].said, None, "the history holds no plain text");
    s.flush();
    let mut s = Store::open(&d, Box::new(Flip));
    let id = s.entries()[0].id;
    assert_eq!(s.open_text(id).as_deref(), Some("meet at five"));
    s.clear();
    assert!(s.entries().is_empty() && !d.join(FILE).exists());
}

#[test]
fn a_text_that_does_not_open_is_dropped_and_its_entry_stays() {
    let d = tmpdir("refused");
    let mut s = Store::open(&d, Box::new(Flip));
    s.add(said(now_unix(), "U")); // 'U' ^ 0x55 = 0, which Flip refuses
    let id = s.entries()[0].id;
    assert_eq!(s.open_text(id), None);
    assert_eq!(s.entries().len(), 1);
    assert_eq!(s.entries()[0].kept, None);
    // A damaged column loses the text, not the line.
    let v = parse(b"tl1\nT\tc\t5\tPixel 8\t\t\t\t1\t\t\t\t\tzz\n").unwrap();
    assert_eq!((v[0].kept.clone(), v[0].peer_id.clone()), (None, None));
}

#[test]
fn a_kept_text_holds_its_entry_for_its_own_time() {
    let now = 100 * 24 * 3600;
    let day = 24 * 3600;
    let mut plain = said(now - 40 * day, "old");
    plain.said = None;
    let text = |age: u64| {
        let mut e = said(now - age * day, "x");
        e.said = None;
        e.kept = Some(vec![1u8; 10].into());
        e
    };
    let left = |keep| {
        let mut v = vec![plain.clone(), text(40), text(8), text(1)];
        prune(&mut v, now, keep);
        let texts = v.iter().filter(|e| e.kept.is_some()).count();
        (v.len(), texts)
    };
    assert_eq!(
        left(Keep::Forever),
        (3, 3),
        "a 40 day old text keeps its entry"
    );
    assert_eq!(left(Keep::UntilClose), (3, 3));
    assert_eq!(left(Keep::Month), (2, 2));
    assert_eq!(
        left(Keep::Week),
        (2, 1),
        "the entry stays 30 days without its text"
    );

    // The newest 5,000; older ones fall back to the plain rule.
    let mut v: Vec<Entry> = (0..TEXT_MAX + 2).map(|_| text(40)).collect();
    v.push(text(1));
    prune(&mut v, now, Keep::Forever);
    assert_eq!(v.len(), TEXT_MAX);
    assert_eq!(v[0].at, now - day);
    let mut big = vec![text(1), text(2)];
    big[0].kept = Some(vec![1u8; TEXT_BYTES].into());
    prune(&mut big, now, Keep::Forever);
    assert_eq!(
        big.iter().filter(|e| e.kept.is_some()).count(),
        1,
        "8 MB in all"
    );
}

#[test]
fn a_shorter_choice_and_a_pc_with_no_lock_take_the_text_off_the_disk() {
    let d = tmpdir("shorter");
    let mut s = Store::open(&d, Box::new(Flip));
    let on_disk = |d: &std::path::Path| {
        let b = std::fs::read(d.join(FILE)).unwrap();
        let v = parse(&Flip.unwrap(&b).unwrap()).unwrap();
        v.iter().filter(|e| e.kept.is_some()).count()
    };
    s.add(said(now_unix() - 8 * 24 * 3600, "last week"));
    s.add(said(now_unix(), "today"));
    s.flush();
    assert_eq!(on_disk(&d), 2);
    s.set_keep(Keep::Week);
    assert_eq!(on_disk(&d), 1);
    s.set_keep(Keep::UntilClose);
    assert_eq!(on_disk(&d), 0);
    assert!(
        s.entries()[0].kept.is_some(),
        "still readable until Relay closes"
    );
    s.set_keep(Keep::Forever);
    s.set_lock(false);
    assert_eq!(on_disk(&d), 0, "no lock: memory only");
    assert!(s.entries()[0].kept.is_some());
}

#[test]
fn corrupt_file_is_replaced_but_a_missing_one_is_just_empty() {
    let d = tmpdir("corrupt");
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    assert!(s.entries().is_empty());
    assert!(
        msgs.lock().unwrap().is_empty(),
        "missing file is not an error"
    );
    std::fs::write(d.join(FILE), b"garbage").unwrap();
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    assert!(s.entries().is_empty());
    assert_eq!(msgs.lock().unwrap().len(), 1);
    assert!(!d.join(FILE).exists());
    assert!(d.join("timeline.sealed.bad").exists(), "old file is kept");
    s.add(clip_text_entry("p", Dir::ToPc, "x", false));
    s.flush();
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 1);
}

#[test]
fn clearing_history_also_removes_the_file_that_was_set_aside() {
    let d = tmpdir("clear-bad");
    std::fs::write(d.join(FILE), b"garbage").unwrap();
    let mut s = Store::open(&d, Box::new(Plain));
    assert!(d.join("timeline.sealed.bad").exists());
    s.clear();
    assert!(
        !d.join("timeline.sealed.bad").exists(),
        "Clear history leaves no copy behind"
    );
}

/// The name was reused, so the second unreadable file deleted the first one.
#[test]
fn a_second_unreadable_history_does_not_replace_the_first() {
    let d = tmpdir("two-bad");
    std::fs::write(d.join(FILE), b"first").unwrap();
    let _ = Store::open(&d, Box::new(Plain));
    std::fs::write(d.join(FILE), b"second").unwrap();
    let mut s = Store::open(&d, Box::new(Plain));
    assert_eq!(
        std::fs::read(d.join("timeline.sealed.bad")).unwrap(),
        b"first"
    );
    assert_eq!(
        std::fs::read(d.join("timeline.sealed.bad2")).unwrap(),
        b"second"
    );
    s.clear();
    assert!(!d.join("timeline.sealed.bad").exists());
    assert!(
        !d.join("timeline.sealed.bad2").exists(),
        "Clear history leaves no copy behind"
    );
}

#[test]
fn leftover_tmp_is_removed_on_open() {
    let d = tmpdir("tmp");
    let tmp = d.join("timeline.sealed.tmp");
    std::fs::write(&tmp, b"half").unwrap();
    let _ = Store::open(&d, Box::new(Plain));
    assert!(!tmp.exists());
}

#[test]
fn exit_inside_the_debounce_still_saves_the_last_entry() {
    let d = tmpdir("debounce");
    let mut s = Store::open(&d, Box::new(Plain));
    s.add(clip_text_entry("p", Dir::ToPc, "one", false));
    s.flush_if_due(Instant::now()); // written now
    let mut last = clip_text_entry("p", Dir::ToPc, "two", false);
    last.chars = Some(777);
    s.add(last);
    s.flush_if_due(Instant::now()); // inside the second: held back
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 1);
    s.flush();
    let r = Store::open(&d, Box::new(Plain));
    assert_eq!(r.entries().len(), 2);
    assert_eq!(r.entries()[0].chars, Some(777));
}

#[test]
fn at_most_one_write_per_second() {
    let d = tmpdir("rate");
    let mut s = Store::open(&d, Box::new(Plain));
    let t0 = Instant::now();
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    assert!(!d.join(FILE).exists(), "add does no file I/O");
    s.flush_if_due(t0);
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 1);
    s.add(clip_text_entry("p", Dir::ToPc, "b", false));
    std::thread::sleep(Duration::from_millis(10));
    s.add(clip_text_entry("p", Dir::ToPc, "c", false));
    s.flush_if_due(t0 + Duration::from_millis(500));
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 1);
    // The trailing write: held-back entries land once a second has passed.
    s.flush_if_due(t0 + Duration::from_millis(1100));
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 3);
}

#[test]
fn flush_when_clean_does_not_touch_the_file() {
    let d = tmpdir("clean");
    let mut s = Store::open(&d, Box::new(Plain));
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    s.flush();
    std::fs::remove_file(d.join(FILE)).unwrap();
    s.flush_if_due(Instant::now() + Duration::from_secs(5));
    s.flush();
    assert!(!d.join(FILE).exists());
}

#[test]
fn a_read_error_keeps_the_file_and_never_overwrites_it() {
    let d = tmpdir("readerr");
    // A directory where the file should be: reading it fails, not NotFound.
    std::fs::create_dir_all(d.join(FILE)).unwrap();
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    assert!(msgs.lock().unwrap()[0].starts_with("TIMELINE read failed: "));
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    s.flush();
    assert_eq!(s.entries().len(), 1, "still recorded in memory");
    assert!(d.join(FILE).is_dir(), "not replaced");
    assert_eq!(msgs.lock().unwrap().len(), 1, "no write attempted");
}

#[test]
fn switching_history_off_deletes_it() {
    let d = tmpdir("off");
    let mut s = Store::open(&d, Box::new(Plain));
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    s.flush();
    assert!(d.join(FILE).exists());
    s.set_enabled(false);
    assert!(!d.join(FILE).exists());
    assert!(s.entries().is_empty());
    s.add(clip_text_entry("p", Dir::ToPc, "b", false));
    s.flush();
    assert!(s.entries().is_empty() && !d.join(FILE).exists());
    s.set_enabled(true);
    s.add(clip_text_entry("p", Dir::ToPc, "c", false));
    assert_eq!(s.entries().len(), 1);
}

#[test]
fn failed_write_logs_and_keeps_data() {
    let d = tmpdir("fail");
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    // A directory where the file should be makes the swap fail.
    std::fs::create_dir_all(d.join(FILE).join("blocker")).unwrap();
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    s.flush();
    assert!(msgs.lock().unwrap()[0].starts_with("TIMELINE write failed: "));
    assert_eq!(s.entries().len(), 1);
}

#[test]
fn version_changes_with_the_entries_only() {
    let d = tmpdir("version");
    let mut s = Store::open(&d, Box::new(Plain));
    let v0 = s.version();
    s.add(clip_text_entry("Pixel", Dir::ToPc, "hi", false));
    let v1 = s.version();
    assert_ne!(v1, v0, "add");
    // Writing to disk does not change what is shown.
    s.flush();
    s.flush_if_due(Instant::now());
    assert_eq!(s.version(), v1);
    s.clear();
    let v2 = s.version();
    assert_ne!(v2, v1, "clear");
    s.add(clip_text_entry("Pixel", Dir::ToPc, "hi", false));
    let v3 = s.version();
    s.set_enabled(false);
    assert_ne!(s.version(), v3, "history off clears");
    // Off: adds are dropped, nothing changes.
    let v4 = s.version();
    s.add(clip_text_entry("Pixel", Dir::ToPc, "hi", false));
    assert_eq!(s.version(), v4);
}

/// The tray's 1 s timer runs for a write only while one is owed and possible.
#[test]
fn wants_a_flush_only_while_an_add_is_unwritten() {
    let d = tmpdir("wants");
    let mut s = Store::open(&d, Box::new(Plain));
    s.set_enabled(true);
    assert!(!s.wants_flush(), "nothing added yet");
    s.add(pic(10, 10, 100));
    assert!(s.wants_flush());
    s.flush();
    assert!(!s.wants_flush(), "written");
    s.add(pic(10, 10, 100));
    s.set_enabled(false);
    assert!(!s.wants_flush(), "history off: nothing to write");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_sensitive_clip_keeps_no_length() {
    let e = clip_text_entry("Pixel", Dir::ToPc, "hunter2", true);
    assert_eq!(e.chars, None);
    assert_eq!(summary(&e), "Text");
    assert!(parse(&encode(std::slice::from_ref(&e))).unwrap()[0]
        .chars
        .is_none());
    // An ordinary one still counts.
    let e = clip_text_entry("Pixel", Dir::ToPhone, "hello", false);
    assert_eq!(summary(&e), "Text, 5 characters");
}

#[test]
fn failed_writes_back_off_to_a_minute() {
    let secs: Vec<u64> = (0..10).map(|n| retry_after(n).as_secs()).collect();
    assert_eq!(secs, [1, 1, 2, 4, 8, 16, 32, 60, 60, 60]);
    assert_eq!(retry_after(u32::MAX), Duration::from_secs(60));
}

#[test]
fn a_failing_write_is_retried_on_the_back_off_and_logged_once() {
    let d = tmpdir("backoff");
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    std::fs::create_dir_all(d.join(FILE).join("blocker")).unwrap();
    s.add(clip_text_entry("p", Dir::ToPc, "a", false));
    let t0 = Instant::now();
    s.flush_if_due(t0); // failure 1: next try after 1 s
    s.flush_if_due(t0 + Duration::from_millis(1100)); // failure 2: then 2 s
    s.flush_if_due(t0 + Duration::from_millis(2200)); // too early
    s.flush_if_due(t0 + Duration::from_millis(3200)); // failure 3: then 4 s
    s.flush_if_due(t0 + Duration::from_millis(6000)); // too early
    assert_eq!(s.write_failures, 3);
    assert_eq!(msgs.lock().unwrap().len(), 1, "{:?}", msgs.lock().unwrap());
    assert!(s.wants_flush(), "the data is still unwritten");
    // The blocker goes: the next due write succeeds and the streak ends.
    std::fs::remove_dir_all(d.join(FILE)).unwrap();
    s.flush_if_due(t0 + Duration::from_millis(7300));
    assert!(!s.wants_flush());
    assert_eq!(s.write_failures, 0);
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 1);
}

#[test]
fn a_notification_row_always_names_a_device() {
    assert_eq!(notification_peer("Pixel 8"), "Pixel 8");
    assert_eq!(notification_peer(""), "your phone");
    assert_eq!(notification_peer("  "), "your phone");
}

#[test]
fn one_bad_line_costs_only_that_line() {
    let d = tmpdir("badline");
    let good = clip_text_entry("p", Dir::ToPc, "x", false);
    let mut plain = encode(std::slice::from_ref(&good));
    plain.extend_from_slice(b"Z\tp\t1\tPhone\t\t\t\t\t\t\t\n");
    plain.extend_from_slice(b"F\tp\n");
    let sealed = Plain.wrap(&plain).unwrap();
    std::fs::write(d.join(FILE), sealed).unwrap();
    let mut s = Store::open(&d, Box::new(Plain));
    let msgs = collect_log(&mut s);
    assert_eq!(s.entries().len(), 1);
    assert!(d.join(FILE).exists());
    assert_eq!(msgs.lock().unwrap().len(), 1);
}

/// A, B and C, newest first, written.
fn three(d: &Path) -> Store {
    let mut s = Store::open(d, Box::new(Plain));
    for (ago, name) in [(30, "a"), (20, "b"), (10, "c")] {
        let mut e = file_entry("Pixel", Dir::ToPhone, name, 1, None);
        e.at = now_unix() - ago;
        s.add(e);
    }
    s.flush();
    s
}

fn names(s: &Store) -> Vec<&str> {
    s.entries()
        .iter()
        .filter_map(|e| e.name.as_deref())
        .collect()
}

#[test]
fn a_row_deleted_during_the_undo_time_stays_deleted_after_quit() {
    let d = tmpdir("delete-quit");
    let mut s = three(&d);
    assert_eq!(s.remove_where(|e| e.name.as_deref() == Some("b")), 1);
    // Relay quits before the undo time ends.
    s.flush();
    assert_eq!(names(&Store::open(&d, Box::new(Plain))), ["c", "a"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn undo_puts_a_deleted_row_back_in_its_place() {
    let d = tmpdir("delete-undo");
    let mut s = three(&d);
    s.remove_where(|e| e.name.as_deref() == Some("b"));
    assert_eq!(names(&s), ["c", "a"], "gone from the list at once");
    s.restore_removed();
    s.flush();
    assert_eq!(names(&Store::open(&d, Box::new(Plain))), ["c", "b", "a"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn undo_after_clearing_history_brings_nothing_back() {
    let d = tmpdir("delete-clear");
    let mut s = three(&d);
    s.remove_where(|e| e.name.as_deref() == Some("b"));
    s.clear();
    s.restore_removed();
    assert!(names(&s).is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

fn until(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(3);
    while !what() {
        assert!(Instant::now() < end, "never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_older_write_never_lands_on_a_newer_one() {
    let d = tmpdir("write-order");
    let file = d.join("f");
    let disk = Disk::default();
    disk.write(2, &file, b"new").unwrap();
    disk.write(1, &file, b"old").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"new");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_due_write_leaves_the_callers_thread_and_quit_and_clear_stay_final() {
    let d = tmpdir("write-behind");
    let mut s = Store::open(&d, Box::new(Plain));
    s.write_in_background();
    let file = s.path.clone();
    let named = |name: &str| file_entry("Pixel", Dir::ToPhone, name, 1, None);
    let disk = s.disk.clone();
    {
        // The disk is busy: the caller goes on.
        let _busy = disk.last.lock().unwrap();
        s.add(named("a"));
        s.flush_if_due(Instant::now());
        assert!(!file.exists(), "written on the caller's thread");
    }
    until(|| file.exists());
    // At quit the last state is on disk when `flush` returns, and stays.
    s.add(named("b"));
    s.flush_if_due(Instant::now() + Duration::from_secs(5));
    s.flush();
    assert_eq!(Store::open(&d, Box::new(Plain)).entries().len(), 2);
    // Cleared with a write still on its way: it does not come back.
    s.add(named("c"));
    s.flush_if_due(Instant::now() + Duration::from_secs(10));
    s.clear();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!file.exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[cfg(windows)]
#[test]
fn a_renamed_phone_keeps_its_history() {
    let d = tmpdir("relabel");
    let mut s = Store::open(&d, Box::new(Plain));
    s.add(clip_text_entry("Pixel 8", Dir::ToPhone, "a", false));
    s.add(clip_text_entry("Other", Dir::ToPhone, "b", false));
    let was = s.version();
    let keys = |s: &Store| {
        s.entries()
            .iter()
            .map(crate::pages::timeline::entry_key)
            .collect::<Vec<_>>()
    };
    let before = keys(&s);
    s.relabel("Nobody", "Work phone");
    assert_eq!(s.version(), was, "nothing renamed, nothing to redraw");
    s.relabel("Pixel 8", "Work phone");
    assert_ne!(s.version(), was, "History is redrawn with the new name");
    assert_eq!(keys(&s), before, "a row keeps its key");
    let names: Vec<&str> = s.entries().iter().map(|e| e.peer.as_str()).collect();
    assert!(names.contains(&"Work phone") && names.contains(&"Other"));
    assert!(!names.contains(&"Pixel 8"));
    s.flush();
    let back = Store::open(&d, Box::new(Plain));
    assert!(back.entries().iter().any(|e| e.peer == "Work phone"));
}

#[cfg(windows)]
#[test]
fn two_notifications_in_one_second_have_their_own_keys() {
    let one = notification_entry("Pixel 8", "Chat");
    let mut two = notification_entry("Pixel 8", "Mail");
    two.at = one.at;
    let key = crate::pages::timeline::entry_key;
    assert_ne!(key(&one), key(&two));
}

#[cfg(windows)]
#[test]
fn delete_removes_the_selection_with_one_undo() {
    let d = tmpdir("selection");
    let mut s = Store::open(&d, Box::new(Plain));
    for n in 0..4 {
        s.add(file_entry("Pixel 8", Dir::ToPc, &format!("f{n}"), 1, None));
    }
    let keys: Vec<u32> = s.entries()[..3]
        .iter()
        .map(crate::pages::timeline::entry_key)
        .collect();
    let (mut hidden, mut count) = (std::collections::HashSet::new(), 0);
    crate::main_window::delete_rows_in(&mut s, &mut hidden, &mut count, &keys);
    assert_eq!((s.entries().len(), count, hidden.len()), (1, 3, 3));
    s.restore_removed();
    assert_eq!(s.entries().len(), 4, "one undo brings all of them back");
}

/// Not a check: `cargo test -p pb-tray -- --ignored --nocapture at_the_limit` prints what a full history costs.
#[cfg(windows)]
#[test]
#[ignore]
fn save_and_load_at_the_limit() {
    let d = tmpdir("limit");
    let dpapi = || Box::new(pb_platform_win::Dpapi);
    let mut s = Store::open(&d, dpapi());
    // 5,000 texts whose sealed forms come to just under 8 MB.
    let text = "y".repeat(1400);
    for i in 0..TEXT_MAX {
        s.add(said(now_unix() - i as u64, &text));
    }
    let kept = s.entries().iter().filter(|e| e.kept.is_some()).count();
    let t = Instant::now();
    let plain = encode(s.entries());
    let encoded = t.elapsed();
    s.dirty = true;
    let t = Instant::now();
    s.flush();
    let saved = t.elapsed();
    let t = Instant::now();
    let s = Store::open(&d, dpapi());
    let loaded = t.elapsed();
    println!(
        "{kept} texts, {} bytes: encode {encoded:?}, save {saved:?}, load {loaded:?}, {} entries back",
        plain.len(),
        s.entries().len()
    );
}

#[test]
fn a_prune_that_leaves_no_text_still_rewrites_the_file() {
    let d = tmpdir("all-expired");
    let mut s = Store::open(&d, Box::new(Flip));
    s.add(said(now_unix() - 8 * 24 * 3600, "last week"));
    s.flush();
    s.set_keep(Keep::Week);
    let mut again = Store::open(&d, Box::new(Flip));
    assert!(
        again.entries().iter().all(|e| e.kept.is_none()),
        "back after a restart"
    );

    // Entries over their 30 days at load leave the disk too.
    let old = pic(1, 1, 1);
    let old = Entry {
        at: now_unix() - MAX_AGE_SECS - 60,
        ..old
    };
    std::fs::write(d.join(FILE), Flip.wrap(&encode(&[old])).unwrap()).unwrap();
    again = Store::open(&d, Box::new(Flip));
    assert!(again.entries().is_empty());
    assert!(again.wants_flush());

    // Time passing on an idle PC: the window opening prunes.
    let d = tmpdir("idle");
    let mut s = Store::open(&d, Box::new(Flip));
    s.set_keep(Keep::Week);
    s.add(said(now_unix(), "today"));
    s.flush();
    s.expire(now_unix() + 8 * 24 * 3600);
    assert!(s.entries()[0].kept.is_none());
    let again = Store::open(&d, Box::new(Flip));
    assert!(again.entries()[0].kept.is_none());
}

#[test]
fn a_pc_known_to_have_no_lock_writes_no_text_after_a_restart() {
    let d = tmpdir("no-lock");
    let mut s = Store::open(&d, Box::new(Flip));
    s.set_lock(false);
    let mut s = Store::open(&d, Box::new(Flip));
    assert!(
        !s.has_lock(),
        "a start over Remote Desktop gets no new answer"
    );
    s.add(said(now_unix(), "today"));
    s.flush();
    let again = Store::open(&d, Box::new(Flip));
    assert!(again.entries()[0].kept.is_none());
    s.set_lock(true);
    assert!(Store::open(&d, Box::new(Flip)).has_lock());
}
