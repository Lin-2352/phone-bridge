use super::*;
use pb_transport::files::Refusal;

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn fail(t: &str) -> Failure {
    Failure {
        title: t.into(),
        hint: String::new(),
    }
}

// ---- lifecycle ----

#[test]
fn a_transfer_goes_waiting_active_done() {
    let mut l = Lifecycle::new(Dir::Send);
    assert_eq!(l.state(), &State::Waiting);
    assert!(l.is_live());
    l.progress(10, 100);
    assert_eq!(l.state(), &State::Active);
    l.finish();
    assert_eq!(l.state(), &State::Done);
    assert!(!l.is_live());
}

#[test]
fn an_empty_file_can_finish_without_any_progress() {
    let mut l = Lifecycle::new(Dir::Send);
    l.finish();
    assert_eq!(l.state(), &State::Done);
}

#[test]
fn cancel_is_final_and_a_second_cancel_changes_nothing() {
    let mut l = Lifecycle::new(Dir::Send);
    l.progress(1, 10);
    assert!(l.cancel(CancelBy::User));
    assert_eq!(l.state(), &State::Cancelled(CancelBy::User));
    assert!(!l.cancel(CancelBy::Pause));
    assert_eq!(l.state(), &State::Cancelled(CancelBy::User));
    // Late progress or failure from the dying transfer is ignored.
    l.progress(5, 10);
    assert!(!l.fail(fail("late")));
    assert_eq!(l.state(), &State::Cancelled(CancelBy::User));
}

#[test]
fn cancel_after_done_changes_nothing() {
    let mut l = Lifecycle::new(Dir::Receive);
    l.finish();
    assert!(!l.cancel(CancelBy::User));
    assert_eq!(l.state(), &State::Done);
}

#[test]
fn a_file_that_arrived_is_done_even_if_the_cancel_raced_it() {
    let mut l = Lifecycle::new(Dir::Receive);
    l.cancel(CancelBy::User);
    l.finish();
    assert_eq!(l.state(), &State::Done);
}

#[test]
fn failure_is_final_and_keeps_its_text() {
    let mut l = Lifecycle::new(Dir::Send);
    assert!(l.fail(fail("Couldn't reach Pixel")));
    assert_eq!(l.state(), &State::Failed(fail("Couldn't reach Pixel")));
    l.progress(1, 2);
    assert!(!l.cancel(CancelBy::User));
    assert_eq!(l.state(), &State::Failed(fail("Couldn't reach Pixel")));
}

#[test]
fn a_failed_or_cancelled_send_can_be_retried_but_not_a_done_one() {
    let mut l = Lifecycle::new(Dir::Send);
    l.fail(fail("x"));
    assert!(l.can_retry());
    assert!(l.retry());
    assert_eq!(l.state(), &State::Waiting);
    l.cancel(CancelBy::Pause);
    assert!(l.can_retry());
    assert!(l.retry());
    l.finish();
    assert!(!l.can_retry());
    assert!(!l.retry());
    assert_eq!(l.state(), &State::Done);
}

#[test]
fn a_live_transfer_cannot_be_retried() {
    let mut l = Lifecycle::new(Dir::Send);
    assert!(!l.retry());
    l.progress(1, 2);
    assert!(!l.retry());
    assert_eq!(l.state(), &State::Active);
}

#[test]
fn a_receive_is_never_retried_from_the_pc() {
    let mut l = Lifecycle::new(Dir::Receive);
    l.fail(fail("x"));
    assert!(!l.can_retry());
    assert!(!l.retry());
}

// ---- speed, ETA ----

#[test]
fn no_speed_or_eta_in_the_first_second() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    m.update(t0 + Duration::from_millis(500), 5_000_000);
    assert_eq!(m.speed(t0 + Duration::from_millis(500)), None);
    assert_eq!(
        m.eta(t0 + Duration::from_millis(500), 5_000_000, 100_000_000),
        None
    );
}

#[test]
fn steady_progress_reads_as_its_rate() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    for i in 1..=20u64 {
        m.update(t0 + Duration::from_millis(250 * i), 1_000_000 * i);
    }
    let now = t0 + s(5);
    let v = m.speed(now).expect("speed");
    assert!((v - 4_000_000.0).abs() < 200_000.0, "{v}");
    let eta = m.eta(now, 20_000_000, 60_000_000).expect("eta");
    assert!((9..=11).contains(&eta.as_secs()), "{eta:?}");
}

#[test]
fn what_was_there_before_a_resume_is_not_speed() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    for i in 1..=8u64 {
        m.update(
            t0 + Duration::from_millis(250 * i),
            1_000_000_000 + 1_000_000 * i,
        );
    }
    let v = m.speed(t0 + s(2)).expect("speed");
    assert!((v - 4_000_000.0).abs() < 200_000.0, "{v}");
}

#[test]
fn one_burst_does_not_make_the_speed_jump() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    for i in 1..=8u64 {
        m.update(t0 + Duration::from_millis(250 * i), 1_000_000 * i);
    }
    // A single sample 50 times faster.
    m.update(t0 + Duration::from_millis(2250), 8_000_000 + 12_500_000);
    let v = m.speed(t0 + Duration::from_millis(2250)).unwrap();
    assert!(v < 12_000_000.0, "smoothed: {v}");
}

#[test]
fn a_stalled_transfer_reads_zero_and_has_no_eta() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    for i in 1..=8u64 {
        m.update(t0 + Duration::from_millis(250 * i), 1_000_000 * i);
    }
    let later = t0 + s(10);
    m.update(later, 8_000_000);
    assert_eq!(m.speed(later), Some(0.0));
    assert_eq!(m.eta(later, 8_000_000, 50_000_000), None);
}

#[test]
fn eta_is_zero_when_complete_and_none_for_an_empty_total() {
    let t0 = Instant::now();
    let mut m = Meter::new(t0);
    for i in 1..=8u64 {
        m.update(t0 + Duration::from_millis(250 * i), 1_000_000 * i);
    }
    let now = t0 + s(2);
    assert_eq!(m.eta(now, 8_000_000, 8_000_000), Some(Duration::ZERO));
    assert_eq!(m.eta(now, 0, 0), None);
}

// ---- formatting ----

/// COMPONENTS C8.1: one size format on both apps, decimal units, one decimal under 10, none above
/// (the phone's `sizeText` gives the same strings).
#[test]
fn sizes_are_decimal_with_one_decimal_under_ten() {
    assert_eq!(fmt_bytes(0), "0 B");
    assert_eq!(fmt_bytes(820), "820 B");
    assert_eq!(fmt_bytes(999), "999 B");
    assert_eq!(fmt_bytes(1000), "1.0 KB");
    assert_eq!(fmt_bytes(1536), "1.5 KB");
    assert_eq!(fmt_bytes(9_950), "10 KB");
    assert_eq!(fmt_bytes(20_000), "20 KB");
    assert_eq!(fmt_bytes(999_999), "1.0 MB");
    assert_eq!(fmt_bytes(9_500_000), "9.5 MB");
    assert_eq!(fmt_bytes(1_200_000_000), "1.2 GB");
    assert_eq!(fmt_bytes(u64::MAX), "18446744074 GB");
}

#[test]
fn a_tiny_file_does_not_read_as_zero_megabytes() {
    assert_ne!(fmt_bytes(40_000), "0.0 MB");
    assert_eq!(fmt_bytes(40_000), "40 KB");
}

#[test]
fn speed_and_eta_read_naturally() {
    assert_eq!(fmt_speed(5_452_595.0), "5.5 MB/s");
    assert_eq!(fmt_speed(800.0), "800 B/s");
    assert_eq!(fmt_eta(s(8)), "8 s left");
    assert_eq!(fmt_eta(Duration::ZERO), "almost done");
    assert_eq!(fmt_eta(s(125)), "2 min 5 s left");
    assert_eq!(fmt_eta(s(3 * 3600 + 120)), "3 h 2 min left");
}

#[test]
fn percent_is_clamped_and_safe_on_empty() {
    assert_eq!(percent(0, 0), 0);
    assert_eq!(percent(50, 200), 25);
    assert_eq!(percent(300, 200), 100);
    assert_eq!(percent(199, 200), 99);
}

// ---- error wording ----

fn ctx(refusal: Option<Refusal>) -> Ctx<'static> {
    Ctx {
        peer: "Pixel",
        file: "a.zip",
        folder: r"D:\Inbox",
        refusal,
    }
}

#[test]
fn a_full_disk_names_the_folder_and_the_next_step() {
    let f = describe(Dir::Receive, &Error::TooLarge, &ctx(Some(Refusal::NoSpace)));
    assert!(f.title.contains(r"D:\Inbox"), "{f:?}");
    assert!(f.title.to_lowercase().contains("space"), "{f:?}");
    assert!(f.hint.contains("Settings"), "{f:?}");
}

#[test]
fn a_file_over_the_cap_says_so() {
    let f = describe(Dir::Receive, &Error::TooLarge, &ctx(Some(Refusal::OverCap)));
    assert!(
        f.title.contains("a.zip") && f.title.contains("4 GB"),
        "{f:?}"
    );
}

#[test]
fn a_hash_mismatch_says_nothing_was_saved_and_to_resend() {
    let f = describe(Dir::Receive, &Error::HashMismatch, &ctx(None));
    assert!(f.title.contains("a.zip"), "{f:?}");
    assert!(f.hint.contains("again"), "{f:?}");
}

#[test]
fn a_vanished_sender_is_named() {
    for e in [Error::Closed, Error::Timeout, Error::Transport("x".into())] {
        let f = describe(Dir::Receive, &e, &ctx(None));
        assert!(
            f.title.contains("Pixel") && f.title.contains("a.zip"),
            "{f:?}"
        );
        assert!(!f.title.contains("transport error"), "{f:?}");
    }
}

#[test]
fn a_save_error_points_at_the_folder() {
    let f = describe(Dir::Receive, &Error::Io("denied".into()), &ctx(None));
    assert!(f.title.contains(r"D:\Inbox"), "{f:?}");
    assert!(
        !f.title.contains("denied"),
        "raw error text stays out: {f:?}"
    );
}

#[test]
fn an_unreachable_phone_says_what_to_check() {
    for e in [Error::Closed, Error::Transport("x".into())] {
        let f = describe(Dir::Send, &e, &ctx(None));
        assert!(f.title.contains("Pixel"), "{f:?}");
        assert!(
            f.hint.contains("Wi-Fi") && f.hint.contains("Relay"),
            "{f:?}"
        );
    }
    let t = describe(Dir::Send, &Error::Timeout, &ctx(None));
    assert!(t.title.contains("didn't answer"), "{t:?}");
}

/// Part 5 C3: a dial that never connected was worded "didn't answer" as if the phone had been asked.
#[test]
fn a_phone_that_was_never_reached_is_not_said_to_have_not_answered() {
    let t = describe(Dir::Send, &Error::Unreachable, &ctx(None));
    assert!(
        t.title.contains("Pixel") && !t.title.contains("didn't answer"),
        "{t:?}"
    );
    assert!(t.title.contains("reach"), "{t:?}");
    assert!(
        t.hint.contains("Wi-Fi") && t.hint.contains("Relay"),
        "{t:?}"
    );
}

#[test]
fn a_declined_send_is_not_phrased_as_a_fault() {
    let f = describe(Dir::Send, &Error::Declined, &ctx(None));
    assert!(
        f.title.contains("Pixel") && f.title.contains("declined"),
        "{f:?}"
    );
}

#[test]
fn a_peer_that_could_not_save_is_told_apart_from_a_local_read_error() {
    let saved = Error::Io("the other device could not save the file".into());
    let f = describe(Dir::Send, &saved, &ctx(None));
    assert!(f.title.contains("couldn't save"), "{f:?}");
    let local = describe(Dir::Send, &Error::Io("denied".into()), &ctx(None));
    assert!(local.title.contains("read"), "{local:?}");
}

#[test]
fn cancels_are_worded_by_who_cancelled() {
    let me = describe(Dir::Send, &Error::Cancelled, &ctx(None));
    assert_eq!(me.title, "Cancelled a.zip");
    let them = describe(Dir::Send, &Error::PeerCancelled, &ctx(None));
    assert!(
        them.title.contains("Pixel") && them.title.contains("cancelled"),
        "{them:?}"
    );
}

#[test]
fn every_error_gets_a_non_empty_title() {
    let all = [
        Error::NotPaired,
        Error::UnknownPeer,
        Error::Rejected,
        Error::Timeout,
        Error::Closed,
        Error::Declined,
        Error::TooLarge,
        Error::PeerChanged,
        Error::HashMismatch,
        Error::Cancelled,
        Error::PeerCancelled,
        Error::Io("x".into()),
        Error::Protocol("x".into()),
        Error::Transport("x".into()),
    ];
    for dir in [Dir::Send, Dir::Receive] {
        for e in &all {
            assert!(
                !describe(dir, e, &ctx(None)).title.is_empty(),
                "{dir:?} {e:?}"
            );
        }
    }
}

// ---- registry ----

fn nt(dir: Dir, name: &str, batch: Option<Batch>) -> NewTransfer {
    NewTransfer {
        dir,
        peer_id: "phone-1".into(),
        peer: "Pixel".into(),
        name: name.into(),
        size: 100,
        path: Some(PathBuf::from(format!(r"C:\{name}"))),
        batch,
    }
}

#[test]
fn pause_cancels_every_live_transfer_fires_the_handles_and_leaves_done_ones() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, ca) = r.add(nt(Dir::Send, "a", None), now);
    let (b, cb) = r.add(nt(Dir::Receive, "b", None), now);
    let (c, cc) = r.add(nt(Dir::Send, "c", None), now);
    r.finish(c, None, now);
    assert_eq!(r.active_count(), 2);
    assert_eq!(r.cancel_all(CancelBy::Pause, now), 2);
    assert!(ca.is_cancelled() && cb.is_cancelled());
    assert!(!cc.is_cancelled());
    assert_eq!(r.active_count(), 0);
    assert_eq!(
        r.row(a, now).unwrap().state,
        State::Cancelled(CancelBy::Pause)
    );
    assert_eq!(
        r.row(b, now).unwrap().state,
        State::Cancelled(CancelBy::Pause)
    );
    assert_eq!(r.row(c, now).unwrap().state, State::Done);
    // A late error from the dying transfer cannot overwrite the pause.
    r.fail(a, fail("Couldn't reach Pixel"), now);
    assert_eq!(
        r.row(a, now).unwrap().state,
        State::Cancelled(CancelBy::Pause)
    );
    // Pausing again does nothing.
    assert_eq!(r.cancel_all(CancelBy::Pause, now), 0);
}

#[test]
fn a_file_held_on_its_own_lets_its_batch_go_on() {
    let now = Instant::now();
    let mut r = Registry::new();
    let b = Batch {
        id: 21,
        index: 1,
        total: 3,
    };
    let (a, _) = r.add(nt(Dir::Send, "a", Some(b)), now);
    // Holding one file stops it like a pause does, which marks its batch stopped...
    r.cancel(a, CancelBy::Pause, now);
    assert!(r.batch_stopped(21));
    // ...and the sender, told it was a hold and not Relay pausing, lets the batch continue.
    r.unstop_batch(21);
    assert!(!r.batch_stopped(21));
}

#[test]
fn stopping_sends_never_touches_an_incoming_file() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (out1, c1) = r.add(nt(Dir::Send, "a", None), now);
    let (out2, c2) = r.add(nt(Dir::Send, "b", None), now);
    let (inc, ci) = r.add(nt(Dir::Receive, "c", None), now);
    // One outgoing file by its phone and path (Pause on one row).
    let a = std::path::Path::new("C:\\a");
    assert_eq!(r.cancel_sending_path("phone-2", a, CancelBy::Pause, now), 0);
    assert_eq!(r.cancel_sending_path("phone-1", a, CancelBy::Pause, now), 1);
    assert!(c1.is_cancelled() && !c2.is_cancelled() && !ci.is_cancelled());
    // Every outgoing file (Pause queue, Cancel all), never the incoming one.
    assert_eq!(r.cancel_all_sending(CancelBy::User, now), 1);
    assert!(c2.is_cancelled() && !ci.is_cancelled());
    assert_eq!(
        r.row(out1, now).unwrap().state,
        State::Cancelled(CancelBy::Pause)
    );
    assert_eq!(
        r.row(out2, now).unwrap().state,
        State::Cancelled(CancelBy::User)
    );
    assert_eq!(
        r.row(inc, now).unwrap().state,
        State::Waiting,
        "still not cancelled"
    );
}

// Part 10: a pause keeps the receiver's partial (a resume then sends only the rest); a cancel and a quit are final.
#[test]
fn a_pause_marks_its_handle_as_a_pause_and_a_cancel_does_not() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (paused, cp) = r.add(nt(Dir::Send, "a", None), now);
    let (cancelled, cc) = r.add(nt(Dir::Send, "b", None), now);
    let (quit, cq) = r.add(nt(Dir::Send, "c", None), now);
    assert!(r.cancel(paused, CancelBy::Pause, now));
    assert!(r.cancel(cancelled, CancelBy::User, now));
    assert!(r.cancel(quit, CancelBy::Quit, now));
    assert!(cp.is_cancelled() && cp.is_paused(), "paused");
    assert!(cc.is_cancelled() && !cc.is_paused(), "a cancel is final");
    assert!(cq.is_cancelled() && !cq.is_paused(), "quitting is final");
}

#[test]
#[cfg(windows)]
fn pause_refuses_new_sends_and_quiet_commands_stay_quiet() {
    use crate::core::Cmd;
    assert!(crate::pause::needs_network(&Cmd::SendFiles(None, vec![])));
    assert!(!crate::pause::is_quiet(&Cmd::SendFiles(None, vec![])));
}

#[test]
fn cancelling_one_file_stops_only_that_file_but_pause_and_quit_stop_the_batch() {
    let now = Instant::now();
    let mut r = Registry::new();
    let b1 = Batch {
        id: 7,
        index: 1,
        total: 3,
    };
    let (a, _) = r.add(nt(Dir::Send, "a", Some(b1)), now);
    assert!(!r.batch_stopped(7));
    r.cancel(a, CancelBy::Peer, now);
    assert!(!r.batch_stopped(7));
    let b2 = Batch {
        id: 8,
        index: 2,
        total: 3,
    };
    let (c, _) = r.add(nt(Dir::Send, "c", Some(b2)), now);
    // The person's Cancel is for this file only (owner, 2026-11-09): the rest of the batch goes on.
    r.cancel(c, CancelBy::User, now);
    assert!(!r.batch_stopped(8));
    // Relay pausing or quitting still stops everything behind it.
    let b3 = Batch {
        id: 9,
        index: 3,
        total: 3,
    };
    let (d, _) = r.add(nt(Dir::Send, "d", Some(b3)), now);
    r.cancel(d, CancelBy::Pause, now);
    assert!(r.batch_stopped(9));
}

#[test]
fn a_multi_file_row_reads_n_of_m_and_a_single_one_does_not() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, _) = r.add(
        nt(
            Dir::Send,
            "a",
            Some(Batch {
                id: 1,
                index: 2,
                total: 5,
            }),
        ),
        now,
    );
    let (b, _) = r.add(
        nt(
            Dir::Send,
            "b",
            Some(Batch {
                id: 2,
                index: 1,
                total: 1,
            }),
        ),
        now,
    );
    assert_eq!(
        r.row(a, now).unwrap().batch_label().as_deref(),
        Some("2 of 5")
    );
    assert_eq!(r.row(b, now).unwrap().batch_label(), None);
}

#[test]
fn retry_gives_a_fresh_handle_and_resets_progress() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, old) = r.add(nt(Dir::Send, "a", None), now);
    r.set_progress(a, 50, 100);
    r.fail(a, fail("x"), now);
    let (new, info) = r.retry(a, now).expect("retry");
    assert!(!new.is_cancelled() && !old.is_cancelled());
    assert_eq!(info.path, PathBuf::from(r"C:\a"));
    let row = r.row(a, now).unwrap();
    assert_eq!((row.state.clone(), row.done), (State::Waiting, 0));
    // Not twice while live, and never for a receive.
    assert!(r.retry(a, now).is_none());
    let (b, _) = r.add(nt(Dir::Receive, "b", None), now);
    r.fail(b, fail("x"), now);
    assert!(r.retry(b, now).is_none());
}

#[test]
fn dismiss_removes_finished_rows_only_and_done_rows_expire() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, _) = r.add(nt(Dir::Send, "a", None), now);
    r.dismiss(a);
    assert_eq!(r.rows(now).len(), 1);
    r.finish(a, None, now);
    r.prune_done(now + s(5), s(12));
    assert_eq!(r.rows(now).len(), 1);
    r.prune_done(now + s(13), s(12));
    assert!(r.card_rows(now).is_empty(), "off the card");
    assert_eq!(r.rows(now).len(), 1, "still on the Transfers page");
}

#[test]
fn the_page_keeps_the_last_200_ended_transfers() {
    let now = Instant::now();
    let mut r = Registry::new();
    for k in 0..=KEPT {
        let (id, _) = r.add(nt(Dir::Receive, &format!("f{k}"), None), now);
        r.finish(id, None, now);
    }
    r.add(nt(Dir::Receive, "live", None), now);
    let rows = r.rows(now);
    assert_eq!(rows.len(), KEPT + 1);
    assert_eq!(rows[0].name, "f1", "the oldest went");
}

#[test]
fn a_received_file_row_offers_open_once_saved_and_the_status_reads_done() {
    let now = Instant::now();
    let mut r = Registry::new();
    let mut t = nt(Dir::Receive, "b", None);
    t.path = None;
    let (b, _) = r.add(t, now);
    assert!(!r.row(b, now).unwrap().can_open);
    r.finish(b, Some(PathBuf::from(r"D:\Inbox\b")), now);
    let row = r.row(b, now).unwrap();
    assert!(row.can_open);
    assert_eq!(row.percent(), 100);
    assert!(row.status_line().starts_with("Done"));
}

#[test]
fn the_status_line_shows_bytes_speed_and_eta() {
    let t0 = Instant::now();
    let mut r = Registry::new();
    let (a, _) = r.add(nt(Dir::Send, "a", None), t0);
    for i in 1..=8u64 {
        r.set_progress(a, i * 10, 100);
        r.tick(t0 + Duration::from_millis(250 * i));
    }
    let line = r.row(a, t0 + s(2)).unwrap().status_line();
    assert!(
        line.contains(" of ") && line.contains("/s") && line.contains("left"),
        "{line}"
    );
}

#[test]
fn file_actions_need_an_existing_file() {
    assert_eq!(
        file_actions(None),
        FileActions {
            open: false,
            show_in_folder: false
        }
    );
    let f = std::env::temp_dir().join(format!("pb-act-{}", std::process::id()));
    std::fs::write(&f, b"x").unwrap();
    assert!(file_actions(Some(&f)).open);
    std::fs::remove_file(&f).unwrap();
    assert!(!file_actions(Some(&f)).show_in_folder);
}

#[test]
fn the_quit_warning_counts_the_transfers() {
    assert_eq!(quit_warning(1).0, "A file transfer is running");
    assert_eq!(quit_warning(3).0, "3 file transfers are running");
    assert!(quit_warning(1).1.contains("stop"));
}

#[test]
fn a_version_mismatch_names_the_device_to_update() {
    use pb_transport::UpdateSide;
    for dir in [Dir::Send, Dir::Receive] {
        let f = describe(
            dir,
            &Error::VersionMismatch(UpdateSide::OtherDevice),
            &ctx(None),
        );
        assert!(f.title.contains("Pixel"), "{f:?}");
        assert!(f.hint.contains("Update Relay on Pixel"), "{f:?}");
        let f = describe(
            dir,
            &Error::VersionMismatch(UpdateSide::ThisDevice),
            &ctx(None),
        );
        assert!(f.hint.contains("Update Relay on this PC"), "{f:?}");
        let f = describe(dir, &Error::VersionMismatch(UpdateSide::Both), &ctx(None));
        assert!(f.hint.contains("Update Relay on both devices"), "{f:?}");
    }
    let s = session_failure(&Error::VersionMismatch(UpdateSide::OtherDevice), "Pixel").unwrap();
    assert!(s.contains("Update Relay on Pixel"), "{s}");
    let s = session_failure(&Error::VersionMismatch(UpdateSide::ThisDevice), "Pixel").unwrap();
    assert!(s.contains("Update Relay on this PC"), "{s}");
    let s = session_failure(&Error::VersionMismatch(UpdateSide::Both), "Pixel").unwrap();
    assert!(s.contains("Update Relay on both devices"), "{s}");
}

#[test]
fn a_storage_failure_is_not_called_unreachable() {
    let e = Error::Storage("disk full".into());
    for dir in [Dir::Send, Dir::Receive] {
        let f = describe(dir, &e, &ctx(None));
        assert!(!f.title.contains("reach"), "{f:?}");
        assert!(f.hint.contains("Try again"), "{f:?}");
    }
    assert!(session_failure(&e, "Pixel").unwrap().contains("Try again"));
    assert!(session_failure(&Error::Timeout, "Pixel").is_none());
}

#[test]
fn a_phone_that_is_not_paired_is_not_reported_as_unreachable() {
    for e in [Error::NotPaired, Error::UnknownPeer, Error::Rejected] {
        let s = session_failure(&e, "Pixel").unwrap();
        assert!(s.contains("Pixel") && s.contains("not paired"), "{s}");
        assert!(s.contains("Devices"), "{s}");
    }
    assert!(session_failure(&Error::Timeout, "Pixel").is_none());
}

#[test]
fn a_failed_reach_names_this_pcs_own_vpn_when_it_routes_the_phone_away() {
    let plain = reach_failed("Pixel", "show its screen", false);
    assert_eq!(plain, "Couldn't reach Pixel to show its screen");
    let vpn = reach_failed("Pixel", "show its screen", true);
    assert!(vpn.starts_with(&plain), "{vpn}");
    assert!(vpn.contains("VPN on this PC"), "{vpn}");
}

/// Between two files of a batch nothing is live: a card the person closed came back for each file.
#[test]
fn the_card_counts_waiting_files() {
    let t0 = Instant::now();
    let mut r = Registry::new();
    let (id, _) = r.add(
        NewTransfer {
            dir: Dir::Send,
            peer_id: "phone-1".into(),
            peer: "Pixel 8".into(),
            name: "a.zip".into(),
            size: 100,
            path: None,
            batch: Some(Batch {
                id: 1,
                index: 1,
                total: 2,
            }),
        },
        t0,
    );
    assert_eq!(r.pending_count(t0), 1);
    r.finish(id, None, t0);
    assert_eq!(r.pending_count(t0), 1, "the next file is still to come");
    assert_eq!(r.pending_count(t0 + s(3)), 0, "nothing came: not for ever");
}

/// Only the transfer window ticked the meters: with it hidden, every other reader saw a moving file as stalled.
#[test]
fn reading_rows_keeps_the_speed_alive() {
    let t0 = Instant::now();
    let mut r = Registry::new();
    let (id, _) = r.add(
        NewTransfer {
            dir: Dir::Send,
            peer_id: "phone-1".into(),
            peer: "Pixel 8".into(),
            name: "a.zip".into(),
            size: 100_000_000,
            path: None,
            batch: None,
        },
        t0,
    );
    let mut speed = None;
    for n in 1..=40u64 {
        r.set_progress(id, n * 1_000_000, 100_000_000);
        speed = r.rows(t0 + Duration::from_millis(250 * n))[0].speed;
    }
    assert!(speed.is_some_and(|v| v > 0.0), "{speed:?}");
}

#[test]
fn removed_rows_come_back_with_one_undo() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, _) = r.add(nt(Dir::Receive, "a", None), now);
    let (b, _) = r.add(nt(Dir::Receive, "b", None), now);
    let (live, _) = r.add(nt(Dir::Receive, "c", None), now);
    r.finish(a, None, now);
    r.finish(b, None, now);
    assert_eq!(r.remove(&[a, b, live]), 2, "a moving file is not removed");
    assert_eq!(r.rows(now).len(), 1);
    r.restore();
    let names: Vec<String> = r.rows(now).into_iter().map(|x| x.name).collect();
    assert_eq!(names, ["a", "b", "c"]);
}

#[test]
fn a_failed_row_says_why_and_offers_retry() {
    let now = Instant::now();
    let mut r = Registry::new();
    let (a, _) = r.add(nt(Dir::Send, "a", None), now);
    r.fail(
        a,
        Failure {
            title: "Pixel 8 declined a".into(),
            hint: "Send it again".into(),
        },
        now,
    );
    let row = &r.rows(now)[0];
    assert_eq!(row.status_line(), "Pixel 8 declined a. Send it again");
    assert!(row.can_retry);
}

/// C5: a full disk is named, not blamed on the connection.
#[test]
fn a_full_disk_is_not_blamed_on_the_connection() {
    let send = describe(Dir::Send, &Error::NoSpace, &ctx(None));
    assert!(send.title.contains("no room"), "{}", send.title);
    let receive = describe(Dir::Receive, &Error::NoSpace, &ctx(None));
    assert!(
        receive.title.starts_with("Not enough space"),
        "{}",
        receive.title
    );
}
