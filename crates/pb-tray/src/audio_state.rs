//! Audio sharing on the PC: the pure part. Which direction is which, what
//! state each is in, whether the PC must ask first, and every sentence the
//! user can read about it. No windows, no network: the runtime
//! (`audio.rs`) and the pages call these.
//!
//! The PC always dials and sends `AudioStart`. Phone audio on this PC: the
//! phone asks its own user. PC audio on the phone: this PC asks its user
//! (unless the Settings toggle skips that). The microphone is never offered
//! here: it is a phone-side mode that nothing on the PC can start.

use pb_protocol::control::{AudioReason, AUDIO_PC_TO_PHONE, AUDIO_PHONE_TO_PC};
use pb_transport::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// The phone's audio plays on this PC.
    PhoneToPc,
    /// This PC's audio plays on the phone.
    PcToPhone,
}

impl Dir {
    pub const ALL: [Dir; 2] = [Dir::PhoneToPc, Dir::PcToPhone];

    /// `AudioStart.direction`.
    pub fn wire(self) -> u32 {
        match self {
            Dir::PhoneToPc => AUDIO_PHONE_TO_PC,
            Dir::PcToPhone => AUDIO_PC_TO_PHONE,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Dir::PhoneToPc => 0,
            Dir::PcToPhone => 1,
        }
    }

    /// The menu entry, the Home card title and the Timeline wording.
    pub fn title(self) -> &'static str {
        match self {
            Dir::PhoneToPc => "Phone audio on this PC",
            Dir::PcToPhone => "PC audio on the phone",
        }
    }

    /// The short Home tile label.
    pub fn tile(self) -> &'static str {
        match self {
            Dir::PhoneToPc => "Phone audio",
            Dir::PcToPhone => "PC audio",
        }
    }

    /// The line under the title while it runs.
    pub fn running_meta(self) -> &'static str {
        match self {
            Dir::PhoneToPc => "Playing on this PC's speakers",
            Dir::PcToPhone => "Playing on the phone",
        }
    }

    /// Short log word.
    pub fn log_word(self) -> &'static str {
        match self {
            Dir::PhoneToPc => "phone_to_pc",
            Dir::PcToPhone => "pc_to_phone",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// Asked; the phone (or this PC's own user) has not answered.
    Asking,
    Running,
    /// The link died; the PC asks the phone again shortly (only the retry loop leaves this, or Stop).
    Retrying,
}

/// One phase per direction: at most one session each.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker([Phase; 2]);

impl Tracker {
    pub const fn new() -> Self {
        Tracker([Phase::Idle, Phase::Idle])
    }

    pub fn phase(&self, d: Dir) -> Phase {
        self.0[d.index()]
    }

    /// Start asking. False when that direction is already asking or running.
    pub fn begin(&mut self, d: Dir) -> bool {
        if self.0[d.index()] != Phase::Idle || self.busy_other(d).is_some() {
            return false;
        }
        self.0[d.index()] = Phase::Asking;
        true
    }

    /// The other direction, when it is asking, running or retrying (ruling R12: one audio share at a time).
    pub fn busy_other(&self, d: Dir) -> Option<Dir> {
        let other = match d {
            Dir::PhoneToPc => Dir::PcToPhone,
            Dir::PcToPhone => Dir::PhoneToPc,
        };
        (self.0[other.index()] != Phase::Idle).then_some(other)
    }

    /// Between retries after a dead link. False unless the direction is idle.
    pub fn retrying(&mut self, d: Dir) -> bool {
        if self.0[d.index()] != Phase::Idle || self.busy_other(d).is_some() {
            return false;
        }
        self.0[d.index()] = Phase::Retrying;
        true
    }

    /// The retry loop asks again. False unless the direction is waiting to retry (Stop ended it).
    pub fn begin_retry(&mut self, d: Dir) -> bool {
        if self.0[d.index()] != Phase::Retrying {
            return false;
        }
        self.0[d.index()] = Phase::Asking;
        true
    }

    /// The session is up. False when it was not being asked for (it ended).
    pub fn running(&mut self, d: Dir) -> bool {
        if self.0[d.index()] != Phase::Asking {
            return false;
        }
        self.0[d.index()] = Phase::Running;
        true
    }

    /// Whatever it was, it is over. Returns the phase it was in.
    pub fn end(&mut self, d: Dir) -> Phase {
        std::mem::take(&mut self.0[d.index()])
    }
}

/// Whether the PC shows its own confirmation first. Only PC audio on the
/// phone has one (the phone asks for its own audio); the Settings toggle
/// skips it. Nothing here ever involves the microphone.
pub fn needs_pc_confirm(d: Dir, skip_pc_to_phone: bool) -> bool {
    match d {
        Dir::PcToPhone => !skip_pc_to_phone,
        Dir::PhoneToPc => false,
    }
}

/// What Home shows for a direction: a share whose audio stopped arriving reads as reconnecting, as the flyout says.
pub fn shown_phase(p: Phase, stalled: bool) -> Phase {
    if p == Phase::Running && stalled {
        Phase::Retrying
    } else {
        p
    }
}

/// Whether the PC's own question for PC audio on the phone is skipped: the switch (every phone) or that phone's
/// own "Always play" (ruling P5).
pub fn pc_question_skipped(switch_on: bool, phone_always: bool) -> bool {
    switch_on || phone_always
}

/// The PC's confirmation dialog: (title, body, once, always, no).
pub fn confirm_text(phone: &str) -> (String, String, &'static str, &'static str, &'static str) {
    (
        format!("Play this PC's audio on {phone}?"),
        "Everything this PC plays will play on the phone, and this PC's own speakers go quiet until you stop it. \
         \"Always play\" stops asking for this phone; Relay settings can ask again."
            .into(),
        "Play once",
        "Always play",
        "Cancel",
    )
}

/// Said when `wanted` cannot start because `running` is on (one audio share at a time).
pub fn busy_text(wanted: Dir, running: Dir) -> String {
    format!(
        "{} is on. Stop it first to start {}",
        running.title(),
        wanted.title().to_lowercase().replacen("pc", "PC", 1)
    )
}

/// Why a request did not start, in words that say what to do next.
pub fn refused_text(d: Dir, phone: &str, e: &Error) -> String {
    match e {
        Error::Declined | Error::AudioRefused(AudioReason::Declined) => match d {
            Dir::PhoneToPc => format!(
                "{phone} didn't share its audio. The request was declined or nobody answered it on the phone."
            ),
            Dir::PcToPhone => format!("{phone} declined to play this PC's audio"),
        },
        Error::AudioRefused(AudioReason::Busy) => match d {
            Dir::PhoneToPc => format!("{phone} is already sharing its audio. Stop it there first."),
            Dir::PcToPhone => {
                format!("{phone} is already playing this PC's audio. Stop it first.")
            }
        },
        Error::AudioRefused(AudioReason::NoPermission) => format!(
            "Relay on {phone} may not capture audio. Allow it in Android settings, then try again."
        ),
        Error::AudioRefused(AudioReason::AppBlocksCapture) => format!(
            "The app playing audio on {phone} doesn't allow it to be shared. Try another app."
        ),
        Error::AudioRefused(AudioReason::BadParams) => {
            format!("{phone} didn't accept the audio format. Update Relay on both devices.")
        }
        Error::AudioRefused(AudioReason::Unavailable) => match d {
            Dir::PhoneToPc => format!(
                "{phone} can't share its audio now. It needs Android 10 or later and Relay open."
            ),
            Dir::PcToPhone => format!("{phone} can't play this PC's audio right now"),
        },
        Error::Unsupported => {
            format!("Relay on {phone} is too old for audio. Update it, then try again.")
        }
        Error::VersionMismatch(side) => crate::transfers::update_hint(*side, phone),
        Error::Timeout => format!("{phone} didn't answer the audio request"),
        Error::PeerChanged => {
            format!("The device answering is not {phone}. Check Devices in Relay.")
        }
        Error::NotPaired | Error::UnknownPeer | Error::Rejected => {
            format!("{phone} is not paired with this PC. Pair it again in Devices.")
        }
        _ => unreachable_text(phone),
    }
}

/// What the user is told when asking failed. `sent` says whether the request
/// ever left: a timeout before that means the phone was never reached, so it
/// must not be blamed for not answering.
pub fn request_failed_text(d: Dir, phone: &str, e: &Error, sent: bool) -> String {
    if !sent && matches!(e, Error::Timeout) {
        return unreachable_text(phone);
    }
    refused_text(d, phone, e)
}

fn unreachable_text(phone: &str) -> String {
    format!("Couldn't reach {phone} for audio. Check that both are on the same Wi-Fi and that no VPN is on.")
}

/// How a running session ended, for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The user pressed Stop here (or paused Relay).
    LocalStop,
    /// The phone stopped it.
    PeerStopped,
    /// The link dropped, or the stream ended.
    LinkLost,
    /// The control channel went silent past the watchdog: the link died. The only end the PC retries.
    LinkDown,
    /// The PC's audio device failed or changed.
    DeviceFailed(String),
    /// The phone sent something the limits forbid.
    Violation,
}

/// What the user is told when it ends; `None` when they ended it
/// themselves (they know).
pub fn ended_text(d: Dir, phone: &str, end: &End) -> Option<String> {
    let t = d.title();
    match end {
        End::LocalStop => None,
        End::PeerStopped => Some(format!("{t} stopped on {phone}")),
        End::LinkLost => Some(format!(
            "{t} stopped: lost the connection to {phone}. Start it again when it is back."
        )),
        // Only the phone's audio is retried (`RetryPlan::after`); PC audio on the phone is not restarted by itself.
        End::LinkDown if d == Dir::PhoneToPc => Some(format!(
            "{t} stopped: lost the connection to {phone}. Trying again for 2 minutes."
        )),
        End::LinkDown => Some(format!(
            "{t} stopped: lost the connection to {phone}. Start it again when it is back."
        )),
        End::DeviceFailed(why) => Some(format!("{t} stopped: {why}")),
        End::Violation => Some(format!("{t} stopped: {phone} sent audio Relay can't use")),
    }
}

/// How one attempt to share ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    /// A session ran, and ended so.
    Ended(End),
    /// The phone said no (a retry with nothing kept, or its user declined).
    Declined,
    /// It never started: unreachable, busy, cancelled, or this PC's own question not confirmed.
    NotStarted,
}

/// After a retry that did not resume the share: ask again only if the phone did not say no.
pub fn keep_retrying(a: &Attempt) -> bool {
    matches!(a, Attempt::NotStarted)
}

/// The retries after a dead link ran out.
pub fn gave_up_text(d: Dir, phone: &str) -> String {
    format!(
        "{} couldn't reconnect to {phone}. Start it again when it is back.",
        d.title()
    )
}

/// After a share ends with [`End::LinkDown`] the PC asks the same phone again this often...
pub const RETRY_EVERY_MS: u64 = 5_000;
/// ...for this long. The phone keeps its capture for as long, so it resumes without asking.
pub const RETRY_FOR_MS: u64 = 120_000;

/// What to do after an attempt that did not resume the share (or before the first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// Ask again after this many ms.
    Wait(u64),
    /// Two minutes are up.
    GiveUp,
}

/// The retries of one share whose link died. Times are ms on one monotonic clock, passed in.
#[derive(Debug, Clone, Copy)]
pub struct RetryPlan {
    lost_ms: u64,
}

impl RetryPlan {
    /// A plan only for a share whose link died, never for one the user, the phone or a fault ended.
    /// Only the phone's audio is asked for again: the phone keeps that capture for it. PC audio on the phone is not
    /// restarted on its speaker minutes later.
    pub fn after(d: Dir, end: &End, now_ms: u64) -> Option<Self> {
        (d == Dir::PhoneToPc && *end == End::LinkDown).then_some(Self { lost_ms: now_ms })
    }

    pub fn next(&self, now_ms: u64) -> Retry {
        if now_ms + RETRY_EVERY_MS <= self.lost_ms + RETRY_FOR_MS {
            Retry::Wait(RETRY_EVERY_MS)
        } else {
            Retry::GiveUp
        }
    }
}

/// Cancels a direction's pending retries: anything the user does to that direction (start, stop, pause, quit,
/// unpair) takes a new ticket, and a retry holding an older one gives up.
pub struct RetryCancel([std::sync::atomic::AtomicU64; 2]);

impl RetryCancel {
    pub const fn new() -> Self {
        Self([
            std::sync::atomic::AtomicU64::new(0),
            std::sync::atomic::AtomicU64::new(0),
        ])
    }

    pub fn ticket(&self, d: Dir) -> u64 {
        self.0[d.index()].load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn cancel(&self, d: Dir) {
        self.0[d.index()].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn valid(&self, d: Dir, ticket: u64) -> bool {
        self.ticket(d) == ticket
    }
}

/// The audio device failed to start or kept running.
pub fn device_text(d: Dir, e: &str) -> String {
    match d {
        Dir::PhoneToPc => format!("Couldn't play on this PC's speakers or headphones ({e})"),
        Dir::PcToPhone => format!("This PC's audio can't be captured ({e})"),
    }
}

/// The line on the PC's pill while the request waits. The PC cannot know
/// whether the phone will ask (its own setting may skip that question), so it
/// is true either way.
pub fn asking_text(d: Dir, phone: &str) -> String {
    match d {
        Dir::PhoneToPc => {
            format!("Asking {phone} to share its audio. If the phone asks, approve it there.")
        }
        Dir::PcToPhone => format!("Asking {phone} to play this PC's audio\u{2026}"),
    }
}

/// What the receiving end learned about frame arrival, for the log: how many
/// frames came and the longest silence between two of them. Jitter shows up
/// here before it shows as an underrun.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arrivals {
    pub frames: u64,
    pub bytes: u64,
    pub max_gap_ms: u64,
    /// Loudest sample in this window, 0..=32767. A level, never the audio.
    pub peak: u16,
    last_ms: Option<u64>,
    recent_gap_ms: u64,
}

impl Arrivals {
    /// A frame of `len` bytes arrived `now_ms` after the session began.
    pub fn frame(&mut self, now_ms: u64, len: usize) {
        if let Some(last) = self.last_ms {
            let gap = now_ms.saturating_sub(last);
            self.max_gap_ms = self.max_gap_ms.max(gap);
            self.recent_gap_ms = self.recent_gap_ms.max(gap);
        }
        self.last_ms = Some(now_ms);
        self.frames += 1;
        self.bytes += len as u64;
    }

    /// Note the loudest sample of a PCM chunk (16-bit LE).
    pub fn level(&mut self, pcm: &[u8]) {
        for b in pcm.as_chunks::<2>().0 {
            let v = i16::from_le_bytes(*b).unsigned_abs().min(32767);
            self.peak = self.peak.max(v);
        }
    }

    /// One log line; the unit of every number is in its name.
    pub fn line(&self, dropped_ms: u64, underruns: u64) -> String {
        format!(
            "frames={} bytes={} max_gap_ms={} peak={} dropped_ms={} underruns={}",
            self.frames, self.bytes, self.max_gap_ms, self.peak, dropped_ms, underruns
        )
    }

    /// The longest gap since the last call, in ms: how much the queue must hold.
    pub fn take_recent_gap_ms(&mut self) -> u32 {
        std::mem::take(&mut self.recent_gap_ms) as u32
    }

    /// Start a new reporting window, keeping the last arrival time.
    pub fn reset_window(&mut self) {
        self.frames = 0;
        self.bytes = 0;
        self.max_gap_ms = 0;
        self.peak = 0;
    }
}

/// "12 s", "4 min 12 s", "1 h 3 min".
/// No frame for this long and the share is stalled (a Wi-Fi hiccup shorter than this is not worth a word).
pub const STALL_MS: u64 = 1_500;

/// Whether a running share has stopped receiving: the flyout says "Reconnecting…" until the next frame.
pub fn reconnecting(since_last_frame_ms: u64) -> bool {
    since_last_frame_ms >= STALL_MS
}

pub fn duration_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => {
            let (m, s) = (secs / 60, secs % 60);
            if s == 0 {
                format!("{m} min")
            } else {
                format!("{m} min {s} s")
            }
        }
        _ => {
            let (h, m) = (secs / 3600, secs % 3600 / 60);
            if m == 0 {
                format!("{h} h")
            } else {
                format!("{h} h {m} min")
            }
        }
    }
}

/// How many shares need the process out of EcoQoS right now (see [`EcoLift`]).
#[derive(Default)]
pub struct EcoLiftState(std::sync::atomic::AtomicUsize);

impl EcoLiftState {
    pub const fn new() -> Self {
        Self(std::sync::atomic::AtomicUsize::new(0))
    }
}

/// Keeps the tray out of EcoQoS (Windows "efficiency mode") while a share that needs even timing runs: the first
/// guard lifts it, the last one to drop puts it back, on every way out (normal end, error, panic). `set_eco(on)`
/// is the call that turns EcoQoS on or off.
pub struct EcoLift<'a> {
    state: &'a EcoLiftState,
    set_eco: fn(bool),
}

impl<'a> EcoLift<'a> {
    pub fn new(state: &'a EcoLiftState, set_eco: fn(bool)) -> Self {
        if state.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            set_eco(false);
        }
        Self { state, set_eco }
    }
}

impl Drop for EcoLift<'_> {
    fn drop(&mut self) {
        if self
            .state
            .0
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
            == 1
        {
            (self.set_eco)(true);
        }
    }
}

#[cfg(test)]
mod eco_tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// Records what the guard asked Windows for: +1 per "lift" (EcoQoS off), -1 per "restore" (EcoQoS on).
    static CALLS: AtomicI32 = AtomicI32::new(0);
    fn record(eco_on: bool) {
        CALLS.fetch_add(if eco_on { -1 } else { 1 }, Ordering::SeqCst);
    }

    /// PC audio to the phone: under EcoQoS the PC captured unevenly (median largest gap 48-51 ms per 10 s against
    /// 33 ms without) and the phone ran dry 5 to 7 times in two minutes against once (2026-11-15). The lift must
    /// last exactly as long as a share needs it and be restored on every way out, panics included.
    #[test]
    fn the_lift_lasts_while_any_share_needs_it_and_is_restored_on_every_exit() {
        let state = EcoLiftState::default();
        {
            let _a = EcoLift::new(&state, record);
            assert_eq!(CALLS.load(Ordering::SeqCst), 1, "lifted at the start");
            {
                let _b = EcoLift::new(&state, record);
                assert_eq!(
                    CALLS.load(Ordering::SeqCst),
                    1,
                    "a second share does not lift twice"
                );
            }
            assert_eq!(
                CALLS.load(Ordering::SeqCst),
                1,
                "still lifted: the first share runs"
            );
        }
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            0,
            "restored when the last share ends"
        );
        let r = std::panic::catch_unwind(|| {
            let _c = EcoLift::new(&state, record);
            panic!("a share that fails");
        });
        assert!(r.is_err());
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            0,
            "restored after a panic too"
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_short_gap_is_not_reconnecting() {
        assert!(!super::reconnecting(1_499));
    }

    #[test]
    fn a_long_gap_is_reconnecting() {
        assert!(super::reconnecting(1_500));
    }

    #[test]
    fn the_next_frame_is_live_again() {
        assert!(!super::reconnecting(0));
    }

    use super::*;

    #[test]
    fn directions_map_to_the_wire_codes() {
        assert_eq!(Dir::PhoneToPc.wire(), 0);
        assert_eq!(Dir::PcToPhone.wire(), 1);
        assert_eq!(Dir::PhoneToPc.index(), 0);
        assert_eq!(Dir::PcToPhone.index(), 1);
    }

    /// Audit (Part 8): Home called a share whose audio stopped arriving live, while the flyout said Reconnecting.
    #[test]
    fn a_stalled_share_is_shown_as_reconnecting() {
        assert_eq!(shown_phase(Phase::Running, true), Phase::Retrying);
        assert_eq!(shown_phase(Phase::Running, false), Phase::Running);
        assert_eq!(shown_phase(Phase::Idle, true), Phase::Idle);
    }

    #[test]
    /// Ruling P5: "Always play" is that phone's own answer; the switch means every phone.
    fn always_play_skips_the_question_for_that_phone_only() {
        assert!(!pc_question_skipped(false, false));
        assert!(
            pc_question_skipped(false, true),
            "this phone said Always play"
        );
        assert!(
            pc_question_skipped(true, false),
            "the switch covers every phone"
        );
    }

    #[test]
    fn only_pc_audio_on_the_phone_asks_on_the_pc_and_the_toggle_skips_it() {
        assert!(needs_pc_confirm(Dir::PcToPhone, false));
        assert!(!needs_pc_confirm(Dir::PcToPhone, true));
        // The phone asks for its own audio; the PC never adds a dialog.
        assert!(!needs_pc_confirm(Dir::PhoneToPc, false));
        assert!(!needs_pc_confirm(Dir::PhoneToPc, true));
    }

    /// Ruling R12 (2026-12-01): one audio share at a time. With both on, the PC's speakers are muted while phone
    /// audio is said to play on them, the phone's silencer mutes Relay's own player for PC audio, and the PC's
    /// capture sends the phone's own sound back to it.
    #[test]
    fn one_audio_share_at_a_time_in_either_direction() {
        let mut t = Tracker::new();
        assert!(t.begin(Dir::PhoneToPc));
        assert!(!t.begin(Dir::PhoneToPc), "already asking");
        assert!(
            !t.begin(Dir::PcToPhone),
            "the other direction waits while one asks"
        );
        assert_eq!(t.busy_other(Dir::PcToPhone), Some(Dir::PhoneToPc));
        assert!(t.running(Dir::PhoneToPc));
        assert!(!t.begin(Dir::PcToPhone), "or runs");
        assert_eq!(t.phase(Dir::PcToPhone), Phase::Idle);
        assert_eq!(t.end(Dir::PhoneToPc), Phase::Running);
        assert_eq!(t.busy_other(Dir::PcToPhone), None);
        assert!(t.begin(Dir::PcToPhone), "free once the other ended");
        assert!(
            !t.retrying(Dir::PhoneToPc),
            "a retry waits for the other direction too"
        );
    }

    #[test]
    fn the_refusal_says_which_share_to_stop() {
        let text = busy_text(Dir::PcToPhone, Dir::PhoneToPc);
        assert!(text.contains("Phone audio on this PC"), "{text}");
        assert!(text.contains("Stop"), "{text}");
        let text = busy_text(Dir::PhoneToPc, Dir::PcToPhone);
        assert!(text.contains("PC audio on the phone"), "{text}");
    }

    #[test]
    fn a_session_that_ended_while_asking_cannot_turn_running() {
        let mut t = Tracker::new();
        assert!(t.begin(Dir::PcToPhone));
        assert_eq!(t.end(Dir::PcToPhone), Phase::Asking);
        assert!(!t.running(Dir::PcToPhone));
        assert_eq!(t.phase(Dir::PcToPhone), Phase::Idle);
    }

    #[test]
    fn every_refusal_names_the_phone_and_is_never_empty() {
        let errs = [
            Error::Declined,
            Error::Unsupported,
            Error::Timeout,
            Error::Closed,
            Error::PeerChanged,
            Error::AudioRefused(AudioReason::Busy),
            Error::AudioRefused(AudioReason::Unavailable),
            Error::AudioRefused(AudioReason::BadParams),
            Error::AudioRefused(AudioReason::NoPermission),
            Error::AudioRefused(AudioReason::AppBlocksCapture),
        ];
        for d in Dir::ALL {
            for e in &errs {
                let t = refused_text(d, "Pixel", e);
                assert!(t.contains("Pixel"), "{e:?}: {t}");
                assert!(!t.contains("Error") && !t.contains("error"), "{t}");
            }
        }
    }

    #[test]
    fn a_request_that_never_left_says_the_phone_could_not_be_reached() {
        let t = request_failed_text(Dir::PhoneToPc, "P", &Error::Timeout, false);
        assert!(t.contains("Couldn't reach P"), "{t}");
        assert!(t.contains("VPN"), "{t}");
        assert!(!t.contains("didn't answer"), "{t}");
    }

    #[test]
    fn a_phone_that_is_not_paired_is_not_reported_as_unreachable_for_audio() {
        for e in [Error::NotPaired, Error::UnknownPeer, Error::Rejected] {
            let t = request_failed_text(Dir::PhoneToPc, "P", &e, true);
            assert!(t.contains("not paired"), "{t}");
            assert!(!t.contains("Couldn't reach"), "{t}");
        }
    }

    #[test]
    fn a_request_the_phone_got_and_left_unanswered_says_so() {
        let t = request_failed_text(Dir::PhoneToPc, "P", &Error::Timeout, true);
        assert!(t.contains("didn't answer"), "{t}");
    }

    #[test]
    fn an_old_phone_and_a_blocking_app_say_what_to_do() {
        let t = refused_text(Dir::PcToPhone, "P", &Error::Unsupported);
        assert!(t.contains("Update"));
        let t = refused_text(
            Dir::PhoneToPc,
            "P",
            &Error::AudioRefused(AudioReason::AppBlocksCapture),
        );
        assert!(t.contains("another app"));
        let t = refused_text(
            Dir::PhoneToPc,
            "P",
            &Error::VersionMismatch(pb_transport::UpdateSide::OtherDevice),
        );
        assert!(t.contains("Update Relay on P"), "{t}");
    }

    #[test]
    fn ending_by_yourself_is_silent_and_every_other_end_says_why() {
        assert_eq!(ended_text(Dir::PhoneToPc, "P", &End::LocalStop), None);
        for end in [
            End::PeerStopped,
            End::LinkLost,
            End::DeviceFailed("no device".into()),
            End::Violation,
        ] {
            let t = ended_text(Dir::PcToPhone, "P", &end).unwrap();
            assert!(t.starts_with("PC audio on the phone stopped"), "{t}");
        }
        assert!(ended_text(Dir::PhoneToPc, "P", &End::LinkLost)
            .unwrap()
            .contains("again"));
    }

    #[test]
    fn the_asking_line_is_true_whether_or_not_the_phone_asks() {
        let t = asking_text(Dir::PhoneToPc, "Pixel");
        assert!(t.contains("Pixel") && t.contains("If the phone asks"));
        assert!(!t.contains("approve it on the phone"));
        assert!(asking_text(Dir::PcToPhone, "Pixel").contains("Pixel"));
    }

    #[test]
    fn arrivals_note_the_loudest_sample() {
        let mut a = Arrivals::default();
        a.level(&[0, 0, 0x10, 0, 0xF0, 0xFF]);
        assert_eq!(a.peak, 16);
        a.level(&[0, 0x80]);
        assert_eq!(a.peak, 32767, "i16::MIN stays in range");
        assert!(a.line(0, 0).contains("peak=32767"));
        a.reset_window();
        assert_eq!(a.peak, 0);
    }

    #[test]
    fn arrivals_track_the_longest_gap_and_name_their_units() {
        let mut a = Arrivals::default();
        a.frame(0, 3840);
        a.frame(20, 3840);
        a.frame(520, 3840);
        a.frame(540, 3840);
        assert_eq!((a.frames, a.bytes, a.max_gap_ms), (4, 15_360, 500));
        let l = a.line(80, 3);
        assert!(
            l.contains("max_gap_ms=500")
                && l.contains("dropped_ms=80")
                && l.contains("underruns=3")
        );
        a.reset_window();
        assert_eq!((a.frames, a.max_gap_ms), (0, 0));
        a.frame(560, 1);
        assert_eq!(
            a.max_gap_ms, 20,
            "the gap across the window edge still counts"
        );
    }

    #[test]
    fn the_recent_gap_restarts_when_read_and_leaves_the_window_alone() {
        let mut a = Arrivals::default();
        a.frame(0, 400);
        a.frame(20, 400);
        a.frame(120, 400);
        assert_eq!(a.take_recent_gap_ms(), 100);
        a.frame(140, 400);
        assert_eq!(a.take_recent_gap_ms(), 20);
        assert_eq!(a.take_recent_gap_ms(), 0);
        assert_eq!(a.max_gap_ms, 100, "the log's own number");
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(0), "0 s");
        assert_eq!(duration_text(59), "59 s");
        assert_eq!(duration_text(60), "1 min");
        assert_eq!(duration_text(252), "4 min 12 s");
        assert_eq!(duration_text(3600), "1 h");
        assert_eq!(duration_text(3780), "1 h 3 min");
    }

    #[test]
    fn the_confirmation_names_the_phone_and_the_off_switch() {
        let (title, body, yes, always, no) = confirm_text("Pixel");
        assert_eq!((yes, always, no), ("Play once", "Always play", "Cancel"));
        assert!(title.contains("Pixel"));
        assert!(body.contains("settings"));
        assert!(
            body.contains("speakers go quiet"),
            "the question must say the PC goes quiet, as it now does"
        );
        assert_ne!(yes, no);
    }

    #[test]
    fn wording_uses_the_user_facing_names() {
        assert_eq!(Dir::PhoneToPc.title(), "Phone audio on this PC");
        assert_eq!(Dir::PcToPhone.title(), "PC audio on the phone");
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    /// D5 (2026-11-15): the link died for 50 s and the share stayed off until the owner restarted it by hand.
    #[test]
    fn only_a_share_whose_link_died_is_retried() {
        assert!(RetryPlan::after(Dir::PhoneToPc, &End::LinkDown, 0).is_some());
        for end in [
            End::LocalStop,
            End::PeerStopped,
            End::LinkLost,
            End::DeviceFailed("no device".into()),
            End::Violation,
        ] {
            assert!(
                RetryPlan::after(Dir::PhoneToPc, &end, 0).is_none(),
                "{end:?}"
            );
        }
    }

    /// Adversarial pass C2: PC audio restarted on the phone's speaker minutes later, unasked. Only the phone's audio,
    /// whose capture the phone keeps for it, is ever asked for again.
    #[test]
    fn pc_audio_on_the_phone_is_never_retried() {
        assert!(RetryPlan::after(Dir::PcToPhone, &End::LinkDown, 0).is_none());
    }

    #[test]
    fn retries_come_every_5_s_for_2_minutes_then_stop() {
        let plan = RetryPlan::after(Dir::PhoneToPc, &End::LinkDown, 1_000).unwrap();
        assert_eq!(plan.next(1_000), Retry::Wait(RETRY_EVERY_MS));
        assert_eq!(
            plan.next(1_000 + RETRY_FOR_MS - RETRY_EVERY_MS),
            Retry::Wait(RETRY_EVERY_MS),
            "the last attempt lands exactly at 2 minutes"
        );
        assert_eq!(
            plan.next(1_001 + RETRY_FOR_MS - RETRY_EVERY_MS),
            Retry::GiveUp
        );
        assert_eq!((RETRY_EVERY_MS, RETRY_FOR_MS), (5_000, 120_000));
    }

    #[test]
    fn anything_the_user_does_to_that_direction_cancels_its_retries() {
        let c = RetryCancel::new();
        let ticket = c.ticket(Dir::PhoneToPc);
        assert!(c.valid(Dir::PhoneToPc, ticket));
        c.cancel(Dir::PcToPhone);
        assert!(
            c.valid(Dir::PhoneToPc, ticket),
            "the other direction is separate"
        );
        c.cancel(Dir::PhoneToPc);
        assert!(!c.valid(Dir::PhoneToPc, ticket));
        assert!(
            c.valid(Dir::PhoneToPc, c.ticket(Dir::PhoneToPc)),
            "a new ticket is valid"
        );
    }

    #[test]
    fn a_dead_link_says_it_is_trying_again_and_giving_up_says_start_it_again() {
        let t = ended_text(Dir::PhoneToPc, "Pixel", &End::LinkDown).unwrap();
        assert!(t.contains("Pixel") && t.contains("Trying again"), "{t}");
        let g = gave_up_text(Dir::PhoneToPc, "Pixel");
        assert!(g.contains("Pixel") && g.contains("Start it again"), "{g}");
    }

    /// Part 5 A4: PC audio on the phone is never retried (`pc_audio_on_the_phone_is_never_retried`), so its notice
    /// must not promise a retry that never comes.
    #[test]
    fn pc_audio_lost_on_a_dead_link_does_not_promise_a_retry() {
        let t = ended_text(Dir::PcToPhone, "Pixel", &End::LinkDown).unwrap();
        assert!(!t.contains("Trying again"), "{t}");
        assert!(t.contains("Pixel") && t.contains("Start it again"), "{t}");
    }
}

#[cfg(test)]
mod retry_phase_tests {
    use super::*;

    /// Between attempts the direction is Retrying: a user start is refused (the tile sends Stop instead), only the
    /// retry loop moves on to asking, and the end of the share leaves it idle.
    #[test]
    fn retrying_takes_only_an_idle_direction_and_only_a_retry_may_ask_from_it() {
        let mut t = Tracker::new();
        let d = Dir::PhoneToPc;
        assert!(t.retrying(d));
        assert_eq!(t.phase(d), Phase::Retrying);
        assert!(!t.begin(d), "a user start waits for Stop");
        assert!(t.begin_retry(d));
        assert_eq!(t.phase(d), Phase::Asking);
        assert!(!t.retrying(d), "only from idle");
        t.end(d);
        assert!(!t.begin_retry(d), "nothing to retry");
        assert!(t.retrying(d));
        t.end(d);
        assert_eq!(t.phase(d), Phase::Idle);
    }

    /// Fable review I3 / adversarial I2: the phone said no (it kept nothing, or its user pressed Stop): stop asking.
    #[test]
    fn a_declined_retry_ends_the_retries() {
        assert!(!keep_retrying(&Attempt::Declined));
        assert!(
            keep_retrying(&Attempt::NotStarted),
            "busy or unreachable: try again"
        );
        assert!(!keep_retrying(&Attempt::Ended(End::LocalStop)));
    }
}
