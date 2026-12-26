//! Per-peer quotas (M7.8): a paired but misbehaving device cannot exhaust the node by opening sessions in a loop
//! or offering many large files at once, and other devices are unaffected. Pure and shared (`Arc`), so the
//! rules are tested without a network. Permits release what they hold when dropped.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use pb_identity::PeerId;

/// Sessions one paired peer may have open at once. Relay itself can hold close to ten for one phone at the extreme
/// (the main session, screen, camera, audio each way, control, concurrent file batches and clipboard sends), so the
/// limit leaves room above that and still bounds a misbehaving peer.
pub const MAX_SESSIONS_PER_PEER: usize = 16;
/// File offers one peer may make in a minute.
pub const MAX_OFFERS_PER_PEER_PER_MIN: usize = 30;
/// How long an offer counts against the per-minute limit.
pub const OFFER_WINDOW: Duration = Duration::from_secs(60);
/// Free space always left on the disk (the same margin as an incoming file's own check).
pub const KEEP_FREE_BYTES: u64 = 256 * 1024 * 1024;

/// File offers this device makes to one peer in a minute: a little under what the peer accepts
/// ([`MAX_OFFERS_PER_PEER_PER_MIN`], counted when they arrive), so a large batch waits instead of being refused.
pub const MAX_OUTGOING_OFFERS_PER_MIN: usize = 28;

/// How long to wait before the next file offer to a peer, given when the recent ones went (`sent`, oldest first).
/// Zero means it may go now, and its time is recorded; otherwise nothing is recorded.
pub fn slot_wait(sent: &mut VecDeque<Instant>, now: Instant) -> Duration {
    while sent
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= OFFER_WINDOW)
    {
        sent.pop_front();
    }
    if sent.len() < MAX_OUTGOING_OFFERS_PER_MIN {
        sent.push_back(now);
        return Duration::ZERO;
    }
    sent.front().map_or(Duration::ZERO, |t| {
        (*t + OFFER_WINDOW).saturating_duration_since(now)
    })
}

/// The recent file offers this process made, per peer.
static OUTGOING: Mutex<Option<HashMap<PeerId, VecDeque<Instant>>>> = Mutex::new(None);

/// Waits until a file offer to `peer` stays under its per-minute limit, then takes the slot.
pub async fn outgoing_offer_slot(peer: PeerId) {
    loop {
        let wait = {
            let mut g = OUTGOING.lock().unwrap_or_else(|p| p.into_inner());
            let map = g.get_or_insert_with(HashMap::new);
            slot_wait(map.entry(peer).or_default(), Instant::now())
        };
        if wait.is_zero() {
            return;
        }
        tokio::time::sleep(wait).await;
    }
}

/// The batches that already took their slot.
static SLOTTED: Mutex<Vec<(PeerId, u64)>> = Mutex::new(Vec::new());

/// Like [`outgoing_offer_slot`], once for all the files of batch `id`.
pub async fn outgoing_batch_slot(peer: PeerId, id: u64) {
    let has = SLOTTED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&(peer, id));
    if !has {
        outgoing_offer_slot(peer).await;
        let mut s = SLOTTED.lock().unwrap_or_else(|p| p.into_inner());
        if s.len() >= 64 {
            s.remove(0);
        }
        s.push((peer, id));
    }
}

/// As if this process had just made all its offers to `peer`.
#[cfg(test)]
pub(crate) fn fill_outgoing(peer: PeerId) {
    let mut g = OUTGOING.lock().unwrap_or_else(|p| p.into_inner());
    g.get_or_insert_with(HashMap::new).insert(
        peer,
        std::iter::repeat_n(Instant::now(), MAX_OUTGOING_OFFERS_PER_MIN).collect(),
    );
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaRefusal {
    TooManySessions,
    TooManyOffers,
    NotEnoughSpace,
}

#[derive(Default)]
struct PeerState {
    sessions: usize,
    offers: VecDeque<Instant>,
    /// Bytes promised to offers that are still being received.
    reserved: u64,
}

#[derive(Default)]
struct Inner {
    peers: HashMap<PeerId, PeerState>,
}

/// The quotas of every paired peer, cloneable (a shared handle).
#[derive(Clone, Default)]
pub struct PeerQuotas {
    inner: Arc<Mutex<Inner>>,
}

/// One open session; dropping it frees the slot.
pub struct SessionPermit {
    quotas: PeerQuotas,
    peer: PeerId,
}

/// One accepted offer's reserved bytes; dropping it releases the reservation.
pub struct OfferPermit {
    quotas: PeerQuotas,
    peer: PeerId,
    size: u64,
}

impl PeerQuotas {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A slot for a new session from `peer`, or `None` when it already has [`MAX_SESSIONS_PER_PEER`].
    pub fn open_session(&self, peer: PeerId) -> Option<SessionPermit> {
        let mut g = self.lock();
        let st = g.peers.entry(peer).or_default();
        if st.sessions >= MAX_SESSIONS_PER_PEER {
            return None;
        }
        st.sessions += 1;
        Some(SessionPermit {
            quotas: self.clone(),
            peer,
        })
    }

    /// Admits a file offer of `size` bytes from `peer` when `free` bytes are free on the disk. At most
    /// [`MAX_OFFERS_PER_PEER_PER_MIN`] offers a minute, and this peer's reservations plus `size` plus
    /// [`KEEP_FREE_BYTES`] must fit in `free`.
    pub fn offer(
        &self,
        peer: PeerId,
        size: u64,
        free: u64,
        now: Instant,
    ) -> Result<OfferPermit, QuotaRefusal> {
        let mut g = self.lock();
        let st = g.peers.entry(peer).or_default();
        while st
            .offers
            .front()
            .is_some_and(|t| now.duration_since(*t) >= OFFER_WINDOW)
        {
            st.offers.pop_front();
        }
        if st.offers.len() >= MAX_OFFERS_PER_PEER_PER_MIN {
            return Err(QuotaRefusal::TooManyOffers);
        }
        let needed = st
            .reserved
            .saturating_add(size)
            .saturating_add(KEEP_FREE_BYTES);
        if needed > free {
            return Err(QuotaRefusal::NotEnoughSpace);
        }
        st.offers.push_back(now);
        st.reserved = st.reserved.saturating_add(size);
        Ok(OfferPermit {
            quotas: self.clone(),
            peer,
            size,
        })
    }

    /// Drops a peer's state (it was unpaired).
    pub fn forget(&self, peer: &PeerId) {
        self.lock().peers.remove(peer);
    }
}

impl Drop for SessionPermit {
    fn drop(&mut self) {
        let mut g = self.quotas.lock();
        if let Some(st) = g.peers.get_mut(&self.peer) {
            st.sessions = st.sessions.saturating_sub(1);
        }
    }
}

impl Drop for OfferPermit {
    fn drop(&mut self) {
        let mut g = self.quotas.lock();
        if let Some(st) = g.peers.get_mut(&self.peer) {
            st.reserved = st.reserved.saturating_sub(self.size);
        }
    }
}

#[cfg(test)]
mod tests {
    use pb_identity::Identity;

    use super::*;

    /// A batch of 40 photos: the receiver refuses the 31st offer in a minute, and the sender used to show it as
    /// declined and drop it (Part 12, T1). The sender waits for a slot instead, a little under the limit.
    #[test]
    fn a_sender_waits_for_a_slot_instead_of_going_over_the_limit() {
        let t0 = Instant::now();
        let mut sent = VecDeque::new();
        for i in 0..MAX_OUTGOING_OFFERS_PER_MIN {
            assert_eq!(
                slot_wait(&mut sent, t0 + Duration::from_millis(i as u64)),
                Duration::ZERO
            );
        }
        const { assert!(MAX_OUTGOING_OFFERS_PER_MIN < MAX_OFFERS_PER_PEER_PER_MIN) };
        let now = t0 + Duration::from_secs(1);
        let wait = slot_wait(&mut sent, now);
        assert_eq!(wait, OFFER_WINDOW - Duration::from_secs(1));
        assert_eq!(
            sent.len(),
            MAX_OUTGOING_OFFERS_PER_MIN,
            "a refused slot is not taken"
        );
        // Once the oldest has left the window, the next one goes at once.
        assert_eq!(
            slot_wait(&mut sent, t0 + OFFER_WINDOW + Duration::from_millis(1)),
            Duration::ZERO
        );
    }

    fn peer(n: u8) -> PeerId {
        Identity::from_seed([n; 32]).peer_id()
    }

    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_session_past_the_quota_is_refused() {
        let q = PeerQuotas::default();
        let held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).expect("within quota"))
            .collect();
        assert!(
            q.open_session(peer(1)).is_none(),
            "one past the quota is refused"
        );
        drop(held);
    }

    #[test]
    fn a_closed_session_frees_its_slot() {
        let q = PeerQuotas::default();
        let held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).unwrap())
            .collect();
        assert!(q.open_session(peer(1)).is_none());
        drop(held.into_iter().next());
        assert!(q.open_session(peer(1)).is_some(), "one closed, one opens");
    }

    #[test]
    fn the_thirty_first_offer_in_a_minute_is_refused() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        for _ in 0..MAX_OFFERS_PER_PEER_PER_MIN {
            drop(q.offer(peer(1), 1, 100 * GB, now).expect("within quota"));
        }
        assert_eq!(
            q.offer(peer(1), 1, 100 * GB, now).err(),
            Some(QuotaRefusal::TooManyOffers)
        );
        // A minute later the window has passed.
        assert!(q.offer(peer(1), 1, 100 * GB, now + OFFER_WINDOW).is_ok());
    }

    #[test]
    fn in_flight_offers_count_against_free_space() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let free = 10 * GB + KEEP_FREE_BYTES;
        let first = q.offer(peer(1), 6 * GB, free, now).expect("fits");
        // 6 GB is promised; another 6 GB would not fit in 10 GB.
        assert_eq!(
            q.offer(peer(1), 6 * GB, free, now).err(),
            Some(QuotaRefusal::NotEnoughSpace)
        );
        // Finishing the first releases its reservation.
        drop(first);
        assert!(q.offer(peer(1), 6 * GB, free, now).is_ok());
    }

    #[test]
    fn other_peers_are_not_affected() {
        let q = PeerQuotas::default();
        let now = Instant::now();
        let _held: Vec<_> = (0..MAX_SESSIONS_PER_PEER)
            .map(|_| q.open_session(peer(1)).unwrap())
            .collect();
        for _ in 0..MAX_OFFERS_PER_PEER_PER_MIN {
            drop(q.offer(peer(1), 1, 100 * GB, now).unwrap());
        }
        assert!(
            q.open_session(peer(2)).is_some(),
            "another peer still opens sessions"
        );
        assert!(
            q.offer(peer(2), 1, 100 * GB, now).is_ok(),
            "and still makes offers"
        );
    }

    #[test]
    fn an_unpaired_peer_is_forgotten() {
        let q = PeerQuotas::default();
        let _s = q.open_session(peer(1)).unwrap();
        q.forget(&peer(1));
        assert!(q.lock().peers.is_empty());
    }
}
