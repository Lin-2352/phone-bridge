//! "Get phone clipboard": wait briefly for an answer, then let an accepted picture
//! finish under the transport's existing idle/size limits. Peer and generation
//! checks keep another phone or an old image completion from finishing this request.

use std::time::{Duration, Instant};

use pb_protocol::control::{ClipboardPullResult, ControlMsg};

/// Time to receive an answer, not a deadline for transferring an accepted picture.
pub const PULL_WAIT: Duration = Duration::from_secs(6);
/// How long the PC listens on its own request connection. The phone either closes it at once (it answers on a
/// connection of its own) or refuses on it straight away; it never thinks for longer there.
pub const REPLY_WAIT: Duration = Duration::from_millis(1500);

/// Where a reply to the request can come from (the request's own connection; a fake in tests).
pub trait ControlRecv {
    fn recv_control(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<ControlMsg>, pb_transport::Error>> + Send;
}

impl ControlRecv for pb_transport::Session {
    fn recv_control(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<ControlMsg>, pb_transport::Error>> + Send
    {
        self.recv()
    }
}

/// A refusal the phone sent back on the PC's own request connection: the phone does that when it cannot open a
/// connection of its own for the answer (Share clipboard is off for this PC). `None` when the phone closed the
/// connection, it broke, or nothing came within `wait`.
pub async fn reply_on_request<R: ControlRecv + Send>(
    conn: &mut R,
    wait: Duration,
) -> Option<ClipboardPullResult> {
    let read = async {
        loop {
            match conn.recv_control().await {
                Ok(Some(ControlMsg::ClipboardPullResult(r))) => return Some(r),
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => return None,
            }
        }
    };
    tokio::time::timeout(wait, read).await.ok().flatten()
}
/// Suppress repeated presses while the hotkey is held.
pub const PULL_REPEAT: Duration = Duration::from_millis(1200);

#[derive(Default)]
pub struct PullState {
    since: Option<Instant>,
    receiving_image: bool,
    generation: u64,
    peer: String,
    /// The PC asked by itself: nobody pressed a key, so nothing is said at the PC when it ends quietly.
    auto: bool,
}

impl PullState {
    pub const fn new() -> Self {
        Self {
            since: None,
            receiving_image: false,
            generation: 0,
            peer: String::new(),
            auto: false,
        }
    }

    /// Start one request made by a key press.
    pub fn start(&mut self, now: Instant, peer: &str) -> bool {
        self.start_with(now, peer, false)
    }

    /// Start one request the PC makes by itself (the user came back to it).
    pub fn start_auto(&mut self, now: Instant, peer: &str) -> bool {
        self.start_with(now, peer, true)
    }

    /// Start one request; do not overlap an image already being received.
    fn start_with(&mut self, now: Instant, peer: &str, auto: bool) -> bool {
        if self.receiving_image
            || self
                .since
                .is_some_and(|at| now.saturating_duration_since(at) < PULL_REPEAT)
        {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.peer = peer.to_owned();
        self.since = Some(now);
        self.auto = auto;
        true
    }

    /// Whether the request in flight is an automatic one.
    pub fn is_auto(&self) -> bool {
        self.auto
    }

    /// When the request in flight went out.
    pub fn started_at(&self) -> Option<Instant> {
        self.since
    }

    pub fn pending(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|at| self.receiving_image || now.saturating_duration_since(at) < PULL_WAIT)
    }

    pub fn pending_from(&self, peer: &str, now: Instant) -> bool {
        self.peer == peer && self.pending(now)
    }

    /// An accepted image offer counts as the answer; retain its request token.
    pub fn image_started(&mut self, now: Instant, peer: &str) -> Option<u64> {
        if !self.pending_from(peer, now) {
            return None;
        }
        self.receiving_image = true;
        Some(self.generation)
    }

    /// Only that image may complete its generation, even if another reply raced it.
    pub fn image_finished(&mut self, generation: u64) -> bool {
        self.receiving_image && self.generation == generation && self.answered()
    }

    pub fn answered_from(&mut self, peer: &str) -> bool {
        self.answered_from_auto(peer).is_some()
    }

    /// Like [`Self::answered_from`], and says whether the request was an automatic one.
    pub fn answered_from_auto(&mut self, peer: &str) -> Option<bool> {
        if self.peer != peer {
            return None;
        }
        let auto = self.auto;
        self.answered().then_some(auto)
    }

    pub fn answered(&mut self) -> bool {
        self.receiving_image = false;
        self.peer.clear();
        self.since.take().is_some()
    }

    /// An image offer already answered; transfer failures have their own truthful result.
    #[cfg(test)]
    pub fn timed_out(&mut self, now: Instant) -> bool {
        self.timed_out_auto(now).is_some()
    }

    /// The wait is over and nothing came: clears the request; says whether it was an automatic one.
    pub fn timed_out_auto(&mut self, now: Instant) -> Option<bool> {
        if !self.receiving_image
            && self
                .since
                .is_some_and(|at| now.saturating_duration_since(at) >= PULL_WAIT)
        {
            let auto = self.auto;
            self.answered().then_some(auto)
        } else {
            None
        }
    }
}

/// A refusal about the clip itself (too big, pictures off, text marked private) is worth saying even when the PC asked
/// by itself: nothing will arrive and the person would not know why. A refusal about the phone (locked, screen off,
/// nothing copied) stays quiet.
pub fn refusal_is_about_the_clip(reason: &str) -> bool {
    let r = reason.to_lowercase();
    r.contains("picture") || r.contains("marked private")
}

/// The longest reason the PC shows or logs.
pub const MAX_REASON_CHARS: usize = 160;

/// A reason the other device sent, as one short line: no line breaks or control characters (it is written to
/// tray.log and shown in the pill), at most [`MAX_REASON_CHARS`].
pub fn shown_reason(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

pub const NO_ANSWER: &str = "The phone did not answer. It must be awake with Relay on";

#[cfg(test)]
mod tests {
    use super::*;

    /// The reason comes from the other device: tray.log and the pill get one short line of it (Part 12, S7).
    #[test]
    fn a_pull_reason_is_one_short_line() {
        let r = shown_reason("line one\r\nPULL forged entry\u{1b}[31m");
        assert!(
            !r.contains('\n') && !r.contains('\r') && !r.contains('\u{1b}'),
            "{r:?}"
        );
        assert!(r.starts_with("line one"));
        assert!(shown_reason(&"x".repeat(5000)).chars().count() <= MAX_REASON_CHARS);
        assert_eq!(shown_reason("Nothing copied"), "Nothing copied");
    }

    #[test]
    fn a_request_is_pending_until_it_is_answered() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        assert!(!p.pending(t0));
        assert!(p.start(t0, "phone"));
        assert!(p.pending(t0 + Duration::from_secs(1)));
        assert!(p.answered());
        assert!(
            !p.pending(t0 + Duration::from_secs(1)),
            "answered requests are done"
        );
        assert!(!p.answered(), "an answer with no request asks nothing");
    }

    #[test]
    fn a_held_hotkey_is_one_request() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        assert!(p.start(t0, "phone"));
        assert!(!p.start(t0 + PULL_REPEAT - Duration::from_millis(1), "phone"));
        assert!(
            p.start(t0 + PULL_REPEAT, "phone"),
            "a deliberate second press goes out again"
        );
    }

    #[test]
    fn silence_times_out_once_and_only_after_the_wait() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        assert!(!p.timed_out(t0), "nothing was asked");
        p.start(t0, "phone");
        assert!(!p.timed_out(t0 + PULL_WAIT - Duration::from_millis(1)));
        assert!(p.timed_out(t0 + PULL_WAIT));
        assert!(
            !p.timed_out(t0 + PULL_WAIT + Duration::from_secs(1)),
            "said once"
        );
    }

    #[test]
    fn a_clip_arriving_after_the_wait_is_not_wanted_any_more() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        p.start(t0, "phone");
        assert!(!p.pending(t0 + PULL_WAIT));
    }
    #[test]
    fn a_picture_in_flight_is_an_answer_even_when_the_bytes_take_longer_than_six_seconds() {
        let now = Instant::now();
        let mut p = PullState::new();
        p.start(now, "phone");
        let generation = p
            .image_started(now + Duration::from_secs(1), "phone")
            .unwrap();
        assert!(
            !p.timed_out(now + PULL_WAIT),
            "a picture offer already answered"
        );
        assert!(p.pending(now + Duration::from_secs(30)));
        assert!(p.image_finished(generation));
        assert!(!p.pending(now + Duration::from_secs(30)));
    }

    #[test]
    fn another_pull_cannot_overlap_the_picture_being_received() {
        let now = Instant::now();
        let mut p = PullState::new();
        p.start(now, "phone");
        p.image_started(now, "phone");
        assert!(!p.start(now + PULL_REPEAT, "phone"));
    }

    #[test]
    fn a_late_image_completion_cannot_finish_a_newer_request() {
        let now = Instant::now();
        let mut p = PullState::new();
        p.start(now, "phone");
        let old = p.image_started(now, "phone").unwrap();
        p.answered();
        assert!(p.start(now + PULL_REPEAT, "phone"));
        let new = p.image_started(now + PULL_REPEAT, "phone").unwrap();
        assert!(!p.image_finished(old));
        assert!(p.pending(now + PULL_REPEAT));
        assert!(p.image_finished(new));
    }

    #[test]
    fn a_late_image_offer_cannot_revive_a_timed_out_request() {
        let now = Instant::now();
        let mut p = PullState::new();
        assert!(p.image_started(now, "phone").is_none());
        p.start(now, "phone");
        assert!(p.timed_out(now + PULL_WAIT));
        assert!(p.image_started(now + PULL_WAIT, "phone").is_none());
    }

    #[test]
    fn another_phone_cannot_answer_or_extend_the_requested_phones_transfer() {
        let now = Instant::now();
        let mut p = PullState::new();
        assert!(p.start(now, "phone-a"));
        assert!(!p.pending_from("phone-b", now));
        assert!(p.image_started(now, "phone-b").is_none());
        assert!(!p.answered_from("phone-b"));
        assert!(p.pending_from("phone-a", now));
    }

    #[test]
    fn an_automatic_request_is_remembered_as_automatic_until_answered() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        assert!(p.start_auto(t0, "phone"));
        assert_eq!(
            p.answered_from_auto("other"),
            None,
            "another phone's answer is not this request's"
        );
        assert_eq!(p.answered_from_auto("phone"), Some(true));
        assert_eq!(p.answered_from_auto("phone"), None, "answered once");
    }

    #[test]
    fn a_manual_request_is_not_automatic() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        assert!(p.start(t0, "phone"));
        assert_eq!(p.answered_from_auto("phone"), Some(false));
    }

    #[test]
    fn a_silent_automatic_request_times_out_as_automatic() {
        let t0 = Instant::now();
        let mut p = PullState::default();
        p.start_auto(t0, "phone");
        assert_eq!(
            p.timed_out_auto(t0 + PULL_WAIT - Duration::from_millis(1)),
            None
        );
        assert_eq!(p.timed_out_auto(t0 + PULL_WAIT), Some(true));
        assert_eq!(p.timed_out_auto(t0 + PULL_WAIT), None, "said once");
    }

    #[test]
    fn an_automatic_refusal_is_shown_only_when_it_is_about_the_clip() {
        for about_the_clip in [
            "The picture is over 10 MB, so it wasn't sent",
            "A picture is copied, but picture sharing is off",
            "That text is marked private; turn on Passwords and codes to send it",
            "The copied picture couldn't be read",
        ] {
            assert!(
                refusal_is_about_the_clip(about_the_clip),
                "{about_the_clip}"
            );
        }
        for about_the_phone in [
            "",
            "Nothing is copied on the phone",
            "The phone is locked. Unlock it and try again",
            "The phone's screen is off. Wake it and try again",
            "Share clipboard is off for this PC on the phone",
            "Relay couldn't read the clipboard (no window focus)",
        ] {
            assert!(
                !refusal_is_about_the_clip(about_the_phone),
                "{about_the_phone}"
            );
        }
    }

    /// Messages a request connection gives back, then silence or a close.
    struct Replies {
        queue: std::collections::VecDeque<Result<Option<ControlMsg>, pb_transport::Error>>,
        then_silent: bool,
    }

    impl ControlRecv for Replies {
        async fn recv_control(&mut self) -> Result<Option<ControlMsg>, pb_transport::Error> {
            match self.queue.pop_front() {
                Some(r) => r,
                None if self.then_silent => std::future::pending().await,
                None => Ok(None),
            }
        }
    }

    fn refusal(reason: &str) -> ControlMsg {
        ControlMsg::ClipboardPullResult(ClipboardPullResult {
            ok: false,
            reason: reason.into(),
        })
    }

    /// The phone refuses on the connection the PC asked on (it has no other way back when Share clipboard is
    /// off for this PC): the PC must read it there, or it logs "no answer" and keeps asking.
    #[tokio::test]
    async fn a_refusal_on_the_request_connection_is_returned() {
        let mut r = Replies {
            queue: [Ok(Some(refusal(
                "Share clipboard is off on the phone for this PC",
            )))]
            .into(),
            then_silent: false,
        };
        let got = reply_on_request(&mut r, REPLY_WAIT)
            .await
            .expect("the refusal");
        assert!(!got.ok);
        assert_eq!(
            got.reason,
            "Share clipboard is off on the phone for this PC"
        );
    }

    #[tokio::test]
    async fn other_messages_on_the_request_connection_are_skipped() {
        let mut r = Replies {
            queue: [
                Ok(Some(ControlMsg::Heartbeat(Default::default()))),
                Ok(Some(refusal(
                    "The phone is locked. Unlock it and try again",
                ))),
            ]
            .into(),
            then_silent: false,
        };
        let got = reply_on_request(&mut r, REPLY_WAIT)
            .await
            .expect("the refusal");
        assert_eq!(got.reason, "The phone is locked. Unlock it and try again");
    }

    /// The usual case: the phone took the request and closed; its answer comes on a connection of its own.
    #[tokio::test]
    async fn a_closed_request_connection_gives_nothing() {
        let mut r = Replies {
            queue: [Ok(None)].into(),
            then_silent: false,
        };
        assert!(reply_on_request(&mut r, REPLY_WAIT).await.is_none());
    }

    #[tokio::test]
    async fn a_broken_request_connection_gives_nothing() {
        let mut r = Replies {
            queue: [Err(pb_transport::Error::Closed)].into(),
            then_silent: false,
        };
        assert!(reply_on_request(&mut r, REPLY_WAIT).await.is_none());
    }

    #[tokio::test]
    async fn silence_on_the_request_connection_gives_nothing_after_the_wait() {
        let mut r = Replies {
            queue: [].into(),
            then_silent: true,
        };
        let t0 = Instant::now();
        assert!(reply_on_request(&mut r, Duration::from_millis(40))
            .await
            .is_none());
        assert!(t0.elapsed() >= Duration::from_millis(40), "it waited");
    }
}
