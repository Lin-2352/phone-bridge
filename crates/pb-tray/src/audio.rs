//! Audio sharing on the PC: dials the phone, plays its audio on the speakers
//! or captures this PC's audio for the phone, and ends cleanly on Stop, a
//! peer stop, a link drop or a device failure. The decisions and every
//! sentence are in `audio_state` (pure, tested); this file wires them to the
//! transport and the audio devices.
//!
//! The PC always dials. The microphone is never involved on this side.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pb_identity::PeerId;
use pb_platform_win::{
    audio_capture::AudioCapture,
    audio_out::{AudioOut, PlayoutTarget, TARGET_WINDOW_S},
    conceal::{ClockConceal, Slot},
    opus::OpusDec,
};
use pb_protocol::control::{AudioStart, AUDIO_SOURCE_PLAYBACK};
use pb_transport::{audio::AudioEvent, Node};
use tokio::sync::{mpsc, oneshot, Notify};

use crate::audio_state::{self as st, Dir, End, Phase, Tracker};
use crate::core::{Log, OfferReply, SharedSettings, UiEvent};

type Ui = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// How long the PC's own question waits before it counts as "no".
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(60);

/// `--test-audio-synth`: no device on this PC. Received audio is measured and
/// thrown away, and a test tone is sent instead of captured sound. Sends
/// nothing of the user's and plays nothing here.
pub static TEST_SYNTH: AtomicBool = AtomicBool::new(false);

fn synth() -> bool {
    TEST_SYNTH.load(Ordering::Relaxed)
}

static TRACK: Mutex<Tracker> = Mutex::new(Tracker::new());
/// The stop signal of each direction's running task.
static STOPS: Mutex<[Option<Arc<Notify>>; 2]> = Mutex::new([None, None]);
/// The phone of each direction's latest session (its retries dial the same one).
static PEERS: Mutex<[Option<PeerId>; 2]> = Mutex::new([None, None]);

fn track<T>(f: impl FnOnce(&mut Tracker) -> T) -> T {
    f(&mut TRACK.lock().unwrap_or_else(|p| p.into_inner()))
}

/// Milliseconds on `CLOCK` when the last phone-audio frame arrived; 0 while no share runs.
static LAST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
/// Shares that keep the tray out of EcoQoS while they run (both directions).
static ECO_LIFT: st::EcoLiftState = st::EcoLiftState::new();
static CLOCK: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// Test builds only (`link down at T` in the script next to Relay.exe): ms into the first share of this run.
#[cfg(feature = "test-hooks")]
fn link_down_after() -> Option<u64> {
    match pb_transport::impair::from_exe_dir() {
        Some(Ok((i, _))) if !LINK_DOWN_FIRED.swap(true, Ordering::SeqCst) => i.link_down_at,
        _ => None,
    }
}

#[cfg(not(feature = "test-hooks"))]
fn link_down_after() -> Option<u64> {
    None
}

/// Test builds only: the `link down at T` hook fires once per run.
#[cfg(feature = "test-hooks")]
static LINK_DOWN_FIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Pending retries after a dead link, per direction; anything the user does to a direction cancels its retries.
static RETRY: st::RetryCancel = st::RetryCancel::new();

fn clock_ms() -> u64 {
    // +1 so a frame in the first millisecond is not mistaken for "none yet".
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Clears the stall clock when the receive loop ends in any way, early returns included.
struct StallClock;

impl Drop for StallClock {
    fn drop(&mut self) {
        LAST_FRAME_MS.store(0, Ordering::Relaxed);
    }
}

/// Whether the running phone-audio share has gone quiet for `STALL_MS` (the flyout shows "Reconnecting…").
pub fn stalled() -> bool {
    let last = LAST_FRAME_MS.load(Ordering::Relaxed);
    last != 0 && st::reconnecting(clock_ms().saturating_sub(last))
}

/// What this direction is doing now (the menu, Home and the flyout read it).
/// The phone the direction was last asked of.
pub fn peer(d: Dir) -> Option<PeerId> {
    PEERS.lock().unwrap_or_else(|p| p.into_inner())[d.index()]
}

pub fn phase(d: Dir) -> Phase {
    track(|t| t.phase(d))
}

/// Ask a direction to end: a question not yet answered is cancelled, a
/// running session is stopped (the phone is told). Nothing happens when idle.
pub fn stop(d: Dir) {
    RETRY.cancel(d);
    if let Some(n) = STOPS.lock().unwrap_or_else(|p| p.into_inner())[d.index()].as_ref() {
        n.notify_one();
    }
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    /// Removing one phone stopped the audio share running with another.
    #[test]
    fn removing_another_phone_keeps_audio() {
        let phone = |n: u8| pb_identity::Identity::from_seed([n; 32]).peer_id();
        let on = [Some(phone(1)), None];
        assert!(dirs_with(&on, &phone(2)).is_empty());
        assert_eq!(dirs_with(&on, &phone(1)), [Dir::ALL[0]]);
    }
}

/// The directions whose session is with `gone`.
fn dirs_with(peers: &[Option<PeerId>; 2], gone: &PeerId) -> Vec<Dir> {
    Dir::ALL
        .into_iter()
        .filter(|d| peers[d.index()].as_ref() == Some(gone))
        .collect()
}

/// Stop what runs (or waits to retry) with one phone: it is being removed.
pub fn stop_peer(gone: &PeerId) {
    let peers = *PEERS.lock().unwrap_or_else(|p| p.into_inner());
    for d in dirs_with(&peers, gone) {
        stop(d);
    }
}

/// Stop both (Relay paused, tray exiting).
pub fn stop_all() {
    for d in Dir::ALL {
        stop(d);
    }
}

/// Ends the direction when the task ends in any way, including being
/// dropped with the runtime, so the state shown is never left behind.
struct Guard {
    d: Dir,
    ui: Ui,
}

impl Drop for Guard {
    fn drop(&mut self) {
        STOPS.lock().unwrap_or_else(|p| p.into_inner())[self.d.index()] = None;
        track(|t| t.end(self.d));
        (self.ui)(UiEvent::AudioChanged);
    }
}

/// The phone whose tap asked for PC audio, until the attempt it started takes the note.
static PHONE_ASKED: Mutex<Option<PeerId>> = Mutex::new(None);

/// A phone's start for PC audio was taken up: if this PC does not go on with it, that phone is told.
pub fn phone_asked(peer: PeerId) {
    *PHONE_ASKED.lock().unwrap_or_else(|p| p.into_inner()) = Some(peer);
}

/// A no, a closed question or no answer: the waiting phone hears it. In the background: the phone may be slow.
fn tell_refused(node: Node, peer: PeerId, phone_waits: bool) {
    if phone_waits {
        tokio::spawn(async move {
            let kind = pb_protocol::control::StartKind::PcAudio;
            let _ = node.start_refused(&peer, kind).await;
        });
    }
}

/// Start (or refuse to start) a session with `peer`. Returns false when that
/// direction is already asking or running.
#[allow(clippy::too_many_arguments)]
pub fn start(
    node: Node,
    peer: PeerId,
    name: String,
    d: Dir,
    log: Log,
    ui: Ui,
    settings: SharedSettings,
) -> bool {
    RETRY.cancel(d);
    let Some(stop) = begin(d, &ui) else {
        return false;
    };
    PEERS.lock().unwrap_or_else(|p| p.into_inner())[d.index()] = Some(peer);
    tokio::spawn(share(node, peer, name, d, log, ui, settings, stop));
    true
}

/// The other direction, while it is on (one audio share at a time, ruling R12).
pub fn busy_other(d: Dir) -> Option<Dir> {
    track(|t| t.busy_other(d))
}

/// Takes the direction for a new attempt: false when it is already asking or running.
fn begin(d: Dir, ui: &Ui) -> Option<Arc<Notify>> {
    if !track(|t| t.begin(d)) {
        return None;
    }
    let stop = Arc::new(Notify::new());
    STOPS.lock().unwrap_or_else(|p| p.into_inner())[d.index()] = Some(stop.clone());
    ui(UiEvent::AudioChanged);
    Some(stop)
}

/// A share the user started, then, if its link died, the retries: every 5 s for 2 minutes, the same phone, until
/// one resumes, the phone says no, or the user does anything to that direction (Stop ends the wait at once).
/// A resumed share whose link dies again starts over.
#[allow(clippy::too_many_arguments)]
async fn share(
    node: Node,
    peer: PeerId,
    name: String,
    d: Dir,
    log: Log,
    ui: Ui,
    settings: SharedSettings,
    stop: Arc<Notify>,
) {
    let word = d.log_word();
    let ticket = RETRY.ticket(d);
    let first = run(&node, &peer, &name, d, &log, &ui, &settings, stop, false).await;
    let mut plan = match &first {
        st::Attempt::Ended(e) => st::RetryPlan::after(d, e, clock_ms()),
        _ => None,
    };
    // Every way out of the loop leaves the direction idle (never stuck on "Reconnecting…").
    let _idle = RetryingGuard { d, ui: ui.clone() };
    while let Some(p) = plan {
        let wait = match p.next(clock_ms()) {
            st::Retry::GiveUp => {
                log.line(&format!("AUDIO {word} retries ran out"));
                ui(UiEvent::Info(st::gave_up_text(d, &name)));
                return;
            }
            st::Retry::Wait(ms) => ms,
        };
        // Stopped, paused or unpaired during the last attempt (audit c3): end now, not after another 5 s of
        // "Reconnecting…".
        if !RETRY.valid(d, ticket) {
            log.line(&format!("AUDIO {word} retries cancelled"));
            return;
        }
        if !track(|t| t.retrying(d)) {
            log.line(&format!(
                "AUDIO {word} retries end: the direction is in use"
            ));
            return;
        }
        let wake = Arc::new(Notify::new());
        STOPS.lock().unwrap_or_else(|p| p.into_inner())[d.index()] = Some(wake.clone());
        ui(UiEvent::AudioChanged);
        tokio::select! {
            () = tokio::time::sleep(std::time::Duration::from_millis(wait)) => {}
            () = wake.notified() => {}
        }
        if !RETRY.valid(d, ticket) || !track(|t| t.begin_retry(d)) {
            log.line(&format!("AUDIO {word} retries cancelled"));
            return;
        }
        let stop = Arc::new(Notify::new());
        STOPS.lock().unwrap_or_else(|p| p.into_inner())[d.index()] = Some(stop.clone());
        ui(UiEvent::AudioChanged);
        log.line(&format!("AUDIO {word} retrying after a dead link"));
        let attempt = run(&node, &peer, &name, d, &log, &ui, &settings, stop, true).await;
        if !st::keep_retrying(&attempt) {
            plan = match &attempt {
                st::Attempt::Ended(e) => st::RetryPlan::after(d, e, clock_ms()),
                _ => {
                    log.line(&format!("AUDIO {word} retries end: the phone declined"));
                    ui(UiEvent::Info(st::gave_up_text(d, &name)));
                    None
                }
            };
        }
    }
}

/// Leaves a direction that is still waiting to retry idle, on every way out of [`share`].
struct RetryingGuard {
    d: Dir,
    ui: Ui,
}

impl Drop for RetryingGuard {
    fn drop(&mut self) {
        let was = track(|t| {
            if t.phase(self.d) == Phase::Retrying {
                t.end(self.d)
            } else {
                t.phase(self.d)
            }
        });
        if was == Phase::Retrying {
            STOPS.lock().unwrap_or_else(|p| p.into_inner())[self.d.index()] = None;
            (self.ui)(UiEvent::AudioChanged);
        }
    }
}

fn timeline_dir(d: Dir) -> crate::timeline::Dir {
    match d {
        Dir::PhoneToPc => crate::timeline::Dir::ToPc,
        Dir::PcToPhone => crate::timeline::Dir::ToPhone,
    }
}

#[allow(clippy::too_many_arguments)]
/// One attempt: ask, run, end. A `retry` asks
/// quietly: no question on the PC (the user agreed to this share), no asking pill, no toast when it fails.
async fn run(
    node: &Node,
    peer: &PeerId,
    name: &str,
    d: Dir,
    log: &Log,
    ui: &Ui,
    settings: &SharedSettings,
    stop: Arc<Notify>,
    retry: bool,
) -> st::Attempt {
    let (node, peer, name, log, ui, settings) = (
        node.clone(),
        *peer,
        name.to_owned(),
        log.clone(),
        ui.clone(),
        settings.clone(),
    );
    let _guard = Guard { d, ui: ui.clone() };
    let word = d.log_word();
    let phone_waits = d == Dir::PcToPhone
        && PHONE_ASKED
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_if(|p| *p == peer)
            .is_some();
    let switch_on = settings
        .lock()
        .map(|s| s.audio_skip_confirm_pc_to_phone)
        .unwrap_or(false);
    let peer_hex = peer.to_string();
    let skip = st::pc_question_skipped(
        switch_on,
        crate::core::perms_of(&settings, &peer_hex).audio_skip_confirm,
    );

    // 1. The PC's own question (PC audio on the phone only).
    if st::needs_pc_confirm(d, skip) && !synth() && !retry {
        let (tx, rx) = oneshot::channel();
        ui(UiEvent::AskAudioShare {
            from: name.clone(),
            peer_id: peer_hex.clone(),
            reply: OfferReply::new(tx),
        });
        let answer = tokio::select! {
            a = tokio::time::timeout(CONFIRM_TIMEOUT, rx) => a,
            () = stop.notified() => {
                log.line(&format!("AUDIO {word} cancelled before asking"));
                tell_refused(node.clone(), peer, phone_waits);
                return st::Attempt::NotStarted;
            }
        };
        if !matches!(answer, Ok(Ok(true))) {
            log.line(&format!("AUDIO {word} not confirmed on the PC"));
            crate::applog::emit(crate::applog::audio("declined_here", word, 0, ""));
            tell_refused(node.clone(), peer, phone_waits);
            return st::Attempt::NotStarted;
        }
    }

    if !retry {
        crate::core::clear_declined(session_kind(d));
    }

    // 2. Ask the phone (it asks its own user for its audio).
    let req = AudioStart {
        id: 0,
        sample_rate: 48_000,
        channels: 2,
        direction: d.wire(),
        source: AUDIO_SOURCE_PLAYBACK,
        resume: retry,
    };
    let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked = {
        let (ui, name, sent) = (ui.clone(), name.clone(), sent.clone());
        move || {
            sent.store(true, std::sync::atomic::Ordering::Relaxed);
            if d == Dir::PhoneToPc && !retry {
                ui(UiEvent::AudioAsking(st::asking_text(d, &name)));
            }
        }
    };
    log.line(&format!("AUDIO {word} asking"));
    crate::applog::emit(crate::applog::audio("asked", word, 0, ""));
    let opened = tokio::select! {
        r = crate::core::dial(&node, &peer, node.open_audio(&peer, req, asked)) => r,
        () = stop.notified() => {
            ui(UiEvent::AudioAskEnded);
            log.line(&format!("AUDIO {word} request cancelled by the user"));
            crate::applog::emit(crate::applog::audio("cancelled", word, 0, ""));
            return st::Attempt::NotStarted;
        }
    };
    let mut sess = match opened {
        Ok(s) => s,
        Err(e) => {
            let sent = sent.load(std::sync::atomic::Ordering::Relaxed);
            log.line(&format!("AUDIO {word} refused: {e} (request sent: {sent})"));
            crate::applog::emit(crate::applog::audio("refused", word, 0, &e.to_string()));
            note_refusal(peer, d, &e);
            if !retry {
                ui(UiEvent::Info(st::request_failed_text(d, &name, &e, sent)));
            }
            return match e {
                pb_transport::Error::AudioRefused(pb_protocol::control::AudioReason::Declined) => {
                    st::Attempt::Declined
                }
                _ => st::Attempt::NotStarted,
            };
        }
    };
    if !track(|t| t.running(d)) {
        sess.stop();
        return st::Attempt::NotStarted;
    }
    crate::core::touch(&peer);
    ui(UiEvent::AudioAskEnded);
    log.line(&format!(
        "AUDIO {word} started ({} Hz, {} ch, codec {})",
        sess.accept.sample_rate, sess.accept.channels, sess.accept.codec
    ));
    crate::applog::emit(crate::applog::audio("started", word, 0, ""));
    ui(UiEvent::AudioChanged);
    let began = Instant::now();

    // 3. Move audio until something ends it, out of EcoQoS (Relay turns it on at start). Throttled, the PC capture
    // delivered frames unevenly and the phone ran dry 5 to 7 times in two minutes against once; playing the phone's
    // audio, one frame's decode took up to 45-48 ms against about 2 ms (both measured 2026-11-15, the second in
    // alternating 5-minute arms). Restored when the share ends.
    let _eco = st::EcoLift::new(&ECO_LIFT, |on| {
        let _ = pb_platform_win::power::set_eco_qos(on);
    });
    let (sess, end) = match d {
        // The output stream is not `Send`: it lives on one thread for the
        // whole session, which drives the async loop from there.
        Dir::PhoneToPc => {
            let (handle, stop, log, ui) = (
                tokio::runtime::Handle::current(),
                stop.clone(),
                log.clone(),
                ui.clone(),
            );
            let joined = tokio::task::spawn_blocking(move || {
                let mut sess = sess;
                let end = handle.block_on(play_phone_audio(&mut sess, &stop, &log, &ui));
                (sess, end)
            })
            .await;
            match joined {
                Ok(r) => r,
                Err(_) => return st::Attempt::NotStarted,
            }
        }
        Dir::PcToPhone => {
            let end = capture_pc_audio(&mut sess, &stop, &log).await;
            (sess, end)
        }
    };
    sess.stop();
    // The last contact is the end of the session, not its start.
    crate::core::touch(&peer);
    let secs = began.elapsed().as_secs();
    log.line(&format!(
        "AUDIO {word} ended after {secs} s: {end:?} ({})",
        sess.end_detail()
    ));
    crate::applog::emit(crate::applog::audio(
        "ended",
        word,
        secs,
        &format!("{end:?}"),
    ));
    crate::core::record(
        &settings,
        &peer,
        crate::timeline::audio_entry(&name, timeline_dir(d), d.title(), secs),
    );
    if let Some(text) = st::ended_text(d, &name, &end) {
        ui(UiEvent::Info(text));
    }
    st::Attempt::Ended(end)
}

/// `peer_resumes`: the phone lists `audio-resume`; a dead link to an older phone is an ordinary lost link (no retries).
fn cause_of(ev: Option<AudioEvent>, peer_resumes: bool) -> End {
    match ev {
        Some(AudioEvent::Stopped { by_peer: true }) => End::PeerStopped,
        Some(AudioEvent::LinkDown) if peer_resumes => End::LinkDown,
        Some(AudioEvent::LinkDown) => End::LinkLost,
        Some(AudioEvent::Violation(_)) => End::Violation,
        Some(AudioEvent::Stopped { by_peer: false } | AudioEvent::WriteFailed(_)) | None => {
            End::LinkLost
        }
    }
}

/// The phone sends, this PC plays.
async fn play_phone_audio(
    sess: &mut pb_transport::audio::AudioSession,
    stop: &Notify,
    log: &Log,
    ui: &Ui,
) -> End {
    let resumes = sess.peer_resumes();
    // The session just came up: the first frame has until STALL_MS to arrive.
    LAST_FRAME_MS.store(clock_ms(), Ordering::Relaxed);
    let _clock = StallClock;
    let mut stall_tick = tokio::time::interval(Duration::from_millis(500));
    let mut was_stalled = false;
    // Packets are about 6 ms each, so this bounds a scheduling hiccup, not
    // the latency: the ring behind it keeps that.
    let (tx, rx) = mpsc::channel::<Vec<u8>>(32);
    let mut opus = None;
    if sess.accept.codec == pb_protocol::control::AUDIO_CODEC_OPUS {
        match OpusDec::new(sess.accept.sample_rate, sess.accept.channels) {
            Ok(d) => opus = Some(d),
            Err(e) => {
                log.line(&format!("AUDIO decoder couldn't start: {e}"));
                return End::DeviceFailed(st::device_text(Dir::PhoneToPc, &e));
            }
        }
    }
    let out = if synth() {
        None
    } else {
        match AudioOut::start(sess.accept.sample_rate, sess.accept.channels, rx) {
            Ok(o) => Some(o),
            Err(e) => {
                log.line(&format!("AUDIO output couldn't start: {e}"));
                return End::DeviceFailed(st::device_text(Dir::PhoneToPc, &e.to_string()));
            }
        }
    };
    if let Some(o) = out.as_ref() {
        log.line(&format!("AUDIO output device {}", o.device()));
    }
    #[cfg(feature = "test-hooks")]
    if let Some(line) = pb_transport::impair::banner() {
        log.line(&line);
    }
    let (dropped, underruns) = {
        let o = out.as_ref();
        (
            move || o.map_or(0, AudioOut::dropped_ms),
            move || o.map_or(0, AudioOut::underruns),
        )
    };
    // Concealment on the clock (pb_platform_win::conceal): off. It failed its A/B on 2026-11-15 (no fewer dropouts;
    // made-up sound in place of 30-50 real frames per 3 min). A test build can turn it on with `playout clock`.
    #[cfg(feature = "test-hooks")]
    let asked =
        matches!(pb_transport::impair::from_exe_dir(), Some(Ok((ref i, _))) if i.playout_clock);
    #[cfg(not(feature = "test-hooks"))]
    let asked = false;
    if asked {
        log.line("AUDIO playout clock (test option): concealment on the clock is on");
    }
    let clock_on = opus.is_some() && out.is_some() && asked;
    // Test builds only (`link down at T`): end the first share of this run as a dead link after T ms, so the resume
    // can be checked on a real phone without cutting the link.
    let link_down_ms = link_down_after();
    let link_down = tokio::time::sleep(std::time::Duration::from_millis(link_down_ms.unwrap_or(0)));
    tokio::pin!(link_down);
    let mut link_down_pending = link_down_ms.is_some();
    if let Some(ms) = link_down_ms {
        log.line(&format!(
            "AUDIO test hook: this share ends as a dead link after {ms} ms"
        ));
    }
    let mut conceal = ClockConceal::default();
    let mut conceal_tick = tokio::time::interval(Duration::from_millis(5));
    conceal_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let (mut last_tick, mut tick_max_ms) = (Instant::now(), 0u64);
    // `recv_frame` borrows the whole session: watch its events separately.
    let mut events = std::mem::replace(&mut sess.events, mpsc::unbounded_channel().1);
    let began = Instant::now();
    let mut arrivals = st::Arrivals::default();
    let mut window = Instant::now();
    let (mut decode_us_total, mut decode_us_max) = (0u64, 0u64);
    // Decoded chunks the player queue had no room for (dropped here, before the ring): cumulative.
    let mut chan_dropped = 0u64;
    let mut ages_before = [0u64; pb_transport::audio::AGE_BINS];
    let mut path_before = None;
    let mut playout = PlayoutTarget::default();
    let mut steered = Instant::now();
    let end = loop {
        tokio::select! {
            // Frames first: the clock must not make up a frame while a real one is waiting.
            biased;
            f = sess.recv_frame() => match f {
                // A full player queue drops the newest chunk; the device
                // side keeps its own latency bound.
                Some(f) => {
                    arrivals.frame(began.elapsed().as_millis() as u64, f.samples.len());
                    LAST_FRAME_MS.store(clock_ms(), Ordering::Relaxed);
                    let t0 = Instant::now();
                    let pcm = match opus.as_mut() {
                        // A slot a made-up frame already stood in for is skipped, never decoded.
                        Some(_)
                            if clock_on
                                && conceal.on_slot(out.as_ref().is_some_and(AudioOut::playing))
                                    == Slot::Skip =>
                        {
                            Vec::new()
                        }
                        Some(d) => d.decode(&f.samples),
                        None => f.samples,
                    };
                    let spent = t0.elapsed().as_micros() as u64;
                    decode_us_total += spent;
                    decode_us_max = decode_us_max.max(spent);
                    arrivals.level(&pcm);
                    if !pcm.is_empty() && tx.try_send(pcm).is_err() {
                        chan_dropped += 1;
                    }
                    if steered.elapsed() >= Duration::from_secs(TARGET_WINDOW_S) {
                        steered = Instant::now();
                        let want = playout.note(arrivals.take_recent_gap_ms());
                        if let Some(o) = out.as_ref() {
                            o.set_target_ms(want);
                        }
                    }
                    if window.elapsed() >= Duration::from_secs(10) {
                        let n = sess.stats();
                        log.line(&format!(
                            "AUDIO arrivals {} packets={} lost={} late={} queue_dropped={} decode_avg_us={} decode_max_us={} target_ms={} max_age_ms={} quic_lost={} paths={} rtt_ms={} chan_dropped={}",
                            arrivals.line(dropped(), underruns()),
                            n.packets, n.lost, n.late, n.queue_dropped,
                            decode_us_total / arrivals.frames.max(1), decode_us_max,
                            out.as_ref().map_or(0, AudioOut::target_ms),
                            n.max_age_ms, n.quic_lost, n.paths, n.rtt_ms, chan_dropped
                        ));
                        if let Some(o) = out.as_ref() {
                            let w = o.take_window();
                            let cw = conceal.take_window();
                            let ages: [u64; pb_transport::audio::AGE_BINS] =
                                std::array::from_fn(|i| n.age_bins[i] - ages_before[i]);
                            ages_before = n.age_bins;
                            log.line(&format!(
                                "AUDIO playout window_ms={} consumed_ms={} dry_ms={} starved={} max_callback_gap_ms={} queue_low_ms={} queue_peak_ms={} trim_ppm={} device_buffer_ms={} thread_priority={} max_sent_gap_ms={} conceal_frames={} repaid={} cleared={} tick_max_ms={} ages_20_40_60_80_100_150_200_300_more={ages:?}",
                                window.elapsed().as_millis(),
                                w.consumed_ms,
                                w.dry_ms,
                                w.starved,
                                w.max_callback_gap_ms,
                                w.queue_low_ms,
                                w.queue_peak_ms,
                                w.trim_ppm,
                                w.device_buffer_ms,
                                o.thread_priority(),
                                n.max_sent_gap_ms,
                                cw.concealed,
                                cw.repaid,
                                cw.cleared,
                                tick_max_ms,
                            ));
                            tick_max_ms = 0;
                        }
                        let path = sess.path_addr().map(|a| a.ip());
                        if path != path_before {
                            log.line(&format!("AUDIO path {path:?}"));
                            path_before = path;
                        }
                        arrivals.reset_window();
                        decode_us_total = 0;
                        decode_us_max = 0;
                        window = Instant::now();
                    }
                }
                None => break cause_of(events.recv().await, resumes),
            },
            ev = events.recv() => break cause_of(ev, resumes),
            () = stop.notified() => break End::LocalStop,
            () = &mut link_down, if link_down_pending => {
                link_down_pending = false;
                #[cfg(feature = "test-hooks")]
                sess.simulate_link_down();
            }
            _ = conceal_tick.tick(), if clock_on => {
                let now = Instant::now();
                tick_max_ms = tick_max_ms.max(now.duration_since(last_tick).as_millis() as u64);
                last_tick = now;
                if let (Some(o), Some(d)) = (out.as_ref(), opus.as_mut()) {
                    if conceal.on_tick(o.playing(), o.queued_ms()) {
                        let pcm = d.decode(&[]);
                        if !pcm.is_empty() && tx.try_send(pcm).is_err() {
                            chan_dropped += 1;
                        }
                    }
                }
            }
            // The flyout only repaints on an event: tell it when the stall starts or ends.
            _ = stall_tick.tick() => {
                if let Some(why) = out.as_ref().and_then(AudioOut::failed) {
                    log.line(&format!("AUDIO output failed: {why}"));
                    break End::DeviceFailed(st::device_text(Dir::PhoneToPc, why));
                }
                let now = stalled();
                if now != was_stalled {
                    was_stalled = now;
                    ui(UiEvent::AudioChanged);
                }
            }
        }
    };
    log.line(&format!(
        "AUDIO playback dropped_ms={} underruns={} (counted per sample frame, not per network chunk)",
        dropped(),
        underruns()
    ));
    end
}

/// This PC captures its output, the phone plays.
async fn capture_pc_audio(
    sess: &mut pb_transport::audio::AudioSession,
    stop: &Notify,
    log: &Log,
) -> End {
    let resumes = sess.peer_resumes();
    if synth() {
        return send_test_tone(sess, stop, log).await;
    }
    let (ftx, mut frx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (etx, mut erx) = mpsc::unbounded_channel::<String>();
    let started = tokio::task::spawn_blocking(move || {
        AudioCapture::start(
            move |f| {
                let _ = ftx.send(f);
            },
            move |e| {
                let _ = etx.send(e.to_string());
            },
        )
    })
    .await;
    let cap = match started {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            log.line(&format!("AUDIO capture couldn't start: {e}"));
            return End::DeviceFailed(st::device_text(Dir::PcToPhone, &e.to_string()));
        }
        Err(_) => return End::DeviceFailed(st::device_text(Dir::PcToPhone, "capture failed")),
    };
    // The PC stays quiet while the phone plays (the capture is taken before the mute, so the phone still gets the
    // sound). Held until this function ends, however it ends; a crash is covered by the note `pc_mute` leaves.
    let quiet = crate::pc_mute::Hold::new();
    log.line(if quiet.muted() {
        "AUDIO this PC's speakers are muted while the phone plays"
    } else {
        "AUDIO this PC's speakers were not muted (already muted, or Windows refused)"
    });
    // Every 10 s: how steadily the capture delivered (a gap here is the PC's, before the network).
    let (mut frames, mut max_gap_ms, mut last_frame, mut window) =
        (0u64, 0u64, None::<Instant>, Instant::now());
    let end = loop {
        tokio::select! {
            f = frx.recv() => match f {
                Some(f) => {
                    let now = Instant::now();
                    if let Some(prev) = last_frame {
                        max_gap_ms = max_gap_ms.max(now.duration_since(prev).as_millis() as u64);
                    }
                    last_frame = Some(now);
                    frames += 1;
                    if sess.send_frame(f).is_err() {
                        break cause_of(sess.events.recv().await, resumes);
                    }
                    if window.elapsed() >= Duration::from_secs(10) {
                        let n = sess.stats();
                        log.line(&format!(
                            "AUDIO sending frames={frames} max_capture_gap_ms={max_gap_ms} packets={} quic_lost={} paths={} rtt_ms={}",
                            n.packets, n.quic_lost, n.paths, n.rtt_ms
                        ));
                        (frames, max_gap_ms, window) = (0, 0, Instant::now());
                    }
                }
                None => {
                    // The capture thread reports the cause (default device
                    // changed, device removed) just before it ends the frames.
                    let why = erx.try_recv().unwrap_or_else(|_| "capture ended".into());
                    break End::DeviceFailed(st::device_text(Dir::PcToPhone, &why));
                }
            },
            e = erx.recv() => if let Some(e) = e {
                break End::DeviceFailed(st::device_text(Dir::PcToPhone, &e));
            },
            ev = sess.events.recv() => break cause_of(ev, resumes),
            () = stop.notified() => break End::LocalStop,
        }
    };
    // Joining the capture thread may wait on the device: not on the runtime.
    let _ = tokio::task::spawn_blocking(move || drop(cap)).await;
    drop(quiet);
    end
}

/// `--test-audio-synth`, PC to phone: a quiet tone at the real rate.
async fn send_test_tone(
    sess: &mut pb_transport::audio::AudioSession,
    stop: &Notify,
    log: &Log,
) -> End {
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let (mut n, mut last_log) = (0u64, Instant::now());
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let mut f = Vec::with_capacity(3840);
                for _ in 0..960 {
                    let phase = (n % 109) as f32 / 109.0 * std::f32::consts::TAU;
                    let v = ((phase.sin() * 800.0) as i16).to_le_bytes();
                    f.extend_from_slice(&v);
                    f.extend_from_slice(&v);
                    n += 1;
                }
                if sess.send_frame(f).is_err() {
                    return cause_of(sess.events.recv().await, sess.peer_resumes());
                }
                if last_log.elapsed() >= Duration::from_secs(10) {
                    let st = sess.stats();
                    log.line(&format!("AUDIO test tone packets={} quic_lost={} paths={} rtt_ms={}", st.packets, st.quic_lost, st.paths, st.rtt_ms));
                    last_log = Instant::now();
                }
            }
            ev = sess.events.recv() => return cause_of(ev, sess.peer_resumes()),
            () = stop.notified() => return End::LocalStop,
        }
    }
}

/// Home says "Declined on the phone" for a refused audio start, as for screen, camera and control.
fn note_refusal(peer: pb_identity::PeerId, d: Dir, e: &pb_transport::Error) {
    let declined = matches!(
        e,
        pb_transport::Error::Declined
            | pb_transport::Error::AudioRefused(pb_protocol::control::AudioReason::Declined)
    );
    if declined {
        crate::core::note_declined(peer, session_kind(d));
    }
}

fn session_kind(d: Dir) -> crate::pages::home::SessionKind {
    match d {
        Dir::PhoneToPc => crate::pages::home::SessionKind::PhoneAudio,
        Dir::PcToPhone => crate::pages::home::SessionKind::PcAudio,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_no_to_a_phones_pc_audio_reaches_that_phone_only_when_it_asked() {
        use pb_protocol::control::{ControlMsg, StartKind, StartRefused};
        let store = || -> pb_transport::SharedStore {
            Arc::new(Mutex::new(pb_identity::MemoryPeerStore::default()))
        };
        let node = |seed: u8, store: pb_transport::SharedStore| async move {
            let config = pb_transport::NodeConfig {
                device_name: format!("node {seed}"),
                port: None,
                discovery_port: None,
                tuning: Default::default(),
            };
            let identity = pb_identity::Identity::from_seed([seed; 32]);
            Node::bind(&identity, store, config).await.unwrap()
        };
        let pc_store = store();
        let (pc, mut pc_ev) = node(232, pc_store.clone()).await;
        let (phone, mut phone_ev) = node(233, store()).await;
        let code = pc
            .open_pairing(vec![format!("127.0.0.1:{}", pc.port())])
            .unwrap();
        let joining = phone.join(&code).await.unwrap();
        let pending = pc_ev.pairings.recv().await.unwrap();
        let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
        assert!(h.is_ok() && j.is_ok());
        let id = phone.peer_id();
        {
            let mut store = pc_store.lock().unwrap();
            let mut p = store.get(&id).unwrap();
            p.addrs = vec![format!("127.0.0.1:{}", phone.port())];
            store.pin(p);
        }
        let dir = std::env::temp_dir().join(format!("pb-no-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = Log::open(dir.join("tray.log"));
        // The person at the PC says no.
        let ui: Ui = Arc::new(|e: UiEvent| {
            if let UiEvent::AskAudioShare { reply, .. } = e {
                reply.answer(false);
            }
        });
        let settings = SharedSettings::default();
        let ask = || {
            run(
                &pc,
                &id,
                "Pixel 8",
                Dir::PcToPhone,
                &log,
                &ui,
                &settings,
                Arc::new(Notify::new()),
                false,
            )
        };
        let second = std::time::Duration::from_secs(1);
        // The PC's own button: the phone hears nothing.
        ask().await;
        assert!(tokio::time::timeout(second, phone_ev.sessions.recv())
            .await
            .is_err());
        phone_asked(id);
        ask().await;
        let mut s = tokio::time::timeout(5 * second, phone_ev.sessions.recv())
            .await
            .expect("the phone is told")
            .unwrap();
        let kind = StartKind::PcAudio as i32;
        assert_eq!(
            s.recv().await.unwrap(),
            Some(ControlMsg::StartRefused(StartRefused { kind }))
        );
        s.close_taken();
        phone.shutdown().await;
        pc.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_audio_start_says_declined() {
        use crate::pages::home::SessionKind;
        use pb_protocol::control::AudioReason;
        let peer = pb_identity::Identity::from_seed([231; 32]).peer_id();
        let now = crate::timeline::now_unix();
        let busy = pb_transport::Error::AudioRefused(AudioReason::Busy);
        note_refusal(peer, Dir::PcToPhone, &busy);
        assert_eq!(crate::core::declined(peer, now), None);
        let no = pb_transport::Error::AudioRefused(AudioReason::Declined);
        note_refusal(peer, Dir::PcToPhone, &no);
        let said = crate::core::declined(peer, now).map(|d| d.0);
        assert_eq!(said, Some(SessionKind::PcAudio));
    }

    /// Early returns in `play_phone_audio` (decoder or output failing) must not leave the next share "stalled".
    #[test]
    fn the_stall_clock_is_cleared_when_the_loop_ends_any_way() {
        LAST_FRAME_MS.store(1, Ordering::Relaxed);
        assert_ne!(
            LAST_FRAME_MS.load(Ordering::Relaxed),
            0,
            "a share is running"
        );
        drop(StallClock);
        assert!(
            !stalled(),
            "after the loop ended there is nothing to be stalled"
        );
        assert_eq!(LAST_FRAME_MS.load(Ordering::Relaxed), 0);
    }
}

#[cfg(test)]
mod resume_cap_tests {
    use super::*;

    /// Adversarial pass C1: an older phone would ask its user afresh on every retry; it gets no retries.
    #[test]
    fn retries_only_a_phone_that_can_resume() {
        assert_eq!(cause_of(Some(AudioEvent::LinkDown), true), End::LinkDown);
        assert_eq!(cause_of(Some(AudioEvent::LinkDown), false), End::LinkLost);
        assert_eq!(cause_of(None, true), End::LinkLost);
    }
}
