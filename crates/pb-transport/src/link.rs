//! The link: while this device's screen is on, one quiet session to each paired peer, so both ends can say
//! "Connected" and mean it (see `docs/DECISIONS.md`, "How the two sides know they are connected").
//!
//! Nothing here runs on a timer while the link is not wanted. While wanted it dials at once, and again on a kick
//! (network change) or a contact from that peer (an authenticated discovery packet, or a session it opened). While
//! held it costs the session heartbeat (5 s) both ways. A link that is lost or refused is tried again after 5 s and
//! 30 s, then every 60 s ([`STEADY`]) while it is still wanted, so a missed event never leaves it down for long (seen
//! on the device: two hours after the phone came back to Wi-Fi). A kick starts that schedule over.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use pb_identity::PeerId;
use pb_protocol::control::{Control, ControlMsg, DeviceState};
use tokio::sync::{watch, Notify};

use crate::{lock, presence::End, write_frame, Error, Inner, Node, Session};

/// How long a link dial may take. A link is a nicety: it must never hold the radio or the user's unlock for long,
/// and it never starts the slower rediscovery of a normal dial.
#[cfg(not(test))]
pub const LINK_DIAL: Duration = Duration::from_secs(4);
#[cfg(test)]
pub const LINK_DIAL: Duration = Duration::from_millis(600);

/// The waits after the first and the second failure in a row; after the third the slow [`STEADY`] timer.
#[cfg(not(test))]
const RETRY: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
#[cfg(test)]
const RETRY: [Duration; 2] = [Duration::from_millis(60), Duration::from_millis(120)];

/// The probe a failed link dial sends is sent at most this often per peer: the peer's answer wakes the link at once,
/// so without a limit a link that cannot connect would dial every second or two (review I1).
#[cfg(not(test))]
const LINK_PROBE_EVERY: Duration = Duration::from_secs(30);
#[cfg(test)]
const LINK_PROBE_EVERY: Duration = Duration::from_secs(5);

/// The slow timer of a wanted link that is down (ruling P13): a missed event (a network change, the PC's answer to
/// a probe) leaves it down for at most this long while someone can look. Nothing runs with the screen off.
#[cfg(not(test))]
pub const STEADY: Duration = Duration::from_secs(60);
#[cfg(test)]
pub const STEADY: Duration = Duration::from_millis(1500);

/// After a failed link dial, the screen coming on again does not dial sooner than this (an unlock away from home
/// must not cost a dial every time).
#[cfg(not(test))]
const AFTER_FAILURE: Duration = Duration::from_secs(60);
#[cfg(test)]
const AFTER_FAILURE: Duration = Duration::from_millis(400);

/// The device state is sent at most this often; the newest value wins.
#[cfg(not(test))]
pub(crate) const STATE_EVERY: Duration = Duration::from_secs(10);
#[cfg(test)]
pub(crate) const STATE_EVERY: Duration = Duration::from_millis(600);

/// The longest network name kept, in characters.
const MAX_NETWORK: usize = 32;

/// What this device says about itself to each peer, and what each linked peer said.
#[derive(Default)]
pub(crate) struct States {
    local: Mutex<HashMap<PeerId, watch::Sender<DeviceState>>>,
    /// With the number of the session it came on, so an old session ending late takes nothing newer away.
    remote: Mutex<HashMap<PeerId, (u64, DeviceState)>>,
    sessions: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    received: std::sync::atomic::AtomicU32,
}

impl States {
    pub(crate) fn forget(&self, peer: &PeerId) {
        lock(&self.local).remove(peer);
        lock(&self.remote).remove(peer);
    }

    fn follow(&self, peer: PeerId) -> watch::Receiver<DeviceState> {
        lock(&self.local).entry(peer).or_default().subscribe()
    }
}

/// One session's part in the exchange: the task that sends this device's state on it.
pub(crate) struct Sharing {
    number: u64,
    task: tokio::task::JoinHandle<()>,
}

/// A peer's words about itself are not trusted: the name is cleaned and short, and a battery is a percentage.
fn clean(mut s: DeviceState) -> DeviceState {
    s.network = s
        .network
        .map(|n| {
            let n = pb_identity::clean_peer_name(&n);
            n.chars()
                .take(MAX_NETWORK)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|n| !n.is_empty());
    s.battery = s.battery.filter(|b| *b <= 100);
    s
}

impl Session {
    fn node_inner(&self) -> Option<std::sync::Arc<Inner>> {
        self.mark.as_ref().and_then(|m| m.inner.upgrade())
    }

    /// Tells the peer this device's state, now and on each change, for as long as the session lives. Nothing is sent
    /// to a peer that doesn't list the capability.
    pub(crate) fn share_state(&mut self) {
        if self.sharing.is_some() || !self.remote_hello.supports(pb_protocol::CAP_DEVICE_STATE) {
            return;
        }
        let Some(inner) = self.node_inner() else {
            return;
        };
        let number = inner
            .states
            .sessions
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut local = inner.states.follow(self.peer);
        let send = self.send.clone();
        let task = tokio::spawn(async move {
            let mut said = None;
            loop {
                let now = local.borrow_and_update().clone();
                if said.as_ref() != Some(&now) {
                    let msg = Control::from(ControlMsg::DeviceState(now.clone()));
                    if write_frame(&mut *send.lock().await, &msg).await.is_err() {
                        break;
                    }
                    said = Some(now);
                    tokio::time::sleep(STATE_EVERY).await;
                } else if local.changed().await.is_err() {
                    break;
                }
            }
        });
        self.sharing = Some(Sharing { number, task });
    }

    /// Keeps what the peer said, and answers with this device's state if it hasn't yet.
    pub(crate) fn heard_state(&mut self, said: DeviceState) {
        self.share_state();
        let (Some(inner), Some(sharing)) = (self.node_inner(), self.sharing.as_ref()) else {
            return;
        };
        #[cfg(test)]
        inner
            .states
            .received
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let said = clean(said);
        let old = lock(&inner.states.remote).insert(self.peer, (sharing.number, said.clone()));
        if old.is_none_or(|(_, old)| old != said) {
            inner.presence_tx.send_modify(|v| *v += 1);
        }
    }

    /// The session is over, or its peer is silent: what it said no longer holds.
    pub(crate) fn forget_state(&mut self) {
        let Some(sharing) = self.sharing.take() else {
            return;
        };
        sharing.task.abort();
        let Some(inner) = self.node_inner() else {
            return;
        };
        let gone = {
            let mut remote = lock(&inner.states.remote);
            let mine = remote
                .get(&self.peer)
                .is_some_and(|(n, _)| *n == sharing.number);
            mine && remote.remove(&self.peer).is_some()
        };
        if gone {
            inner.presence_tx.send_modify(|v| *v += 1);
        }
    }
}

/// How the last link attempt ended, as the keeper sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The dial did not reach the peer.
    DialFailed,
    /// The link was up and went silent (its watchdog gave up), or reset.
    Lost,
    /// The peer said it is going away (quit, pause, suspend).
    Away,
    /// The peer refused this device (not paired there, busy, another version, a changed key).
    Refused,
    /// The peer closed it in an ordinary way.
    Ended,
}

/// What the keeper does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Dial,
    Wait(Duration),
}

/// After an attempt ended in `o`, with `failures` failures in a row counting this one.
pub fn next_step(o: Outcome, failures: u32) -> Step {
    match o {
        Outcome::DialFailed | Outcome::Lost => match failures {
            0 | 1 => Step::Wait(RETRY[0]),
            2 => Step::Wait(RETRY[1]),
            _ => Step::Wait(STEADY),
        },
        // Events usually bring it back sooner (the PC's probe at start or resume); the timer is the safety net.
        Outcome::Away | Outcome::Refused | Outcome::Ended => Step::Wait(STEADY),
    }
}

/// The first step when a link is wanted again: a dial, unless a link dial to that peer failed a moment ago.
pub fn first_step(since_failure: Option<Duration>) -> Step {
    match since_failure {
        Some(d) if d < AFTER_FAILURE => Step::Wait(AFTER_FAILURE - d),
        _ => Step::Dial,
    }
}

fn outcome_of_end(end: Option<End>) -> Outcome {
    match end {
        Some(End::PeerAway) => Outcome::Away,
        Some(End::PeerRefused) => Outcome::Refused,
        Some(End::PeerIdle | End::PeerDone) => Outcome::Ended,
        Some(End::Lost) | None => Outcome::Lost,
        Some(End::Local) => Outcome::Ended,
    }
}

fn outcome_of_error(e: &Error, end: Option<End>) -> Outcome {
    match (e, end) {
        (_, Some(End::PeerAway)) => Outcome::Away,
        (Error::NotPaired | Error::Busy | Error::VersionMismatch(_) | Error::PeerChanged, _) => {
            Outcome::Refused
        }
        (Error::Rejected, _) => Outcome::Refused,
        (_, Some(End::PeerRefused)) => Outcome::Refused,
        _ => Outcome::DialFailed,
    }
}

/// The node's links: wanted or not, one task per peer while wanted.
pub(crate) struct Links {
    wanted: watch::Sender<bool>,
    tasks: Mutex<HashMap<PeerId, tokio::task::JoinHandle<()>>>,
    kick: Notify,
    /// Bumped by every kick, so a kick that lands while a task is dialing (not waiting) is not lost.
    kick_gen: std::sync::atomic::AtomicU64,
    failed_at: Mutex<HashMap<PeerId, Instant>>,
    rt: tokio::runtime::Handle,
    /// Link dials made (tests count them).
    dials: std::sync::atomic::AtomicU32,
    /// Set by shutdown: no link task starts after it.
    stopped: std::sync::atomic::AtomicBool,
    /// Probes asked for after a failed link dial (tests count them).
    rediscovers: std::sync::atomic::AtomicU32,
    /// When a failed link dial last probed for each peer.
    probed_at: Mutex<HashMap<PeerId, Instant>>,
}

impl Links {
    pub(crate) fn new() -> Self {
        Self {
            wanted: watch::channel(false).0,
            tasks: Mutex::default(),
            kick: Notify::new(),
            kick_gen: 0.into(),
            failed_at: Mutex::default(),
            rt: tokio::runtime::Handle::current(),
            dials: 0.into(),
            stopped: false.into(),
            rediscovers: 0.into(),
            probed_at: Mutex::default(),
        }
    }
}

impl Node {
    /// `true` while this device's screen is on and its app is up: hold one quiet session
    /// to each paired peer. `false` closes them as idle and leaves no task and no timer behind. Safe to call often.
    pub fn set_link_wanted(&self, on: bool) {
        let links = &self.inner.links;
        if links.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        links.wanted.send_replace(on);
        if !on {
            return;
        }
        let peers: Vec<PeerId> = lock(&self.inner.store)
            .list()
            .iter()
            .map(|p| p.id)
            .collect();
        let mut tasks = lock(&links.tasks);
        tasks.retain(|_, h| !h.is_finished());
        for peer in peers {
            if tasks.contains_key(&peer) {
                continue;
            }
            let node = self.clone();
            tasks.insert(peer, links.rt.spawn(run_link(node, peer)));
        }
    }

    /// What this device tells `peer` over the link from now on.
    pub fn set_device_state(&self, peer: &PeerId, s: DeviceState) {
        lock(&self.inner.states.local)
            .entry(*peer)
            .or_default()
            .send_if_modified(|old| {
                let changed = *old != s;
                *old = s;
                changed
            });
    }

    /// What `peer` last said about itself; only while linked.
    pub fn device_state(&self, peer: &PeerId) -> Option<DeviceState> {
        lock(&self.inner.states.remote)
            .get(peer)
            .map(|(_, s)| s.clone())
    }

    #[cfg(test)]
    pub(crate) fn states_received(&self) -> u32 {
        self.inner
            .states
            .received
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Follows [`Self::set_link_wanted`].
    pub(crate) fn watch_link_wanted(&self) -> watch::Receiver<bool> {
        self.inner.links.wanted.subscribe()
    }

    /// Something changed that may make a peer reachable (the network): waiting links dial now, on a fresh schedule.
    pub fn kick_links(&self) {
        self.inner
            .links
            .kick_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.links.kick.notify_waiters();
    }

    /// Ends every link task now (shutdown: a task that holds the node keeps its port).
    pub(crate) fn stop_links(&self) {
        self.inner
            .links
            .stopped
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.links.wanted.send_replace(false);
        for (_, h) in lock(&self.inner.links.tasks).drain() {
            h.abort();
        }
    }

    /// A pairing made again starts with a clean link (no "failed a moment ago").
    pub(crate) fn forget_link_failure(&self, peer: &PeerId) {
        lock(&self.inner.links.failed_at).remove(peer);
    }

    /// Ends `peer`'s link task (unpaired).
    pub(crate) fn stop_link(&self, peer: &PeerId) {
        if let Some(h) = lock(&self.inner.links.tasks).remove(peer) {
            h.abort();
        }
    }

    #[cfg(test)]
    pub(crate) fn link_tasks(&self) -> usize {
        let mut tasks = lock(&self.inner.links.tasks);
        tasks.retain(|_, h| !h.is_finished());
        tasks.len()
    }

    #[cfg(test)]
    pub(crate) fn link_rediscovers(&self) -> u32 {
        self.inner
            .links
            .rediscovers
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn link_dials(&self) -> u32 {
        self.inner
            .links
            .dials
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Why a wait ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wake {
    /// The link is no longer wanted: end the task.
    Unwanted,
    /// A network change: the retry schedule starts over (ruling P14).
    Kicked,
    /// A contact from the peer, or the timer.
    Due,
}

/// Waits for the next reason to dial.
async fn wait_for(
    node: &Node,
    peer: PeerId,
    wanted: &mut watch::Receiver<bool>,
    contact: &mut tokio::sync::broadcast::Receiver<PeerId>,
    timeout: Duration,
    kicked_since: u64,
) -> Wake {
    let sleep = tokio::time::sleep(timeout);
    tokio::pin!(sleep);
    loop {
        // Registered before the counter is read, so a kick between the two is not lost (a kick during the last
        // attempt counts too).
        let kicked = node.inner.links.kick.notified();
        tokio::pin!(kicked);
        kicked.as_mut().enable();
        if node
            .inner
            .links
            .kick_gen
            .load(std::sync::atomic::Ordering::SeqCst)
            != kicked_since
        {
            return Wake::Kicked;
        }
        tokio::select! {
            biased;
            r = wanted.changed() => {
                if r.is_err() || !*wanted.borrow() {
                    return Wake::Unwanted;
                }
            }
            () = &mut kicked => return Wake::Kicked,
            c = contact.recv() => match c {
                Ok(p) if p == peer => return Wake::Due,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Wake::Unwanted,
            },
            () = &mut sleep => return Wake::Due,
        }
    }
}

/// Holds a link until it ends. `None`: it was closed because it is no longer wanted.
async fn hold(mut s: Session, wanted: &mut watch::Receiver<bool>) -> Option<Outcome> {
    // The dialling side speaks first; the other answers on the same session.
    s.share_state();
    loop {
        tokio::select! {
            biased;
            r = wanted.changed() => {
                if r.is_err() || !*wanted.borrow() {
                    s.close_idle();
                    return None;
                }
            }
            m = s.recv() => match m {
                // Nothing is expected on a link; anything that comes is ignored.
                Ok(Some(_)) => {}
                Err(Error::Timeout) => return Some(Outcome::Lost),
                Ok(None) | Err(_) => {
                    let _ = tokio::time::timeout(Duration::from_secs(2), s.closed()).await;
                    return Some(outcome_of_end(s.conn.close_reason().map(|r| crate::end_of(&r))));
                }
            },
        }
    }
}

async fn run_link(node: Node, peer: PeerId) {
    loop {
        keep_link(&node, peer).await;
        // Leave only under the tasks lock, after looking at `wanted` once more: a quick off-on that saw this task
        // still running did not start another one, so this one must carry on. The peer store is read first and
        // never under the tasks lock: the store is shared with the app, so the two are never held together.
        let paired = lock(&node.inner.store).get(&peer).is_some();
        let mut tasks = lock(&node.inner.links.tasks);
        let again = *node.inner.links.wanted.borrow()
            && !node
                .inner
                .links
                .stopped
                .load(std::sync::atomic::Ordering::SeqCst)
            && paired;
        if !again {
            tasks.remove(&peer);
            return;
        }
    }
}

/// One stretch of wanting the link: returns when it is no longer wanted, or the peer is gone.
async fn keep_link(node: &Node, peer: PeerId) {
    let node = node.clone();
    let mut wanted = node.inner.links.wanted.subscribe();
    let since_failure = lock(&node.inner.links.failed_at)
        .get(&peer)
        .map(|t| t.elapsed());
    let mut step = first_step(since_failure);
    // The last try failed and the link is wanted again (the screen came on): look for the peer too, so one that is
    // back answers now. A screen coming on is the user's own act, so this one probe is not rate-limited.
    let mut look = since_failure.is_some();
    let mut failures = 0u32;
    let mut kicks = node
        .inner
        .links
        .kick_gen
        .load(std::sync::atomic::Ordering::SeqCst);
    loop {
        if !*wanted.borrow() || lock(&node.inner.store).get(&peer).is_none() {
            return;
        }
        // Only contacts newer than the last attempt count: those that came while the link was up, or during the
        // dial, are old news (they would skip the waits).
        let mut contact = node.inner.contact_tx.subscribe();
        if std::mem::take(&mut look) {
            look_for(&node, peer);
        }
        let wake = match step {
            Step::Dial => Wake::Due,
            Step::Wait(d) => wait_for(&node, peer, &mut wanted, &mut contact, d, kicks).await,
        };
        if wake == Wake::Kicked {
            // A new network: the failures on the old one say nothing about this one.
            failures = 0;
        }
        let go = wake != Wake::Unwanted;
        if !go || lock(&node.inner.store).get(&peer).is_none() {
            return;
        }
        // Kicks from now on count for the next wait.
        kicks = node
            .inner
            .links
            .kick_gen
            .load(std::sync::atomic::Ordering::SeqCst);
        node.inner
            .links
            .dials
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // The dial ends as soon as the link is no longer wanted (the screen went off): no dial runs on with it off.
        let dialed = tokio::select! {
            biased;
            () = until_unwanted(&mut wanted) => return,
            r = node.connect_with(&peer, LINK_DIAL, false) => r,
        };
        let outcome = match dialed {
            (Ok(s), _) => {
                failures = 0;
                lock(&node.inner.links.failed_at).remove(&peer);
                match hold(s, &mut wanted).await {
                    Some(o) => o,
                    None => return,
                }
            }
            (Err(Error::UnknownPeer), _) => return,
            (Err(e), end) => {
                let o = outcome_of_error(&e, end);
                if o == Outcome::DialFailed {
                    lock(&node.inner.links.failed_at).insert(peer, Instant::now());
                    // The saved address may be old (a new lease, another access point): look for the peer again,
                    // at most once per LINK_PROBE_EVERY (its answer is a contact that wakes this task at once).
                    let due = lock(&node.inner.links.probed_at)
                        .get(&peer)
                        .is_none_or(|t| t.elapsed() >= LINK_PROBE_EVERY);
                    if due {
                        look_for(&node, peer);
                    }
                }
                o
            }
        };
        if matches!(outcome, Outcome::DialFailed | Outcome::Lost) {
            failures += 1;
        } else {
            // The peer answered for itself (away, refused, done): network changes from before that are old news.
            kicks = node
                .inner
                .links
                .kick_gen
                .load(std::sync::atomic::Ordering::SeqCst);
        }
        step = next_step(outcome, failures);
    }
}

/// Probes for `peer`; its answer is a contact that wakes a waiting link.
fn look_for(node: &Node, peer: PeerId) {
    let links = &node.inner.links;
    lock(&links.probed_at).insert(peer, Instant::now());
    links
        .rediscovers
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let n = node.clone();
    tokio::spawn(async move { n.rediscover().await });
}

/// Returns once the link is no longer wanted.
async fn until_unwanted(wanted: &mut watch::Receiver<bool>) {
    while *wanted.borrow_and_update() {
        if wanted.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_tried_twice_more_then_on_the_slow_timer() {
        assert_eq!(next_step(Outcome::DialFailed, 1), Step::Wait(RETRY[0]));
        assert_eq!(next_step(Outcome::Lost, 1), Step::Wait(RETRY[0]));
        assert_eq!(next_step(Outcome::DialFailed, 2), Step::Wait(RETRY[1]));
        assert_eq!(next_step(Outcome::DialFailed, 3), Step::Wait(STEADY));
        assert_eq!(next_step(Outcome::Lost, 9), Step::Wait(STEADY));
    }

    #[test]
    fn a_peer_that_said_no_or_went_away_is_tried_again_on_the_slow_timer() {
        for o in [Outcome::Away, Outcome::Refused, Outcome::Ended] {
            assert_eq!(next_step(o, 0), Step::Wait(STEADY), "{o:?}");
        }
    }

    #[test]
    fn the_screen_coming_on_right_after_a_failed_dial_does_not_dial_again() {
        assert_eq!(first_step(None), Step::Dial);
        assert_eq!(first_step(Some(Duration::ZERO)), Step::Wait(AFTER_FAILURE));
        // Only what is left is waited: most of a minute gone means a short wait, not another whole minute.
        let left = Duration::from_millis(10);
        assert_eq!(first_step(Some(AFTER_FAILURE - left)), Step::Wait(left));
        assert_eq!(first_step(Some(AFTER_FAILURE)), Step::Dial);
    }

    #[test]
    fn ends_and_errors_map_to_what_the_keeper_does() {
        assert_eq!(outcome_of_end(Some(End::PeerAway)), Outcome::Away);
        assert_eq!(outcome_of_end(Some(End::Lost)), Outcome::Lost);
        assert_eq!(outcome_of_end(None), Outcome::Lost);
        assert_eq!(outcome_of_end(Some(End::PeerDone)), Outcome::Ended);
        assert_eq!(
            outcome_of_error(&Error::Unreachable, None),
            Outcome::DialFailed
        );
        assert_eq!(
            outcome_of_error(&Error::Closed, Some(End::PeerAway)),
            Outcome::Away
        );
        assert_eq!(outcome_of_error(&Error::NotPaired, None), Outcome::Refused);
        assert_eq!(outcome_of_error(&Error::Busy, None), Outcome::Refused);
    }
}
