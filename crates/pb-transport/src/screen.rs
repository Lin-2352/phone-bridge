//! "Phone screen on the PC": one session carries the consent and window
//! state on its control stream, video records phone → PC on one uni stream,
//! and the window's input PC → phone on another (one consent covers both).
//! See `docs/WIRE_PROTOCOL.md`, "Phone screen".

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use pb_identity::PeerId;
use pb_protocol::{
    control::{
        CameraLens, ControlMsg, OfferReply, ScreenAccept, ScreenFeedback, ScreenStart, ScreenState,
    },
    InputDatagram, InputEvent,
};
use pb_video::{
    pacer::QUEUE_CAP,
    record::{self, Decoder, Record, MAGIC},
};
use tokio::sync::mpsc;

use crate::{
    input::{read_input, sender_on, InputSender},
    tx, Error, Node, Session, SessionCloser,
};

/// The phone may take this long: our ask, then Android's capture prompt.
pub const ACCEPT_TIMEOUT: Duration = Duration::from_secs(40);

/// Largest video side a phone may announce.
const MAX_VIDEO_SIDE: u32 = 8192;

/// What a phone's `ScreenAccept`/`CameraAccept` may say: a codec this side
/// knows, a size within reason, a right-angle rotation.
pub(crate) fn usable_video(codec: u32, width: u32, height: u32, rotation: u32) -> bool {
    pb_video::Codec::from_u32(codec).is_some()
        && (1..=MAX_VIDEO_SIDE).contains(&width)
        && (1..=MAX_VIDEO_SIDE).contains(&height)
        && matches!(rotation, 0 | 90 | 180 | 270)
}
/// Opening the streams after accepting.
pub(crate) const STREAM_TIMEOUT: Duration = Duration::from_secs(10);
/// Records waiting for the PC's decoder.
pub(crate) const RECORDS_CHANNEL: usize = 16;
/// The phone keeps capturing (paused) this long after a dropped link, so a
/// new request from the same PC resumes without Android's prompt.
pub const RESUME_GRACE: Duration = Duration::from_secs(30);

/// `next` over a state not yet read: a report that leaves the control value or the notice out keeps the older one.
fn newest(older: Option<ScreenState>, mut next: ScreenState) -> ScreenState {
    if let Some(older) = older {
        if next.control == 0 {
            next.control = older.control;
        }
        if next.notice.is_empty() {
            next.notice = older.notice;
        }
    }
    next
}

/// PC side of a running screen session.
pub struct ScreenView {
    pub accept: ScreenAccept,
    /// Video records in order, all of them: a decoder that falls behind
    /// slows the stream (the phone's pacer then drops to a key frame).
    pub records: mpsc::Receiver<Record>,
    /// The window's mouse and keyboard.
    pub input: InputSender,
    /// Phone → PC state (notices).
    pub state: mpsc::Receiver<ScreenState>,
    ctl: mpsc::UnboundedSender<ControlMsg>,
    closer: SessionCloser,
}

impl ScreenView {
    /// A shareable remote (input, feedback, state, close) and the streams.
    pub fn into_parts(
        self,
    ) -> (
        ScreenRemote,
        mpsc::Receiver<Record>,
        mpsc::Receiver<ScreenState>,
    ) {
        (
            ScreenRemote {
                accept: self.accept,
                input: self.input,
                ctl: self.ctl,
                closer: self.closer,
            },
            self.records,
            self.state,
        )
    }

    pub fn feedback(&self, presented_pts_us: i64) {
        let _ = self.ctl.send(ControlMsg::ScreenFeedback(ScreenFeedback {
            presented_pts_us,
        }));
    }

    pub fn set_state(&self, active: bool, dim: bool) {
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active,
            dim,
            ..Default::default()
        }));
    }

    /// Decoding failed: ask the phone for the next codec.
    pub fn codec_failed(&self) {
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active: true,
            codec_failed: true,
            ..Default::default()
        }));
    }

    pub fn close(&self) {
        self.closer.close(b"screen closed on the PC");
    }
}

/// The PC window's handle on a screen session (thread-safe).
pub struct ScreenRemote {
    pub accept: ScreenAccept,
    pub input: InputSender,
    ctl: mpsc::UnboundedSender<ControlMsg>,
    closer: SessionCloser,
}

impl ScreenRemote {
    pub fn feedback(&self, presented_pts_us: i64) {
        let _ = self.ctl.send(ControlMsg::ScreenFeedback(ScreenFeedback {
            presented_pts_us,
        }));
    }

    pub fn set_state(&self, active: bool, dim: bool) {
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active,
            dim,
            ..Default::default()
        }));
    }

    pub fn codec_failed(&self) {
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active: true,
            codec_failed: true,
            ..Default::default()
        }));
    }

    pub fn close(&self) {
        self.closer.close(b"screen closed on the PC");
    }
}

impl Node {
    /// Ask `peer` to share its screen; `on_asked` runs once the request has
    /// reached it (the phone is asking its user).
    pub async fn open_screen(
        &self,
        peer: &PeerId,
        mut req: ScreenStart,
        on_asked: impl FnOnce(),
    ) -> Result<ScreenView, Error> {
        let mut s = self.connect(peer).await?;
        req.id = crate::files::new_id();
        let id = req.id;
        s.send(ControlMsg::ScreenStart(req)).await?;
        on_asked();
        let accept = tokio::time::timeout(ACCEPT_TIMEOUT, async {
            loop {
                match s.recv().await? {
                    Some(ControlMsg::ScreenAccept(a)) if a.id == id => return Ok(a),
                    Some(ControlMsg::OfferReply(r)) if r.id == id && !r.accept => {
                        return Err(Error::Declined)
                    }
                    Some(_) => continue,
                    None => return Err(Error::Closed),
                }
            }
        })
        .await
        .map_err(|_| Error::Timeout)??;
        if !usable_video(accept.codec, accept.width, accept.height, accept.rotation) {
            s.conn.close(0u32.into(), b"unusable video format");
            return Err(Error::Protocol(
                "the phone sent an unusable video format".into(),
            ));
        }
        let conn = s.conn.clone();
        // Input: a stream exists for the peer only once data is on it.
        let mut out = conn.open_uni().await.map_err(tx)?;
        let hello = InputDatagram {
            seq: 0,
            event: InputEvent::MouseMove { dx: 0, dy: 0 },
        };
        out.write_all(&hello.encode()).await.map_err(tx)?;
        let input = sender_on(out, conn.clone(), async {});
        let mut video = tokio::time::timeout(STREAM_TIMEOUT, conn.accept_uni())
            .await
            .map_err(|_| Error::Io("the phone did not open the video stream".into()))?
            .map_err(tx)?;
        let (rec_tx, records) = mpsc::channel(RECORDS_CHANNEL);
        tokio::spawn(async move {
            let mut decoder = Decoder::new();
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(Some(n)) = video.read(&mut buf).await {
                let Ok(recs) = decoder.push(&buf[..n]) else {
                    break;
                };
                // Backpressure, never dropping here: a missing P-frame would
                // corrupt the picture until the next key frame. A slow decoder
                // slows the stream, and the phone's pacer drops cleanly to a
                // key frame and lowers the bitrate.
                for r in recs {
                    if rec_tx.send(r).await.is_err() {
                        return;
                    }
                }
            }
        });
        let closer = s.closer();
        let (ctl, mut ctl_rx) = mpsc::unbounded_channel::<ControlMsg>();
        let (state_tx, state) = mpsc::channel(8);
        tokio::spawn(async move {
            let mut lost = false;
            // The newest state the reader has no room for yet: it waits here, never in front of the session.
            let mut waiting: Option<ScreenState> = None;
            loop {
                tokio::select! {
                    p = state_tx.reserve(), if waiting.is_some() => match (p, waiting.take()) {
                        (Ok(p), Some(st)) => p.send(st),
                        // Nobody reads states any more; the session goes on.
                        _ => {}
                    },
                    m = ctl_rx.recv() => match m {
                        Some(m) => {
                            if s.send(m).await.is_err() {
                                break;
                            }
                        }
                        // The view was dropped: end the session.
                        None => break,
                    },
                    r = s.recv() => match r {
                        Ok(Some(ControlMsg::ScreenState(st))) => {
                            waiting = Some(newest(waiting.take(), st));
                        }
                        Ok(Some(_)) => {}
                        other => {
                            lost = matches!(other, Err(Error::Timeout));
                            break;
                        }
                    },
                }
            }
            let code = if lost { crate::CLOSE_LINK_DOWN } else { 0 };
            s.conn.close(code.into(), b"screen done");
        });
        Ok(ScreenView {
            accept,
            records,
            input,
            state,
            ctl,
            closer,
        })
    }
}

/// Bytes waiting to be written, capped: a full queue refuses new records
/// (the pacer drops to the next key frame).
#[derive(Clone, Default)]
pub struct ByteQueue(Arc<AtomicUsize>);

impl ByteQueue {
    pub fn try_push(&self, len: usize) -> bool {
        let mut q = self.0.load(Ordering::Acquire);
        loop {
            if q + len > QUEUE_CAP {
                return false;
            }
            match self
                .0
                .compare_exchange_weak(q, q + len, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(now) => q = now,
            }
        }
    }

    /// Room for a record: frames only under the cap; a new encoder's
    /// headers (tiny, needed by the next key frame) always.
    pub fn admit(&self, len: usize, config: bool) -> bool {
        if config {
            self.0.fetch_add(len, Ordering::AcqRel);
            return true;
        }
        self.try_push(len)
    }

    pub fn pop(&self, len: usize) {
        let mut q = self.0.load(Ordering::Acquire);
        while let Err(now) = self.0.compare_exchange_weak(
            q,
            q.saturating_sub(len),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            q = now;
        }
    }

    pub fn len(&self) -> usize {
        self.0.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendOutcome {
    /// Queued; the bytes now waiting.
    Queued(usize),
    Full,
    Closed,
}

#[derive(Debug, PartialEq)]
pub enum ScreenEvent {
    Feedback(i64),
    State(ScreenState),
    Input(InputEvent),
    /// The session ended. `by_peer`: the PC closed it on purpose (window
    /// closed, tray quit), not a lost link, so there is nothing to resume.
    Closed {
        by_peer: bool,
    },
}

/// Phone side of a running screen session.
pub struct ScreenServer {
    pub events: mpsc::UnboundedReceiver<ScreenEvent>,
    sink: ScreenSink,
}

impl ScreenServer {
    /// The sending half (shareable across threads) and the events.
    pub fn into_parts(self) -> (ScreenSink, mpsc::UnboundedReceiver<ScreenEvent>) {
        (self.sink, self.events)
    }

    pub fn send(&self, r: Record) -> SendOutcome {
        self.sink.send(r)
    }

    pub fn queued_bytes(&self) -> usize {
        self.sink.queued_bytes()
    }

    pub fn notice(&self, text: &str) {
        self.sink.notice(text);
    }

    /// See [`ScreenSink::control_state`].
    pub fn control_state(&self, state: u32) {
        self.sink.control_state(state);
    }

    pub fn close(&self) {
        self.sink.close();
    }
}

/// Sends video and notices on a running screen session.
#[derive(Clone)]
pub struct ScreenSink {
    video: mpsc::UnboundedSender<Vec<u8>>,
    queue: ByteQueue,
    ctl: mpsc::UnboundedSender<ControlMsg>,
    closer: SessionCloser,
    /// The PC's Hello lists `screen-control`: it reads [`ScreenSink::control_state`]. An older PC reads every
    /// phone `ScreenState` as a notice, so it is never sent one.
    control_reports: bool,
}

impl ScreenSink {
    /// A sink that never sends control reports (camera sessions have no touch).
    pub(crate) fn new(
        video: mpsc::UnboundedSender<Vec<u8>>,
        queue: ByteQueue,
        ctl: mpsc::UnboundedSender<ControlMsg>,
        closer: SessionCloser,
    ) -> Self {
        Self {
            video,
            queue,
            ctl,
            closer,
            control_reports: false,
        }
    }

    pub fn send(&self, r: Record) -> SendOutcome {
        let mut bytes = Vec::with_capacity(13 + r.payload.len());
        record::encode(&r, &mut bytes);
        if !self
            .queue
            .admit(bytes.len(), r.flags & record::FLAG_CONFIG != 0)
        {
            return SendOutcome::Full;
        }
        let len = bytes.len();
        if self.video.send(bytes).is_err() {
            self.queue.pop(len);
            return SendOutcome::Closed;
        }
        SendOutcome::Queued(self.queue.len())
    }

    pub fn queued_bytes(&self) -> usize {
        self.queue.len()
    }

    /// Something for the PC window to say.
    pub fn notice(&self, text: &str) {
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active: true,
            notice: text.to_owned(),
            ..Default::default()
        }));
    }

    /// Whether this phone can act on the window's touch and keys now (one of `pb_protocol::control::SCREEN_CONTROL_*`).
    /// The PC window shows Touch unavailable, with the reason, for anything but "available".
    pub fn control_state(&self, state: u32) {
        if !self.control_reports {
            return;
        }
        let _ = self.ctl.send(ControlMsg::ScreenState(ScreenState {
            active: true,
            control: state,
            ..Default::default()
        }));
    }

    /// Camera sessions: the lens now in use (0 back, 1 front; others are
    /// not sent, the PC would reject them).
    pub fn send_lens(&self, lens: u8) {
        if lens <= 1 {
            let _ = self.ctl.send(ControlMsg::CameraLens(CameraLens { lens }));
        }
    }

    pub fn close(&self) {
        self.closer.close(b"screen stopped on the phone");
    }
}

/// Video out, from a capped byte queue, until the sender goes or the connection ends. The sender
/// can outlive the session (the app frees it only when its garbage collector runs), and waiting on
/// it alone would keep the connection, and so the node's port, in use after the node stops.
pub(crate) async fn write_video(
    mut out: iroh::endpoint::SendStream,
    mut video: mpsc::UnboundedReceiver<Vec<u8>>,
    queue: ByteQueue,
    conn: iroh::endpoint::Connection,
) {
    loop {
        let next = tokio::select! {
            bytes = video.recv() => bytes,
            _ = conn.closed() => None,
        };
        let Some(bytes) = next else { break };
        let len = bytes.len();
        let ok = out.write_all(&bytes).await.is_ok();
        queue.pop(len);
        if !ok {
            break;
        }
    }
    let _ = out.finish();
}

/// Phone side: answer a `ScreenStart` (`None` declines) and run the session.
pub async fn serve_screen(
    mut session: Session,
    start: ScreenStart,
    answer: Option<ScreenAccept>,
) -> Result<ScreenServer, Error> {
    let Some(mut accept) = answer else {
        session
            .send(ControlMsg::OfferReply(OfferReply {
                id: start.id,
                accept: false,
                too_large: false,
                ..Default::default()
            }))
            .await?;
        crate::files::wait_for_close(&session).await;
        return Err(Error::Declined);
    };
    accept.id = start.id;
    session.send(ControlMsg::ScreenAccept(accept)).await?;
    let conn = session.conn.clone();
    let mut out = conn.open_uni().await.map_err(tx)?;
    out.write_all(MAGIC).await.map_err(tx)?;
    let input = tokio::time::timeout(STREAM_TIMEOUT, conn.accept_uni())
        .await
        .map_err(|_| Error::Io("the PC did not open the input stream".into()))?
        .map_err(tx)?;
    let (ev_tx, events) = mpsc::unbounded_channel();
    // Input from the window.
    let input_tx = ev_tx.clone();
    let input_conn = conn.clone();
    tokio::spawn(async move {
        let r = read_input(input, |e| {
            if !matches!(e, InputEvent::MouseMove { dx: 0, dy: 0 }) {
                let _ = input_tx.send(ScreenEvent::Input(e));
            }
        })
        .await;
        if r.is_err() {
            input_conn.close(1u32.into(), b"input flood");
        }
    });
    // Video out, from a capped byte queue.
    let queue = ByteQueue::default();
    let (video, video_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(write_video(out, video_rx, queue.clone(), conn.clone()));
    // Control both ways.
    let closer = session.closer();
    let control_reports = session
        .remote_hello
        .supports(pb_protocol::CAP_SCREEN_CONTROL);
    let (ctl, mut ctl_rx) = mpsc::unbounded_channel::<ControlMsg>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                m = ctl_rx.recv() => match m {
                    Some(m) => {
                        if session.send(m).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                r = session.recv() => match r {
                    Ok(Some(ControlMsg::ScreenFeedback(f))) => {
                        let _ = ev_tx.send(ScreenEvent::Feedback(f.presented_pts_us));
                    }
                    Ok(Some(ControlMsg::ScreenState(st))) => {
                        let _ = ev_tx.send(ScreenEvent::State(st));
                    }
                    Ok(Some(_)) => {}
                    _ => break,
                },
            }
        }
        let by_peer = crate::peer_ended_it(&session.conn);
        let _ = ev_tx.send(ScreenEvent::Closed { by_peer });
        session.conn.close(0u32.into(), b"screen done");
    });
    Ok(ScreenServer {
        events,
        sink: ScreenSink {
            video,
            queue,
            ctl,
            closer,
            control_reports,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usable_video_formats_from_the_phone_are_taken() {
        assert!(usable_video(3, 1920, 1080, 0));
        assert!(usable_video(1, 1080, 2400, 270));
        assert!(!usable_video(257, 1920, 1080, 0), "unknown codec");
        assert!(!usable_video(0, 1920, 1080, 0));
        assert!(!usable_video(3, 0, 1080, 0));
        assert!(!usable_video(3, 1920, 100_000, 0));
        assert!(!usable_video(3, 1920, 1080, 45));
    }

    #[test]
    fn config_records_pass_a_full_queue() {
        let q = ByteQueue::default();
        assert!(q.try_push(QUEUE_CAP));
        assert!(!q.admit(100, false), "a frame waits for room");
        assert!(q.admit(100, true), "a new encoder's headers always go");
        assert_eq!(q.len(), QUEUE_CAP + 100);
    }

    #[test]
    fn byte_queue_refuses_past_the_cap() {
        let q = ByteQueue::default();
        assert!(q.try_push(QUEUE_CAP - 10));
        assert!(!q.try_push(11), "over the 1 MiB cap");
        assert!(q.try_push(10));
        q.pop(QUEUE_CAP);
        assert!(q.is_empty());
        q.pop(5); // never below zero
        assert_eq!(q.len(), 0);
    }
}
