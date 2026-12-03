//! What this device knows about each paired peer: one answer for every screen that shows it.
//!
//! No timer and no probe: everything here is learned from events that happen anyway (a connection opens or
//! closes in either direction, an authenticated discovery packet arrives, a dial starts or fails).
//!
//! * **Connected**: at least one authenticated connection that finished its Hello is open right now.
//! * **Connecting**: nothing is open and a dial is in flight.
//! * **Ready**: nothing is open; the last thing seen said the peer is up.
//! * **Away**: the peer said it was going away (quit, pause, suspend, switched off).
//! * **CantReach**: the last thing that happened was a failed dial or a connection that went silent.
//! * **Unknown**: nothing seen yet in this run.
//!
//! How a connection ended matters ([`End`]): only a close made by the peer is a sign of life. A connection that
//! timed out says the opposite, and one this device closed says nothing about the peer.
//!
//! A crash or a power cut while nothing is open cannot be seen until the next contact: the price of no keepalive.

use pb_identity::PeerId;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Unknown,
    Connecting,
    Connected,
    Ready,
    Away,
    CantReach,
}

/// How a connection ended, as far as this device can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The peer closed a link it held only while its screen was on: it is still there.
    PeerIdle,
    /// The peer said it is going away (quit, pause, suspend, switched off, "disconnect everything").
    PeerAway,
    /// The peer refused this device (not paired there, busy, incompatible): asking again will not help.
    PeerRefused,
    /// The peer closed in the ordinary way (a finished session).
    PeerDone,
    /// This device closed it: that says nothing about the peer.
    Local,
    /// It went silent: timed out, reset, a transport error, or a session watchdog gave up on it.
    Lost,
}

/// One peer's state and when it was last heard from (milliseconds since the Unix epoch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkInfo {
    pub peer: PeerId,
    pub link: Link,
    pub last_contact_ms: Option<u64>,
}

/// What the peer reads as while nothing is open: decided by the last event, never by comparing clocks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Rest {
    #[default]
    Unknown,
    Ready,
    Away,
    CantReach,
}

#[derive(Default, Clone, Copy)]
struct Entry {
    open: u32,
    /// When the newest connection finished its Hello. One opened after a lost one shows the peer answering
    /// since (a phone restarted without a clean close dials again before its old connection is lost).
    newest_open_ms: Option<u64>,
    dialing: u32,
    rest: Rest,
    last_contact_ms: Option<u64>,
}

impl Entry {
    fn link(&self) -> Link {
        if self.open > 0 {
            return Link::Connected;
        }
        // A dial says Connecting only while nothing is known to be wrong: over Can't reach or Away it would hide
        // what is known (a background dial can take 40 s).
        if self.dialing > 0 && matches!(self.rest, Rest::Unknown | Rest::Ready) {
            return Link::Connecting;
        }
        match self.rest {
            Rest::Unknown => Link::Unknown,
            Rest::Ready => Link::Ready,
            Rest::Away => Link::Away,
            Rest::CantReach => Link::CantReach,
        }
    }

    /// A last contact at `at`, kept only if it is newer than the one known.
    fn heard_until(&mut self, at: u64) {
        if self.last_contact_ms.is_none_or(|c| c < at) {
            self.last_contact_ms = Some(at);
        }
    }

    fn alive(&mut self, now: u64) {
        self.rest = Rest::Ready;
        self.last_contact_ms = Some(now);
    }
}

/// How long an open connection may be silent before the session watchdog ends it (lib.rs `DEFAULT_WATCHDOG`).
const SILENT_MS: u64 = 15_000;

#[derive(Default)]
pub struct Presence {
    peers: HashMap<PeerId, Entry>,
}

impl Presence {
    /// A connection to or from `peer` finished its Hello. Returns whether the shown state changed.
    pub fn opened(&mut self, peer: PeerId, now: u64) -> bool {
        self.change(peer, |e| {
            e.open += 1;
            e.newest_open_ms = Some(now);
            e.alive(now);
        })
    }

    /// A connection ended. `was_open` says whether [`Self::opened`] was called for it (one that never finished its
    /// Hello was not). Never creates an entry: a close that arrives after [`Self::forget`] is dropped.
    pub fn closed(&mut self, peer: PeerId, end: End, was_open: bool, now: u64) -> bool {
        self.closed_since(peer, end, was_open, None, now)
    }

    /// [`Self::closed`] for a connection whose Hello finished at `opened_ms`: a loss of it says nothing when a
    /// newer connection to the same peer opened after it.
    pub fn closed_since(
        &mut self,
        peer: PeerId,
        end: End,
        was_open: bool,
        opened_ms: Option<u64>,
        now: u64,
    ) -> bool {
        if !self.peers.contains_key(&peer) {
            return false;
        }
        self.change(peer, |e| {
            if was_open {
                e.open = e.open.saturating_sub(1);
            }
            match end {
                // Opened before the peer said it is going away: it does not bring the peer back.
                End::PeerIdle | End::PeerDone if e.rest == Rest::Away => {
                    e.last_contact_ms = Some(now)
                }
                End::PeerIdle | End::PeerDone => e.alive(now),
                End::PeerAway => {
                    e.rest = Rest::Away;
                    e.last_contact_ms = Some(now);
                }
                // Alive, but it will not talk to this device: the last resting state stands.
                End::PeerRefused => e.last_contact_ms = Some(now),
                // An open connection that ended here or went silent was answering until at most the session
                // watchdog's time before the end (a quieter one is ended by it): never later than the truth.
                End::Local => {
                    if was_open {
                        e.heard_until(now.saturating_sub(SILENT_MS));
                    }
                }
                End::Lost => {
                    // Another connection still open shows the peer answering. So does one opened after this one
                    // that was heard from within the watchdog's time (it went silent no earlier than that): the
                    // loss then changes nothing shown.
                    let newer = opened_ms.is_some_and(|o| e.newest_open_ms.is_some_and(|n| n > o));
                    let heard_lately = e
                        .last_contact_ms
                        .is_some_and(|t| t > now.saturating_sub(SILENT_MS));
                    if e.open == 0 && !(newer && heard_lately) {
                        e.rest = Rest::CantReach;
                    }
                    if was_open {
                        e.heard_until(now.saturating_sub(SILENT_MS));
                    }
                }
            }
        })
    }

    /// An authenticated packet from the peer (keyed discovery): its node is up.
    pub fn heard(&mut self, peer: PeerId, now: u64) -> bool {
        self.change(peer, |e| e.alive(now))
    }

    /// A dial to the peer started (`true`) or ended (`false`).
    pub fn dialing(&mut self, peer: PeerId, on: bool) -> bool {
        self.change(peer, |e| {
            e.dialing = if on {
                e.dialing + 1
            } else {
                e.dialing.saturating_sub(1)
            };
        })
    }

    /// A dial to the peer failed: it was never reached.
    pub fn dial_failed(&mut self, peer: PeerId) -> bool {
        self.change(peer, |e| e.rest = Rest::CantReach)
    }

    /// The pairing was removed.
    pub fn forget(&mut self, peer: &PeerId) -> bool {
        self.peers.remove(peer).is_some()
    }

    pub fn link(&self, peer: &PeerId) -> Link {
        self.peers.get(peer).map_or(Link::Unknown, Entry::link)
    }

    pub fn info(&self, peer: PeerId) -> LinkInfo {
        let e = self.peers.get(&peer).copied().unwrap_or_default();
        LinkInfo {
            peer,
            link: e.link(),
            last_contact_ms: e.last_contact_ms,
        }
    }

    /// Changes whenever any peer's last contact does (a newer one alone changes no state, but is shown).
    pub fn contact_stamp(&self) -> u64 {
        self.peers
            .values()
            .map(|e| e.last_contact_ms.unwrap_or(0))
            .fold(0u64, u64::wrapping_add)
    }

    fn change(&mut self, peer: PeerId, f: impl FnOnce(&mut Entry)) -> bool {
        let before = self.link(&peer);
        f(self.peers.entry(peer).or_default());
        before != self.link(&peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: u8) -> PeerId {
        pb_identity::Identity::from_seed([n; 32]).peer_id()
    }

    /// Audit (Part 8): the phone's Home said "last seen 2 h ago" right after a two-hour link closed. A connection
    /// that was open until it closed here or was lost was contact until then.
    #[test]
    fn a_link_that_ends_here_or_is_lost_keeps_a_fresh_last_contact() {
        let mut s = Presence::default();
        s.opened(p(1), 10_000);
        s.closed(p(1), End::Local, true, 7_200_000);
        assert_eq!(s.info(p(1)).last_contact_ms, Some(7_200_000 - 15_000));
        s.opened(p(1), 7_300_000);
        s.closed(p(1), End::Lost, true, 9_000_000);
        assert_eq!(s.info(p(1)).last_contact_ms, Some(9_000_000 - 15_000));
        assert_eq!(s.link(&p(1)), Link::CantReach);
    }

    /// A phone restarted without a clean close: its new connection opens before the old one is declared lost. The
    /// late loss says nothing about a peer that is answering on the other one (Part 12, link review L1).
    #[test]
    fn a_lost_connection_while_a_newer_one_is_open_leaves_no_cant_reach() {
        let mut s = Presence::default();
        s.opened(p(1), 10_000);
        s.opened(p(1), 20_000);
        s.closed_since(p(1), End::Lost, true, Some(10_000), 30_000);
        assert_eq!(s.link(&p(1)), Link::Connected);
        // This PC then closes the newer one itself (pause, quit): no loss of its own.
        s.closed(p(1), End::Local, true, 40_000);
        assert_ne!(s.link(&p(1)), Link::CantReach);
    }

    /// A held link that once overlapped a short transfer and is lost much later is a real loss.
    #[test]
    fn a_real_loss_long_after_an_overlap_reads_cant_reach() {
        let mut s = Presence::default();
        s.opened(p(1), 10_000);
        s.opened(p(1), 20_000);
        s.closed(p(1), End::PeerDone, true, 25_000);
        s.closed_since(p(1), End::Lost, true, Some(10_000), 600_000);
        assert_eq!(s.link(&p(1)), Link::CantReach);
    }

    /// Same restart, but the newer connection ends idle (the phone's screen went off) before the old one is lost.
    #[test]
    fn a_loss_older_than_the_last_contact_leaves_no_cant_reach() {
        let mut s = Presence::default();
        s.opened(p(1), 10_000);
        s.opened(p(1), 20_000);
        s.closed(p(1), End::PeerIdle, true, 22_000);
        s.closed_since(p(1), End::Lost, true, Some(10_000), 30_000);
        assert_eq!(s.link(&p(1)), Link::Ready);
    }

    #[test]
    fn nothing_seen_reads_unknown() {
        assert_eq!(Presence::default().link(&p(1)), Link::Unknown);
    }

    #[test]
    fn a_connection_either_way_reads_connected_and_a_finished_one_reads_ready() {
        let mut s = Presence::default();
        assert!(s.opened(p(1), 10));
        assert_eq!(s.link(&p(1)), Link::Connected);
        assert!(
            !s.opened(p(1), 11),
            "a second connection changes nothing shown"
        );
        s.closed(p(1), End::PeerDone, true, 20);
        assert_eq!(s.link(&p(1)), Link::Connected, "one is still open");
        assert!(s.closed(p(1), End::PeerDone, true, 30));
        assert_eq!(s.link(&p(1)), Link::Ready);
        assert_eq!(s.info(p(1)).last_contact_ms, Some(30));
    }

    /// The defect this rewrite fixes: a peer that went silent must not read as there.
    #[test]
    fn a_connection_that_timed_out_reads_cant_reach() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        assert!(s.closed(p(1), End::Lost, true, 70));
        assert_eq!(s.link(&p(1)), Link::CantReach);
        assert_eq!(
            s.info(p(1)).last_contact_ms,
            Some(10),
            "a timeout is not a contact"
        );
    }

    #[test]
    fn a_local_close_is_not_a_sign_of_life() {
        let mut s = Presence::default();
        s.dial_failed(p(1));
        s.opened(p(1), 10);
        s.dial_failed(p(1));
        s.closed(p(1), End::Local, true, 99);
        assert_eq!(s.link(&p(1)), Link::CantReach, "what was known stands");
        assert_eq!(s.info(p(1)).last_contact_ms, Some(10));
    }

    #[test]
    fn a_peer_that_is_going_away_reads_away_until_it_is_seen_again() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        assert!(s.closed(p(1), End::PeerAway, true, 20));
        assert_eq!(s.link(&p(1)), Link::Away);
        assert_eq!(
            s.info(p(1)).last_contact_ms,
            Some(20),
            "it was there when it said so"
        );
        assert!(s.heard(p(1), 50));
        assert_eq!(s.link(&p(1)), Link::Ready);
    }

    #[test]
    fn an_idle_close_reads_ready() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.closed(p(1), End::PeerIdle, true, 20);
        assert_eq!(s.link(&p(1)), Link::Ready);
    }

    /// A paused PC closes before Hello: the connection was never counted, and it must not read Connected.
    #[test]
    fn a_refused_connection_never_reads_connected() {
        let mut s = Presence::default();
        s.dialing(p(1), true);
        assert_eq!(s.link(&p(1)), Link::Connecting);
        s.closed(p(1), End::PeerAway, false, 5);
        s.dialing(p(1), false);
        assert_eq!(s.link(&p(1)), Link::Away);
    }

    /// One that never opened must not take another connection's count with it.
    #[test]
    fn an_unopened_close_leaves_an_open_connection_counted() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.closed(p(1), End::Lost, false, 11);
        assert_eq!(s.link(&p(1)), Link::Connected);
    }

    #[test]
    fn a_failed_dial_reads_cant_reach_until_the_peer_is_heard_again() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.closed(p(1), End::PeerDone, true, 20);
        assert!(s.dial_failed(p(1)));
        assert_eq!(s.link(&p(1)), Link::CantReach);
        assert!(s.heard(p(1), 40), "an authenticated packet proves it is up");
        assert_eq!(s.link(&p(1)), Link::Ready);
    }

    #[test]
    fn a_failed_dial_never_hides_an_open_connection() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.dial_failed(p(1));
        assert_eq!(s.link(&p(1)), Link::Connected);
    }

    #[test]
    fn a_dial_in_flight_reads_connecting_and_ends_with_its_result() {
        let mut s = Presence::default();
        assert!(s.dialing(p(1), true));
        assert_eq!(s.link(&p(1)), Link::Connecting);
        // The failure shows as soon as it is known, while the dial is still winding down.
        assert!(s.dial_failed(p(1)));
        assert_eq!(s.link(&p(1)), Link::CantReach);
        assert!(!s.dialing(p(1), false));
        assert_eq!(s.link(&p(1)), Link::CantReach);
    }

    /// Device check 2026-12-01: the PC was killed and a background dial in flight showed "Connecting" for 40 s.
    /// A dial says Connecting only while nothing is known to be wrong.
    #[test]
    fn a_dial_over_a_known_bad_state_keeps_saying_it() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.closed(p(1), End::Lost, true, 20);
        s.dialing(p(1), true);
        assert_eq!(s.link(&p(1)), Link::CantReach);
        s.dialing(p(1), false);
        s.closed(p(1), End::PeerAway, false, 30);
        s.dialing(p(1), true);
        assert_eq!(s.link(&p(1)), Link::Away);
        // Nothing known, or the peer was there: a dial is Connecting.
        let mut t = Presence::default();
        t.dialing(p(2), true);
        assert_eq!(t.link(&p(2)), Link::Connecting);
        t.heard(p(2), 5);
        assert_eq!(t.link(&p(2)), Link::Connecting);
    }

    /// A connection that closes in the ordinary way after the peer said it is going away was opened before: it
    /// does not bring the peer back (only a new contact does). Found as a flaky two-node test, 2026-12-01.
    #[test]
    fn an_ordinary_close_after_going_away_stays_away() {
        let mut s = Presence::default();
        s.opened(p(1), 10);
        s.opened(p(1), 11);
        s.closed(p(1), End::PeerAway, true, 20);
        s.closed(p(1), End::PeerDone, true, 21);
        assert_eq!(s.link(&p(1)), Link::Away);
        s.closed(p(1), End::PeerIdle, false, 22);
        assert_eq!(s.link(&p(1)), Link::Away);
        s.opened(p(1), 30);
        s.closed(p(1), End::PeerDone, true, 31);
        assert_eq!(
            s.link(&p(1)),
            Link::Ready,
            "a new connection is a new contact"
        );
    }

    /// Unpair forgets the peer before its connections close: the late close must not bring the entry back.
    #[test]
    fn a_close_after_forget_creates_no_entry() {
        let mut s = Presence::default();
        s.opened(p(1), 1);
        assert!(s.forget(&p(1)));
        assert!(!s.closed(p(1), End::PeerRefused, true, 2));
        assert_eq!(s.link(&p(1)), Link::Unknown);
        assert_eq!(s.info(p(1)).last_contact_ms, None);
    }

    #[test]
    fn peers_are_independent() {
        let mut s = Presence::default();
        s.opened(p(1), 1);
        assert_eq!(s.link(&p(2)), Link::Unknown);
    }
}
