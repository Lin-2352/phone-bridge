//! Shared mouse and keyboard: one device drives the other's pointer and keys.
//!
//! The controller opens a session, sends `InputStart`, and on acceptance
//! streams fixed 8-byte [`InputDatagram`] records on one unidirectional
//! stream. A reliable stream (not datagrams) keeps clicks and key releases
//! from ever being lost; on a local link its latency is the same. Pointer
//! moves queued faster than the link drains are merged into one.

use std::time::Duration;

use iroh::endpoint::{RecvStream, SendStream};
use pb_protocol::{
    control::{ControlMsg, InputStart, OfferReply},
    InputDatagram, InputEvent, TouchPhase, INPUT_DATAGRAM_LEN,
};
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::{files::new_id, tx, Error, Node, PeerId, Session};

/// Close code of an input session whose other end went silent past the watchdog.
const CLOSE_INPUT_SILENT: u32 = 408;

/// Reads the control channel until the peer is silent for the session's watchdog (its heartbeats keep it from
/// that). A channel that closed or broke never returns: the input stream ends by itself then.
async fn until_silent(session: &mut Session) {
    loop {
        match session.recv().await {
            Ok(Some(_)) => {}
            Err(Error::Timeout) => return,
            _ => return std::future::pending().await,
        }
    }
}

/// Handle for sending input; cheap to call from UI threads. Dropping it (or
/// calling [`InputSender::stop`]) ends the session.
pub struct InputSender {
    tx: UnboundedSender<InputEvent>,
    done: tokio::task::JoinHandle<()>,
    /// Set by `cancel`: whatever is still queued (a long paste) is dropped.
    cancel: std::sync::Arc<Stop>,
}

/// The cancel flag, plus a wake-up for a write stalled by flow control.
#[derive(Default)]
struct Stop {
    flag: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
}

impl Stop {
    fn is_set(&self) -> bool {
        self.flag.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Write `buf` unless cancelled first or while waiting: a link stalled by
/// flow control must not keep a cancelled session's input queued. False when
/// not written.
async fn write_unless_stopped(out: &mut SendStream, buf: &[u8], stop: &Stop) -> bool {
    if stop.is_set() {
        return false;
    }
    tokio::select! {
        r = out.write_all(buf) => r.is_ok(),
        () = stop.wake.notified() => false,
    }
}

impl InputSender {
    /// Queue an event; never blocks. Returns false once the session ended.
    pub fn send(&self, ev: InputEvent) -> bool {
        self.tx.send(ev).is_ok()
    }

    pub fn is_open(&self) -> bool {
        !self.tx.is_closed() && !self.done.is_finished()
    }

    /// End the session after what is already queued (e.g. key releases).
    pub fn stop(self) {
        drop(self.tx);
    }

    /// End the session now, dropping what is still queued (a long paste
    /// must not keep typing after the user stopped).
    pub fn cancel(self) {
        self.cancel
            .flag
            .store(true, std::sync::atomic::Ordering::Release);
        // A permit if the sender is not waiting yet: its next wait ends.
        self.cancel.wake.notify_one();
        drop(self.tx);
    }
}

impl Node {
    /// Ask `peer` to accept our input; on success events flow until the
    /// returned sender is dropped or the peer goes away.
    pub async fn open_input(&self, peer: &PeerId) -> Result<InputSender, Error> {
        self.open_input_with(peer, || {}).await
    }

    /// Like [`Self::open_input`]; `on_asked` runs once the request has
    /// reached the peer (connected and sent), so a UI can tell "connecting"
    /// from "waiting for the other device to allow".
    pub async fn open_input_with(
        &self,
        peer: &PeerId,
        on_asked: impl FnOnce(),
    ) -> Result<InputSender, Error> {
        let mut s = self.connect(peer).await?;
        let id = new_id();
        s.send(ControlMsg::InputStart(InputStart { id })).await?;
        on_asked();
        if !crate::files::await_reply(&mut s, id).await? {
            s.conn.close(0u32.into(), b"declined");
            return Err(Error::Declined);
        }
        let mut out = s.conn.open_uni().await.map_err(tx)?;
        // A stream exists for the peer only once data is on it: send a no-op
        // move now so it does not time out waiting while the user is idle.
        let hello = InputDatagram {
            seq: 0,
            event: InputEvent::MouseMove { dx: 0, dy: 0 },
        };
        out.write_all(&hello.encode()).await.map_err(tx)?;
        let conn = s.conn.clone();
        let (sent_all, wait_close) = tokio::sync::oneshot::channel::<()>();
        // A controlled device that vanished must not read as still controlled: closing ends the sender.
        let session = tokio::spawn(async move {
            tokio::select! {
                _ = wait_close => {}
                () = until_silent(&mut s) => {
                    s.conn.close(CLOSE_INPUT_SILENT.into(), b"peer silent");
                    return;
                }
            }
            crate::files::await_peer_close(&mut s, crate::files::close_wait(0)).await;
        });
        Ok(sender_on(out, conn, async move {
            let _ = sent_all.send(());
            let _ = session.await;
        }))
    }
}

/// A pointer or finger move that may merge with the next one.
fn mergeable_touch(e: &InputEvent) -> bool {
    matches!(
        e,
        InputEvent::Touch {
            phase: TouchPhase::Hover | TouchPhase::Move,
            ..
        }
    )
}

/// The paced sender on an open input stream; `after` runs once the stream
/// is finished (the input session waits there for the peer to close). It also
/// ends with `conn`: the sender can outlive the session (the app frees it only
/// when its garbage collector runs), and waiting on it alone would keep the
/// connection, and so the node's port, in use after the node stops.
pub(crate) fn sender_on(
    mut out: SendStream,
    conn: iroh::endpoint::Connection,
    after: impl std::future::Future<Output = ()> + Send + 'static,
) -> InputSender {
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<InputEvent>();
        let cancel = std::sync::Arc::new(Stop::default());
        let stopped = cancel.clone();
        let done = tokio::spawn(async move {
            let mut seq: u16 = 0;
            let mut buf = Vec::with_capacity(64 * INPUT_DATAGRAM_LEN);
            let mut push = |e: InputEvent, buf: &mut Vec<u8>| {
                seq = seq.wrapping_add(1);
                buf.extend_from_slice(&InputDatagram { seq, event: e }.encode());
            };
            // Stay inside the receiver's limits however fast the source is
            // (gaming mice report 8000 times a second, a paste is thousands
            // of keys): extra moves merge, other events wait their turn.
            let mut moves = Bucket::new(SEND_MOVES_PER_SEC, BURST);
            let mut others = Bucket::new(SEND_OTHER_PER_SEC, BURST);
            let mut pending: Option<(i32, i32)> = None;
            // The latest absolute hover/move: only the newest position matters.
            let mut pending_touch: Option<InputEvent> = None;
            let mut open = true;
            'run: while open || pending.is_some() || pending_touch.is_some() {
                if stopped.is_set() {
                    break;
                }
                let mut batch = Vec::new();
                let first = if pending.is_some() || pending_touch.is_some() {
                    // A merged move is held back: wake when it may go.
                    tokio::select! {
                        e = rx.recv(), if open => Some(e),
                        () = tokio::time::sleep(moves.wait()) => None,
                        _ = conn.closed() => break 'run,
                    }
                } else {
                    tokio::select! {
                        e = rx.recv() => Some(e),
                        _ = conn.closed() => break 'run,
                    }
                };
                match first {
                    Some(Some(e)) => {
                        batch.push(e);
                        while let Ok(e) = rx.try_recv() {
                            batch.push(e);
                        }
                    }
                    Some(None) => open = false,
                    None => {}
                }
                buf.clear();
                for e in batch {
                    match e {
                        InputEvent::MouseMove { dx, dy } => {
                            let (x, y) = pending.unwrap_or((0, 0));
                            pending = Some((x + i32::from(dx), y + i32::from(dy)));
                        }
                        e if mergeable_touch(&e) => pending_touch = Some(e),
                        other => {
                            // Order matters: the movement before a click goes first.
                            if let Some((x, y)) = pending.take() {
                                moves.take_anyway();
                                push_move(x, y, &mut push, &mut buf);
                            }
                            if let Some(t) = pending_touch.take() {
                                moves.take_anyway();
                                push(t, &mut buf);
                            }
                            while !others.try_take() {
                                if !write_unless_stopped(&mut out, &buf, &stopped).await {
                                    break 'run;
                                }
                                buf.clear();
                                tokio::time::sleep(others.wait()).await;
                            }
                            push(other, &mut buf);
                        }
                    }
                }
                if pending.is_some() && (!open || moves.try_take()) {
                    let (x, y) = pending.take().unwrap_or_default();
                    push_move(x, y, &mut push, &mut buf);
                }
                if pending_touch.is_some() && (!open || moves.try_take()) {
                    if let Some(t) = pending_touch.take() {
                        push(t, &mut buf);
                    }
                }
                if !buf.is_empty() && !write_unless_stopped(&mut out, &buf, &stopped).await {
                    break;
                }
            }
            if stopped.is_set() {
                // Drop what QUIC still holds too: nothing queued may reach
                // the peer once the link comes back.
                let _ = out.reset(0u32.into());
            } else {
                let _ = out.finish();
            }
            after.await;
        });
        InputSender { tx, done, cancel }
    }
}

/// A merged move can exceed i16; split it.
fn push_move(
    mut x: i32,
    mut y: i32,
    push: &mut impl FnMut(InputEvent, &mut Vec<u8>),
    buf: &mut Vec<u8>,
) {
    loop {
        let dx = x.clamp(i16::MIN.into(), i16::MAX.into());
        let dy = y.clamp(i16::MIN.into(), i16::MAX.into());
        push(
            InputEvent::MouseMove {
                dx: dx as i16,
                dy: dy as i16,
            },
            buf,
        );
        x -= dx;
        y -= dy;
        if x == 0 && y == 0 {
            break;
        }
    }
}

/// Sender pacing; with the burst, any one second stays under the receiver's
/// limits below (800 + 100 moves, 250 + 100 other events).
const SEND_MOVES_PER_SEC: f64 = 800.0;
const SEND_OTHER_PER_SEC: f64 = 250.0;
const BURST: f64 = 100.0;

/// Token bucket: `rate` events per second, up to `burst` at once.
struct Bucket {
    tokens: f64,
    rate: f64,
    burst: f64,
    at: tokio::time::Instant,
}

impl Bucket {
    fn new(rate: f64, burst: f64) -> Self {
        Self {
            tokens: burst,
            rate,
            burst,
            at: tokio::time::Instant::now(),
        }
    }

    fn refill(&mut self) {
        let now = tokio::time::Instant::now();
        let gained = now.duration_since(self.at).as_secs_f64() * self.rate;
        self.tokens = (self.tokens + gained).min(self.burst);
        self.at = now;
    }

    fn try_take(&mut self) -> bool {
        self.refill();
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Spend a token even if there is none (repaid by waiting later).
    fn take_anyway(&mut self) {
        self.refill();
        self.tokens -= 1.0;
    }

    /// How long until a token is available.
    fn wait(&self) -> Duration {
        Duration::from_secs_f64(((1.0 - self.tokens).max(0.0) / self.rate).max(0.001))
    }
}

// Receiver limits, judged on arrival time: a Wi-Fi stall can bunch a few
// hundred paced events into one second, so they sit well above the sender's
// pacing (250 other events/s) and far below a flood.
const MAX_MOVES_PER_SEC: u32 = 2000;
const MAX_OTHER_PER_SEC: u32 = 1000;
const MAX_RECORDS_PER_SEC: u32 = 4000;

/// Receiver side, called when `InputStart` arrives on a session. Answers,
/// then feeds every event to `on_event` until the controller stops.
pub async fn receive_input(
    session: &mut Session,
    start: InputStart,
    accept: bool,
    on_event: impl FnMut(InputEvent),
) -> Result<(), Error> {
    session
        .send(ControlMsg::OfferReply(OfferReply {
            id: start.id,
            accept,
            too_large: false,
            ..Default::default()
        }))
        .await?;
    if !accept {
        crate::files::wait_for_close(session).await;
        return Err(Error::Declined);
    }
    let stream = tokio::time::timeout(Duration::from_secs(10), session.conn.accept_uni())
        .await
        .map_err(|_| Error::Io("controller did not open the input stream".into()))?
        .map_err(tx)?;
    // Held keys and buttons must not wait for QUIC's idle timeout when the controller vanishes. The person may
    // have taken a while to answer: the silence counts from now.
    session.last_rx = std::time::Instant::now();
    let read = tokio::select! {
        r = read_input(stream, on_event) => Some(r),
        () = until_silent(session) => None,
    };
    let Some(read) = read else {
        session
            .conn
            .close(CLOSE_INPUT_SILENT.into(), b"controller silent");
        return Err(Error::Timeout);
    };
    if let Err(e) = read {
        session.conn.close(1u32.into(), b"input flood");
        return Err(e);
    }
    // Stream ended: we read last, so we close.
    session.conn.close(0u32.into(), b"input done");
    Ok(())
}

/// Read input records until the stream ends, within the limits above; a
/// flood is an error (the caller closes the connection).
pub(crate) async fn read_input(
    mut stream: RecvStream,
    mut on_event: impl FnMut(InputEvent),
) -> Result<(), Error> {
    let mut rec = [0u8; INPUT_DATAGRAM_LEN];
    // A real mouse and keyboard produce at most a few hundred events per
    // second. Beyond the budget, moves are dropped; a peer flooding clicks or
    // keys far past any human rate ends the session.
    let mut window = std::time::Instant::now();
    let (mut moves, mut others, mut total) = (0u32, 0u32, 0u32);
    while stream.read_exact(&mut rec).await.is_ok() {
        if window.elapsed() >= Duration::from_secs(1) {
            window = std::time::Instant::now();
            moves = 0;
            others = 0;
            total = 0;
        }
        // Every record counts, even ones we drop or cannot decode.
        total += 1;
        if total > MAX_RECORDS_PER_SEC {
            return Err(Error::Io("input flood".into()));
        }
        let Ok(d) = InputDatagram::decode(&rec) else {
            continue;
        };
        let is_move = match d.event {
            // The controller's opening no-op.
            InputEvent::MouseMove { dx: 0, dy: 0 } => continue,
            InputEvent::MouseMove { .. } => true,
            ref e => mergeable_touch(e),
        };
        if is_move {
            moves += 1;
            if moves > MAX_MOVES_PER_SEC {
                continue;
            }
        } else {
            others += 1;
            if others > MAX_OTHER_PER_SEC {
                return Err(Error::Io("input flood".into()));
            }
        }
        on_event(d.event);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_merged_moves_are_split_into_i16_steps() {
        let mut out = Vec::new();
        let mut events = Vec::new();
        let mut push = |e: InputEvent, _: &mut Vec<u8>| events.push(e);
        push_move(40_000, -5, &mut push, &mut out);
        assert_eq!(
            events,
            vec![
                InputEvent::MouseMove {
                    dx: i16::MAX,
                    dy: -5
                },
                InputEvent::MouseMove {
                    dx: (40_000 - i32::from(i16::MAX)) as i16,
                    dy: 0
                },
            ]
        );
    }
}
