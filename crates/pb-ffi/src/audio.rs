//! Audio sharing for the phone: the responder side of `AudioStart` (the PC
//! dials, see `pb_transport::audio`). Direction 0 (phone to PC) is consented
//! on the phone: the app is asked and answers with [`PbNode::answer_audio_accept`]
//! / [`PbNode::answer_audio_refuse`]. Direction 1 (PC to phone) was consented on
//! the PC, so the phone only checks limits and busy, then plays.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pb_protocol::control::{
    AudioAccept, AudioReason, AudioStart, AUDIO_CODEC_OPUS, AUDIO_PC_TO_PHONE, AUDIO_PHONE_TO_PC,
    AUDIO_SOURCE_PLAYBACK,
};
use pb_transport::audio::{serve_audio, AudioEvent, AudioSession, AudioSlots};
use pb_transport::Session;
use tokio::sync::{mpsc, oneshot, Notify};

use crate::opus_enc::OpusEnc;
use crate::{fail, push, Events, PbError, PbEvent};

/// How long the user has to answer an audio request (the PC waits 40 s).
pub(crate) const ASK_TIMEOUT: Duration = Duration::from_secs(35);

/// Why an audio session ended (`PbEvent::AudioEnded`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PbAudioEnd {
    /// The PC pressed Stop (or closed its side on purpose).
    PeerStopped,
    /// This phone ended it (Stop in the app or notification, sharing app closed).
    LocalStop,
    /// The link dropped.
    LinkLost,
    /// The link died (heartbeat silence) during a phone-to-PC share: keep the capture for
    /// [`AUDIO_RESUME_GRACE`], that PC's retry resumes it without asking.
    LinkDown,
    /// The PC broke the audio rules (bad frame, bad stream); the session was closed.
    Violation { message: String },
    /// Writing to the PC failed.
    WriteFailed { message: String },
}

/// Receives the PCM of a PC to phone session. Called on a Rust thread, one
/// frame at a time, in order. The frame is a whole number of 16-bit samples.
#[uniffi::export(with_foreign)]
pub trait AudioSink: Send + Sync {
    fn on_frame(&self, frame: Vec<u8>) -> Result<(), PbError>;
}

/// The phone's side of a phone to PC session: Kotlin feeds PCM in here.
#[derive(uniffi::Object)]
pub struct PbAudioOut {
    /// Only while the session runs: the app keeps this handle until its garbage collector frees it,
    /// and a session kept here would keep the node's port in use after the node stops.
    session: Mutex<Option<Arc<AudioSession>>>,
    ended: AtomicBool,
    ctl: Arc<Ctl>,
    /// [`Self::send_pcm`]'s encoder, made at its first frame the PC can receive.
    enc: Mutex<Option<OpusEnc>>,
    /// The slowest hand-over to the transport since the last stats line, in microseconds.
    send_max_us: AtomicU64,
}

/// Whether [`PbAudioOut::send_pcm`] can encode this format (the app falls back
/// to Android's encoder when it cannot).
#[uniffi::export]
pub fn native_opus_supported(sample_rate: u32, channels: u32) -> bool {
    OpusEnc::new(sample_rate, channels).is_ok()
}

/// Stop request shared by the session task and its handles.
#[derive(Default)]
struct Ctl {
    notify: Notify,
    local: AtomicBool,
}

impl Ctl {
    fn stop(&self) {
        self.local.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }
}

#[uniffi::export]
impl PbAudioOut {
    /// Send one PCM frame (16-bit LE interleaved, exactly the bytes of one
    /// capture buffer: copy the buffer to its length before calling). Frames
    /// given before the PC has the stream are dropped. Fails once the session
    /// ended or when the frame breaks the format rules.
    pub fn send_frame(&self, frame: Vec<u8>) -> Result<(), PbError> {
        let session = lock(&self.session).clone();
        match session {
            Some(s) => self.timed(|| s.send_frame(frame)).map_err(fail),
            None if self.ended.load(Ordering::SeqCst) => Err(fail(pb_transport::Error::Closed)),
            None => Ok(()),
        }
    }

    /// Send one PCM frame (as for [`Self::send_frame`]) as Opus, encoded here
    /// on the calling thread: for a session accepted with the Opus codec. A
    /// 20 ms packet leaves with every 20 ms of frames given. Frames given before
    /// the PC has the stream are dropped, not encoded.
    pub fn send_pcm(&self, frame: Vec<u8>) -> Result<(), PbError> {
        let session = lock(&self.session).clone();
        let Some(s) = session else {
            return if self.ended.load(Ordering::SeqCst) {
                Err(fail(pb_transport::Error::Closed))
            } else {
                Ok(())
            };
        };
        let packets = {
            let mut enc = lock(&self.enc);
            if enc.is_none() {
                if s.accept.codec != AUDIO_CODEC_OPUS {
                    return Err(fail("this share was accepted as PCM, not Opus"));
                }
                *enc = Some(OpusEnc::new(s.accept.sample_rate, s.accept.channels).map_err(fail)?);
            }
            match enc.as_mut() {
                Some(e) => e.push(&frame).map_err(fail)?,
                None => return Ok(()),
            }
        };
        for p in packets {
            self.timed(|| s.send_frame(p)).map_err(fail)?;
        }
        Ok(())
    }

    /// Whether the session has ended (a send then fails with "closed"): the app keeps its capture after a dead
    /// link, so a send that fails on an ended session must not end the capture.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// End the session (the PC is told). Idempotent.
    pub fn stop(&self) {
        self.ctl.stop();
    }

    /// One log line about the sending side (counts only).
    pub fn stats_line(&self) -> String {
        let session = lock(&self.session).clone();
        match session {
            Some(s) => {
                let n = s.stats();
                let mut line = format!(
                    "packets={} quic_lost={} paths={} rtt_ms={} skipped_frames={} peak_backlog_bytes={}",
                    n.packets, n.quic_lost, n.paths, n.rtt_ms, n.skipped_frames, n.peak_backlog_bytes
                );
                line += &format!(
                    " transport_send_max_us={}",
                    self.send_max_us.swap(0, Ordering::Relaxed)
                );
                if let Some(e) = lock(&self.enc).as_mut() {
                    let t = e.take_timing();
                    line += &format!(
                        " encoded={} encode_avg_us={} encode_max_us={}",
                        t.packets,
                        t.total_us / t.packets.max(1),
                        t.max_us
                    );
                }
                line
            }
            None => "no session yet".into(),
        }
    }
}

impl PbAudioOut {
    /// Runs one hand-over to the transport and keeps the slowest for the stats line.
    fn timed<R>(&self, send: impl FnOnce() -> R) -> R {
        let began = std::time::Instant::now();
        let r = send();
        self.send_max_us
            .fetch_max(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        r
    }
}

/// The user's answer to an audio request.
enum Answer {
    Accept {
        sample_rate: u32,
        channels: u32,
        codec: u32,
        out: Arc<PbAudioOut>,
    },
    Refuse(AudioReason),
}

/// One direction's running state.
#[derive(Default)]
struct Dir {
    /// Being asked or running.
    busy: AtomicBool,
    ctl: Mutex<Option<Arc<Ctl>>>,
}

/// What the phone does with an `AudioStart` before anyone is asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Refuse(AudioReason),
    /// Phone audio goes to the PC: the phone's user decides.
    Ask,
    /// PC audio to the phone: the PC's user already decided.
    Accept,
}

/// Limits first, then the receiver being there, then busy. `valid`: the
/// request passed `AudioStart::validate`.
pub(crate) fn gate(direction: u32, valid: bool, has_sink: bool, busy: bool) -> Gate {
    if !valid {
        return Gate::Refuse(AudioReason::BadParams);
    }
    if direction == AUDIO_PC_TO_PHONE && !has_sink {
        return Gate::Refuse(AudioReason::Unavailable);
    }
    if busy {
        return Gate::Refuse(AudioReason::Busy);
    }
    if direction == AUDIO_PHONE_TO_PC {
        Gate::Ask
    } else {
        Gate::Accept
    }
}

/// How a session ended, from the transport's report, whether this phone
/// asked for the stop and whether the PC retries after a dead link (`audio-resume`).
pub(crate) fn end_cause(
    ev: Option<AudioEvent>,
    local_stop: bool,
    peer_resumes: bool,
) -> PbAudioEnd {
    if local_stop {
        return PbAudioEnd::LocalStop;
    }
    match ev {
        Some(AudioEvent::Stopped { by_peer: true }) => PbAudioEnd::PeerStopped,
        Some(AudioEvent::LinkDown) if peer_resumes => PbAudioEnd::LinkDown,
        Some(AudioEvent::LinkDown) => PbAudioEnd::LinkLost,
        Some(AudioEvent::Violation(message)) => PbAudioEnd::Violation { message },
        Some(AudioEvent::WriteFailed(message)) => PbAudioEnd::WriteFailed { message },
        Some(AudioEvent::Stopped { by_peer: false }) | None => PbAudioEnd::LinkLost,
    }
}

/// How long a phone-to-PC capture is kept after its link died, for the PC's retries. Longer than the PC's 120 s of
/// retries: each side's 45 s watchdog fires on its own clock.
pub(crate) const AUDIO_RESUME_GRACE: Duration = Duration::from_secs(150);

/// The PC whose phone-to-PC share lost its link, and until when its retry may resume it.
#[derive(Debug, Clone)]
pub(crate) struct AudioGrace {
    peer: String,
    until: std::time::Instant,
}

impl AudioGrace {
    pub(crate) fn new(peer: String, now: std::time::Instant) -> Self {
        Self {
            peer,
            until: now + AUDIO_RESUME_GRACE,
        }
    }
}

/// What a phone-to-PC request gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResumeGate {
    /// A share the user started: the usual question.
    Ask,
    /// The PC's retry within the grace: the app re-attaches the capture it kept, without asking.
    Resume,
    /// A retry with nothing to resume: declined without a word to the user, never a new question.
    DeclineQuietly,
}

/// `resume`: the request says it is a retry. A request the user started drops what was kept.
pub(crate) fn resume_gate(
    resume: bool,
    grace: &mut Option<AudioGrace>,
    peer: &str,
    now: std::time::Instant,
) -> ResumeGate {
    if !resume {
        *grace = None;
        return ResumeGate::Ask;
    }
    if grace
        .as_ref()
        .is_some_and(|g| g.peer == peer && now < g.until)
    {
        *grace = None;
        ResumeGate::Resume
    } else {
        ResumeGate::DeclineQuietly
    }
}

/// A resumed session that never started gives back the grace it took (same PC, same deadline), so the next
/// retry still resumes. Never replaces a grace set meanwhile.
pub(crate) fn restore_grace(slot: &mut Option<AudioGrace>, taken: Option<AudioGrace>) {
    if slot.is_none() {
        *slot = taken;
    }
}

/// Audio state shared by the node and the session pumps.
pub(crate) struct AudioHub {
    events: Events,
    slots: AudioSlots,
    sink: Mutex<Option<Arc<dyn AudioSink>>>,
    dirs: [Dir; 2],
    pending: Mutex<HashMap<u64, oneshot::Sender<Answer>>>,
    /// The receiving session's last stats line (PC to phone).
    rx_line: Mutex<String>,
    /// A phone-to-PC share whose link died, kept for that PC's retry.
    grace: Mutex<Option<AudioGrace>>,
    arm: Arc<crate::Arm>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn take_events(s: &mut AudioSession) -> mpsc::UnboundedReceiver<AudioEvent> {
    std::mem::replace(&mut s.events, mpsc::unbounded_channel().1)
}

impl AudioHub {
    pub(crate) fn new(events: Events, slots: AudioSlots, arm: Arc<crate::Arm>) -> Self {
        Self {
            events,
            slots,
            sink: Mutex::new(None),
            dirs: [Dir::default(), Dir::default()],
            pending: Mutex::default(),
            rx_line: Mutex::default(),
            grace: Mutex::default(),
            arm,
        }
    }

    pub(crate) fn rx_stats_line(&self) -> String {
        lock(&self.rx_line).clone()
    }

    pub(crate) fn set_sink(&self, sink: Option<Arc<dyn AudioSink>>) {
        *lock(&self.sink) = sink;
    }

    pub(crate) fn active(&self, direction: u8) -> bool {
        self.dirs
            .get(direction as usize)
            .is_some_and(|d| d.busy.load(Ordering::SeqCst))
    }

    /// Stop the session (or the question) of `direction`. False: none.
    pub(crate) fn stop(&self, direction: u8) -> bool {
        let Some(d) = self.dirs.get(direction as usize) else {
            return false;
        };
        match lock(&d.ctl).as_ref() {
            Some(c) => {
                c.stop();
                true
            }
            None => false,
        }
    }

    pub(crate) fn accept(
        &self,
        id: u64,
        sample_rate: u32,
        channels: u32,
        codec: u32,
    ) -> Option<Arc<PbAudioOut>> {
        let tx = lock(&self.pending).remove(&id)?;
        let out = Arc::new(PbAudioOut {
            session: Mutex::new(None),
            ended: AtomicBool::new(false),
            ctl: Arc::default(),
            enc: Mutex::new(None),
            send_max_us: AtomicU64::new(0),
        });
        tx.send(Answer::Accept {
            sample_rate,
            channels,
            codec,
            out: out.clone(),
        })
        .ok()?;
        Some(out)
    }

    pub(crate) fn refuse(&self, id: u64, reason: u8) {
        if let Some(tx) = lock(&self.pending).remove(&id) {
            let _ = tx.send(Answer::Refuse(AudioReason::from_code(reason.into())));
        }
    }

    fn release(&self, direction: u32) {
        let d = &self.dirs[direction as usize];
        *lock(&d.ctl) = None;
        d.busy.store(false, Ordering::SeqCst);
    }

    /// A PC sent `AudioStart`: gate, ask if needed, serve, run to the end.
    pub(crate) async fn serve(&self, s: Session, start: AudioStart, name: String) -> String {
        let pid = s.peer.to_string();
        let direction = start.direction;
        let valid = start.validate().is_ok();
        let has_sink = lock(&self.sink).is_some();
        let was_busy = valid
            && self.dirs[direction as usize]
                .busy
                .swap(true, Ordering::SeqCst);
        let g = gate(direction, valid, has_sink, was_busy);
        let resume = start.resume;
        if let Gate::Refuse(reason) = g {
            if valid && !was_busy {
                self.release(direction);
            }
            // A retry the phone cannot take now (still busy with the old session) tries again in 5 s: no notice.
            if resume {
                let _ = serve_audio(s, start, Err(reason), &self.slots).await;
                return format!("audio retry refused: {reason:?}");
            }
            push(
                &self.events,
                PbEvent::AudioRefused {
                    peer_name: name,
                    peer_id: pid.clone(),
                    direction: direction.min(255) as u8,
                    source: start.source.min(255) as u8,
                    reason: reason.code() as u8,
                },
            );
            let _ = serve_audio(s, start, Err(reason), &self.slots).await;
            return format!("audio refused: {reason:?}");
        }
        let ctl: Arc<Ctl>;
        let mut out: Option<Arc<PbAudioOut>> = None;
        // A resume that fails before the session runs gives the grace back.
        let mut resumed: Option<AudioGrace> = None;
        let accept = if g == Gate::Ask {
            let before = lock(&self.grace).clone();
            let rg = resume_gate(
                resume,
                &mut lock(&self.grace),
                &pid,
                std::time::Instant::now(),
            );
            if rg == ResumeGate::Resume {
                resumed = before;
            }
            if rg == ResumeGate::DeclineQuietly {
                self.release(direction);
                let _ = serve_audio(s, start, Err(AudioReason::Declined), &self.slots).await;
                return "audio retry declined: nothing kept to resume".into();
            }
            // A tap covers the phone's sound only: never the microphone, never a PC's own retry.
            let armed = !resume
                && start.source == AUDIO_SOURCE_PLAYBACK
                && self.arm.take(
                    &s.peer,
                    crate::PbStart::PhoneAudio,
                    std::time::Instant::now(),
                );
            let id = crate::next_ask();
            let (tx, rx) = oneshot::channel();
            lock(&self.pending).insert(id, tx);
            // Stop works while the user is still being asked.
            let ask_ctl: Arc<Ctl> = Arc::default();
            *lock(&self.dirs[direction as usize].ctl) = Some(ask_ctl.clone());
            push(
                &self.events,
                PbEvent::AudioRequest {
                    id,
                    peer_name: name.clone(),
                    peer_id: pid.clone(),
                    source: start.source as u8,
                    sample_rate: start.sample_rate,
                    channels: start.channels,
                    resume: rg == ResumeGate::Resume,
                    armed,
                },
            );
            // An answer that is ready wins over a close or a Stop ready at the same moment: dropping it would leave
            // the app capturing for a session that never starts.
            let answer = tokio::select! {
                biased;
                r = tokio::time::timeout(ASK_TIMEOUT, rx) => r.ok().and_then(|r| r.ok()),
                () = s.closed() => None,
                () = ask_ctl.notify.notified() => None,
            };
            lock(&self.pending).remove(&id);
            match answer {
                Some(Answer::Accept {
                    sample_rate,
                    channels,
                    codec,
                    out: o,
                }) => {
                    ctl = o.ctl.clone();
                    *lock(&self.dirs[direction as usize].ctl) = Some(ctl.clone());
                    out = Some(o);
                    Ok(AudioAccept {
                        id: 0,
                        sample_rate,
                        channels,
                        accepted: true,
                        reason: 0,
                        codec,
                    })
                }
                other => {
                    let reason = match other {
                        Some(Answer::Refuse(r)) => r,
                        _ => AudioReason::Declined,
                    };
                    push(&self.events, PbEvent::AudioAskEnded { id });
                    restore_grace(&mut lock(&self.grace), resumed.take());
                    self.release(direction);
                    let _ = serve_audio(s, start, Err(reason), &self.slots).await;
                    return format!("audio not accepted: {reason:?}");
                }
            }
        } else {
            ctl = Arc::default();
            *lock(&self.dirs[direction as usize].ctl) = Some(ctl.clone());
            Ok(AudioAccept {
                id: 0,
                sample_rate: start.sample_rate,
                channels: start.channels,
                accepted: true,
                reason: 0,
                codec: pb_protocol::control::AUDIO_CODEC_PCM,
            })
        };
        let source = start.source as u8;
        let mut session = match serve_audio(s, start, accept, &self.slots).await {
            Ok(a) => a,
            Err(e) => {
                push(
                    &self.events,
                    PbEvent::AudioEnded {
                        direction: direction as u8,
                        cause: end_cause(None, ctl.local.load(Ordering::SeqCst), false),
                    },
                );
                restore_grace(&mut lock(&self.grace), resumed.take());
                self.release(direction);
                return e.to_string();
            }
        };
        let peer_resumes = session.peer_resumes();
        push(
            &self.events,
            PbEvent::AudioStarted {
                peer_name: name,
                peer_id: pid.clone(),
                direction: direction as u8,
                source,
                sample_rate: session.accept.sample_rate,
                channels: session.accept.channels,
            },
        );
        let mut events = take_events(&mut session);
        let cause = if let Some(o) = out {
            let session = Arc::new(session);
            *lock(&o.session) = Some(session.clone());
            let ev = tokio::select! {
                ev = events.recv() => ev,
                () = ctl.notify.notified() => {
                    session.stop();
                    drain(&mut events).await
                }
            };
            o.ended.store(true, Ordering::SeqCst);
            *lock(&o.session) = None;
            end_cause(ev, ctl.local.load(Ordering::SeqCst), peer_resumes)
        } else {
            let ev;
            let mut seen = 0u32;
            loop {
                tokio::select! {
                    f = session.recv_frame() => match f {
                        Some(f) => {
                            seen += 1;
                            if seen.is_multiple_of(500) {
                                let n = session.stats();
                                *lock(&self.rx_line) = format!(
                                    "packets={} lost={} late={} max_age_ms={} quic_lost={} paths={} rtt_ms={}",
                                    n.packets, n.lost, n.late, n.max_age_ms, n.quic_lost, n.paths, n.rtt_ms
                                );
                            }
                            let sink = lock(&self.sink).clone();
                            if let Some(sink) = sink {
                                let _ = sink.on_frame(f.samples);
                            }
                        }
                        None => {
                            ev = drain(&mut events).await;
                            break;
                        }
                    },
                    () = ctl.notify.notified() => {
                        session.stop();
                        ev = drain(&mut events).await;
                        break;
                    }
                }
            }
            end_cause(ev, ctl.local.load(Ordering::SeqCst), peer_resumes)
        };
        if direction == AUDIO_PHONE_TO_PC && cause == PbAudioEnd::LinkDown {
            *lock(&self.grace) = Some(AudioGrace::new(pid.clone(), std::time::Instant::now()));
        }
        // The app hears the end before another request can start.
        push(
            &self.events,
            PbEvent::AudioEnded {
                direction: direction as u8,
                cause,
            },
        );
        self.release(direction);
        "audio ended".into()
    }
}

/// The session's end reason, which the transport reports within moments.
async fn drain(events: &mut mpsc::UnboundedReceiver<AudioEvent>) -> Option<AudioEvent> {
    tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb_identity::{Identity, MemoryPeerStore, PairedPeer};
    use pb_protocol::control::{ControlMsg, AUDIO_SOURCE_MIC};
    use pb_transport::{Node, NodeConfig, SharedStore};

    #[test]
    fn bad_limits_are_refused_before_anything_else() {
        assert_eq!(
            gate(0, false, false, true),
            Gate::Refuse(AudioReason::BadParams)
        );
        assert_eq!(
            gate(1, false, true, false),
            Gate::Refuse(AudioReason::BadParams)
        );
    }

    #[test]
    fn pc_audio_needs_a_player_and_is_never_asked_on_the_phone() {
        assert_eq!(
            gate(AUDIO_PC_TO_PHONE, true, false, false),
            Gate::Refuse(AudioReason::Unavailable)
        );
        assert_eq!(gate(AUDIO_PC_TO_PHONE, true, true, false), Gate::Accept);
    }

    #[test]
    fn phone_audio_always_asks_the_phone_user() {
        assert_eq!(gate(AUDIO_PHONE_TO_PC, true, false, false), Gate::Ask);
        assert_eq!(gate(AUDIO_PHONE_TO_PC, true, true, false), Gate::Ask);
    }

    #[test]
    fn a_busy_direction_is_refused_busy_in_both_directions() {
        assert_eq!(
            gate(AUDIO_PHONE_TO_PC, true, true, true),
            Gate::Refuse(AudioReason::Busy)
        );
        assert_eq!(
            gate(AUDIO_PC_TO_PHONE, true, true, true),
            Gate::Refuse(AudioReason::Busy)
        );
    }

    /// Only a dead link (heartbeat silence) leaves the capture kept for a resume; every other end releases it.
    #[test]
    fn a_dead_link_is_its_own_end() {
        assert_eq!(
            end_cause(Some(AudioEvent::LinkDown), false, true),
            PbAudioEnd::LinkDown
        );
        assert_eq!(
            end_cause(Some(AudioEvent::LinkDown), true, true),
            PbAudioEnd::LocalStop,
            "a stop on the phone wins"
        );
    }

    /// Fable review I5: the link flaps during the resumed handshake. The grace must come back (same PC, same
    /// deadline) so the next retry still resumes instead of being declined.
    #[test]
    fn a_resume_that_fails_to_start_keeps_the_grace() {
        let t0 = std::time::Instant::now();
        let before = Some(AudioGrace::new("pc-a".into(), t0));
        let mut g = before.clone();
        assert_eq!(resume_gate(true, &mut g, "pc-a", t0), ResumeGate::Resume);
        restore_grace(&mut g, before);
        assert_eq!(
            resume_gate(true, &mut g, "pc-a", t0 + Duration::from_secs(1)),
            ResumeGate::Resume
        );
        let mut g = Some(AudioGrace::new("pc-a".into(), t0));
        restore_grace(&mut g, None);
        assert_eq!(
            resume_gate(true, &mut g, "pc-a", t0 + AUDIO_RESUME_GRACE),
            ResumeGate::DeclineQuietly,
            "same deadline, never extended"
        );
    }

    /// Adversarial pass I7: an older PC never retries, so the phone must not hold its capture for it.
    #[test]
    fn holds_only_for_a_pc_that_retries() {
        assert_eq!(
            end_cause(Some(AudioEvent::LinkDown), false, false),
            PbAudioEnd::LinkLost
        );
    }

    #[test]
    fn a_retry_resumes_only_the_same_pc_within_the_grace_and_is_declined_quietly_otherwise() {
        let t0 = std::time::Instant::now();
        let kept = || Some(AudioGrace::new("pc-a".into(), t0));
        let mut g = kept();
        assert_eq!(resume_gate(false, &mut g, "pc-a", t0), ResumeGate::Ask);
        assert!(
            g.is_none(),
            "a share the user starts replaces what was kept"
        );
        let mut g = kept();
        assert_eq!(
            resume_gate(true, &mut g, "pc-b", t0),
            ResumeGate::DeclineQuietly
        );
        assert!(g.is_some(), "another PC does not take it");
        assert_eq!(
            resume_gate(
                true,
                &mut g,
                "pc-a",
                t0 + AUDIO_RESUME_GRACE - Duration::from_millis(1)
            ),
            ResumeGate::Resume
        );
        assert!(g.is_none(), "taken once");
        assert_eq!(
            resume_gate(true, &mut g, "pc-a", t0),
            ResumeGate::DeclineQuietly
        );
        let mut g = kept();
        assert_eq!(
            resume_gate(true, &mut g, "pc-a", t0 + AUDIO_RESUME_GRACE),
            ResumeGate::DeclineQuietly,
            "ran out"
        );
        assert_eq!(
            AUDIO_RESUME_GRACE,
            Duration::from_secs(150),
            "longer than the PC's 120 s of retries: the two watchdogs fire apart"
        );
    }

    #[test]
    fn end_causes_follow_who_stopped() {
        let c = |ev, local| end_cause(ev, local, true);
        assert_eq!(
            c(Some(AudioEvent::Stopped { by_peer: true }), false),
            PbAudioEnd::PeerStopped
        );
        assert_eq!(
            c(Some(AudioEvent::Stopped { by_peer: false }), false),
            PbAudioEnd::LinkLost
        );
        assert_eq!(c(None, false), PbAudioEnd::LinkLost);
        assert_eq!(
            c(Some(AudioEvent::Stopped { by_peer: false }), true),
            PbAudioEnd::LocalStop
        );
        assert_eq!(c(None, true), PbAudioEnd::LocalStop);
        assert_eq!(
            c(Some(AudioEvent::Violation("x".into())), false),
            PbAudioEnd::Violation {
                message: "x".into()
            }
        );
        assert_eq!(
            c(Some(AudioEvent::WriteFailed("w".into())), false),
            PbAudioEnd::WriteFailed {
                message: "w".into()
            }
        );
    }

    // ---- over a real node pair -------------------------------------------

    #[derive(Default)]
    struct Rec(Mutex<Vec<String>>, Mutex<Vec<PbEvent>>);
    impl crate::EventListener for Rec {
        fn on_event(&self, e: PbEvent) -> Result<(), PbError> {
            let tag = match &e {
                PbEvent::AudioRequest { .. } => "request",
                PbEvent::AudioStarted { .. } => "started",
                PbEvent::AudioEnded { .. } => "ended",
                PbEvent::AudioRefused { .. } => "refused",
                PbEvent::AudioAskEnded { .. } => "askended",
                _ => return Ok(()),
            };
            lock(&self.0).push(tag.into());
            lock(&self.1).push(e);
            Ok(())
        }
    }
    impl Rec {
        async fn wait_for(&self, tag: &str) -> PbEvent {
            for _ in 0..400 {
                {
                    let tags = lock(&self.0);
                    if let Some(i) = tags.iter().position(|t| t == tag) {
                        let evs = lock(&self.1);
                        return clone_event(&evs[i]);
                    }
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("no {tag} event, got {:?}", lock(&self.0));
        }
    }

    fn clone_event(e: &PbEvent) -> PbEvent {
        match e {
            PbEvent::AudioRequest {
                id,
                peer_name,
                peer_id,
                source,
                sample_rate,
                channels,
                resume,
                armed,
            } => PbEvent::AudioRequest {
                id: *id,
                peer_name: peer_name.clone(),
                peer_id: peer_id.clone(),
                source: *source,
                sample_rate: *sample_rate,
                channels: *channels,
                resume: *resume,
                armed: *armed,
            },
            PbEvent::AudioStarted {
                peer_name,
                peer_id,
                direction,
                source,
                sample_rate,
                channels,
            } => PbEvent::AudioStarted {
                peer_name: peer_name.clone(),
                peer_id: peer_id.clone(),
                direction: *direction,
                source: *source,
                sample_rate: *sample_rate,
                channels: *channels,
            },
            PbEvent::AudioEnded { direction, cause } => PbEvent::AudioEnded {
                direction: *direction,
                cause: cause.clone(),
            },
            PbEvent::AudioRefused {
                peer_name,
                peer_id,
                direction,
                source,
                reason,
            } => PbEvent::AudioRefused {
                peer_name: peer_name.clone(),
                peer_id: peer_id.clone(),
                direction: *direction,
                source: *source,
                reason: *reason,
            },
            PbEvent::AudioAskEnded { id } => PbEvent::AudioAskEnded { id: *id },
            _ => unreachable!(),
        }
    }

    #[derive(Default)]
    struct Frames(Mutex<Vec<Vec<u8>>>);
    impl AudioSink for Frames {
        fn on_frame(&self, f: Vec<u8>) -> Result<(), PbError> {
            lock(&self.0).push(f);
            Ok(())
        }
    }

    struct Rig {
        pc: Node,
        phone: Node,
        hub: Arc<AudioHub>,
        rec: Arc<Rec>,
        sink: Arc<Frames>,
        _pc_ev: pb_transport::NodeEvents,
        sessions: Arc<tokio::sync::Mutex<mpsc::Receiver<Session>>>,
    }

    async fn bind(seed: u8, name: &str) -> (Node, pb_transport::NodeEvents, SharedStore) {
        let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
        let config = NodeConfig {
            device_name: name.into(),
            port: None,
            discovery_port: None,
            tuning: Default::default(),
        };
        let (n, ev) = Node::bind(&Identity::from_seed([seed; 32]), store.clone(), config)
            .await
            .unwrap();
        (n, ev, store)
    }

    async fn rig() -> Rig {
        let (pc, mut pc_ev, pc_store) = bind(41, "PC").await;
        let (phone, phone_ev, _) = bind(42, "Phone").await;
        let code = pc
            .open_pairing(vec![format!("127.0.0.1:{}", pc.port())])
            .unwrap();
        let joining = phone.join(&code).await.unwrap();
        let pending = pc_ev.pairings.recv().await.unwrap();
        let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
        assert!(h.is_ok() && j.is_ok());
        // The PC dials the phone over loopback (LAN addresses may be firewalled).
        let phone_id = phone.peer_id();
        let mut p: PairedPeer = pc_store.lock().unwrap().get(&phone_id).unwrap();
        p.addrs = vec![format!("127.0.0.1:{}", phone.port())];
        pc_store.lock().unwrap().pin(p);
        let rec = Arc::new(Rec::default());
        let hub = Arc::new(AudioHub::new(
            rec.clone(),
            phone.audio_slots().clone(),
            Arc::default(),
        ));
        let sink = Arc::new(Frames::default());
        Rig {
            pc,
            phone,
            hub,
            rec,
            sink,
            _pc_ev: pc_ev,
            sessions: Arc::new(tokio::sync::Mutex::new(phone_ev.sessions)),
        }
    }

    fn start(direction: u32, source: u32) -> AudioStart {
        AudioStart {
            id: 0,
            sample_rate: 48000,
            channels: 2,
            direction,
            source,
            resume: false,
        }
    }

    impl Rig {
        /// The phone pumps the next incoming `AudioStart` into the hub.
        fn phone_pump(&mut self) -> tokio::task::JoinHandle<String> {
            let hub = self.hub.clone();
            let sessions = self.sessions.clone();
            tokio::spawn(async move {
                let mut s = sessions.lock().await.recv().await.unwrap();
                loop {
                    match s.recv().await {
                        Ok(Some(ControlMsg::AudioStart(st))) => {
                            return hub.serve(s, st, "PC".into()).await
                        }
                        Ok(Some(_)) => continue,
                        _ => return "closed".into(),
                    }
                }
            })
        }
    }

    /// Fits one datagram, so it arrives as it was sent.
    fn frame(i: u8) -> Vec<u8> {
        vec![i; 960]
    }

    /// The app keeps its handle until its garbage collector frees it: a stopped
    /// node must still let go of its port, or the next start fails.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ended_share_does_not_hold_the_port_for_the_next_start() {
        let mut r = rig().await;
        let port = r.phone.port();
        let pump = r.phone_pump();
        let phone_id = r.phone.peer_id();
        let pc = r.pc.clone();
        let req = tokio::spawn(async move { pc.open_audio(&phone_id, start(0, 0), || {}).await });
        let PbEvent::AudioRequest { id, .. } = r.rec.wait_for("request").await else {
            unreachable!()
        };
        let out = r.hub.accept(id, 48000, 2, 0).expect("accepted");
        let pc_session = req.await.unwrap().expect("pc side");
        r.rec.wait_for("started").await;
        out.send_frame(frame(1)).unwrap();
        assert!(r.hub.stop(0));
        r.rec.wait_for("ended").await;
        pump.await.unwrap();
        assert!(
            out.send_frame(frame(2)).is_err(),
            "an ended share refuses frames"
        );
        drop(pc_session);
        r.phone.shutdown().await;
        drop(r.phone);
        let mut free = false;
        for _ in 0..15 {
            let store: SharedStore = Arc::new(Mutex::new(MemoryPeerStore::default()));
            let config = NodeConfig {
                device_name: "next start".into(),
                port: Some(port),
                discovery_port: None,
                tuning: Default::default(),
            };
            if let Ok((n, _)) = Node::bind(&Identity::from_seed([98; 32]), store, config).await {
                n.shutdown().await;
                free = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert!(free, "the ended share still holds the port");
        drop(out);
    }

    /// A tap on "phone audio" never covers the microphone, and a PC's own retry does not use it up.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_audio_tap_never_covers_the_microphone_or_a_retry() {
        let mut r = rig().await;
        let pc_id = r.pc.peer_id();
        r.hub
            .arm
            .set(pc_id, crate::PbStart::PhoneAudio, std::time::Instant::now());
        let mic = start(0, AUDIO_SOURCE_MIC);
        let mut retry = start(0, 0);
        retry.resume = true;
        for (n, (req, marked)) in [(mic, false), (retry, false), (start(0, 0), true)]
            .into_iter()
            .enumerate()
        {
            let pump = r.phone_pump();
            let (pcs, pc) = (r.phone.peer_id(), r.pc.clone());
            let is_retry = req.resume;
            let asking =
                tokio::spawn(async move { pc.open_audio(&pcs, req, || {}).await.is_ok() });
            // A retry with nothing kept is declined without a question.
            if is_retry {
                assert!(!asking.await.unwrap());
                pump.await.unwrap();
                continue;
            }
            let PbEvent::AudioRequest { id, armed, .. } = r.rec.wait_for("request").await else {
                unreachable!()
            };
            assert_eq!(armed, marked, "request {n}");
            r.hub.refuse(id, 1);
            assert!(!asking.await.unwrap());
            pump.await.unwrap();
            lock(&r.rec.0).clear();
            lock(&r.rec.1).clear();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn phone_audio_asks_then_streams_to_the_pc_and_the_phone_can_stop_it() {
        let mut r = rig().await;
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let pc = r.pc.clone();
        let req = tokio::spawn(async move { pc.open_audio(&pcs, start(0, 0), || {}).await });
        let PbEvent::AudioRequest {
            id,
            peer_id,
            source,
            sample_rate,
            channels,
            ..
        } = r.rec.wait_for("request").await
        else {
            unreachable!()
        };
        // The phone's event names the PC by id, not only by name.
        assert_eq!(peer_id, r.pc.peer_id().to_string());
        assert_eq!((source, sample_rate, channels), (0, 48000, 2));
        let out = r.hub.accept(id, 48000, 2, 0).expect("accepted");
        let mut pc_session = req.await.unwrap().expect("pc side");
        assert!(matches!(
            r.rec.wait_for("started").await,
            PbEvent::AudioStarted {
                direction: 0,
                source: 0,
                ..
            }
        ));
        assert!(r.hub.active(0) && !r.hub.active(1));
        for i in 0..3 {
            out.send_frame(frame(i)).unwrap();
        }
        for i in 0..3 {
            let f = pc_session.recv_frame().await.unwrap();
            assert_eq!(f.samples[0], i);
        }
        assert!(
            out.send_frame(vec![0; 3]).is_err(),
            "misaligned frame is rejected"
        );
        assert!(
            out.send_pcm(vec![0; 1920]).is_err(),
            "a share accepted as PCM has no Opus to encode"
        );
        assert!(r.hub.stop(0));
        let PbEvent::AudioEnded { direction, cause } = r.rec.wait_for("ended").await else {
            unreachable!()
        };
        assert_eq!((direction, cause), (0, PbAudioEnd::LocalStop));
        assert_eq!(pump.await.unwrap(), "audio ended");
        assert!(!r.hub.active(0));
        assert!(out.send_frame(frame(9)).is_err(), "closed after the end");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pcm_encoded_on_the_phone_reaches_the_pc_as_opus_it_decodes() {
        use crate::opus_enc::testing::{frame as tone, Dec};
        let mut r = rig().await;
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let pc = r.pc.clone();
        let req = tokio::spawn(async move { pc.open_audio(&pcs, start(0, 0), || {}).await });
        let PbEvent::AudioRequest { id, .. } = r.rec.wait_for("request").await else {
            unreachable!()
        };
        let out = r
            .hub
            .accept(id, 48000, 2, AUDIO_CODEC_OPUS)
            .expect("accepted");
        let mut pc_session = req.await.unwrap().expect("pc side");
        assert_eq!(pc_session.accept.codec, AUDIO_CODEC_OPUS);
        r.rec.wait_for("started").await;
        // The session reaches `out` just after the started event.
        while lock(&out.session).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        for f in 0..10 {
            out.send_pcm(tone(f * 480)).unwrap();
        }
        let mut dec = Dec::new();
        for _ in 0..5 {
            let f = tokio::time::timeout(Duration::from_secs(5), pc_session.recv_frame())
                .await
                .expect("a packet for every 20 ms")
                .unwrap();
            assert_eq!(dec.decode(&f.samples).len(), 1920, "20 ms of stereo");
        }
        let line = out.stats_line();
        assert!(line.contains(" encoded=5 "), "{line}");
        assert!(
            out.send_pcm(vec![0; 1922]).is_err(),
            "a frame that splits a sample"
        );
        assert!(r.hub.stop(0));
        r.rec.wait_for("ended").await;
        pump.await.unwrap();
        assert!(out.send_pcm(tone(0)).is_err(), "closed after the end");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn microphone_request_carries_its_source_and_a_refusal_reaches_the_pc() {
        let mut r = rig().await;
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let pc = r.pc.clone();
        let req =
            tokio::spawn(
                async move { pc.open_audio(&pcs, start(0, AUDIO_SOURCE_MIC), || {}).await },
            );
        let PbEvent::AudioRequest { id, source, .. } = r.rec.wait_for("request").await else {
            unreachable!()
        };
        assert_eq!(source, 1);
        r.hub.refuse(id, AudioReason::NoPermission.code() as u8);
        let err = req.await.unwrap().err().expect("refused");
        assert!(
            matches!(
                err,
                pb_transport::Error::AudioRefused(AudioReason::NoPermission)
            ),
            "{err:?}"
        );
        pump.await.unwrap();
        assert!(!r.hub.active(0));
        assert!(matches!(
            r.rec.wait_for("askended").await,
            PbEvent::AudioAskEnded { .. }
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pc_audio_plays_without_asking_and_the_pc_can_stop_it() {
        let mut r = rig().await;
        r.hub.set_sink(Some(r.sink.clone()));
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let pc = r.pc.clone();
        let session = pc.open_audio(&pcs, start(1, 0), || {}).await.unwrap();
        assert!(matches!(
            r.rec.wait_for("started").await,
            PbEvent::AudioStarted {
                direction: 1,
                sample_rate: 48000,
                ..
            }
        ));
        assert!(
            !lock(&r.rec.0).contains(&"request".to_string()),
            "no ask on the phone for PC audio"
        );
        for i in 0..3 {
            session.send_frame(frame(i)).unwrap();
        }
        for _ in 0..200 {
            if lock(&r.sink.0).len() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let got: Vec<u8> = lock(&r.sink.0).iter().map(|f| f[0]).collect();
        assert_eq!(got, vec![0, 1, 2]);
        session.stop();
        let PbEvent::AudioEnded { direction, cause } = r.rec.wait_for("ended").await else {
            unreachable!()
        };
        assert_eq!((direction, cause), (1, PbAudioEnd::PeerStopped));
        pump.await.unwrap();
        assert!(!r.hub.active(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_phone_can_stop_pc_audio_and_a_link_drop_ends_it() {
        let mut r = rig().await;
        r.hub.set_sink(Some(r.sink.clone()));
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let session = r.pc.open_audio(&pcs, start(1, 0), || {}).await.unwrap();
        r.rec.wait_for("started").await;
        assert!(r.hub.stop(1));
        let PbEvent::AudioEnded { cause, .. } = r.rec.wait_for("ended").await else {
            unreachable!()
        };
        assert_eq!(cause, PbAudioEnd::LocalStop);
        pump.await.unwrap();
        drop(session);

        // A second session; the PC vanishes without a Stop.
        let mut r2 = rig().await;
        r2.hub.set_sink(Some(r2.sink.clone()));
        let pump = r2.phone_pump();
        let pcs = r2.phone.peer_id();
        let session = r2.pc.open_audio(&pcs, start(1, 0), || {}).await.unwrap();
        r2.rec.wait_for("started").await;
        session.close();
        let PbEvent::AudioEnded { cause, .. } = r2.rec.wait_for("ended").await else {
            unreachable!()
        };
        assert!(
            matches!(cause, PbAudioEnd::LinkLost | PbAudioEnd::PeerStopped),
            "{cause:?}"
        );
        pump.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_in_a_busy_direction_is_refused_busy_and_keeps_the_running_one() {
        let mut r = rig().await;
        r.hub.set_sink(Some(r.sink.clone()));
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let first = r.pc.open_audio(&pcs, start(1, 0), || {}).await.unwrap();
        r.rec.wait_for("started").await;
        // A second request that this PC node does not know to be a duplicate
        // (its own slots are separate): the phone refuses it by itself.
        let pump2 = r.phone_pump();
        let s = r.pc.connect(&pcs).await.unwrap();
        let err = pb_transport::audio::request_audio(s, start(1, 0), &AudioSlots::default(), || {})
            .await
            .err()
            .expect("busy");
        assert!(
            matches!(err, pb_transport::Error::AudioRefused(AudioReason::Busy)),
            "{err:?}"
        );
        pump2.await.unwrap();
        assert!(matches!(
            r.rec.wait_for("refused").await,
            PbEvent::AudioRefused { reason: 3, .. }
        ));
        assert!(r.hub.active(1), "the running session is untouched");
        first.stop();
        pump.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pc_audio_without_a_player_is_unavailable_and_bad_limits_are_refused() {
        let mut r = rig().await;
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let err =
            r.pc.open_audio(&pcs, start(1, 0), || {})
                .await
                .err()
                .expect("refused");
        assert!(
            matches!(
                err,
                pb_transport::Error::AudioRefused(AudioReason::Unavailable)
            ),
            "{err:?}"
        );
        pump.await.unwrap();
        let PbEvent::AudioRefused { reason, .. } = r.rec.wait_for("refused").await else {
            unreachable!()
        };
        assert_eq!(reason, AudioReason::Unavailable.code() as u8);
        assert!(!r.hub.active(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unanswered_ask_ends_when_the_pc_gives_up_or_stop_is_called() {
        let mut r = rig().await;
        let pump = r.phone_pump();
        let pcs = r.phone.peer_id();
        let pc = r.pc.clone();
        let req = tokio::spawn(async move { pc.open_audio(&pcs, start(0, 0), || {}).await });
        r.rec.wait_for("request").await;
        assert!(r.hub.active(0));
        assert!(r.hub.stop(0), "stop works while the user is being asked");
        pump.await.unwrap();
        assert!(req.await.unwrap().is_err());
        assert!(!r.hub.active(0));
        assert!(matches!(
            r.rec.wait_for("askended").await,
            PbEvent::AudioAskEnded { .. }
        ));
    }
}
